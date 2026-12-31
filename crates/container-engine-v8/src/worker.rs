//! 原生 V8 独立 OS 线程 Worker 支持（最小通用 `wx.createWorker` 实现）。
//!
//! 每个 Worker 在独立 OS 线程中持有独立的 `v8::Isolate` 与上下文，通过有界队列与
//! 结构化二进制值（支持 `ArrayBuffer` 零 JSON 传输）与主线程非阻塞通信。

use std::cell::RefCell;
use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::Instant;

/// 单运行域同时存活的最大 Worker 数量。
pub(crate) const MAX_LIVE_WORKERS: usize = 4;
/// 入站与出站队列容量上限。
const MAX_QUEUE_DEPTH: usize = 32;
/// 单条消息允许的最大总字节数（覆盖 640 KB 级二进制缓冲并防 OOM）。
const MAX_MESSAGE_BYTES: usize = 16 * 1024 * 1024;
/// 结构化消息最大嵌套深度。
const MAX_MESSAGE_DEPTH: usize = 32;
/// 结构化消息最大节点数。
const MAX_MESSAGE_NODES: usize = 4096;
/// Worker 独立 Isolate 默认堆上限（128 MiB）。
const DEFAULT_WORKER_HEAP_LIMIT_BYTES: usize = 128 * 1024 * 1024;

/// 跨线程传递的结构化消息值，原生承载 `ArrayBuffer` 字节避免 JSON 编解码。
#[derive(Debug)]
enum WorkerValue {
    Undefined,
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Bytes(Vec<u8>),
    Array(Vec<WorkerValue>),
    Object(Vec<(String, WorkerValue)>),
}

enum WorkerEvent {
    Message(WorkerValue),
    Error(String),
}

struct EncodeBudget {
    bytes: usize,
    nodes: usize,
}

impl EncodeBudget {
    fn new() -> Self {
        Self { bytes: 0, nodes: 0 }
    }

    fn take_node(&mut self) -> Result<(), &'static str> {
        self.nodes += 1;
        if self.nodes > MAX_MESSAGE_NODES {
            return Err("worker message exceeds node limit");
        }
        Ok(())
    }

    fn take_bytes(&mut self, len: usize) -> Result<(), &'static str> {
        self.bytes = self.bytes.saturating_add(len);
        if self.bytes > MAX_MESSAGE_BYTES {
            return Err("worker message exceeds byte limit");
        }
        Ok(())
    }
}

fn encode_value(
    scope: &mut v8::PinScope,
    value: v8::Local<v8::Value>,
    depth: usize,
    budget: &mut EncodeBudget,
) -> Result<WorkerValue, &'static str> {
    if depth > MAX_MESSAGE_DEPTH {
        return Err("worker message exceeds nesting depth");
    }
    budget.take_node()?;
    if value.is_undefined() {
        return Ok(WorkerValue::Undefined);
    }
    if value.is_null() {
        return Ok(WorkerValue::Null);
    }
    if value.is_boolean() {
        return Ok(WorkerValue::Bool(value.boolean_value(scope)));
    }
    if value.is_number() {
        let n = value
            .number_value(scope)
            .ok_or("invalid worker number value")?;
        return Ok(WorkerValue::Number(n));
    }
    if value.is_string() {
        let s = value
            .to_string(scope)
            .ok_or("invalid worker string value")?
            .to_rust_string_lossy(scope);
        budget.take_bytes(s.len())?;
        return Ok(WorkerValue::String(s));
    }
    if let Ok(ab) = v8::Local::<v8::ArrayBuffer>::try_from(value) {
        if ab.was_detached() {
            return Err("worker message contains detached ArrayBuffer");
        }
        let store = ab.get_backing_store();
        let len = store.byte_length();
        budget.take_bytes(len)?;
        let bytes = if len == 0 {
            Vec::new()
        } else if let Some(ptr) = store.data() {
            // SAFETY: BackingStore 在同步编码期间由 SharedRef 固定，无并发 JS 执行。
            unsafe { std::slice::from_raw_parts(ptr.as_ptr().cast::<u8>(), len).to_vec() }
        } else {
            Vec::new()
        };
        return Ok(WorkerValue::Bytes(bytes));
    }
    if let Ok(view) = v8::Local::<v8::ArrayBufferView>::try_from(value) {
        let Some(ab) = view.buffer(scope) else {
            return Err("worker message contains invalid ArrayBufferView");
        };
        if ab.was_detached() {
            return Err("worker message contains detached ArrayBufferView");
        }
        let store = ab.get_backing_store();
        let start = view.byte_offset();
        let len = view.byte_length();
        let end = start
            .checked_add(len)
            .ok_or("worker ArrayBufferView range overflow")?;
        budget.take_bytes(len)?;
        let bytes = if len == 0 {
            Vec::new()
        } else if let Some(ptr) = store.data() {
            let full = unsafe {
                std::slice::from_raw_parts(ptr.as_ptr().cast::<u8>(), store.byte_length())
            };
            full.get(start..end)
                .ok_or("worker ArrayBufferView out of bounds")?
                .to_vec()
        } else {
            return Err("worker ArrayBufferView backing store unavailable");
        };
        return Ok(WorkerValue::Bytes(bytes));
    }
    if let Ok(arr) = v8::Local::<v8::Array>::try_from(value) {
        let len = arr.length();
        let mut items = Vec::with_capacity(len.min(MAX_MESSAGE_NODES as u32) as usize);
        for i in 0..len {
            let item = arr
                .get_index(scope, i)
                .unwrap_or_else(|| v8::undefined(scope).into());
            items.push(encode_value(scope, item, depth + 1, budget)?);
        }
        return Ok(WorkerValue::Array(items));
    }
    if let Ok(obj) = v8::Local::<v8::Object>::try_from(value) {
        let args = v8::GetPropertyNamesArgsBuilder::new()
            .property_filter(v8::PropertyFilter::ONLY_ENUMERABLE | v8::PropertyFilter::SKIP_SYMBOLS)
            .build();
        let Some(keys) = obj.get_own_property_names(scope, args) else {
            return Err("failed to enumerate worker message object");
        };
        let len = keys.length();
        let mut entries = Vec::with_capacity(len.min(MAX_MESSAGE_NODES as u32) as usize);
        for i in 0..len {
            let Some(key_val) = keys.get_index(scope, i) else {
                continue;
            };
            let Some(key_str) = key_val.to_string(scope) else {
                continue;
            };
            let key = key_str.to_rust_string_lossy(scope);
            budget.take_bytes(key.len())?;
            let prop_val = obj
                .get(scope, key_val)
                .unwrap_or_else(|| v8::undefined(scope).into());
            entries.push((key, encode_value(scope, prop_val, depth + 1, budget)?));
        }
        return Ok(WorkerValue::Object(entries));
    }
    Err("unsupported value in worker message")
}

fn decode_value<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    value: WorkerValue,
) -> Option<v8::Local<'s, v8::Value>> {
    match value {
        WorkerValue::Undefined => Some(v8::undefined(scope).into()),
        WorkerValue::Null => Some(v8::null(scope).into()),
        WorkerValue::Bool(b) => Some(v8::Boolean::new(scope, b).into()),
        WorkerValue::Number(n) => Some(v8::Number::new(scope, n).into()),
        WorkerValue::String(s) => v8::String::new(scope, &s).map(Into::into),
        WorkerValue::Bytes(bytes) => {
            let store = v8::ArrayBuffer::new_backing_store_from_vec(bytes).make_shared();
            Some(v8::ArrayBuffer::with_backing_store(scope, &store).into())
        }
        WorkerValue::Array(items) => {
            let arr = v8::Array::new(scope, items.len() as i32);
            for (i, item) in items.into_iter().enumerate() {
                let val = decode_value(scope, item)?;
                arr.set_index(scope, i as u32, val)?;
            }
            Some(arr.into())
        }
        WorkerValue::Object(entries) => {
            let obj = v8::Object::new(scope);
            for (k, v) in entries {
                let key = v8::String::new(scope, &k)?;
                let val = decode_value(scope, v)?;
                obj.set(scope, key.into(), val)?;
            }
            Some(obj.into())
        }
    }
}

struct InboundState {
    messages: VecDeque<WorkerValue>,
    terminated: bool,
}

struct WorkerChannels {
    inbound: (Mutex<InboundState>, Condvar),
    outbound: Mutex<VecDeque<WorkerEvent>>,
    pending_outbound: Arc<AtomicUsize>,
    isolate_handle: Mutex<Option<v8::IsolateHandle>>,
}

impl WorkerChannels {
    fn push_outbound(&self, event: WorkerEvent) -> Result<(), &'static str> {
        let mut queue = self
            .outbound
            .lock()
            .map_err(|_| "worker outbound queue poisoned")?;
        if queue.len() >= MAX_QUEUE_DEPTH {
            return Err("worker outbound queue full");
        }
        queue.push_back(event);
        self.pending_outbound.fetch_add(1, Ordering::Release);
        Ok(())
    }

    fn signal_terminate(&self) {
        if let Ok(mut guard) = self.inbound.0.lock() {
            guard.terminated = true;
            guard.messages.clear();
        }
        self.inbound.1.notify_all();
        if let Ok(guard) = self.isolate_handle.lock() {
            if let Some(handle) = guard.as_ref() {
                handle.terminate_execution();
            }
        }
    }
}

struct LiveWorker {
    id: u64,
    channels: Arc<WorkerChannels>,
    dispatcher: Option<v8::Global<v8::Function>>,
    join: Option<JoinHandle<()>>,
    terminated: bool,
}

impl LiveWorker {
    fn terminate(&mut self) {
        if self.terminated {
            return;
        }
        self.terminated = true;
        self.dispatcher = None;
        self.channels.signal_terminate();
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
        if let Ok(mut out) = self.channels.outbound.lock() {
            let dropped = out.len();
            out.clear();
            if dropped > 0 {
                let _ = self.channels.pending_outbound.try_update(
                    Ordering::AcqRel,
                    Ordering::Acquire,
                    |cur| Some(cur.saturating_sub(dropped)),
                );
            }
        }
    }
}

struct WorkerHandleData {
    host: *const Host,
    id: u64,
}

/// 归属于单个 `NativeV8` 实例的 Worker 宿主状态；声明在 `isolate` 之后以保证回调指针稳定。
pub(crate) struct Host {
    workers_dir: RefCell<Option<String>>,
    scripts: RefCell<BTreeMap<String, String>>,
    wasm_assets: RefCell<Arc<BTreeMap<String, Vec<u8>>>>,
    heap_limit_bytes: usize,
    next_id: RefCell<u64>,
    live: RefCell<Vec<LiveWorker>>,
    pending_outbound: Arc<AtomicUsize>,
    // Stable callback data for V8 External handles.
    #[allow(clippy::vec_box)]
    handle_slots: RefCell<Vec<Box<WorkerHandleData>>>,
}

impl Host {
    pub(crate) fn new(heap_limit_bytes: Option<usize>) -> Self {
        Self {
            workers_dir: RefCell::new(None),
            scripts: RefCell::new(BTreeMap::new()),
            wasm_assets: RefCell::new(Arc::new(BTreeMap::new())),
            heap_limit_bytes: heap_limit_bytes.unwrap_or(DEFAULT_WORKER_HEAP_LIMIT_BYTES),
            next_id: RefCell::new(1),
            live: RefCell::new(Vec::new()),
            pending_outbound: Arc::new(AtomicUsize::new(0)),
            handle_slots: RefCell::new(Vec::new()),
        }
    }

    pub(crate) fn set_wasm_assets(&self, assets: Arc<BTreeMap<String, Vec<u8>>>) {
        *self.wasm_assets.borrow_mut() = assets;
    }

    pub(crate) fn set_worker_scripts(
        &self,
        workers_dir: Option<String>,
        scripts: BTreeMap<String, String>,
    ) {
        *self.workers_dir.borrow_mut() = workers_dir;
        *self.scripts.borrow_mut() = scripts;
    }

    /// 终止并回收所有存活 Worker 线程与 V8 Global 回调句柄，必须在 `NativeV8::drop` 中调用。
    pub(crate) fn shutdown_all(&self) {
        let mut live = self.live.borrow_mut();
        for worker in live.iter_mut() {
            worker.terminate();
        }
        live.clear();
    }

    /// 在主线程 V8 全局对象上安装私有 Worker 创建入口（引导后立即删除）。
    pub(crate) fn install(
        &self,
        scope: &mut v8::PinScope,
        context: v8::Local<v8::Context>,
    ) -> Option<()> {
        let external = v8::External::new(scope, (self as *const Host).cast_mut().cast());
        let create_fn = v8::Function::builder(Self::create_callback)
            .data(external.into())
            .build(scope)?;
        let key = v8::String::new(scope, "__container_native_worker_create")?;
        context
            .global(scope)
            .define_own_property(
                scope,
                key.into(),
                create_fn.into(),
                v8::PropertyAttribute::DONT_ENUM,
            )?
            .then_some(())
    }

    /// 非阻塞排空所有 Worker 出站消息并投递到主线程 `onMessage`/`onError` 回调。
    pub(crate) fn drain_outbound(
        &self,
        scope: &mut v8::PinScope,
        context: v8::Local<v8::Context>,
    ) -> bool {
        if self.pending_outbound.load(Ordering::Acquire) == 0 {
            return false;
        }
        scope.perform_microtask_checkpoint();
        let mut batch: Vec<(v8::Global<v8::Function>, WorkerEvent)> = Vec::new();
        {
            let live = self.live.borrow();
            for worker in live.iter() {
                if worker.terminated {
                    continue;
                }
                let Some(dispatcher) = worker.dispatcher.as_ref() else {
                    continue;
                };
                if let Ok(mut out) = worker.channels.outbound.lock() {
                    let count = out.len();
                    if count > 0 {
                        let _ = self.pending_outbound.try_update(
                            Ordering::AcqRel,
                            Ordering::Acquire,
                            |cur| Some(cur.saturating_sub(count)),
                        );
                        while let Some(ev) = out.pop_front() {
                            batch.push((dispatcher.clone(), ev));
                        }
                    }
                }
            }
        }
        if batch.is_empty() {
            return false;
        }
        let global = context.global(scope);
        for (dispatcher, event) in batch {
            v8::tc_scope!(let tc, scope);
            let func = v8::Local::new(tc, &dispatcher);
            match event {
                WorkerEvent::Message(val) => {
                    if let (Some(kind), Some(payload)) =
                        (v8::String::new(tc, "message"), decode_value(tc, val))
                    {
                        let _ = func.call(tc, global.into(), &[kind.into(), payload]);
                    }
                }
                WorkerEvent::Error(msg) => {
                    if let (Some(kind), Some(payload)) =
                        (v8::String::new(tc, "error"), v8::String::new(tc, &msg))
                    {
                        let _ = func.call(tc, global.into(), &[kind.into(), payload.into()]);
                    }
                }
            }
            // A listener may terminate the handle from a promise continuation.
            // The bootstrap guard must observe it before the next queued event.
            tc.perform_microtask_checkpoint();
        }
        true
    }

    fn resolve_script(&self, raw_path: &str) -> Result<String, String> {
        let dir_guard = self.workers_dir.borrow();
        let Some(dir) = dir_guard.as_deref() else {
            return Err("app.json has not declared a workers directory".into());
        };
        let path = raw_path.trim();
        if path.is_empty()
            || path.starts_with('/')
            || path.contains("..")
            || path.contains('\\')
            || path.contains('\0')
            || path.contains("://")
        {
            return Err(format!("invalid worker script path: {raw_path}"));
        }
        let prefix = format!("{dir}/");
        if !path.starts_with(&prefix) || !path.ends_with(".js") {
            return Err(format!(
                "worker script must reside inside declared workers directory ({dir}/): {raw_path}"
            ));
        }
        self.scripts
            .borrow()
            .get(path)
            .cloned()
            .ok_or_else(|| format!("worker script not found in package: {path}"))
    }

    fn create_callback(
        scope: &mut v8::PinScope,
        args: v8::FunctionCallbackArguments,
        mut rv: v8::ReturnValue,
    ) {
        let Ok(external) = v8::Local::<v8::External>::try_from(args.data()) else {
            throw_js_error(scope, "invalid worker host state");
            return;
        };
        // SAFETY: Host is boxed in NativeV8 after isolate and outlives all V8 callbacks.
        let host = unsafe { &*external.value().cast::<Host>() };
        let Some(path_str) = args.get(0).to_string(scope) else {
            throw_js_error(scope, "wx.createWorker requires a script path string");
            return;
        };
        let path = path_str.to_rust_string_lossy(scope);
        let Ok(dispatcher_fn) = v8::Local::<v8::Function>::try_from(args.get(1)) else {
            throw_js_error(scope, "wx.createWorker requires an internal dispatcher");
            return;
        };
        let script_source = match host.resolve_script(&path) {
            Ok(source) => source,
            Err(error) => {
                throw_js_error(scope, &error);
                return;
            }
        };

        let active_count = host.live.borrow().iter().filter(|w| !w.terminated).count();
        if active_count >= MAX_LIVE_WORKERS {
            throw_js_error(scope, "maximum concurrent workers limit reached");
            return;
        }

        let id = {
            let mut next = host.next_id.borrow_mut();
            let current = *next;
            *next = next.saturating_add(1);
            current
        };
        let channels = Arc::new(WorkerChannels {
            inbound: (
                Mutex::new(InboundState {
                    messages: VecDeque::new(),
                    terminated: false,
                }),
                Condvar::new(),
            ),
            outbound: Mutex::new(VecDeque::new()),
            pending_outbound: host.pending_outbound.clone(),
            isolate_handle: Mutex::new(None),
        });
        let wasm_assets = host.wasm_assets.borrow().clone();
        let heap_limit = host.heap_limit_bytes;
        let thread_channels = channels.clone();
        let join =
            match container_core::spawn_worker_thread(format!("weapp-v8-worker-{id}"), move || {
                run_worker_thread(script_source, wasm_assets, heap_limit, thread_channels);
            }) {
                Ok(handle) => handle,
                Err(error) => {
                    throw_js_error(scope, &format!("failed to spawn worker thread: {error}"));
                    return;
                }
            };

        let dispatcher = v8::Global::new(scope, dispatcher_fn);
        host.live.borrow_mut().push(LiveWorker {
            id,
            channels,
            dispatcher: Some(dispatcher),
            join: Some(join),
            terminated: false,
        });

        let mut slot = Box::new(WorkerHandleData {
            host: host as *const Host,
            id,
        });
        let slot_ptr = (&mut *slot as *mut WorkerHandleData).cast();
        host.handle_slots.borrow_mut().push(slot);

        let handle_ext = v8::External::new(scope, slot_ptr);
        let Some(post_fn) = v8::Function::builder(Self::post_callback)
            .data(handle_ext.into())
            .build(scope)
        else {
            return;
        };
        let Some(terminate_fn) = v8::Function::builder(Self::terminate_callback)
            .data(handle_ext.into())
            .build(scope)
        else {
            return;
        };
        let obj =
            v8::Object::with_prototype_and_properties(scope, v8::null(scope).into(), &[], &[]);
        if let (Some(post_key), Some(term_key)) = (
            v8::String::new(scope, "post"),
            v8::String::new(scope, "terminate"),
        ) {
            let _ = obj.set(scope, post_key.into(), post_fn.into());
            let _ = obj.set(scope, term_key.into(), terminate_fn.into());
        }
        rv.set(obj.into());
    }

    fn post_callback(
        scope: &mut v8::PinScope,
        args: v8::FunctionCallbackArguments,
        mut rv: v8::ReturnValue,
    ) {
        let Ok(external) = v8::Local::<v8::External>::try_from(args.data()) else {
            throw_js_error(scope, "invalid worker handle");
            return;
        };
        let slot = unsafe { &*external.value().cast::<WorkerHandleData>() };
        let host = unsafe { &*slot.host };
        let channels = {
            let live = host.live.borrow();
            live.iter()
                .find(|w| w.id == slot.id && !w.terminated)
                .map(|w| w.channels.clone())
        };
        let Some(channels) = channels else {
            throw_js_error(scope, "worker is terminated");
            return;
        };
        let mut budget = EncodeBudget::new();
        let encoded = match encode_value(scope, args.get(0), 0, &mut budget) {
            Ok(v) => v,
            Err(err) => {
                throw_js_error(scope, err);
                return;
            }
        };
        let Ok(mut guard) = channels.inbound.0.lock() else {
            throw_js_error(scope, "worker queue unavailable");
            return;
        };
        if guard.terminated {
            throw_js_error(scope, "worker is terminated");
            return;
        }
        if guard.messages.len() >= MAX_QUEUE_DEPTH {
            throw_js_error(scope, "worker inbound message queue is full");
            return;
        }
        guard.messages.push_back(encoded);
        drop(guard);
        channels.inbound.1.notify_one();
        rv.set(v8::Boolean::new(scope, true).into());
    }

    fn terminate_callback(
        _scope: &mut v8::PinScope,
        args: v8::FunctionCallbackArguments,
        _rv: v8::ReturnValue,
    ) {
        let Ok(external) = v8::Local::<v8::External>::try_from(args.data()) else {
            return;
        };
        let slot = unsafe { &*external.value().cast::<WorkerHandleData>() };
        let host = unsafe { &*slot.host };
        let mut live = host.live.borrow_mut();
        if let Some(worker) = live.iter_mut().find(|w| w.id == slot.id) {
            worker.terminate();
        }
        live.retain(|w| !w.terminated);
    }
}

fn throw_js_error(scope: &mut v8::PinScope, message: &str) {
    if let Some(msg) = v8::String::new(scope, message) {
        let err = v8::Exception::error(scope, msg);
        scope.throw_exception(err);
    }
}

struct WorkerRuntimeState {
    channels: Arc<WorkerChannels>,
    wasm_assets: Arc<BTreeMap<String, Vec<u8>>>,
    started_at: Instant,
}

fn worker_wasm_asset_callback(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let Ok(external) = v8::Local::<v8::External>::try_from(args.data()) else {
        rv.set(v8::null(scope).into());
        return;
    };
    let state = unsafe { &*external.value().cast::<WorkerRuntimeState>() };
    let arg = args.get(0);
    if !arg.is_string() {
        rv.set(v8::null(scope).into());
        return;
    }
    let Some(path) = arg.to_string(scope) else {
        rv.set(v8::null(scope).into());
        return;
    };
    let path = path.to_rust_string_lossy(scope);
    let key = path.strip_prefix('/').unwrap_or(&path);
    match state.wasm_assets.get(key) {
        Some(bytes) => {
            let store = v8::ArrayBuffer::new_backing_store_from_vec(bytes.clone()).make_shared();
            let ab = v8::ArrayBuffer::with_backing_store(scope, &store);
            rv.set(ab.into());
        }
        None => rv.set(v8::null(scope).into()),
    }
}

fn worker_post_message_callback(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue,
) {
    let Ok(external) = v8::Local::<v8::External>::try_from(args.data()) else {
        throw_js_error(scope, "worker channel unavailable");
        return;
    };
    let state = unsafe { &*external.value().cast::<WorkerRuntimeState>() };
    let mut budget = EncodeBudget::new();
    let encoded = match encode_value(scope, args.get(0), 0, &mut budget) {
        Ok(v) => v,
        Err(err) => {
            throw_js_error(scope, err);
            return;
        }
    };
    if let Err(err) = state.channels.push_outbound(WorkerEvent::Message(encoded)) {
        throw_js_error(scope, err);
    }
}

fn worker_perf_now_callback(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let Ok(external) = v8::Local::<v8::External>::try_from(args.data()) else {
        rv.set(v8::Number::new(scope, 0.0).into());
        return;
    };
    let state = unsafe { &*external.value().cast::<WorkerRuntimeState>() };
    let ms = state.started_at.elapsed().as_secs_f64() * 1000.0;
    rv.set(v8::Number::new(scope, ms).into());
}

const WORKER_ENV_BOOTSTRAP: &str = r#"
(function() {
  const hostPost = globalThis.__container_worker_post;
  const hostNow = globalThis.__container_worker_perf_now;
  delete globalThis.__container_worker_post;
  delete globalThis.__container_worker_perf_now;
  let listener = null;
  globalThis.worker = {
    onMessage(callback) {
      listener = typeof callback === "function" ? callback : null;
    },
    postMessage(message) {
      hostPost(message);
    },
  };
  if (typeof globalThis.performance === "undefined") {
    globalThis.performance = { now() { return hostNow(); } };
  }
  if (typeof globalThis.console === "undefined") {
    const noop = function() {};
    globalThis.console = { log: noop, info: noop, warn: noop, error: noop, debug: noop };
  }
  return function __dispatch_worker_message(message) {
    if (typeof listener === "function") listener(message);
  };
})();
"#;

fn pump_worker_isolate(platform: &v8::SharedRef<v8::Platform>, isolate: &mut v8::OwnedIsolate) {
    while v8::Platform::pump_message_loop(platform, isolate, false) {}
    isolate.perform_microtask_checkpoint();
    let mut pumped = false;
    while v8::Platform::pump_message_loop(platform, isolate, false) {
        pumped = true;
    }
    if pumped {
        isolate.perform_microtask_checkpoint();
    }
}

fn format_tc_exception(tc: &mut v8::PinnedRef<'_, v8::TryCatch<v8::HandleScope>>) -> String {
    tc.exception()
        .and_then(|e| e.to_string(tc))
        .map(|s| s.to_rust_string_lossy(tc))
        .unwrap_or_else(|| "uncaught worker exception".into())
}

fn run_worker_thread(
    script_source: String,
    wasm_assets: Arc<BTreeMap<String, Vec<u8>>>,
    heap_limit_bytes: usize,
    channels: Arc<WorkerChannels>,
) {
    let platform = super::initialize_v8_platform();
    let mut params = v8::CreateParams::default();
    params = params.set_max_old_generation_size_in_bytes(heap_limit_bytes);
    let mut isolate = v8::Isolate::new(params);
    isolate.set_microtasks_policy(v8::MicrotasksPolicy::Explicit);
    if let Ok(mut guard) = channels.isolate_handle.lock() {
        *guard = Some(isolate.thread_safe_handle());
    }

    // Check if terminate was already signaled before isolate setup completed.
    if channels
        .inbound
        .0
        .lock()
        .map(|g| g.terminated)
        .unwrap_or(true)
    {
        if let Ok(mut guard) = channels.isolate_handle.lock() {
            *guard = None;
        }
        return;
    }

    let state = Box::new(WorkerRuntimeState {
        channels: channels.clone(),
        wasm_assets,
        started_at: Instant::now(),
    });
    let state_ptr = (&*state as *const WorkerRuntimeState).cast_mut().cast();

    let (context_global, dispatch_global) = {
        v8::scope!(let scope, &mut isolate);
        let context = v8::Context::new(scope, Default::default());
        let ctx_global = v8::Global::new(scope, context);
        v8::scope_with_context!(let scope, scope, context);
        let global = context.global(scope);
        let ext = v8::External::new(scope, state_ptr);

        let install_ok = (|| -> Option<()> {
            let wasm_fn = v8::Function::builder(worker_wasm_asset_callback)
                .data(ext.into())
                .build(scope)?;
            let post_fn = v8::Function::builder(worker_post_message_callback)
                .data(ext.into())
                .build(scope)?;
            let now_fn = v8::Function::builder(worker_perf_now_callback)
                .data(ext.into())
                .build(scope)?;
            let k1 = v8::String::new(scope, "__container_native_wasm_asset")?;
            let k2 = v8::String::new(scope, "__container_worker_post")?;
            let k3 = v8::String::new(scope, "__container_worker_perf_now")?;
            global.define_own_property(
                scope,
                k1.into(),
                wasm_fn.into(),
                v8::PropertyAttribute::DONT_ENUM,
            )?;
            global.define_own_property(
                scope,
                k2.into(),
                post_fn.into(),
                v8::PropertyAttribute::DONT_ENUM,
            )?;
            global.define_own_property(
                scope,
                k3.into(),
                now_fn.into(),
                v8::PropertyAttribute::DONT_ENUM,
            )?;
            Some(())
        })()
        .is_some();

        if !install_ok {
            let _ = channels.push_outbound(WorkerEvent::Error(
                "failed to initialize worker host bindings".into(),
            ));
            if let Ok(mut guard) = channels.isolate_handle.lock() {
                *guard = None;
            }
            return;
        }

        // 1. 安装 WXWebAssembly（与主线程复用同一套 bootstrap）。
        let wasm_boot = container_core::worker_webassembly_bootstrap();
        {
            v8::tc_scope!(let tc, scope);
            let Some(code) = v8::String::new(tc, &wasm_boot) else {
                return;
            };
            let Some(script) = v8::Script::compile(tc, code, None) else {
                let _ = channels.push_outbound(WorkerEvent::Error(format_tc_exception(tc)));
                return;
            };
            if script.run(tc).is_none() {
                let _ = channels.push_outbound(WorkerEvent::Error(format_tc_exception(tc)));
                return;
            }
        }

        // 2. 安装 worker.onMessage / worker.postMessage 并捕获内部派发函数。
        let dispatch_fn = {
            v8::tc_scope!(let tc, scope);
            let Some(code) = v8::String::new(tc, WORKER_ENV_BOOTSTRAP) else {
                return;
            };
            let Some(script) = v8::Script::compile(tc, code, None) else {
                let _ = channels.push_outbound(WorkerEvent::Error(format_tc_exception(tc)));
                return;
            };
            let Some(val) = script.run(tc) else {
                let _ = channels.push_outbound(WorkerEvent::Error(format_tc_exception(tc)));
                return;
            };
            let Ok(func) = v8::Local::<v8::Function>::try_from(val) else {
                return;
            };
            v8::Global::new(tc, func)
        };

        // 3. 执行独立的 Worker 脚本。
        {
            v8::tc_scope!(let tc, scope);
            let Some(code) = v8::String::new(tc, &script_source) else {
                return;
            };
            let Some(script) = v8::Script::compile(tc, code, None) else {
                if !tc.has_terminated() {
                    let _ = channels.push_outbound(WorkerEvent::Error(format_tc_exception(tc)));
                }
                return;
            };
            if script.run(tc).is_none() && !tc.has_terminated() {
                let _ = channels.push_outbound(WorkerEvent::Error(format_tc_exception(tc)));
            }
        }
        (ctx_global, dispatch_fn)
    };
    pump_worker_isolate(platform, &mut isolate);

    // 4. 阻塞等待主线程消息，收到后在当前 OS 线程上执行 onMessage 与微任务。
    loop {
        let next_msg = {
            let Ok(mut guard) = channels.inbound.0.lock() else {
                break;
            };
            while guard.messages.is_empty() && !guard.terminated {
                match channels.inbound.1.wait(guard) {
                    Ok(g) => guard = g,
                    Err(_) => return,
                }
            }
            if guard.terminated {
                break;
            }
            guard.messages.pop_front()
        };
        let Some(msg) = next_msg else {
            continue;
        };
        {
            v8::scope!(let scope, &mut isolate);
            let context = v8::Local::new(scope, &context_global);
            v8::scope_with_context!(let scope, scope, context);
            v8::tc_scope!(let tc, scope);
            let dispatch = v8::Local::new(tc, &dispatch_global);
            let recv = context.global(tc).into();
            if let Some(arg) = decode_value(tc, msg) {
                if dispatch.call(tc, recv, &[arg]).is_none() && !tc.has_terminated() {
                    let _ = channels.push_outbound(WorkerEvent::Error(format_tc_exception(tc)));
                }
            }
            if tc.has_terminated() {
                break;
            }
        }
        pump_worker_isolate(platform, &mut isolate);
    }

    // 显式在 Isolate 销毁前释放 Global 句柄与中断句柄。
    drop(dispatch_global);
    drop(context_global);
    if let Ok(mut guard) = channels.isolate_handle.lock() {
        *guard = None;
    }
    drop(isolate);
    drop(state);
}
