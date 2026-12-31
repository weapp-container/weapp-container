use super::{vm, Page, Result};
use nshs::{ExecMode, Vm};
use serde_json::{json, Value};
use std::time::Instant;

// Share the loop bodies. Only signatures, exports and the transport differ.
// This measures coordinate packing, not drawing, GPU uploads or frame rate.
const PROJECT: &str = r#"
    const xy = new Uint8Array(count * 4);
    for (let i = 0; i < count; i++) {
        const x = (i * 73 + tick * 17) % 375;
        const y = (i * 47 + tick * 13) % 667;
        xy[4*i] = x & 255;
        xy[4*i+1] = x >> 8;
        xy[4*i+2] = y & 255;
        xy[4*i+3] = y >> 8;
    }
    let sum = 0;
    for (let i = 0; i < xy.length; i++) sum += xy[i] * (i % 7 + 1);
    return sum;
"#;
const MODEL: &str = r#"
    const labels = ['item-' + tick];
    for (let i = 1; i < 64; i++) labels.push('item-' + (tick + i));
    const model = { title: 'items', position: { x: tick, y: tick * 2 }, labels: labels };
"#;

fn javascript() -> String {
    format!("function project(count, tick) {{ {PROJECT} }}\nfunction items(tick) {{ {MODEL} return model; }}")
}

pub(super) fn page_module() -> String {
    javascript()
        + r#"
    exports.inspect = () => ({ trace: getApp().trace, index: getApp().events[0].target.dataset.index,
                              nested: getCurrentPages()[0].data.object.nested[2].value });
    let value = 0;
    exports.schedule = () => { Promise.resolve(41).then(n => { value = n + 1; }); return value; };
    exports.read = () => value;
    function publish(result) { getCurrentPages()[0].setData({ result }); }
    exports.publish = publish;
    exports.local = (count, tick) => publish(project(count, tick));
    exports.localItems = tick => publish(items(tick));
    exports.publishItems = text => publish(JSON.parse(text));
    "#
}

/// Load the real game module without rewriting it. Reference moves and cascade
/// scores come from running the same seeded board in Node.js.
pub(super) fn check_board(page: &mut Page, mode: ExecMode) -> Result<()> {
    let mut guest = vm(mode);
    guest.add_source(
        "board.ts",
        include_str!("../../../apps/xing-tang-xiao/src/games/match/board.ts"),
    )?;
    guest.load("play.ts", r#"
        import { Board, mulberry32 } from './board';
        export function play(seed: number): string {
            const board = new Board(mulberry32(seed), 6);
            board.fillFresh();
            const hint = board.findHint();
            if (!hint) throw new Error('no opening move');
            const from = hint[0], to = hint[1];
            const swap = board.trySwap(from.r, from.c, to.r, to.c);
            if (!swap.ok) throw new Error('hint was rejected');
            const steps = board.settle(swap.seed, to);
            return JSON.stringify({ from, to, scores: steps.map(step => step.score), matched: board.hasMatch() });
        }
    "#)?;
    let play = guest.get_func::<(i32,), String>("play")?;
    for (seed, from, to, scores) in [
        (7, (0, 6), (0, 7), &[90][..]),
        (42, (0, 4), (1, 4), &[90][..]),
        (1234, (1, 2), (1, 3), &[90, 135][..]),
    ] {
        let result = play.call(&mut guest, (seed,))?;
        page.call("publishItems", vec![Value::String(result)])?;
        assert_eq!(
            effect(&page.drain()?),
            &json!({
                "from":{"r":from.0,"c":from.1}, "to":{"r":to.0,"c":to.1},
                "scores":scores, "matched":false
            })
        );
    }
    println!("nshs {mode:?}: board.ts → QuickJS setData passed for seeds 7, 42, 1234");
    Ok(())
}

fn reference(count: u32, tick: u32) -> u32 {
    (0..count)
        .map(|i| {
            let x = (i * 73 + tick * 17) % 375;
            let y = (i * 47 + tick * 13) % 667;
            let [a, b] = (x as u16).to_le_bytes();
            let [c, d] = (y as u16).to_le_bytes();
            [a, b, c, d]
                .into_iter()
                .enumerate()
                .map(|(k, v)| u32::from(v) * ((4 * i + k as u32) % 7 + 1))
                .sum::<u32>()
        })
        .sum()
}

const ROUNDS: usize = 6;
const WARMUP: usize = 3;
const CALLS: usize = 16;
const SIZES: [u32; 2] = [32, 4096];

#[derive(Clone, Copy, Debug)]
enum Backend {
    QuickJs,
    Nshs(ExecMode),
}
const BACKENDS: &[Backend] = &[
    Backend::QuickJs,
    Backend::Nshs(ExecMode::Interpreter),
    #[cfg(feature = "jit")]
    Backend::Nshs(ExecMode::Jit),
];

// Keep the results until after timing. Check every tick, including warmup.
fn measure<T>(mut call: impl FnMut(u32) -> Result<T>, check: impl Fn(u32, &T)) -> Result<u128> {
    let mut observed = Vec::with_capacity(WARMUP + CALLS);
    for tick in 0..WARMUP {
        observed.push(call(tick as u32)?);
    }
    let start = Instant::now();
    for tick in WARMUP..WARMUP + CALLS {
        observed.push(call(tick as u32)?);
    }
    let ns = start.elapsed().as_nanos() / CALLS as u128;
    for (tick, result) in observed.iter().enumerate() {
        check(tick as u32, result);
    }
    Ok(ns)
}

fn effect(batch: &Value) -> &Value {
    assert_eq!(batch["errors"], json!([]));
    let [event] = batch["events"].as_array().unwrap().as_slice() else {
        panic!("expected one event: {batch}")
    };
    assert_eq!(event["type"], "data.patch.batch");
    assert_eq!(event["pageId"], 1);
    let [patch] = event["patches"].as_array().unwrap().as_slice() else {
        panic!("expected one patch: {event}")
    };
    assert_eq!(patch["path"], "result");
    assert_eq!(patch["op"], "set");
    &patch["value"]
}

#[derive(Default, Clone, Copy)]
struct Sample {
    create: u128,
    ready: u128,
    compile: u128,
    codegen: u128,
    cached: u128,
    direct: [u128; SIZES.len()],
    page: [u128; SIZES.len()],
    items: u128,
}

impl Sample {
    fn numeric(
        &mut self,
        page: &mut Page,
        backend: Backend,
        mut project: impl FnMut(u32, u32) -> Result<f64>,
    ) -> Result<()> {
        for (i, count) in SIZES.into_iter().enumerate() {
            self.direct[i] = measure(
                |tick| project(count, tick),
                |tick, sum| {
                    assert_eq!(*sum, f64::from(reference(count, tick)));
                },
            )?;
            self.page[i] = measure(
                |tick| {
                    match backend {
                        Backend::QuickJs => page.call("local", vec![json!(count), json!(tick)])?,
                        Backend::Nshs(_) => {
                            page.call("publish", vec![json!(project(count, tick)?)])?
                        }
                    };
                    page.drain()
                },
                |tick, batch| assert_eq!(effect(batch), reference(count, tick)),
            )?;
        }
        Ok(())
    }

    fn nested(
        &mut self,
        page: &mut Page,
        export: &str,
        mut input: impl FnMut(u32) -> Result<Value>,
    ) -> Result<()> {
        self.items = measure(
            |tick| {
                page.call(export, vec![input(tick)?])?;
                page.drain()
            },
            |tick, batch| {
                let labels: Vec<_> = (tick..tick + 64).map(|i| format!("item-{i}")).collect();
                assert_eq!(
                    effect(batch),
                    &json!({"title":"items", "position":{"x":tick,"y":tick*2}, "labels":labels})
                );
            },
        )?;
        Ok(())
    }
}

fn check_tier(guest: &Vm, mode: ExecMode) {
    let (native, interpreted) = guest.function_tiers();
    let tier = if mode == ExecMode::Jit {
        native
    } else {
        interpreted
    };
    for name in ["project", "items"] {
        assert!(tier.contains(&name), "{name} did not run in {mode:?}");
    }
}

fn trial(
    page: &mut Page,
    backend: Backend,
    ts: &str,
    compiled: &nshs::CompiledModule,
) -> Result<Sample> {
    let mut sample = Sample::default();
    match backend {
        Backend::QuickJs => {
            let source = format!(
                "(() => {{ {} return {{ project, items }}; }})()",
                javascript()
            );
            let start = Instant::now();
            let runtime = rquickjs::Runtime::new()?;
            runtime.set_memory_limit(64 << 20);
            let context = rquickjs::Context::full(&runtime)?;
            sample.create = start.elapsed().as_nanos();
            context.with(|ctx| -> Result<()> {
                let exports: rquickjs::Object = ctx.eval(source)?;
                let project: rquickjs::Function = exports.get("project")?;
                let _items: rquickjs::Function = exports.get("items")?;
                sample.ready = start.elapsed().as_nanos();
                sample.numeric(page, backend, |count, tick| {
                    Ok(project.call((f64::from(count), f64::from(tick)))?)
                })
            })?;
            sample.nested(page, "localItems", |tick| Ok(json!(tick)))?;
        }
        Backend::Nshs(mode) => {
            let start = Instant::now();
            let mut guest = vm(mode);
            sample.create = start.elapsed().as_nanos();
            guest.load("kernel.ts", ts)?;
            let project = guest.get_func::<(f64, f64), f64>("project")?;
            let items = guest.get_func::<(f64,), String>("items")?;
            sample.ready = start.elapsed().as_nanos();
            let timings = guest.load_timings();
            sample.compile = timings.compile.as_nanos();
            sample.codegen = timings.jit.as_nanos();
            check_tier(&guest, mode);
            sample.numeric(page, backend, |count, tick| {
                Ok(project.call(&mut guest, (f64::from(count), f64::from(tick)))?)
            })?;
            sample.nested(page, "publishItems", |tick| {
                Ok(Value::String(items.call(&mut guest, (f64::from(tick),))?))
            })?;
            // An in-process compiled module skips the frontend, not JIT code generation.
            let start = Instant::now();
            let mut cached = vm(mode);
            cached.load_compiled(compiled)?;
            let project = cached.get_func::<(f64, f64), f64>("project")?;
            let items = cached.get_func::<(f64,), String>("items")?;
            sample.cached = start.elapsed().as_nanos();
            check_tier(&cached, mode);
            assert_eq!(
                project.call(&mut cached, (32.0, 7.0))?,
                f64::from(reference(32, 7))
            );
            let model: Value = serde_json::from_str(&items.call(&mut cached, (7.0,))?)?;
            assert_eq!(model["labels"][63], "item-70");
        }
    }
    Ok(sample)
}

fn stats(mut samples: [u128; ROUNDS]) -> String {
    samples.sort_unstable();
    format!(
        "{} [{},{}]",
        (samples[ROUNDS / 2 - 1] + samples[ROUNDS / 2]) / 2,
        samples[0],
        samples[ROUNDS - 1]
    )
}

pub(super) fn run(page: &mut Page) -> Result<()> {
    let ts = format!("export function project(count: number, tick: number): number {{ {PROJECT} }}\nexport function items(tick: number): string {{ {MODEL} return JSON.stringify(model); }}");
    let compiled = vm(ExecMode::Interpreter).compile("kernel.ts", &ts)?;
    // Each backend starts equally often. With three backends cover all six orders.
    let mut rows = [[Sample::default(); BACKENDS.len()]; ROUNDS];
    for (round, row) in rows.iter_mut().enumerate() {
        let step = if round < ROUNDS / 2 {
            1
        } else {
            BACKENDS.len() - 1
        };
        for offset in 0..BACKENDS.len() {
            let index = (round + offset * step) % BACKENDS.len();
            row[index] = trial(page, BACKENDS[index], &ts, &compiled)?;
        }
    }
    println!("{ROUNDS} rotated rounds; {WARMUP} warmups + {CALLS} calls per timed batch; median [min,max] ns; no rendering");
    for (index, backend) in BACKENDS.iter().enumerate() {
        let rounds = rows.each_ref().map(|row| &row[index]);
        println!(
            "{backend:?}: create={} source_ready={}",
            stats(rounds.map(|r| r.create)),
            stats(rounds.map(|r| r.ready))
        );
        if let Backend::Nshs(mode) = backend {
            println!(
                "  compile={} cached_ready={}",
                stats(rounds.map(|r| r.compile)),
                stats(rounds.map(|r| r.cached))
            );
            if *mode == ExecMode::Jit {
                println!("  codegen={}", stats(rounds.map(|r| r.codegen)));
            }
        }
        for (i, count) in SIZES.into_iter().enumerate() {
            println!(
                "  points={count} direct={} to_page={}",
                stats(rounds.map(|r| r.direct[i])),
                stats(rounds.map(|r| r.page[i]))
            );
        }
        println!("  nested_to_page={}", stats(rounds.map(|r| r.items)));
    }
    Ok(())
}
