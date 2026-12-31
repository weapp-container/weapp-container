//! Real macOS memory-pressure producer and simulator host subscription owner
//! for ordinary mini-program `wx.onMemoryWarning` / `wx.offMemoryWarning`.
//!
//! Mini-game packs keep their independent `game.event` path and never attach
//! this host service. Non-macOS targets do not fabricate a fake producer.

use crate::SimulatorError;
use container_bridge::BridgeBatch;
use container_host_common::HostSessionError;
use container_ir::CapabilitySupport;
use container_runtime::{
    HostApiEvent, HostApiProvider, HostRequest, NetworkType, ProviderContext, ProviderError,
    ProviderStart, SandboxProvider, Session,
};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::fmt;

/// WeChat Mini Program `wx.onMemoryWarning` level for moderate pressure.
pub const MEMORY_WARNING_LEVEL_MODERATE: u8 = 5;
/// WeChat Mini Program `wx.onMemoryWarning` level for low-memory warning.
pub const MEMORY_WARNING_LEVEL_LOW: u8 = 10;
/// WeChat Mini Program `wx.onMemoryWarning` level for critical memory pressure.
pub const MEMORY_WARNING_LEVEL_CRITICAL: u8 = 15;

/// Account epoch used by simulator host service subscriptions.
pub(crate) const SIMULATOR_MEMORY_WARNING_ACCOUNT_EPOCH: u64 = 1;

/// Policy controlling whether the simulator attaches the host memory-pressure
/// producer for ordinary mini-programs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MemoryWarningProviderMode {
    /// Attach the real platform memory-pressure producer when available
    /// (currently macOS `DISPATCH_SOURCE_TYPE_MEMORYPRESSURE`); leave
    /// `wx.onMemoryWarning` unregistered and unsupported when unavailable.
    #[default]
    Auto,
    /// Do not attach any memory-pressure producer (degrades to unsupported).
    Disabled,
}

/// Validate a documented WeChat `wx.onMemoryWarning` level (`5`, `10`, `15`).
/// Never accept `0` or fabricated levels.
pub const fn is_valid_memory_warning_level(level: u8) -> bool {
    matches!(
        level,
        MEMORY_WARNING_LEVEL_MODERATE | MEMORY_WARNING_LEVEL_LOW | MEMORY_WARNING_LEVEL_CRITICAL
    )
}

#[cfg(target_os = "macos")]
mod platform {
    use super::{MEMORY_WARNING_LEVEL_CRITICAL, MEMORY_WARNING_LEVEL_LOW};
    use std::collections::VecDeque;
    use std::ffi::{c_char, c_void};
    use std::fmt;
    use std::ptr;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};

    #[cfg(test)]
    pub(crate) const DISPATCH_MEMORYPRESSURE_NORMAL: usize = 0x01;
    pub(crate) const DISPATCH_MEMORYPRESSURE_WARN: usize = 0x02;
    pub(crate) const DISPATCH_MEMORYPRESSURE_CRITICAL: usize = 0x04;
    const MAX_PENDING_EVENTS: usize = 64;

    #[repr(C)]
    struct DispatchSourceTypeS {
        _private: [u8; 0],
    }

    type DispatchObject = *mut c_void;
    type DispatchQueue = *mut c_void;
    type DispatchSource = *mut c_void;
    type DispatchSourceType = *const DispatchSourceTypeS;

    #[link(name = "System")]
    extern "C" {
        static _dispatch_source_type_memorypressure: DispatchSourceTypeS;
        fn dispatch_queue_create(label: *const c_char, attr: *const c_void) -> DispatchQueue;
        fn dispatch_source_create(
            kind: DispatchSourceType,
            handle: usize,
            mask: usize,
            queue: DispatchQueue,
        ) -> DispatchSource;
        fn dispatch_set_context(object: DispatchObject, context: *mut c_void);
        fn dispatch_source_set_event_handler_f(
            source: DispatchSource,
            handler: extern "C" fn(*mut c_void),
        );
        fn dispatch_source_set_cancel_handler_f(
            source: DispatchSource,
            handler: extern "C" fn(*mut c_void),
        );
        fn dispatch_source_get_data(source: DispatchSource) -> usize;
        fn dispatch_resume(object: DispatchObject);
        fn dispatch_source_cancel(source: DispatchSource);
        fn dispatch_release(object: DispatchObject);
    }

    /// Map macOS `DISPATCH_SOURCE_TYPE_MEMORYPRESSURE` flags to WeChat
    /// `wx.onMemoryWarning` levels. Normal/empty flags emit no warning.
    pub(crate) const fn map_pressure_flags(flags: usize) -> Option<u8> {
        if (flags & DISPATCH_MEMORYPRESSURE_CRITICAL) != 0 {
            Some(MEMORY_WARNING_LEVEL_CRITICAL)
        } else if (flags & DISPATCH_MEMORYPRESSURE_WARN) != 0 {
            Some(MEMORY_WARNING_LEVEL_LOW)
        } else {
            None
        }
    }

    struct Inner {
        active: AtomicBool,
        queue: Mutex<VecDeque<u8>>,
    }

    impl Inner {
        fn push_level(&self, level: u8) {
            if let Ok(mut queue) = self.queue.lock() {
                if queue.len() >= MAX_PENDING_EVENTS {
                    queue.pop_front();
                }
                queue.push_back(level);
            }
        }
    }

    struct DispatchContext {
        source: DispatchSource,
        inner: Arc<Inner>,
    }

    extern "C" fn handle_memory_pressure(context: *mut c_void) {
        if context.is_null() {
            return;
        }
        // SAFETY: `context` was created with `Box::into_raw` and is only freed
        // in `cancel_memory_pressure` after GCD guarantees no event handler runs.
        let ctx = unsafe { &*(context as *const DispatchContext) };
        if !ctx.inner.active.load(Ordering::Acquire) {
            return;
        }
        let flags = unsafe { dispatch_source_get_data(ctx.source) };
        if let Some(level) = map_pressure_flags(flags) {
            ctx.inner.push_level(level);
        }
    }

    extern "C" fn cancel_memory_pressure(context: *mut c_void) {
        if context.is_null() {
            return;
        }
        // SAFETY: GCD invokes the cancel handler once after all event handlers
        // have finished, transferring ownership of the boxed context back here.
        unsafe {
            drop(Box::from_raw(context as *mut DispatchContext));
        }
    }

    pub(crate) struct PlatformMemoryPressureSource {
        queue: DispatchQueue,
        source: DispatchSource,
        inner: Arc<Inner>,
    }

    impl fmt::Debug for PlatformMemoryPressureSource {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.debug_struct("PlatformMemoryPressureSource")
                .field("active", &self.inner.active.load(Ordering::Relaxed))
                .finish()
        }
    }

    impl PlatformMemoryPressureSource {
        pub(crate) fn try_start() -> Option<Self> {
            let label = c"dev.weapp-container.simulator.memory-pressure";
            // SAFETY: Valid C string label and null attributes create a serial GCD queue.
            let queue = unsafe { dispatch_queue_create(label.as_ptr(), ptr::null()) };
            if queue.is_null() {
                return None;
            }
            let mask = DISPATCH_MEMORYPRESSURE_WARN | DISPATCH_MEMORYPRESSURE_CRITICAL;
            // SAFETY: `_dispatch_source_type_memorypressure` is a libSystem symbol
            // and `queue` is a non-null serial dispatch queue.
            let source = unsafe {
                dispatch_source_create(
                    ptr::addr_of!(_dispatch_source_type_memorypressure),
                    0,
                    mask,
                    queue,
                )
            };
            if source.is_null() {
                unsafe { dispatch_release(queue) };
                return None;
            }
            let inner = Arc::new(Inner {
                active: AtomicBool::new(true),
                queue: Mutex::new(VecDeque::new()),
            });
            let context = Box::into_raw(Box::new(DispatchContext {
                source,
                inner: Arc::clone(&inner),
            })) as *mut c_void;
            // SAFETY: Context is set before handlers and resumed once; cancel
            // handler frees `context` when `Drop` cancels `source`.
            unsafe {
                dispatch_set_context(source, context);
                dispatch_source_set_event_handler_f(source, handle_memory_pressure);
                dispatch_source_set_cancel_handler_f(source, cancel_memory_pressure);
                dispatch_resume(source);
            }
            Some(Self {
                queue,
                source,
                inner,
            })
        }

        pub(crate) fn push_controlled_level(&self, level: u8) {
            self.inner.push_level(level);
        }

        pub(crate) fn drain_levels(&self) -> Vec<u8> {
            let Ok(mut queue) = self.inner.queue.lock() else {
                return Vec::new();
            };
            queue.drain(..).collect()
        }
    }

    impl Drop for PlatformMemoryPressureSource {
        fn drop(&mut self) {
            self.inner.active.store(false, Ordering::Release);
            // SAFETY: `source` and `queue` were created by GCD and retained by `self`.
            // Cancelling schedules `cancel_memory_pressure` which frees the context.
            unsafe {
                dispatch_source_cancel(self.source);
                dispatch_release(self.source);
                dispatch_release(self.queue);
            }
        }
    }
}

#[cfg(not(target_os = "macos"))]
mod platform {
    #[derive(Debug)]
    pub(crate) struct PlatformMemoryPressureSource;

    impl PlatformMemoryPressureSource {
        pub(crate) fn try_start() -> Option<Self> {
            None
        }

        pub(crate) fn push_controlled_level(&self, _level: u8) {}

        pub(crate) fn drain_levels(&self) -> Vec<u8> {
            Vec::new()
        }
    }
}

pub(crate) use platform::PlatformMemoryPressureSource;
#[cfg(all(test, target_os = "macos"))]
pub(crate) use platform::{
    map_pressure_flags, DISPATCH_MEMORYPRESSURE_CRITICAL, DISPATCH_MEMORYPRESSURE_NORMAL,
    DISPATCH_MEMORYPRESSURE_WARN,
};

/// Headless simulator fallback provider wrapping `SandboxProvider` under a
/// simulator-specific name so `Session::configure_host_services` can attach
/// real host services (such as macOS memory pressure) without disabling the
/// simulator's existing sandbox APIs.
pub(crate) struct SimulatorSandboxProvider {
    sandbox: SandboxProvider,
}

impl SimulatorSandboxProvider {
    pub(crate) fn new() -> Self {
        Self {
            sandbox: SandboxProvider::new(),
        }
    }
}

impl HostApiProvider for SimulatorSandboxProvider {
    fn stable_sync_capabilities(&self) -> bool {
        self.sandbox.stable_sync_capabilities()
    }

    fn name(&self) -> &'static str {
        "simulator-sandbox"
    }

    fn capabilities(&self) -> BTreeMap<String, CapabilitySupport> {
        let mut capabilities = self.sandbox.capabilities();
        capabilities
            .entry("wx.createCanvasContext".to_owned())
            .or_insert(CapabilitySupport::Full);
        capabilities
    }

    fn sync_file_snapshot(&self) -> BTreeMap<String, Vec<u8>> {
        self.sandbox.sync_file_snapshot()
    }

    fn supports_sync_filesystem(&self) -> bool {
        self.sandbox.supports_sync_filesystem()
    }

    fn provider_file(&self, path: &str) -> Option<Vec<u8>> {
        self.sandbox.provider_file(path)
    }

    fn store_provider_file(&mut self, path: &str, bytes: Vec<u8>) -> Result<(), ProviderError> {
        self.sandbox.store_provider_file(path, bytes)
    }

    fn cancel(&mut self, token: &str) -> bool {
        self.sandbox.cancel(token)
    }

    fn update_network_type(&mut self, network_type: NetworkType) -> Result<(), ProviderError> {
        self.sandbox.update_network_type(network_type)
    }

    fn current_network_type(&self) -> NetworkType {
        self.sandbox.current_network_type()
    }

    fn device_snapshot(&self) -> Value {
        self.sandbox.device_snapshot()
    }

    fn set_screen_brightness(&mut self, value: f64) -> Result<(), ProviderError> {
        self.sandbox.set_screen_brightness(value)
    }

    fn set_battery(&mut self, level: u8, charging: bool) -> Result<(), ProviderError> {
        self.sandbox.set_battery(level, charging)
    }

    fn permission_snapshot(&self) -> Value {
        self.sandbox.permission_snapshot()
    }

    fn set_permission(&mut self, permission: &str, granted: bool) -> Result<(), ProviderError> {
        self.sandbox.set_permission(permission, granted)
    }

    fn location_updates_active(&self) -> bool {
        self.sandbox.location_updates_active()
    }

    fn clipboard_text(&self) -> String {
        self.sandbox.clipboard_text()
    }

    fn replace_clipboard(&mut self, text: String) -> Result<(), ProviderError> {
        self.sandbox.replace_clipboard(text)
    }

    fn call(
        &mut self,
        name: &str,
        payload: &Map<String, Value>,
        context: &ProviderContext,
    ) -> Result<Value, ProviderError> {
        self.sandbox.call(name, payload, context)
    }

    fn start_call(
        &mut self,
        name: &str,
        payload: &Map<String, Value>,
        context: &ProviderContext,
    ) -> ProviderStart {
        self.sandbox.start_call(name, payload, context)
    }
}

#[derive(Debug)]
struct ActiveMemoryWarningSubscription {
    call_id: String,
    next_sequence: u64,
}

pub(crate) struct SimulatorMemoryWarningHost {
    source: PlatformMemoryPressureSource,
    session_id: String,
    account_epoch: u64,
    subscriptions: BTreeMap<String, ActiveMemoryWarningSubscription>,
}

impl fmt::Debug for SimulatorMemoryWarningHost {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SimulatorMemoryWarningHost")
            .field("source", &self.source)
            .field("session_id", &self.session_id)
            .field("active_subscriptions", &self.subscriptions.len())
            .finish()
    }
}

impl SimulatorMemoryWarningHost {
    pub(crate) fn new(
        source: PlatformMemoryPressureSource,
        session_id: String,
        account_epoch: u64,
    ) -> Self {
        Self {
            source,
            session_id,
            account_epoch,
            subscriptions: BTreeMap::new(),
        }
    }

    pub(crate) fn active_subscription_count(&self) -> usize {
        self.subscriptions.len()
    }

    pub(crate) fn handle_request(
        &mut self,
        request: HostRequest,
        session: &mut Session,
        batch: &mut BridgeBatch,
    ) -> Result<Option<HostRequest>, SimulatorError> {
        match request {
            HostRequest::Call {
                call_id,
                method,
                payload,
                ..
            } if method == "wx.onMemoryWarning" => {
                if let Some(subscription_id) = payload
                    .get("subscriptionId")
                    .and_then(Value::as_str)
                    .filter(|id| !id.is_empty())
                {
                    self.subscriptions.insert(
                        subscription_id.to_owned(),
                        ActiveMemoryWarningSubscription {
                            call_id: call_id.clone(),
                            next_sequence: 1,
                        },
                    );
                }
                let completed = session
                    .complete_host_api_call(&call_id, Ok(json!({})))
                    .map_err(HostSessionError::from)?;
                batch.messages.extend(completed.messages);
                Ok(None)
            }
            HostRequest::Cancel { ref call_id } => {
                let removed = self
                    .subscriptions
                    .iter()
                    .find(|(_, entry)| entry.call_id == *call_id)
                    .map(|(id, _)| id.clone());
                if let Some(subscription_id) = removed {
                    self.subscriptions.remove(&subscription_id);
                    Ok(None)
                } else {
                    Ok(Some(request))
                }
            }
            other => Ok(Some(other)),
        }
    }

    pub(crate) fn drain_and_dispatch(
        &mut self,
        session: &mut Session,
    ) -> Result<BridgeBatch, SimulatorError> {
        let levels = self.source.drain_levels();
        if levels.is_empty() || self.subscriptions.is_empty() {
            return Ok(BridgeBatch::new(Vec::new()));
        }
        let mut combined = Vec::new();
        let ids: Vec<String> = self.subscriptions.keys().cloned().collect();
        for level in levels {
            if !is_valid_memory_warning_level(level) {
                continue;
            }
            for subscription_id in &ids {
                let Some(entry) = self.subscriptions.get_mut(subscription_id) else {
                    continue;
                };
                let sequence = entry.next_sequence;
                entry.next_sequence = entry.next_sequence.saturating_add(1);
                let delivered = session
                    .dispatch_host_api_event(HostApiEvent {
                        session_id: self.session_id.clone(),
                        account_epoch: self.account_epoch,
                        subscription_id: subscription_id.clone(),
                        sequence,
                        value: json!({ "level": level }),
                        object_id: None,
                        event: Some("MemoryWarning".to_owned()),
                    })
                    .map_err(HostSessionError::from)?;
                combined.extend(delivered.messages);
            }
        }
        Ok(BridgeBatch::new(combined))
    }

    pub(crate) fn inject_level(
        &mut self,
        level: u8,
        session: &mut Session,
    ) -> Result<BridgeBatch, SimulatorError> {
        if !is_valid_memory_warning_level(level) {
            return Err(SimulatorError::Config(format!(
                "invalid memory warning level {level}; expected 5, 10, or 15"
            )));
        }
        self.source.push_controlled_level(level);
        self.drain_and_dispatch(session)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_warning_level_validation_rejects_zero_and_unknown_values() {
        assert!(is_valid_memory_warning_level(MEMORY_WARNING_LEVEL_MODERATE));
        assert!(is_valid_memory_warning_level(MEMORY_WARNING_LEVEL_LOW));
        assert!(is_valid_memory_warning_level(MEMORY_WARNING_LEVEL_CRITICAL));
        assert!(!is_valid_memory_warning_level(0));
        assert!(!is_valid_memory_warning_level(1));
        assert!(!is_valid_memory_warning_level(20));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_memory_pressure_flags_map_only_warn_and_critical_and_source_starts() {
        assert_eq!(map_pressure_flags(0), None);
        assert_eq!(map_pressure_flags(DISPATCH_MEMORYPRESSURE_NORMAL), None);
        assert_eq!(
            map_pressure_flags(DISPATCH_MEMORYPRESSURE_WARN),
            Some(MEMORY_WARNING_LEVEL_LOW)
        );
        assert_eq!(
            map_pressure_flags(DISPATCH_MEMORYPRESSURE_CRITICAL),
            Some(MEMORY_WARNING_LEVEL_CRITICAL)
        );
        assert_eq!(
            map_pressure_flags(DISPATCH_MEMORYPRESSURE_WARN | DISPATCH_MEMORYPRESSURE_CRITICAL),
            Some(MEMORY_WARNING_LEVEL_CRITICAL)
        );
        let source = PlatformMemoryPressureSource::try_start()
            .expect("macOS DISPATCH_SOURCE_TYPE_MEMORYPRESSURE should initialize");
        assert!(source.drain_levels().is_empty());
        drop(source);
    }
}
