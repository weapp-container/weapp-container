use super::{
    bench::{measure_batch, stats},
    workloads, Result,
};
use nshs::{ExecMode, HostModule, Vm};
use rquickjs::{Context, Function, Runtime};
use std::{
    cell::Cell,
    rc::Rc,
    time::{Duration, Instant},
};

const CROSSINGS: u32 = 32;
const BACKENDS: &[(&str, Option<ExecMode>)] = &[
    ("QuickJS", None),
    ("nshs interpreter", Some(ExecMode::Interpreter)),
    #[cfg(feature = "jit")]
    ("nshs eager JIT (native exports)", Some(ExecMode::Jit)),
];

const ROUNDS: usize = 2 * BACKENDS.len();
// Amortize clock reads for sub-microsecond calls. Keep every result for
// validation after timing, including the callback count after each batch.
const CALLS: usize = 1024;

fn measure<T>(call: impl FnMut(u32) -> Result<T>, check: impl Fn(u32, &T)) -> Result<u128> {
    measure_batch(CALLS, call, check)
}

// Only the host binding, exports and type signatures differ in QuickJS.
pub(super) const APPLY: &str = r#"
const apply = Reflect.apply;
function callback(this: { base: number }, offset: number): number {
    return Reflect.get(this, "base") + offset;
}
export function applyOnce(base: number, offset: number): number {
    return apply(callback, { base }, [offset]);
}
"#;

const JOBS_AND_HOST: &str = r#"
let value = 0;
export function queueOne(tick: number): void {
    value = 0;
    Promise.resolve(tick).then((n: number): void => { value += n + 1; });
}
export function readJob(): number { return value; }

export function hostLoop(count: number, tick: number): number {
    let sum = 0;
    for (let i = 0; i < count; i++) sum += hostStep(tick + i);
    return sum;
}
"#;

fn host_step(calls: Rc<Cell<u32>>) -> impl Fn(f64) -> f64 {
    move |n| {
        calls.set(calls.get() + 1);
        2.0 * n + 1.0
    }
}

fn apply_args(tick: u32) -> (f64, f64) {
    let tick = f64::from(tick);
    (41.0 + tick, -2.0 * tick)
}

fn check_apply(tick: u32, result: &f64) {
    assert_eq!(*result, 41.0 - f64::from(tick), "captured Reflect.apply");
}

fn check_job(tick: u32, &(before, after): &(f64, f64)) {
    assert_eq!(before, 0.0, "Promise callback ran before host drain");
    assert_eq!(after, f64::from(tick + 1), "Promise callback after drain");
}

fn check_loop(tick: u32, &(sum, calls): &(f64, u32)) {
    assert_eq!(calls, (tick + 1) * CROSSINGS, "cumulative Rust calls");
    assert_eq!(sum, f64::from(CROSSINGS * (2 * tick + CROSSINGS)));
}

#[derive(Clone, Copy, Default)]
struct Sample {
    apply: u128,
    promise: u128,
    host_loop: u128,
}

fn quick_js(source: &str) -> Result<Sample> {
    let runtime = Runtime::new()?;
    runtime.set_memory_limit(64 << 20);
    let start = Instant::now();
    runtime.set_interrupt_handler(Some(Box::new(move || {
        start.elapsed() >= Duration::from_secs(2)
    })));
    Context::full(&runtime)?.with(|ctx| {
        let calls = Rc::new(Cell::new(0));
        let globals = ctx.globals();
        globals.set(
            "hostStep",
            Function::new(ctx.clone(), host_step(calls.clone()))?,
        )?;
        ctx.eval::<(), _>(source)?;
        let apply: Function = globals.get("applyOnce")?;
        let queue: Function = globals.get("queueOne")?;
        let read: Function = globals.get("readJob")?;
        let host: Function = globals.get("hostLoop")?;
        Ok(Sample {
            apply: measure(|tick| Ok(apply.call(apply_args(tick))?), check_apply)?,
            promise: measure(
                |tick| {
                    queue.call::<_, ()>((f64::from(tick),))?;
                    let before = read.call(())?;
                    ctx.drain_jobs()?;
                    Ok((before, read.call(())?))
                },
                check_job,
            )?,
            host_loop: measure(
                |tick| {
                    let sum = host.call((f64::from(CROSSINGS), f64::from(tick)))?;
                    Ok((sum, calls.get()))
                },
                check_loop,
            )?,
        })
    })
}

fn guest(mode: ExecMode, source: &str) -> Result<Sample> {
    let mut config = workloads::config(mode);
    config.jit_lazy = false;
    config.jit_background = false;
    let mut vm = Vm::with_config(config);
    let calls = Rc::new(Cell::new(0));
    vm.register_module(
        HostModule::new("host:boundary").func("hostStep", host_step(calls.clone())),
    )?;
    vm.load("boundary.ts", source)?;
    let (native, interpreted) = vm.function_tiers();
    let entries = if mode == ExecMode::Jit {
        native
    } else {
        interpreted
    };
    for name in ["applyOnce", "queueOne", "readJob", "hostLoop"] {
        assert!(
            entries.contains(&name),
            "{name}: wrong entry tier for {mode:?}"
        );
    }
    let apply = vm.get_func::<(f64, f64), f64>("applyOnce")?;
    let queue = vm.get_func::<(f64,), ()>("queueOne")?;
    let read = vm.get_func::<(), f64>("readJob")?;
    let host = vm.get_func::<(f64, f64), f64>("hostLoop")?;
    Ok(Sample {
        apply: measure(
            |tick| Ok(apply.call(&mut vm, apply_args(tick))?),
            check_apply,
        )?,
        promise: measure(
            |tick| {
                queue.call(&mut vm, (f64::from(tick),))?;
                let before = read.call(&mut vm, ())?;
                vm.run_microtasks()?;
                Ok((before, read.call(&mut vm, ())?))
            },
            check_job,
        )?,
        host_loop: measure(
            |tick| {
                let sum = host.call(&mut vm, (f64::from(CROSSINGS), f64::from(tick)))?;
                Ok((sum, calls.get()))
            },
            check_loop,
        )?,
    })
}

#[test]
fn guest_preserves_job_order_and_exact_host_call_count() -> Result<()> {
    let ts = format!("import {{ hostStep }} from 'host:boundary';\n{APPLY}{JOBS_AND_HOST}");
    guest(ExecMode::Interpreter, &ts)?;
    #[cfg(feature = "jit")]
    guest(ExecMode::Jit, &ts)?;
    Ok(())
}

pub(super) fn run() -> Result<()> {
    let source = format!("{APPLY}{JOBS_AND_HOST}");
    let ts = format!("import {{ hostStep }} from 'host:boundary';\n{source}");
    let js = source
        .replace("export ", "")
        .replace("this: { base: number }, ", "")
        .replace(": number", "")
        .replace(": void", "");
    let mut rows = [[Sample::default(); BACKENDS.len()]; ROUNDS];
    for (round, row) in rows.iter_mut().enumerate() {
        for offset in 0..BACKENDS.len() {
            let index = (round + offset) % BACKENDS.len();
            row[index] = match BACKENDS[index].1 {
                None => quick_js(&js)?,
                Some(mode) => guest(mode, &ts)?,
            };
        }
    }
    println!("Boundary: {ROUNDS} rotated rounds, {CALLS} measured calls, median [min,max] ns; Promise turn = schedule + read + host drain + read; Rust loop includes {CROSSINGS} synchronous numeric calls");
    for (index, (name, _)) in BACKENDS.iter().enumerate() {
        let samples = rows.each_ref().map(|row| &row[index]);
        println!(
            "{name}: Reflect.apply/call={} Promise/turn={} Rust/loop={} Rust/call (amortized)={}",
            stats(samples.map(|s| s.apply)),
            stats(samples.map(|s| s.promise)),
            stats(samples.map(|s| s.host_loop)),
            stats(samples.map(|s| s.host_loop / u128::from(CROSSINGS))),
        );
    }
    Ok(())
}
