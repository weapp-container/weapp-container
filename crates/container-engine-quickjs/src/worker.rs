//! Each macOS QuickJS worker runs in a separate runtime on its own OS thread.
//! Only owned values and validated package bytes cross the thread boundary.
mod thread;
mod value;

use rquickjs::{Ctx, Exception, Function, Object, Persistent, Value};
use std::{
    cell::RefCell,
    collections::BTreeMap,
    rc::Rc,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{sync_channel, Receiver, SyncSender, TryRecvError},
        Arc, Mutex, Weak,
    },
    thread::JoinHandle,
};
use value::{decode, encode, WorkerValue};

const LIVE_LIMIT: usize = 4;
const QUEUE_LIMIT: usize = 32;
type Callback = Persistent<Function<'static>>;
type Cancels = Arc<Mutex<Vec<Weak<AtomicBool>>>>;
pub(super) type Assets = Rc<RefCell<Arc<BTreeMap<String, Vec<u8>>>>>;

impl super::QuickJsEngine {
    /// 只接收宿主已经验证摘要和路径的包内资源，子线程共享只读快照。
    pub fn set_wasm_assets(&self, assets: BTreeMap<String, Vec<u8>>) {
        if let Some(native) = self.native.as_ref() {
            *native.workers.borrow().wasm.borrow_mut() = Arc::new(assets);
        }
    }

    /// 目录来自 app.json。未声明目录时不允许访问任意工作区和包内脚本。
    pub fn set_worker_scripts(&self, directory: Option<String>, scripts: BTreeMap<String, String>) {
        if let Some(native) = self.native.as_ref() {
            let mut host = native.workers.borrow_mut();
            host.prefix = directory.map(|dir| format!("{dir}/"));
            host.scripts = scripts
                .into_iter()
                .map(|(path, src)| (path, Arc::from(src)))
                .collect();
        }
    }
}

struct Worker {
    id: u64,
    callback: Callback,
    sender: Option<SyncSender<WorkerValue>>,
    inbox: Receiver<WorkerValue>,
    cancelled: Arc<AtomicBool>,
    handle: Option<JoinHandle<Result<(), String>>>,
}

impl Worker {
    fn stop(&mut self) -> Result<(), String> {
        self.cancelled.store(true, Ordering::Release);
        // Disconnect before joining to wake even a completely idle receiver.
        self.sender.take();
        self.join()
    }

    fn join(&mut self) -> Result<(), String> {
        match self.handle.take() {
            None => Ok(()),
            Some(handle) => handle
                .join()
                .map_err(|_| "worker thread failed".to_owned())?,
        }
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

#[derive(Default)]
pub(super) struct Host {
    pub(super) wasm: Assets,
    prefix: Option<String>,
    scripts: BTreeMap<String, Arc<str>>,
    live: Vec<Worker>,
    last_id: u64,
    cancels: Cancels,
}

impl Host {
    pub(super) fn new(execution: &super::ExecutionControl) -> Rc<RefCell<Self>> {
        let host = Self::default();
        let cancels = host.cancels.clone();
        execution.retire_on_fault(move || {
            if let Ok(flags) = cancels.lock() {
                for flag in flags.iter().filter_map(Weak::upgrade) {
                    flag.store(true, Ordering::Release);
                }
            }
        });
        Rc::new(RefCell::new(host))
    }

    fn start(&mut self, path: &str, callback: Callback) -> Result<u64, &'static str> {
        let prefix = self
            .prefix
            .as_ref()
            .ok_or("app.json has not declared a workers directory")?;
        let path = path.trim();
        if !path.starts_with(prefix)
            || !path.ends_with(".js")
            || path.contains("..")
            || path.contains(['\\', '\0'])
            || path.contains("://")
        {
            return Err("invalid worker script path");
        }
        let script = self
            .scripts
            .get(path)
            .ok_or("worker script not found in package")?
            .clone();
        if self.live.len() >= LIVE_LIMIT {
            return Err("concurrent worker limit exceeded");
        }
        let id = self.last_id.checked_add(1).ok_or("worker id exhausted")?;
        let (sender, inbound) = sync_channel(QUEUE_LIMIT);
        let (outbound, inbox) = sync_channel(QUEUE_LIMIT);
        let cancelled = Arc::new(AtomicBool::new(false));
        {
            let mut flags = self
                .cancels
                .lock()
                .map_err(|_| "worker registry unavailable")?;
            flags.retain(|flag| flag.strong_count() != 0);
            flags.push(Arc::downgrade(&cancelled));
        }
        let stop = cancelled.clone();
        let wasm = self.wasm.borrow().clone();
        let handle =
            container_core::spawn_worker_thread(format!("wc-quickjs-worker-{id}"), move || {
                thread::run(script, wasm, inbound, outbound, stop)
            })
            .map_err(|_| "could not start QuickJS worker")?;
        self.last_id = id;
        self.live.push(Worker {
            id,
            callback,
            sender: Some(sender),
            inbox,
            handle: Some(handle),
            cancelled,
        });
        Ok(id)
    }

    pub(super) fn shutdown(&mut self) {
        self.live.clear();
    }

    pub(super) fn install<'js>(ctx: &Ctx<'js>, host: &Rc<RefCell<Self>>) -> rquickjs::Result<()> {
        // Functions live in the JS realm. A weak handle avoids an Rc cycle via
        // the retained dispatcher, which may itself close over a JS worker.
        value::install(ctx)?;
        let weak = Rc::downgrade(host);
        let create = Function::new(
            ctx.clone(),
            move |ctx: Ctx<'js>, path: String, callback: Function<'js>| {
                let host = weak
                    .upgrade()
                    .ok_or_else(|| Exception::throw_message(&ctx, "worker host retired"))?;
                let callback = Persistent::save(&ctx, callback);
                let id = host
                    .borrow_mut()
                    .start(&path, callback)
                    .map_err(|message| Exception::throw_message(&ctx, message))?;
                let bind = || -> rquickjs::Result<Object<'js>> {
                    let object = Object::new_proto(ctx.clone(), None)?;
                    let target = weak.clone();
                    let post =
                        Function::new(ctx.clone(), move |ctx: Ctx<'js>, data: Value<'js>| {
                            // Getters can re-enter terminate(). Never borrow the host during encoding.
                            let message = encode(data)?;
                            let host = target.upgrade().ok_or_else(|| {
                                Exception::throw_message(&ctx, "worker host retired")
                            })?;
                            let host = host.borrow();
                            let sender = host
                                .live
                                .iter()
                                .find(|w| w.id == id)
                                .and_then(|w| w.sender.as_ref())
                                .ok_or_else(|| {
                                    Exception::throw_message(&ctx, "worker is terminated")
                                })?;
                            sender.try_send(message).map_err(|_| {
                                Exception::throw_message(&ctx, "worker queue full or closed")
                            })
                        })?;
                    object.set("post", post)?;
                    let target = weak.clone();
                    object.set(
                        "terminate",
                        Function::new(ctx.clone(), move || {
                            if let Some(host) = target.upgrade() {
                                host.borrow_mut().live.retain(|w| w.id != id);
                            }
                        })?,
                    )?;
                    Ok(object)
                };
                let result = bind();
                if result.is_err() {
                    host.borrow_mut().live.retain(|w| w.id != id);
                }
                result
            },
        )?;
        ctx.globals()
            .set("__container_native_worker_create", create)
    }

    fn next(&mut self, id: u64) -> Option<(Callback, &'static str, WorkerValue)> {
        let index = self.live.iter().position(|w| w.id == id)?;
        let worker = &self.live[index];
        match worker.inbox.try_recv() {
            Ok(data) => Some((worker.callback.clone(), "message", data)),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                let mut ended = self.live.remove(index);
                // A natural exit may still be unwinding its context. Do not
                // turn its pending startup failure into requested cancellation.
                let error = ended.join().err()?;
                Some((ended.callback.clone(), "error", WorkerValue::String(error)))
            }
        }
    }

    pub(super) fn drain(
        ctx: &Ctx<'_>,
        host: &RefCell<Self>,
        execution: &super::ExecutionControl,
    ) -> Result<(), container_core::EngineError> {
        // Freeze the eligible identities only. A listener may terminate itself
        // or its neighbour and start another one while handling this turn.
        let mut ids = [0; LIVE_LIMIT];
        let count = {
            let state = host.borrow();
            for (slot, worker) in ids.iter_mut().zip(&state.live) {
                *slot = worker.id;
            }
            state.live.len()
        };
        for &id in &ids[..count] {
            for _ in 0..QUEUE_LIMIT {
                let event = host.borrow_mut().next(id);
                let Some((callback, kind, value)) = event else {
                    break;
                };
                decode(ctx, value)
                    .and_then(|arg| callback.restore(ctx)?.call::<_, ()>((kind, arg)))
                    .map_err(|error| {
                        super::native_execution_error(
                            execution,
                            ctx,
                            error,
                            container_core::EngineErrorCode::Microtasks,
                        )
                    })?;
                // Termination from a listener's Promise continuation must take
                // effect before deciding whether to deliver another message.
                super::drain_native_jobs(execution, ctx)?;
            }
        }
        Ok(())
    }
}