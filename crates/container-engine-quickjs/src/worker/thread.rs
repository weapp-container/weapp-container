//! The runtime, context, listeners and pending promises never leave this OS thread.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::io::Write;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, TrySendError};
use std::sync::Arc;
use std::time::{Duration, Instant};

use container_core::{EngineError, EngineErrorCode, EngineExecutionBudget};
use rquickjs::{
    context::EvalOptions, ArrayBuffer, Context, Ctx, Exception, Function, Persistent, Runtime, Value,
};

use super::value::{decode, encode, WorkerValue};
use crate::{drain_native_jobs, native_execution_error, ExecutionControl};

const HEAP_LIMIT: usize = 128 * 1024 * 1024;
const STACK_LIMIT: usize = 768 * 1024;
const TURN_TIMEOUT: Duration = Duration::from_secs(5);
const CANCEL_POLL: Duration = Duration::from_millis(100);

type WasmAssets = Arc<BTreeMap<String, Vec<u8>>>;
type SavedValue = Persistent<Value<'static>>;
type Rejections = RefCell<Vec<(SavedValue, SavedValue)>>;

// Keep the dispatcher and native callbacks out of application-writable globals.
const WORKER_ENV: &str = r#"
((post, now, write) => {
  let listener = null;
  globalThis.worker = {
    onMessage(callback) { listener = typeof callback === 'function' ? callback : null; },
    postMessage(message) { post(message); }
  };
  globalThis.performance = { now };
  const text = String, slice = Function.prototype.call.bind(String.prototype.slice);
  const console = {};
  for (const level of ['log', 'info', 'warn', 'error', 'debug']) {
    console[level] = (...args) => {
      let line = '';
      for (let i = 0; i < args.length && i < 16 && line.length < 2048; i++) {
        const value = args[i], type = typeof value;
        const rendered = type === 'object' && value !== null ? '[Object]' :
          type === 'function' ? '[Function]' : text(value);
        line += (i ? ' ' : '') + slice(rendered, 0, 1024);
      }
      write(level, slice(line, 0, 2048));
    };
  }
  globalThis.console = console;
  return message => { if (listener) listener(message); };
})
"#;

fn install<'js>(
    ctx: &Ctx<'js>,
    wasm: WasmAssets,
    outbound: SyncSender<WorkerValue>,
    execution: ExecutionControl,
) -> rquickjs::Result<Function<'js>> {
    let origin = Instant::now();
    super::value::install(ctx)?;
    #[cfg(feature = "native-webgl")]
    {
        let assets = Rc::new(RefCell::new(wasm.clone()));
        crate::native_wasm::install(ctx, &assets)?;
    }
    // The native installer is also gated at runtime. The software interpreter
    // must still see the same immutable package, never a host filesystem.
    if !ctx.globals().contains_key("__container_native_wasm_asset")? {
        let read = Function::new(
            ctx.clone(),
            move |ctx: Ctx<'js>, path: String| -> rquickjs::Result<Value<'js>> {
                match wasm.get(path.strip_prefix('/').unwrap_or(&path)) {
                    Some(bytes) => Ok(ArrayBuffer::new_copy(ctx, bytes.as_slice())?.into_value()),
                    None => Ok(Value::new_null(ctx)),
                }
            },
        )?;
        ctx.globals().set("__container_native_wasm_asset", read)?;
    }
    ctx.eval::<(), _>(container_core::worker_webassembly_bootstrap())?;

    let post = Function::new(ctx.clone(), move |ctx: Ctx<'js>, value: Value<'js>| {
        let message = encode(value)?;
        if execution.check().is_err() {
            return Err(Exception::throw_message(&ctx, "worker is terminated"));
        }
        outbound.try_send(message).map_err(|error| {
            let message = match error {
                TrySendError::Full(_) => "worker outbound message queue is full",
                TrySendError::Disconnected(_) => "worker is terminated",
            };
            Exception::throw_message(&ctx, message)
        })
    })?;
    let now = Function::new(ctx.clone(), move || {
        origin.elapsed().as_secs_f64() * 1000.0
    })?;
    let write = Function::new(ctx.clone(), |level: String, line: String| {
        let _ = writeln!(std::io::stderr().lock(), "[worker:{level}] {line}");
    })?;
    let setup: Function = ctx.eval(WORKER_ENV)?;
    setup.call((post, now, write))
}

// A rejection can gain a handler in a later job of this same checkpoint. Keep
// the original values until then, without calling guest code inside the hook.
fn track_rejections(runtime: &Runtime) -> Rc<Rejections> {
    let pending = Rc::new(Rejections::default());
    let tracker = Rc::downgrade(&pending);
    runtime.set_host_promise_rejection_tracker(Some(Box::new(
        move |ctx, promise, reason, handled| {
            if let Some(pending) = tracker.upgrade() {
                let promise = Persistent::save(&ctx, promise);
                let mut pending = pending.borrow_mut();
                if handled {
                    pending.retain(|(key, _)| key != &promise);
                } else {
                    pending.push((promise, Persistent::save(&ctx, reason)));
                }
            }
        },
    )));
    pending
}

fn checkpoint(
    execution: &ExecutionControl,
    ctx: &Ctx<'_>,
    pending: &Rejections,
) -> Result<(), EngineError> {
    drain_native_jobs(execution, ctx)?;
    let first = pending.borrow_mut().drain(..).next();
    if let Some((_, reason)) = first {
        let error = match reason.restore(ctx) {
            Ok(reason) => ctx.throw(reason),
            Err(error) => error,
        };
        return Err(native_execution_error(
            execution,
            ctx,
            error,
            EngineErrorCode::Microtasks,
        ));
    }
    Ok(())
}

pub(super) fn run(
    source: Arc<str>,
    wasm: WasmAssets,
    inbound: Receiver<WorkerValue>,
    outbound: SyncSender<WorkerValue>,
    cancelled: Arc<AtomicBool>,
) -> Result<(), String> {
    if cancelled.load(Ordering::Acquire) {
        return Ok(());
    }
    let runtime = Runtime::new().map_err(|error| error.to_string())?;
    runtime.set_memory_limit(HEAP_LIMIT);
    runtime.set_max_stack_size(STACK_LIMIT);
    let execution = ExecutionControl::default();
    let interrupt = execution.clone();
    runtime.set_interrupt_handler(Some(Box::new(move || interrupt.check().is_err())));
    let context = Context::full(&runtime).map_err(|error| error.to_string())?;
    let pending = track_rejections(&runtime);
    let result = context.with(|ctx| -> Result<(), EngineError> {
        // Idle time is not charged. Every active turn, including its entire
        // microtask checkpoint, shares one absolute deadline and cancellation.
        let begin = || {
            execution.begin(EngineExecutionBudget {
                timeout: Some(TURN_TIMEOUT),
                cancellation: Some(cancelled.clone()),
            })
        };
        let fail = |error| native_execution_error(&execution, &ctx, error, EngineErrorCode::Call);
        let startup = begin()?;
        let dispatch = install(&ctx, wasm, outbound, execution.clone()).map_err(fail)?;
        execution.check()?;
        // As on V8, a package worker is a classic script, not a strict module.
        let mut options = EvalOptions::default();
        options.strict = false;
        ctx.eval_with_options::<(), _>(source.as_ref(), options)
            .map_err(fail)?;
        checkpoint(&execution, &ctx, &pending)?;
        startup.finish()?;

        while !cancelled.load(Ordering::Acquire) {
            let message = match inbound.recv_timeout(CANCEL_POLL) {
                Ok(message) => message,
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => break,
            };
            let turn = begin()?;
            let argument = decode(&ctx, message).map_err(fail)?;
            execution.check()?;
            dispatch.call::<_, ()>((argument,)).map_err(fail)?;
            checkpoint(&execution, &ctx, &pending)?;
            turn.finish()?;
        }
        Ok(())
    });
    match result {
        Ok(()) => Ok(()),
        Err(_) if cancelled.load(Ordering::Acquire) => Ok(()),
        Err(error) if error.code == EngineErrorCode::Timeout => {
            Err("QuickJS worker exceeded its execution deadline".into())
        }
        Err(error) => Err(error.message),
    }
}
