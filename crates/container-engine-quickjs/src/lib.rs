//! QuickJS integration boundary.
//!
//! The default adapter is deliberately a metadata-only boundary. Native
//! QuickJS bindings can be enabled by downstream hosts without changing the
//! core protocol. This crate never silently falls back between engines.
//!
//! The native bootstrap gives generated mini-program modules their registration
//! globals and a deterministic, host-independent subset of `wx`. Host-visible
//! side effects are appended to queues and can be drained in one bridge batch.

#[allow(unused_macros)]
macro_rules! include_engine_source {
    ($path:literal) => {
        include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/generated/guest/", $path))
    };
}

mod execution;
#[cfg(all(feature = "native-webgl", target_os = "macos"))]
mod metal_preview;
#[cfg(all(feature = "native-webgl", target_os = "macos"))]
mod native_wasm;
#[cfg(all(
    feature = "quickjs-native",
    feature = "native-webgl",
    target_os = "macos"
))]
mod native_webgl;
#[cfg(feature = "quickjs-native")]
mod sprites;
#[cfg(all(feature = "native-webgl", target_os = "macos"))]
pub use metal_preview::MetalPreview;
mod view;
use execution::ExecutionControl;
#[cfg(all(feature = "quickjs-native", not(target_arch = "wasm32")))]
use std::time::Instant as TurnSchedulerInstant;
pub use view::QuickJsViewEngine;
#[cfg(all(feature = "quickjs-native", target_arch = "wasm32"))]
use web_time::Instant as TurnSchedulerInstant;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EngineMode {
    Stub,
    QuickJs,
    Unavailable,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuickJsConfig {
    pub memory_limit_bytes: Option<usize>,
    pub max_stack_bytes: Option<usize>,
}

impl Default for QuickJsConfig {
    fn default() -> Self {
        Self {
            memory_limit_bytes: Some(64 * 1024 * 1024),
            // QuickJS subtracts this value from the current shadow-stack
            // pointer. WASM's default stack is only 1 MiB; a larger limit
            // wraps and converts a catchable RangeError into a hard trap.
            max_stack_bytes: Some(
                if cfg!(all(target_arch = "wasm32", target_os = "unknown")) {
                    256 * 1024
                } else {
                    2 * 1024 * 1024
                },
            ),
        }
    }
}

// Resolve rquickjs-sys's sole ambient clock import inside this WASM
// module. web-time delegates to the actual JavaScript Date clock; generated
// bindings therefore carry ordinary wasm-bindgen imports, with no custom
// env module or WASI authority required from the embedding application.
#[cfg(all(
    target_arch = "wasm32",
    target_os = "unknown",
    feature = "quickjs-native"
))]
#[no_mangle]
pub extern "C" fn __rquickjs_host_now_us() -> f64 {
    web_time::SystemTime::now()
        .duration_since(web_time::UNIX_EPOCH)
        .map(|duration| duration.as_secs_f64() * 1_000_000.0)
        .unwrap_or(0.0)
}

pub struct QuickJsEngine {
    config: QuickJsConfig,
    loaded_modules: usize,
    interrupted: bool,
    #[cfg(feature = "quickjs-native")]
    deferred_storage_commit: bool,
    execution: ExecutionControl,
    #[cfg(feature = "quickjs-native")]
    native: Option<NativeQuickJs>,
}

#[cfg(feature = "quickjs-native")]
struct NativePromiseRejections {
    collector: rquickjs::Persistent<rquickjs::Function<'static>>,
    failed: std::cell::Cell<bool>,
}

#[cfg(feature = "quickjs-native")]
struct NativeQuickJs {
    #[cfg(all(feature = "native-webgl", target_os = "macos"))]
    metal: Option<metal_preview::Registry>,
    #[cfg(all(feature = "native-webgl", target_os = "macos"))]
    webgl: native_webgl::Layers,
    #[cfg(all(feature = "native-webgl", target_os = "macos"))]
    wasm_assets: native_wasm::Assets,
    #[cfg(feature = "testing")]
    testing: rquickjs::Persistent<rquickjs::Function<'static>>,
    batch_call: rquickjs::Persistent<rquickjs::Function<'static>>,
    host_environment: rquickjs::Persistent<rquickjs::Function<'static>>,
    receiver_incarnations: rquickjs::Persistent<rquickjs::Function<'static>>,
    receiver_event: rquickjs::Persistent<rquickjs::Function<'static>>,
    event_channel_binding: rquickjs::Persistent<rquickjs::Function<'static>>,
    lifecycle_notification: rquickjs::Persistent<rquickjs::Function<'static>>,
    route_notification: rquickjs::Persistent<rquickjs::Function<'static>>,
    flush_rejections: rquickjs::Persistent<rquickjs::Function<'static>>,
    promise_rejections: std::rc::Rc<NativePromiseRejections>,
    route_rewrite: std::rc::Rc<container_core::RouteRewriteSlot>,
    api_delivery_provider: std::sync::Arc<container_core::ApiDeliveryProviderSlot>,
    log_manager: std::sync::Arc<container_core::LogManagerJournal>,
    performance_lifetime: std::sync::Arc<container_core::PerformanceLifetime>,
    buffer_urls: std::sync::Arc<container_core::BufferUrlStore>,
    context: rquickjs::Context,
    modules: std::collections::BTreeMap<u64, String>,
    // Drop the persistent function and context before their Runtime owner.
    // rquickjs 0.15 no longer exposes one-step execution on Runtime, so this
    // field is held only to keep that owner alive.
    #[allow(dead_code)]
    runtime: rquickjs::Runtime,
}

#[cfg(feature = "quickjs-native")]
impl Drop for NativeQuickJs {
    fn drop(&mut self) {
        self.log_manager.retire();
        self.performance_lifetime.retire();
        self.buffer_urls.retire();
    }
}

/// Small host-independent subset of the mini-program registration surface.
///
/// We deliberately keep this in the engine adapter instead of teaching every
/// host about `App`/`Page` globals.  The generated weapp-vite modules execute
/// those globals while they are loaded; the runtime can then invoke the
/// registered hooks through the regular batch `Global` call target.
#[cfg(feature = "quickjs-native")]
const MINI_PROGRAM_BOOTSTRAP: &str = concat!(
    include_engine_source!("bootstrap/bootstrap_runtime.js"),
    "\n",
    include_engine_source!("bootstrap/bootstrap_observers.js"),
    "\n",
    include_engine_source!("bootstrap/bootstrap_components.js"),
);

impl std::fmt::Debug for QuickJsEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("QuickJsEngine")
            .field("config", &self.config)
            .field("loaded_modules", &self.loaded_modules)
            .field("interrupted", &self.interrupted)
            .field("mode", &self.mode())
            .finish()
    }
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
    Interrupted,
    NativeBackendUnavailable,
    ScriptError(String),
    Execution(container_core::EngineError),
}

impl std::fmt::Display for EngineError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::EmptyModule => f.write_str("module batch contains an empty module"),
            Self::Interrupted => f.write_str("engine execution was interrupted"),
            Self::NativeBackendUnavailable => {
                f.write_str("QuickJS native backend is unavailable in this build")
            }
            Self::ScriptError(message) => write!(f, "QuickJS script error: {message}"),
            Self::Execution(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for EngineError {}

// Storage admission permits a value at depth 128; its diagnostic effect adds
// envelope containers. Bound native JSON before using serde's recursive parser
// with its default 128-container restriction disabled. This changes only the
// depth budget; native result bytes/nodes retain their existing contract.
#[cfg(feature = "quickjs-native")]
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
impl EngineError {
    /// Preserve execution-control failures across the legacy adapter API.
    pub fn into_core_error(self) -> container_core::EngineError {
        match self {
            Self::Execution(error) => error,
            Self::Interrupted => container_core::EngineError::new(
                container_core::EngineErrorCode::Interrupted,
                "QuickJS was interrupted",
            ),
            Self::EmptyModule => container_core::EngineError::new(
                container_core::EngineErrorCode::ModuleLoad,
                "module batch contains an empty module",
            ),
            other => container_core::EngineError::new(
                container_core::EngineErrorCode::Call,
                other.to_string(),
            ),
        }
    }
}

#[cfg(feature = "quickjs-native")]
fn native_execution_error(
    execution: &ExecutionControl,
    ctx: &rquickjs::Ctx<'_>,
    error: rquickjs::Error,
    code: container_core::EngineErrorCode,
) -> container_core::EngineError {
    let mut message = error.to_string();
    if matches!(error, rquickjs::Error::Exception) {
        let thrown = ctx.catch();
        // Cancellation and timeout take precedence, including over otherwise
        // useful guest diagnostics. Reading an exception must never run guest
        // getters, Proxy traps, toString, or prototype hooks.
        if let Err(interruption) = execution.check() {
            return interruption;
        }
        let detail = if let Some(string) = thrown.as_string() {
            match string.to_string() {
                Ok(message) => Some(message),
                Err(_) => {
                    let _ = ctx.catch();
                    None
                }
            }
        } else if thrown.is_error() {
            native_error_data_message(ctx, &thrown)
        } else {
            None
        };
        if let Some(detail) = detail {
            message = detail;
        }
    }
    execution
        .check()
        .err()
        .unwrap_or_else(|| container_core::EngineError::new(code, message))
}

#[cfg(feature = "quickjs-native")]
fn native_error_data_message(
    ctx: &rquickjs::Ctx<'_>,
    thrown: &rquickjs::Value<'_>,
) -> Option<String> {
    use rquickjs::qjs;

    // JS_IsError checks the native class (a Proxy around Error is false). An
    // actual Error has no exotic getOwnProperty handler, so this C API reads
    // its own descriptor without executing application JavaScript. Never use
    // Object.getOwnPropertyDescriptor or Exception::message at this boundary.
    debug_assert!(thrown.is_error());
    let mut descriptor = qjs::JSPropertyDescriptor {
        flags: 0,
        value: qjs::JS_UNDEFINED,
        getter: qjs::JS_UNDEFINED,
        setter: qjs::JS_UNDEFINED,
    };
    let found = unsafe {
        qjs::JS_GetOwnProperty(
            ctx.as_raw().as_ptr(),
            &mut descriptor,
            thrown.as_raw(),
            qjs::JS_ATOM_message as qjs::JSAtom,
        )
    };
    if found <= 0 {
        // Allocation errors must not leak a pending secondary exception into
        // a later host turn or replace the original execution failure.
        if found < 0 {
            let _ = ctx.catch();
        }
        return None;
    }
    // The bundled QuickJS JS_GetOwnPropertyInternal2 initializes all three fields
    // before returning success. Transfer each owned reference into an RAII
    // Value, even for accessors which we intentionally skip.
    let value = unsafe { rquickjs::Value::from_raw(ctx.clone(), descriptor.value) };
    let _getter = unsafe { rquickjs::Value::from_raw(ctx.clone(), descriptor.getter) };
    let _setter = unsafe { rquickjs::Value::from_raw(ctx.clone(), descriptor.setter) };
    if descriptor.flags & qjs::JS_PROP_GETSET as i32 != 0 {
        return None;
    }
    match value.as_string()?.to_string() {
        Ok(message) => Some(message),
        Err(_) => {
            let _ = ctx.catch();
            None
        }
    }
}

include!("lib_modules/quickjs_setup.rs");
include!("lib_modules/quickjs_runtime.rs");

impl Default for QuickJsEngine {
    fn default() -> Self {
        Self::new(QuickJsConfig::default())
    }
}

impl JsEngineAdapter for QuickJsEngine {
    fn engine_name(&self) -> &'static str {
        "quickjs"
    }

    fn mode(&self) -> EngineMode {
        #[cfg(feature = "quickjs-native")]
        {
            if self.native.is_some() {
                EngineMode::QuickJs
            } else {
                EngineMode::Unavailable
            }
        }
        #[cfg(not(feature = "quickjs-native"))]
        {
            EngineMode::Stub
        }
    }

    fn load_module_batch(&mut self, modules: &[&[u8]]) -> Result<usize, EngineError> {
        if modules.iter().any(|module| module.is_empty()) {
            return Err(EngineError::EmptyModule);
        }
        if self.mode() != EngineMode::QuickJs {
            return Err(EngineError::NativeBackendUnavailable);
        }
        self.with_execution(|engine| {
            for module in modules {
                container_core::JsEngine::load_module(engine, module)?;
            }
            Ok(modules.len())
        })
        .map_err(|error| match error.code {
            container_core::EngineErrorCode::Interrupted => EngineError::Interrupted,
            _ => EngineError::Execution(error),
        })
    }

    fn interrupt(&mut self) {
        self.interrupted = true;
        self.execution.interrupt();
    }
}

impl QuickJsEngine {
    fn load_module_within_turn(
        &mut self,
        module: &[u8],
    ) -> Result<container_core::ModuleId, container_core::EngineError> {
        if module.is_empty() {
            return Err(container_core::EngineError::new(
                container_core::EngineErrorCode::ModuleLoad,
                EngineError::EmptyModule.to_string(),
            ));
        }
        if self.mode() != EngineMode::QuickJs {
            return Err(container_core::EngineError::new(
                container_core::EngineErrorCode::ModuleLoad,
                EngineError::NativeBackendUnavailable.to_string(),
            ));
        }
        if self.interrupted {
            return Err(container_core::EngineError::new(
                container_core::EngineErrorCode::Interrupted,
                EngineError::Interrupted.to_string(),
            ));
        }
        let id = container_core::ModuleId(self.loaded_modules.saturating_add(1) as u64);
        #[cfg(feature = "quickjs-native")]
        if self.native.is_some() {
            let source = String::from_utf8(module.to_vec()).map_err(|error| {
                container_core::EngineError::new(
                    container_core::EngineErrorCode::ModuleLoad,
                    format!("module is not UTF-8: {error}"),
                )
            })?;
            self.install_host_environment_payload_within_turn(
                serde_json::json!({
                    "kind":"module-command", "operation":"anonymous", "id":"",
                    "number":id.0, "source":source,
                }),
                true,
            )?;
            if let Some(native) = &mut self.native {
                native.modules.insert(id.0, source);
            }
        }
        self.loaded_modules = id.0 as usize;
        Ok(id)
    }

    fn call_within_turn(
        &mut self,
        _target: container_core::CallTarget,
        args: container_core::ValueBatch,
    ) -> Result<container_core::ValueBatch, container_core::EngineError> {
        if self.interrupted {
            return Err(container_core::EngineError::new(
                container_core::EngineErrorCode::Interrupted,
                EngineError::Interrupted.to_string(),
            ));
        }
        if self.mode() != EngineMode::QuickJs {
            return Err(container_core::EngineError::new(
                container_core::EngineErrorCode::Call,
                EngineError::NativeBackendUnavailable.to_string(),
            ));
        }
        if matches!(
            &_target,
            container_core::CallTarget::Global { name } if name == "__container_drain_timers"
        ) {
            return self.drain_native_timer_tasks(args);
        }
        #[cfg(feature = "quickjs-native")]
        if let Some(native) = &self.native {
            let args_json = serde_json::to_string(&args).map_err(|error| {
                container_core::EngineError::new(
                    container_core::EngineErrorCode::Call,
                    error.to_string(),
                )
            })?;
            let (module_id, name) = match _target {
                container_core::CallTarget::Global { name } => (None, name),
                container_core::CallTarget::Module { id, export } => (Some(id.0), export),
            };
            return native.context.with(|ctx| {
                let result = || -> rquickjs::Result<String> {
                    let values = ctx.json_parse(args_json.as_bytes())?;
                    let function = native.batch_call.clone().restore(&ctx)?;
                    function.call((module_id, name.as_str(), values))
                };
                let encoded = result().map_err(|error| {
                    native_execution_error(
                        &self.execution,
                        &ctx,
                        error,
                        container_core::EngineErrorCode::Call,
                    )
                })?;
                self.execution.check()?;
                let value = decode_native_result_json(&encoded).map_err(|error| {
                    container_core::EngineError::new(
                        container_core::EngineErrorCode::Call,
                        error.to_string(),
                    )
                })?;
                self.execution.check()?;
                Ok(match value {
                    serde_json::Value::Array(values) => values,
                    value => vec![value],
                })
            });
        }
        Ok(args)
    }

    fn drain_microtasks_within_turn(&mut self) -> Result<(), container_core::EngineError> {
        if self.interrupted {
            return Err(container_core::EngineError::new(
                container_core::EngineErrorCode::Interrupted,
                EngineError::Interrupted.to_string(),
            ));
        }
        #[cfg(feature = "quickjs-native")]
        if let Some(native) = &self.native {
            // rquickjs 0.15 runs one job through JS_ExecutePendingJob while
            // Context::with holds the runtime lock. The host deadline is
            // checked between jobs, so an infinite microtask chain still stops.
            let execution = self.execution.clone();
            native
                .context
                .with(|ctx| -> Result<(), container_core::EngineError> {
                    loop {
                        execution.check()?;
                        let runtime =
                            unsafe { rquickjs::qjs::JS_GetRuntime(ctx.as_raw().as_ptr()) };
                        let mut job_context = std::ptr::null_mut();
                        let status = unsafe {
                            rquickjs::qjs::JS_ExecutePendingJob(runtime, &mut job_context)
                        };
                        if status == 0 {
                            break;
                        }
                        if status == 1 {
                            execution.check()?;
                            continue;
                        }
                        let same_context =
                            !job_context.is_null() && job_context == ctx.as_raw().as_ptr();
                        let owned = if same_context {
                            None
                        } else {
                            let Some(pointer) = std::ptr::NonNull::new(job_context) else {
                                return Err(container_core::EngineError::new(
                                    container_core::EngineErrorCode::Microtasks,
                                    "QuickJS job failed without a context",
                                ));
                            };
                            Some(unsafe { rquickjs::Ctx::from_raw(pointer) })
                        };
                        return Err(native_execution_error(
                            &execution,
                            owned.as_ref().unwrap_or(&ctx),
                            rquickjs::Error::Exception,
                            container_core::EngineErrorCode::Microtasks,
                        ));
                    }
                    Ok(())
                })?;
            if native.promise_rejections.failed.get() {
                return Err(container_core::EngineError::new(
                    container_core::EngineErrorCode::Microtasks,
                    "native promise rejection capture failed",
                ));
            }
            native.context.with(|ctx| {
                native
                    .flush_rejections
                    .clone()
                    .restore(&ctx)
                    .and_then(|flush| flush.call::<_, ()>(()))
                    .map_err(|error| {
                        native_execution_error(
                            &self.execution,
                            &ctx,
                            error,
                            container_core::EngineErrorCode::Microtasks,
                        )
                    })
            })?;
            self.execution.check()?;
        }
        Ok(())
    }

    fn snapshot_within_turn(
        &mut self,
    ) -> Result<Option<container_core::Snapshot>, container_core::EngineError> {
        if self.mode() != EngineMode::QuickJs {
            return Err(container_core::EngineError::new(
                container_core::EngineErrorCode::Snapshot,
                EngineError::NativeBackendUnavailable.to_string(),
            ));
        }
        Ok(None)
    }

    fn interrupt_within_turn(&mut self) {
        self.interrupted = true;
        self.execution.interrupt();
    }
}

impl container_core::JsEngine for QuickJsEngine {
    fn install_api_delivery_provider(
        &mut self,
        provider: std::sync::Arc<dyn container_core::ApiDeliveryProvider>,
    ) -> Result<(), container_core::EngineError> {
        #[cfg(not(feature = "quickjs-native"))]
        {
            let _ = provider;
            Err(container_core::EngineError::new(
                container_core::EngineErrorCode::Call,
                "native QuickJS API delivery claims are unavailable",
            ))
        }
        #[cfg(feature = "quickjs-native")]
        self.native
            .as_ref()
            .ok_or_else(|| {
                container_core::EngineError::new(
                    container_core::EngineErrorCode::Call,
                    "QuickJS is unavailable",
                )
            })?
            .api_delivery_provider
            .install(provider)
    }

    fn install_sync_host_api(
        &mut self,
        provider: std::sync::Arc<dyn container_core::SyncHostApi>,
    ) -> Result<(), container_core::EngineError> {
        #[cfg(not(feature = "quickjs-native"))]
        {
            let _ = provider;
            return Err(container_core::EngineError::new(
                container_core::EngineErrorCode::Call,
                "native QuickJS synchronous host callback is unavailable",
            ));
        }
        #[cfg(feature = "quickjs-native")]
        {
            let native = self.native.as_ref().ok_or_else(|| {
                container_core::EngineError::new(
                    container_core::EngineErrorCode::Call,
                    "QuickJS is unavailable",
                )
            })?;
            native.context.with(|ctx| -> rquickjs::Result<()> {
                if ctx.globals().contains_key("__container_host_sync_call")? {return Err(rquickjs::Error::new_from_js_message("function","sync host callback","callback already installed"));}
                let callback=rquickjs::Function::new(ctx.clone(),move |name:String,payload:String| {container_core::invoke_sync_host_api(provider.as_ref(),&name,&payload)})?;
                ctx.globals().set("__container_host_sync_call",callback)?;
                ctx.eval::<(),_>("Object.defineProperty(globalThis,'__container_host_sync_call',{writable:false,configurable:false,enumerable:false});")
            }).map_err(|error|container_core::EngineError::new(container_core::EngineErrorCode::Call,error.to_string()))
        }
    }
    fn begin_host_turn(
        &mut self,
        budget: container_core::EngineExecutionBudget,
    ) -> Result<container_core::EngineTurnGuard, container_core::EngineError> {
        if self.mode() != EngineMode::QuickJs {
            return if budget.is_unbounded() {
                Ok(container_core::EngineTurnGuard::unbounded())
            } else {
                Err(container_core::EngineError::new(
                    container_core::EngineErrorCode::UnsupportedExecutionBudget,
                    "bounded host turns require the actual QuickJS provider",
                ))
            };
        }
        self.execution.begin(budget)
    }

    fn load_module(
        &mut self,
        module: &[u8],
    ) -> Result<container_core::ModuleId, container_core::EngineError> {
        self.with_execution(|engine| engine.load_module_within_turn(module))
    }

    fn call(
        &mut self,
        target: container_core::CallTarget,
        args: container_core::ValueBatch,
    ) -> Result<container_core::ValueBatch, container_core::EngineError> {
        #[cfg(feature = "quickjs-native")]
        if matches!(&target, container_core::CallTarget::Global { name } if name == "__container_set_storage_snapshot")
        {
            let mut snapshot = args
                .first()
                .cloned()
                .unwrap_or_else(|| serde_json::json!({}));
            if let Some(object) = snapshot.as_object_mut() {
                object
                    .entry("values")
                    .or_insert_with(|| serde_json::json!({}));
                object
                    .entry("undefinedKeys")
                    .or_insert_with(|| serde_json::json!([]));
            }
            self.install_host_environment_payload(
                serde_json::json!({"kind":"storage-restore","storage":snapshot}),
            )
            .map_err(EngineError::into_core_error)?;
            return Ok(vec![serde_json::Value::Bool(true)]);
        }
        #[cfg(feature = "quickjs-native")]
        let effect_drain = matches!(&target, container_core::CallTarget::Global { name } if name == "__container_drain_events");
        #[allow(unused_mut)]
        let mut output = self.with_execution(|engine| engine.call_within_turn(target, args))?;
        #[cfg(feature = "quickjs-native")]
        if effect_drain {
            self.acknowledge_effect_drain(&mut output)?;
        }
        Ok(output)
    }

    fn drain_microtasks(&mut self) -> Result<(), container_core::EngineError> {
        self.with_execution(Self::drain_microtasks_within_turn)
    }

    fn snapshot(
        &mut self,
    ) -> Result<Option<container_core::Snapshot>, container_core::EngineError> {
        self.with_execution(Self::snapshot_within_turn)
    }

    fn interrupt(&mut self) {
        self.interrupt_within_turn();
    }
}

#[cfg(all(test, feature = "quickjs-native"))]
mod api_delivery_tests;
#[cfg(all(test, feature = "quickjs-native"))]
mod console_tests;
#[cfg(all(test, feature = "quickjs-native"))]
mod event_channel_tests;

#[cfg(all(test, feature = "quickjs-native"))]
mod canvas_tests {
    use super::QuickJsEngine as Engine;
    include!("../../container-core/src/canvas-tests.rs");
}

#[cfg(all(test, feature = "quickjs-native"))]
mod host_environment_tests;
#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;

#[cfg(all(test, feature = "quickjs-native"))]
mod receiver_incarnation_tests {
    type NativeEngine = super::QuickJsEngine;
    include!("../../../fixtures/receiver-incarnation-engine.rs");
}

#[cfg(all(test, feature = "quickjs-native"))]
mod performance_tests {
    type NativeEngine = super::QuickJsEngine;
    include!("../../../fixtures/performance-engine.rs");
}

#[cfg(all(test, feature = "quickjs-native"))]
mod animation_tests {
    type NativeEngine = super::QuickJsEngine;
    include!("../../../fixtures/animation-engine.rs");
}

#[cfg(all(test, feature = "quickjs-native"))]
mod storage_transaction_tests {
    type NativeEngine = super::QuickJsEngine;
    include!("../../../fixtures/storage-engine.rs");
}

#[cfg(all(test, feature = "quickjs-native"))]
mod media_query_tests {
    type NativeEngine = super::QuickJsEngine;
    include!("../../../fixtures/media-query-engine.rs");
}

#[cfg(all(test, feature = "quickjs-native"))]
mod basic_selector_query_engine_contract {
    type NativeEngine = super::QuickJsEngine;
    include!("../../../fixtures/selector-basic-engine.rs");
}

#[cfg(all(test, feature = "quickjs-native", not(target_arch = "wasm32")))]
mod turn_scheduler_tests {
    type NativeEngine = super::QuickJsEngine;
    include!("../../../fixtures/turn-scheduler-engine.rs");
}

#[cfg(all(test, feature = "quickjs-native", not(target_arch = "wasm32")))]
mod nexttick_owner_tests {
    type NativeEngine = super::QuickJsEngine;
    include!("../../../fixtures/nexttick-owner-engine.rs");
}

#[cfg(all(test, feature = "quickjs-native", not(target_arch = "wasm32")))]
mod nexttick_canvas_tests {
    type NativeEngine = super::QuickJsEngine;
    include!("../../../fixtures/nexttick-canvas-engine.rs");
}

#[cfg(all(test, feature = "quickjs-native", not(target_arch = "wasm32")))]
mod nexttick_framework_tests {
    type NativeEngine = super::QuickJsEngine;
    include!("../../../fixtures/nexttick-framework-engine.rs");
}

#[cfg(all(test, feature = "quickjs-native"))]
mod log_manager_tests {
    use super::QuickJsEngine as Engine;
    include!("../../container-core/src/log-manager-tests.rs");
}
