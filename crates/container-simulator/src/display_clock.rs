//! Interactive WebSurface only. The CoreVideo thread never touches a Session,
//! enters JavaScript, blocks on the owner, or queues work per missed refresh.
use crate::Simulator;
use container_bridge::BridgeBatch;
use container_runtime::Session;
use std::collections::BTreeMap;
use std::ffi::c_void;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

type Link = *mut c_void;
type Callback =
    extern "C" fn(Link, *const c_void, *const c_void, u64, *mut u64, *mut c_void) -> i32;

#[link(name = "CoreVideo", kind = "framework")]
extern "C" {
    fn CVDisplayLinkCreateWithActiveCGDisplays(link: *mut Link) -> i32;
    fn CVDisplayLinkSetOutputCallback(link: Link, callback: Callback, context: *mut c_void) -> i32;
    fn CVDisplayLinkStart(link: Link) -> i32;
    fn CVDisplayLinkStop(link: Link) -> i32;
    fn CVDisplayLinkRelease(link: Link);
    fn CVGetCurrentHostTime() -> u64;
}

// Opaque, never-dereferenced cookies rather than borrowed Rust pointers. A late
// callback after stop/reload cannot reach a retired owner or a reused link.
static NEXT_COOKIE: AtomicUsize = AtomicUsize::new(1);
static TICKS: Mutex<BTreeMap<usize, u64>> = Mutex::new(BTreeMap::new());

extern "C" fn refresh(
    _: Link,
    _: *const c_void,
    _: *const c_void,
    _: u64,
    _: *mut u64,
    context: *mut c_void,
) -> i32 {
    if let Ok(mut ticks) = TICKS.try_lock() {
        if let Some(latest) = ticks.get_mut(&(context as usize)) {
            // SAFETY: CoreVideo's host clock takes no arguments and is thread-safe.
            *latest = unsafe { CVGetCurrentHostTime() };
        }
    }
    0
}

#[derive(Debug)]
struct DisplayLink {
    raw: Link,
    cookie: usize,
    last_refresh: Instant,
}

impl DisplayLink {
    fn start() -> Result<Self, i32> {
        let mut raw = std::ptr::null_mut();
        // SAFETY: on success CoreVideo transfers one retained reference. The
        // guard releases it even if registration or startup fails.
        let result = unsafe { CVDisplayLinkCreateWithActiveCGDisplays(&mut raw) };
        if result != 0 || raw.is_null() {
            return Err(result);
        }
        let cookie = NEXT_COOKIE.fetch_add(1, Ordering::Relaxed);
        let link = Self {
            raw,
            cookie,
            last_refresh: Instant::now(),
        };
        TICKS.lock().unwrap().insert(cookie, 0);
        // SAFETY: the function and mailbox live for the process lifetime. No
        // mailbox lock is held across any link lifecycle operation.
        let result = unsafe { CVDisplayLinkSetOutputCallback(raw, refresh, cookie as *mut c_void) };
        if result != 0 {
            return Err(result);
        }
        // SAFETY: the link is retained and the callback registered above.
        let result = unsafe { CVDisplayLinkStart(raw) };
        if result != 0 {
            return Err(result);
        }
        Ok(link)
    }

    fn take_refresh(&mut self) -> u64 {
        let mut ticks = TICKS.lock().unwrap();
        let latest = std::mem::take(
            ticks
                .get_mut(&self.cookie)
                .expect("registered display link"),
        );
        if latest != 0 {
            self.last_refresh = Instant::now();
        }
        latest
    }
}

impl Drop for DisplayLink {
    fn drop(&mut self) {
        TICKS.lock().unwrap().remove(&self.cookie);
        // SAFETY: the owner is outside the callback, holds the sole reference,
        // and has already made in-flight callbacks harmless. Stop also accepts
        // an unstarted link (returns kCVReturnDisplayLinkNotRunning).
        unsafe {
            CVDisplayLinkStop(self.raw);
            CVDisplayLinkRelease(self.raw);
        }
    }
}

#[derive(Debug)]
pub(super) struct DisplayClock {
    link: Option<DisplayLink>,
    unavailable: bool,
    trace: bool,
}

impl Simulator {
    /// Opt a live WebSurface session into display pacing. Deterministic CLI,
    /// automation and other hosts retain their ordinary timer clock.
    pub fn enable_web_display_clock(&mut self) {
        self.display_clock.get_or_insert_with(|| DisplayClock {
            link: None,
            unavailable: false,
            trace: std::env::var("WEAPP_CONTAINER_DISPLAY_TRACE").as_deref() == Ok("1"),
        });
    }
}

impl DisplayClock {
    pub(super) fn stop(&mut self) {
        self.link = None;
    }

    pub(super) fn poll(
        &mut self,
        session: &mut Session,
        now_ns: u64,
        frame_due: bool,
    ) -> BridgeBatch {
        let mut host_time = 0;
        if let Some(link) = self.link.as_mut().filter(|_| frame_due) {
            // The display is the source of refreshes; the preview's target FPS
            // is a ceiling. Keep only the latest tick while the gate is closed.
            host_time = link.take_refresh();
            // A disconnected/asleep display may silently stop signaling even
            // when creation and start succeeded. Never strand a pending RAF.
            if host_time == 0 && link.last_refresh.elapsed() > Duration::from_millis(500) {
                self.stop();
                self.unavailable = true;
                if self.trace {
                    eprintln!("weapp-simulator: CVDisplayLink stalled; using timer fallback");
                }
            }
        }
        if self.unavailable {
            return session.poll_timers(now_ns);
        }
        let (batch, pending, tasks) = session.poll_timers_with_display(now_ns, host_time != 0);
        if self.trace && host_time != 0 && tasks != 0 {
            eprintln!("weapp-simulator: CVDisplayLink hostTime={host_time} frameTasks={tasks}");
        }
        if !pending {
            self.stop();
        } else if self.link.is_none() {
            match DisplayLink::start() {
                Ok(link) => self.link = Some(link),
                Err(code) => {
                    self.unavailable = true;
                    if self.trace {
                        eprintln!(
                            "weapp-simulator: CVDisplayLink failed ({code}); using timer fallback"
                        );
                    }
                }
            }
        }
        batch
    }
}
