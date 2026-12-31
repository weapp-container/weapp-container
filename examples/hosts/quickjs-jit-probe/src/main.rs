//! Fixed, trusted inputs only. From the repository root on a JIT-capable desktop:
//! `cargo run --release --locked --manifest-path examples/hosts/quickjs-jit-probe/Cargo.toml`
//! The fork's automatic tier may leave a workload interpreted. Native counters are
//! runtime-wide, not evidence that every instruction in a kernel ran natively.

use rquickjs::{Context, Ctx, Function, Object, Promise, Runtime};
use rquickjs_jit::platform::{CodeAllocator, CodeMemoryError};
use rquickjs_jit::{Jit, JitConfig, JitMetrics};
use serde_json::{json, Value};
use std::time::{Duration, Instant};

type Result<T, E = Box<dyn std::error::Error>> = std::result::Result<T, E>;
type Block = [f64; 8];

const WORKLOAD: &str = include_str!("../../../apps/js-engine-bench/workload.js");
const KERNELS: [(&str, i32); 3] = [("scalar", 4096), ("project", 4096), ("matrix", 256)];
const SEED: i32 = 7;
const HOT_BLOCKS: usize = 8;

// Poll outside Context::with: installation takes the runtime lock. Sample around
// direct function calls only, excluding suite helpers, Promise jobs and warmup.
fn snapshot(jit: &Jit) -> JitMetrics {
    jit.poll();
    jit.metrics()
}

fn delta(before: &JitMetrics, after: &JitMetrics) -> Value {
    let entries = after.native_entries - before.native_entries;
    let retries = after.native_retries - before.native_retries;
    let fallbacks = after.native_fallbacks - before.native_fallbacks;
    let status = if !after.native_enabled() {
        "disabled"
    } else if entries <= retries + fallbacks {
        "inconclusive"
    } else {
        "native_entry_observed"
    };
    json!({
        "status": status,
        "native_enabled": after.native_enabled(),
        "native_entries": entries,
        "native_exits": after.native_exits - before.native_exits,
        "native_retries": retries,
        "tier2_entries": after.tier2_entries - before.tier2_entries,
        "osr_entries": after.osr_entries - before.osr_entries,
        "native_fallbacks": fallbacks,
        "deopts": after.deopts - before.deopts,
        "interpreter_demotions": after.interpreter_demotions - before.interpreter_demotions,
        "compile_failures": after.compile_failures - before.compile_failures,
        "tier1_rejections": after.tier1_rejections - before.tier1_rejections,
        "install_failures": after.install_failures - before.install_failures,
    })
}

fn suite(ctx: Ctx<'_>) -> Result<Value> {
    let promise: Promise = ctx.eval(
        r#"Promise.resolve({n: 6}).then(obj => {
            const add = new Function('a', 'b', 'return a + b');
            const n = Reflect.get(obj, 'n');
            return add(n, 1) === 7 && Reflect.apply(add, null, ['js', n]) === 'js6';
        })"#,
    )?;
    if !promise.finish::<bool>()? {
        return Err("dynamic JS, Reflect, new Function or Promise check failed".into());
    }
    ctx.globals().set("exports", Object::new(ctx.clone())?)?;
    ctx.eval::<(), _>(WORKLOAD)?;
    let report: String = ctx.eval("JSON.stringify(exports.suite())")?;
    Ok(serde_json::from_str(&report)?)
}

fn kernel<'js>(ctx: &Ctx<'js>, name: &str) -> rquickjs::Result<Function<'js>> {
    let exports: Object = ctx.globals().get("exports")?;
    exports.get(name)
}

fn block(function: &Function<'_>, count: i32) -> Result<Block> {
    let mut values = Block::default();
    for (index, value) in values.iter_mut().enumerate() {
        // Avoid FromJs<i32>, which truncates fractional errors.
        *value = function.call::<_, f64>((count, SEED + index as i32))?;
        if value.fract() != 0.0 {
            return Err("expected a finite integer checksum".into());
        }
    }
    Ok(values)
}

fn check_suspended(jit: &Jit, context: &Context, expected: &[Block]) -> Result<()> {
    jit.suspend()?;
    let before = snapshot(jit);
    for ((name, count), values) in KERNELS.into_iter().zip(expected) {
        let actual = context.with(|ctx| block(&kernel(&ctx, name)?, count))?;
        if actual != *values {
            return Err(format!("{name}: suspended interpreter result changed").into());
        }
    }
    let after = snapshot(jit);
    if !jit.is_suspended() || before.native_entries != after.native_entries {
        return Err("suspended tier still active".into());
    }
    jit.resume()?;
    if jit.is_suspended() {
        return Err("failed to resume automatic tier".into());
    }
    Ok(())
}

fn set_deadline(runtime: &Runtime, deadline: Instant) {
    runtime.set_interrupt_handler(Some(Box::new(move || Instant::now() >= deadline)));
}

// Keep even this negative control finite if an engine stops servicing interrupts.
fn check_interrupt(
    runtime: &Runtime,
    context: &Context,
    jit: Option<&Jit>,
    deadline: Instant,
    expected: f64,
) -> Result<Option<Value>> {
    let (name, count) = KERNELS[0];
    let before = jit.map(snapshot);
    set_deadline(runtime, Instant::now() + Duration::from_millis(1));
    context.with(|ctx| -> Result<()> {
        let scalar = kernel(&ctx, name)?;
        match scalar.call::<_, ()>((2_000_000, SEED)) {
            Err(rquickjs::Error::Exception) => {
                let thrown = ctx.catch();
                if thrown.as_exception().and_then(|e| e.message()).as_deref() != Some("interrupted")
                {
                    return Err(format!("unexpected exception: {thrown:?}").into());
                }
                Ok(())
            }
            Err(error) => Err(error.into()),
            Ok(()) => Err("scalar finished despite the interrupt deadline".into()),
        }
    })?;
    set_deadline(runtime, deadline);
    let counters = before
        .zip(jit)
        .map(|(start, guard)| delta(&start, &snapshot(guard)));
    let recovered = context.with(|ctx| kernel(&ctx, name)?.call::<_, f64>((count, SEED)))?;
    if recovered != expected {
        return Err("wrong result after interrupt".into());
    }
    Ok(counters)
}

fn probe(runtime: &Runtime, jit: Option<&Jit>) -> Result<([Block; KERNELS.len()], Value)> {
    let deadline = Instant::now() + Duration::from_secs(30);
    set_deadline(runtime, deadline);
    runtime.set_memory_limit(64 * 1024 * 1024);
    let context = Context::full(runtime)?;
    let report = context.with(suite)?;
    let mut results = [Block::default(); KERNELS.len()];
    let mut direct = json!({});
    for ((name, count), values) in KERNELS.into_iter().zip(&mut results) {
        let before = jit.map(snapshot);
        let mut observed = [Block::default(); HOT_BLOCKS];
        let elapsed = context.with(|ctx| -> Result<_> {
            let function = kernel(&ctx, name)?;
            let start = Instant::now();
            for output in &mut observed {
                *output = block(&function, count)?;
            }
            Ok(start.elapsed())
        })?;
        *values = observed[0];
        if observed[1..].iter().any(|other| other != values) {
            return Err(format!("{name}: hot call changed result").into());
        }
        let counters = before
            .zip(jit)
            .map(|(start, guard)| delta(&start, &snapshot(guard)));
        let checksum = values.iter().sum::<f64>();
        if report[name]["count"] != count || report[name]["checksum"].as_f64() != Some(checksum) {
            return Err(format!("{name}: suite and direct block disagree").into());
        }
        direct[name] = json!({
            "count": count, "seed": SEED, "blocks": HOT_BLOCKS,
            "calls": HOT_BLOCKS * values.len(), "checksum": checksum,
            "checksums": values, "metrics": counters, "direct_ns": elapsed.as_nanos(),
        });
    }
    if let Some(guard) = jit {
        check_suspended(guard, &context, &results)?;
    }
    let interrupt = check_interrupt(runtime, &context, jit, deadline, results[0][0])?;
    let output = json!({
        "engine": "quickjs-jit",
        "mode": if jit.is_some() { "automatic" } else { "interpreter" },
        "suite": report, "direct": direct,
        "dynamic_js": "passed", "interrupt_and_recovery": "passed",
        "interrupt_metrics": interrupt,
        "suspend_and_resume": if jit.is_some() { "passed" } else { "not_applicable" },
    });
    Ok((results, output))
}

fn main() -> Result<()> {
    let (expected, baseline) = probe(&Runtime::new()?, None)?;
    println!("{baseline}");
    match CodeAllocator::for_host() {
        Ok(_) => {}
        Err(
            reason @ (CodeMemoryError::UnsupportedPlatform
            | CodeMemoryError::UnsupportedWriteProtection { .. }
            | CodeMemoryError::MissingEntitlement { .. }),
        ) => {
            println!(
                "{}",
                json!({
                    "engine": "quickjs-jit", "mode": "automatic",
                    "status": "unsupported", "reason": reason.to_string(),
                })
            );
            return Ok(());
        }
        Err(error) => return Err(error.into()),
    }
    let runtime = Runtime::new()?;
    let jit = Jit::attach(&runtime, JitConfig::default())?;
    jit.require_native()?;
    let (actual, automatic) = probe(&runtime, Some(&jit))?;
    if actual != expected {
        return Err(format!("interpreter {expected:?} != automatic {actual:?}").into());
    }
    println!("{automatic}");
    Ok(())
}
