//! All QuickJS values, including the message dispatcher, stay on one thread.
use super::{ModuleFormat, ProviderError, Value, WorkerPack};
use rquickjs::{
    loader::{ImportAttributes, Loader, Resolver},
    CaughtError, Context, Ctx, Exception, Function, Module, Runtime,
};
use serde_json::json;
use std::{
    cell::Cell,
    rc::Rc,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender},
        Arc,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

const QUEUE: usize = 16;
const MESSAGE_BYTES: usize = 64 * 1024;
const TURN: Duration = Duration::from_millis(500);
const HEAP_BYTES: usize = 16 * 1024 * 1024;

struct Failure {
    code: &'static str,
    message: String,
}

impl Failure {
    fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    fn event(self, id: u64) -> Value {
        json!({"workerId":id,"kind":"error","value":{"error":{
            "code":self.code,"message":self.message
        }}})
    }
}

pub(super) struct Worker {
    pub(super) id: u64,
    input: Option<SyncSender<Vec<u8>>>,
    output: Receiver<String>,
    cancelled: Arc<AtomicBool>,
    thread: Option<JoinHandle<Result<(), Failure>>>,
}

impl Worker {
    pub(super) fn spawn(
        id: u64,
        pack: Arc<WorkerPack>,
        entry: String,
    ) -> Result<Self, ProviderError> {
        let (input, requests) = mpsc::sync_channel(QUEUE);
        let (replies, output) = mpsc::sync_channel(QUEUE);
        let cancelled = Arc::new(AtomicBool::new(false));
        let stop = cancelled.clone();
        let thread = thread::Builder::new()
            .name("weapp-preview-worker".into())
            .stack_size(4 * 1024 * 1024)
            .spawn(move || run(pack, &entry, requests, &replies, stop))
            .map_err(|_| ProviderError::invalid("could not start QuickJS worker"))?;
        Ok(Self {
            id,
            input: Some(input),
            output,
            cancelled,
            thread: Some(thread),
        })
    }

    pub(super) fn post(&self, message: &Value) -> Result<(), ProviderError> {
        // Bound both traversal depth and the initial allocation before
        // serialization; escaped UTF-8 bytes are checked on the actual wire.
        let mut remaining = MESSAGE_BYTES;
        if !fits(message, 0, &mut remaining) {
            return Err(ProviderError::invalid("worker message exceeds limits"));
        }
        let bytes =
            serde_json::to_vec(message).map_err(|e| ProviderError::invalid(e.to_string()))?;
        if bytes.len() > MESSAGE_BYTES {
            return Err(ProviderError::invalid("worker message exceeds 64 KiB"));
        }
        self.input
            .as_ref()
            .expect("active worker")
            .try_send(bytes)
            .map_err(|e| match e {
                mpsc::TrySendError::Full(_) => ProviderError::invalid("worker input queue full"),
                mpsc::TrySendError::Disconnected(_) => ProviderError::cancelled("worker stopped"),
            })
    }

    pub(super) fn drain(&mut self) -> (Vec<Value>, bool) {
        let mut events = Vec::new();
        // A producer may refill concurrently. Never starve the owner loop.
        for _ in 0..QUEUE {
            match self.output.try_recv() {
                Ok(text) => match serde_json::from_str::<Value>(&text) {
                    Ok(message) => {
                        let mut event = json!({"workerId":self.id,"kind":"message","value":{}});
                        event["value"]["message"] = message;
                        events.push(event);
                    }
                    Err(_) => {
                        events.push(
                            Failure::new("ERR_WORKER_MESSAGE", "invalid worker JSON")
                                .event(self.id),
                        );
                        return (events, true);
                    }
                },
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    // The thread owns the last sender until after QuickJS is
                    // released. Its exit result cannot be lost to a full queue.
                    if let Err(error) = self.finish() {
                        events.push(error.event(self.id));
                    }
                    return (events, true);
                }
            }
        }
        (events, false)
    }

    fn finish(&mut self) -> Result<(), Failure> {
        self.cancelled.store(true, Ordering::Release);
        self.input.take(); // Wake an idle worker. A running worker sees the interrupt.
        if let Some(thread) = self.thread.take() {
            return thread
                .join()
                .map_err(|_| Failure::new("ERR_WORKER_EXIT", "worker exited unexpectedly"))?;
        }
        Ok(())
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.finish();
    }
}

fn fits(value: &Value, depth: usize, left: &mut usize) -> bool {
    if depth > 64 || *left == 0 {
        return false;
    }
    *left -= 1;
    match value {
        Value::String(text) => {
            if text.len() > *left {
                return false;
            }
            *left -= text.len();
            true
        }
        Value::Array(items) => items.iter().all(|v| fits(v, depth + 1, left)),
        Value::Object(map) => map.iter().all(|(key, v)| {
            if key.len() > *left {
                return false;
            }
            *left -= key.len();
            fits(v, depth + 1, left)
        }),
        _ => true,
    }
}

// Never install rquickjs's file, native library or URL loaders. A module
// request (including a dynamic import) has only this in-memory namespace.
struct Modules(Arc<WorkerPack>);

impl Resolver for Modules {
    fn resolve<'js>(
        &mut self,
        ctx: &Ctx<'js>,
        base: &str,
        name: &str,
        _: Option<ImportAttributes<'js>>,
    ) -> rquickjs::Result<String> {
        self.0
            .resolve(base, name)
            .map(str::to_owned)
            .ok_or_else(|| Exception::throw_reference(ctx, "worker import not in package"))
    }
}

impl Loader for Modules {
    fn load<'js>(
        &mut self,
        ctx: &Ctx<'js>,
        name: &str,
        _: Option<ImportAttributes<'js>>,
    ) -> rquickjs::Result<Module<'js>> {
        let file = self
            .0
            .files
            .get(name)
            .filter(|f| f.format != ModuleFormat::Json)
            .ok_or_else(|| Exception::throw_reference(ctx, "worker script not in package"))?;
        Module::declare(ctx.clone(), name, file.source.as_str())
    }
}

struct Budget {
    cancelled: Arc<AtomicBool>,
    deadline: Cell<Instant>,
    overflow: Cell<bool>,
    rejected: Cell<usize>,
}

impl Budget {
    fn interrupted(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
            || self.overflow.get()
            || Instant::now() >= self.deadline.get()
    }

    fn check(&self) -> Result<(), Failure> {
        if self.overflow.get() {
            return Err(Failure::new(
                "ERR_WORKER_LIMIT",
                "worker output limit exceeded",
            ));
        }
        if self.interrupted() {
            return Err(Failure::new(
                "ERR_WORKER_TIMEOUT",
                "worker turn interrupted",
            ));
        }
        Ok(())
    }

    fn settle<T>(&self, ctx: &Ctx<'_>, result: rquickjs::Result<T>) -> Result<T, Failure> {
        self.check()?;
        result.map_err(|error| {
            let detail = match CaughtError::from_error(ctx, error) {
                CaughtError::Exception(e) => e.message(),
                CaughtError::Value(v) => v.as_string().and_then(|s| s.to_string().ok()),
                CaughtError::Error(e) => Some(e.to_string()),
            };
            let mut message = detail.unwrap_or_else(|| "worker script failed".into());
            message.truncate(message.floor_char_boundary(1024));
            Failure::new("ERR_WORKER_SCRIPT", message)
        })
    }

    fn checkpoint(&self, ctx: &Ctx<'_>) -> Result<(), Failure> {
        // Bound microtasks as well as elapsed time. A recursive promise
        // chain can retain every parent until the heap is exhausted, before
        // the wall-clock interrupt has a chance to fire.
        const MAX_JOBS_PER_TURN: usize = 4096;
        for _ in 0..MAX_JOBS_PER_TURN {
            self.check()?;
            let mut job_context = std::ptr::null_mut();
            // SAFETY: Context::with holds the runtime lock, this is the only
            // context in it, and no JS value crosses the thread boundary.
            let status = unsafe {
                let rt = rquickjs::qjs::JS_GetRuntime(ctx.as_raw().as_ptr());
                rquickjs::qjs::JS_ExecutePendingJob(rt, &mut job_context)
            };
            match status {
                0 => return Ok(()),
                1 => continue,
                _ => return self.settle(ctx, Err(rquickjs::Error::Exception)),
            }
        }
        Err(Failure::new(
            "ERR_WORKER_TIMEOUT",
            "worker microtask budget exhausted",
        ))
    }

    fn check_rejections(&self) -> Result<(), Failure> {
        if self.rejected.get() > 0 {
            return Err(Failure::new(
                "ERR_WORKER_REJECTION",
                "unhandled worker rejection",
            ));
        }
        Ok(())
    }
}

fn run(
    pack: Arc<WorkerPack>,
    entry: &str,
    requests: Receiver<Vec<u8>>,
    replies: &SyncSender<String>,
    cancelled: Arc<AtomicBool>,
) -> Result<(), Failure> {
    let budget = Rc::new(Budget {
        cancelled,
        deadline: Cell::new(Instant::now() + TURN),
        overflow: Cell::new(false),
        rejected: Cell::new(0),
    });
    budget.check()?;
    let init_error =
        |_: rquickjs::Error| Failure::new("ERR_WORKER_INIT", "QuickJS initialization failed");
    let runtime = Runtime::new().map_err(init_error)?;
    runtime.set_memory_limit(HEAP_BYTES);
    runtime.set_max_stack_size(512 * 1024);
    let interrupt = budget.clone();
    runtime.set_interrupt_handler(Some(Box::new(move || interrupt.interrupted())));
    let rejection = budget.clone();
    runtime.set_host_promise_rejection_tracker(Some(Box::new(move |_, _, _, handled| {
        let count = rejection.rejected.get();
        rejection.rejected.set(if handled {
            count.saturating_sub(1)
        } else {
            count + 1
        });
    })));
    runtime.set_loader(Modules(pack.clone()), Modules(pack.clone()));
    let context = Context::full(&runtime).map_err(init_error)?;
    context.with(|ctx| {
        let dispatch = budget.settle(
            &ctx,
            install(&ctx, &pack, entry, replies.clone(), budget.clone()),
        )?;
        let file = &pack.files[entry];
        let pending = (file.format == ModuleFormat::Esm)
            .then(|| Module::evaluate(ctx.clone(), entry, file.source.as_str()))
            .transpose();
        let pending = budget.settle(&ctx, pending)?;
        budget.checkpoint(&ctx)?;
        if let Some(module) = pending {
            let result = module
                .result::<()>()
                .unwrap_or(Err(rquickjs::Error::WouldBlock));
            budget.settle(&ctx, result)?;
        }
        budget.check_rejections()?;
        while let Ok(bytes) = requests.recv() {
            budget.deadline.set(Instant::now() + TURN);
            budget.check()?;
            let message = budget.settle(&ctx, ctx.json_parse(bytes))?;
            budget.settle(&ctx, dispatch.call::<_, ()>((message,)))?;
            budget.checkpoint(&ctx)?;
            budget.check_rejections()?;
        }
        Ok(())
    })
}

fn install<'js>(
    ctx: &Ctx<'js>,
    pack: &Arc<WorkerPack>,
    entry: &str,
    replies: SyncSender<String>,
    budget: Rc<Budget>,
) -> rquickjs::Result<Function<'js>> {
    let post = Function::new(ctx.clone(), move |text: String| {
        let accepted =
            !budget.interrupted() && text.len() <= MESSAGE_BYTES && replies.try_send(text).is_ok();
        if !accepted {
            budget.overflow.set(true);
        }
        accepted
    })?;
    let modules = pack.clone();
    let resolve = Function::new(ctx.clone(), move |base: String, name: String| {
        modules.resolve(&base, &name).map(str::to_owned)
    })?;
    let sources = pack.clone();
    let read = Function::new(ctx.clone(), move |ctx: Ctx<'js>, path: String| {
        let file = sources
            .files
            .get(&path)
            .filter(|f| f.format != ModuleFormat::Esm)
            .ok_or_else(|| {
                Exception::throw_reference(
                    &ctx,
                    "worker require needs a packaged CommonJS or JSON file",
                )
            })?;
        rquickjs::String::from_str(ctx, &file.source)
    })?;
    let boot: Function = ctx.eval(include_str!("dev_worker_bootstrap.js"))?;
    let commonjs = (pack.files[entry].format == ModuleFormat::Commonjs).then_some(entry);
    boot.call((post, resolve, read, commonjs, MESSAGE_BYTES))
}
