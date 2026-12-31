impl Default for V8Config {
    fn default() -> Self {
        Self {
            heap_limit_bytes: Some(128 * 1024 * 1024),
        }
    }
}

#[cfg(feature = "v8-native")]
struct HostEnvironmentTransports {
    batch_call: v8::Global<v8::Function>,
    installer: v8::Global<v8::Function>,
    incarnations: v8::Global<v8::Function>,
    event_factory: v8::Global<v8::Function>,
    channel_binding: v8::Global<v8::Function>,
    lifecycle_notification: v8::Global<v8::Function>,
    route_notification: v8::Global<v8::Function>,
    rejection_collector: v8::Global<v8::Function>,
    flush_rejections: v8::Global<v8::Function>,
}

#[cfg(feature = "v8-native")]
struct NativePromiseRejections {
    collector: Option<v8::Global<v8::Function>>,
    failed: std::cell::Cell<bool>,
}

// The slot holds only an address into NativeV8's stable boxed owner. NativeV8
// remains thread-affine; no callback or Global is shared with another Session.
#[cfg(feature = "v8-native")]
struct PromiseRejectionSlot(usize);

/// The native provider is kept behind a feature so the portable workspace can
/// build without downloading a V8 archive. Each JS turn holds a scoped isolate
/// lock, allowing a validated development candidate to coexist with the active
/// session and either instance to be disposed independently. The adapter stays
/// thread-affine even though V8's shared isolate supports cross-thread locking.
#[cfg(feature = "v8-native")]
type SharedWasmAssets =
    std::cell::RefCell<std::sync::Arc<std::collections::BTreeMap<String, Vec<u8>>>>;

#[cfg(feature = "v8-native")]
struct NativeV8 {
    batch_call: Option<v8::Global<v8::Function>>,
    host_environment: Option<v8::Global<v8::Function>>,
    receiver_incarnations: Option<v8::Global<v8::Function>>,
    receiver_event: Option<v8::Global<v8::Function>>,
    event_channel_binding: Option<v8::Global<v8::Function>>,
    lifecycle_notification: Option<v8::Global<v8::Function>>,
    route_notification: Option<v8::Global<v8::Function>>,
    flush_rejections: Option<v8::Global<v8::Function>>,
    promise_rejections: Box<NativePromiseRejections>,
    context: v8::Global<v8::Context>,
    isolate: v8::SharedIsolate,
    modules: std::collections::BTreeMap<u64, String>,
    sync_host_api: Option<Box<std::sync::Arc<dyn container_core::SyncHostApi>>>,
    // Stable callback data; declared after the isolate so it outlives its VM.
    api_delivery_provider: Box<container_core::ApiDeliveryProviderSlot>,
    performance_origin: Box<std::time::Instant>,
    performance_lifetime: std::sync::Arc<container_core::PerformanceLifetime>,
    // Box keeps the Arc handle itself at a stable address for V8 External
    // callbacks; the extra allocation is intentional and scoped here.
    #[allow(clippy::redundant_allocation)]
    log_manager: Box<std::sync::Arc<container_core::LogManagerJournal>>,
    #[allow(clippy::redundant_allocation)]
    buffer_urls: Box<std::sync::Arc<container_core::BufferUrlStore>>,
    terminal_resources: std::sync::Arc<container_core::EngineTerminalResources>,
    route_rewrite: std::rc::Rc<container_core::RouteRewriteSlot>,
    offscreen_text: Box<container_core::offscreen_text::Slot>,
    wasm_assets: Box<SharedWasmAssets>,
    workers: Box<worker::Host>,
    #[cfg(all(feature = "native-webgl", target_os = "macos"))]
    webgl: Box<native_webgl::Host>,
    _owner: std::marker::PhantomData<std::rc::Rc<()>>,
}

#[cfg(feature = "v8-native")]
impl Drop for NativeV8 {
    fn drop(&mut self) {
        self.terminal_resources.retire();
        self.workers.shutdown_all();
        let mut isolate = self.isolate.lock();
        isolate.set_promise_reject_callback(Self::ignore_promise_rejection);
        isolate.remove_slot::<PromiseRejectionSlot>();
        isolate.remove_slot::<std::sync::Arc<container_core::EngineTerminalResources>>();
        self.promise_rejections.collector = None;
    }
}

#[cfg(feature = "v8-native")]
impl fmt::Debug for NativeV8 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NativeV8")
            .field("modules", &self.modules.len())
            .field(
                "terminating",
                &self.isolate.thread_safe_handle().is_execution_terminating(),
            )
            .finish()
    }
}

#[derive(Debug)]
#[cfg_attr(not(feature = "v8-native"), derive(Clone, PartialEq, Eq))]
pub struct V8Engine {
    config: V8Config,
    loaded_modules: usize,
    interrupted: bool,
    #[cfg(feature = "v8-native")]
    deferred_storage_commit: bool,
    #[cfg(feature = "v8-native")]
    native: Option<NativeV8>,
}

pub trait JsEngineAdapter {
    fn engine_name(&self) -> &'static str;
    fn mode(&self) -> EngineMode;
    fn load_module_batch(&mut self, modules: &[&[u8]]) -> Result<usize, EngineError>;
    fn interrupt(&mut self);
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EngineError {
    EmptyModule,
    InvalidUtf8,
    Interrupted,
    NativeBackendUnavailable,
    Runtime(String),
    Execution(container_core::EngineError),
}

impl fmt::Display for EngineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyModule => f.write_str("module batch contains an empty module"),
            Self::InvalidUtf8 => f.write_str("module is not valid UTF-8"),
            Self::Interrupted => f.write_str("engine execution was interrupted"),
            Self::NativeBackendUnavailable => {
                f.write_str("V8 native backend is unavailable in this build")
            }
            Self::Runtime(message) => write!(f, "V8 runtime error: {message}"),
            Self::Execution(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for EngineError {}

// Storage admission permits a value at depth 128; its diagnostic effect adds
// envelope containers. Bound native JSON before using serde's recursive parser
// with its default 128-container restriction disabled. This changes only the
// depth budget; native result bytes/nodes retain their existing contract.
#[cfg(feature = "v8-native")]
fn decode_native_result_json(encoded: &str) -> Result<serde_json::Value, String> {
    let (mut quoted, mut escaped, mut nesting) = (false, false, 0usize);
    for byte in encoded.bytes() {
        if quoted {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == b'"' {
                quoted = false;
            }
        } else {
            match byte {
                b'"' => quoted = true,
                b'[' | b'{' => {
                    nesting += 1;
                    if nesting > 256 {
                        return Err("native result JSON nesting exceeds 256 containers".into());
                    }
                }
                b']' | b'}' => {
                    nesting = nesting
                        .checked_sub(1)
                        .ok_or("invalid native result JSON nesting")?;
                }
                _ => {}
            }
        }
    }
    let mut decoder = serde_json::Deserializer::from_str(encoded);
    decoder.disable_recursion_limit();
    let mut values = decoder.into_iter::<serde_json::Value>();
    let value = values
        .next()
        .ok_or("native result JSON is empty")?
        .map_err(|error| error.to_string())?;
    if let Some(trailing) = values.next() {
        return Err(match trailing {
            Ok(_) => "native result JSON has a trailing value".into(),
            Err(error) => error.to_string(),
        });
    }
    Ok(value)
}
// Read native termination while the TryCatch still owns its exception. V8's
// isolate-level flag is transient and may be reset when that scope unwinds.
#[cfg(feature = "v8-native")]
fn native_transport_error(
    scope: &v8::PinnedRef<'_, v8::TryCatch<v8::HandleScope>>,
    message: &str,
) -> container_core::EngineError {
    if scope.has_terminated() || scope.is_execution_terminating() {
        if let Some(resources) =
            scope.get_slot::<std::sync::Arc<container_core::EngineTerminalResources>>()
        {
            resources.retire();
        }
        container_core::EngineError::new(
            container_core::EngineErrorCode::Interrupted,
            "V8 was interrupted",
        )
    } else {
        container_core::EngineError::new(container_core::EngineErrorCode::Call, message)
    }
}

#[cfg(feature = "v8-native")]
fn latch_native_control_result<T>(
    interrupted: &mut bool,
    result: Result<T, container_core::EngineError>,
) -> Result<T, container_core::EngineError> {
    if matches!(&result, Err(error) if error.code == container_core::EngineErrorCode::Interrupted) {
        *interrupted = true;
    }
    result
}

impl EngineError {
    /// Preserve execution-control failures across the legacy adapter API.
    pub fn into_core_error(self) -> container_core::EngineError {
        match self {
            Self::Execution(error) => error,
            Self::Interrupted => container_core::EngineError::new(
                container_core::EngineErrorCode::Interrupted,
                "V8 was interrupted",
            ),
            Self::EmptyModule | Self::InvalidUtf8 => container_core::EngineError::new(
                container_core::EngineErrorCode::ModuleLoad,
                self.to_string(),
            ),
            other => container_core::EngineError::new(
                container_core::EngineErrorCode::Call,
                other.to_string(),
            ),
        }
    }
}

