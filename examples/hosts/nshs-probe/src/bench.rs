use super::{
    compute::{Compute, Image, Images, Mode, MODES},
    workloads::{javascript, typescript, FUEL},
    Page, Result,
};
use nshs::CompiledModule;
use serde_json::{json, Value};
use std::time::Instant;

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

/// Reference moves and cascade scores from running the same seeded board in Node.js.
pub(super) fn board_cases() -> [(i32, Value); 3] {
    [
        (7, (0, 6), (0, 7), &[90][..]),
        (42, (0, 4), (1, 4), &[90][..]),
        (1234, (1, 2), (1, 3), &[90, 135][..]),
    ]
    .map(|(seed, from, to, scores)| {
        (
            seed,
            json!({
                "from":{"r":from.0,"c":from.1}, "to":{"r":to.0,"c":to.1},
                "scores":scores, "matched":false
            }),
        )
    })
}

pub(super) fn check_board(page: &mut Page, mode: Mode, game: &CompiledModule) -> Result<()> {
    let mut guest = mode.guest();
    guest.load_compiled(game)?;
    let play = guest.get_func::<(i32,), String>("play")?;
    for (seed, expected) in board_cases() {
        guest.set_fuel(FUEL);
        let result = play.call(&mut guest, (seed,))?;
        if seed == 7 {
            mode.check_first(&guest, &["play"]);
        }
        page.call("publishItems", vec![Value::String(result)])?;
        assert_eq!(effect(&page.drain()?), &expected);
    }
    println!("nshs {mode:?}: board.ts → QuickJS setData passed for seeds 7, 42, 1234");
    Ok(())
}

pub(super) fn reference(count: u32, tick: u32) -> u32 {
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

const BACKENDS: usize = MODES.len() + 1;
const ROUNDS: usize = 2 * BACKENDS;
const WARMUP: usize = 3;
const CALLS: usize = 16;
const SIZES: [u32; 2] = [32, 4096];

// Keep the results until after timing. Check every tick, including warmup.
pub(super) fn measure<T>(
    call: impl FnMut(u32) -> Result<T>,
    check: impl Fn(u32, &T),
) -> Result<u128> {
    measure_batch(CALLS, call, check)
}

pub(super) fn measure_batch<T>(
    calls: usize,
    mut call: impl FnMut(u32) -> Result<T>,
    check: impl Fn(u32, &T),
) -> Result<u128> {
    let mut observed = Vec::with_capacity(WARMUP + calls);
    for tick in 0..WARMUP {
        observed.push(call(tick as u32)?);
    }
    let start = Instant::now();
    for tick in WARMUP..WARMUP + calls {
        observed.push(call(tick as u32)?);
    }
    let ns = start.elapsed().as_nanos() / calls as u128;
    for (tick, result) in observed.iter().enumerate() {
        check(tick as u32, result);
    }
    Ok(ns)
}

fn direct(
    name: &str,
    mut call: impl FnMut(u32, u32) -> Result<f64>,
) -> Result<[u128; SIZES.len()]> {
    let mut samples = [0; SIZES.len()];
    for (i, count) in SIZES.into_iter().enumerate() {
        samples[i] = measure(
            |tick| call(count, tick),
            |tick, sum| {
                assert_eq!(
                    *sum,
                    f64::from(reference(count, tick)),
                    "{name}({count}, {tick})"
                )
            },
        )?;
    }
    Ok(samples)
}

pub(super) fn effect(batch: &Value) -> &Value {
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
    setup: u128,
    decode: u128,
    cold_page: u128,
    cached: u128,
    cached_page: u128,
    scalar_direct: [u128; SIZES.len()],
    project_direct: [u128; SIZES.len()],
    page: [u128; SIZES.len()],
    items: u128,
}

impl Sample {
    fn project(
        &mut self,
        page: &mut Page,
        local: bool,
        mut project: impl FnMut(u32, u32) -> Result<f64>,
    ) -> Result<()> {
        self.project_direct = direct("project", &mut project)?;
        for (i, count) in SIZES.into_iter().enumerate() {
            self.page[i] = measure(
                |tick| {
                    if local {
                        page.call("local", vec![json!(count), json!(tick)])?;
                    } else {
                        page.call("publish", vec![json!(project(count, tick)?)])?;
                    }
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

fn quick_js(page: &mut Page) -> Result<Sample> {
    let mut sample = Sample::default();
    let source = format!(
        "(() => {{ {} return {{ scalar, project, items }}; }})()",
        javascript()
    );
    let start = Instant::now();
    let runtime = rquickjs::Runtime::new()?;
    runtime.set_memory_limit(64 << 20);
    let context = rquickjs::Context::full(&runtime)?;
    sample.create = start.elapsed().as_nanos();
    context.with(|ctx| -> Result<()> {
        let exports: rquickjs::Object = ctx.eval(source)?;
        let scalar: rquickjs::Function = exports.get("scalar")?;
        let project: rquickjs::Function = exports.get("project")?;
        let _items: rquickjs::Function = exports.get("items")?;
        sample.ready = start.elapsed().as_nanos();
        sample.scalar_direct = direct("scalar", |count, tick| {
            Ok(scalar.call((f64::from(count), f64::from(tick)))?)
        })?;
        sample.project(page, true, |count, tick| {
            Ok(project.call((f64::from(count), f64::from(tick)))?)
        })
    })?;
    sample.nested(page, "localItems", |tick| Ok(json!(tick)))?;
    Ok(sample)
}

// Includes a real first invocation and the complete JS patch drain, not just
// typed handle lookup. The page is already mounted in all three cases.
fn first_patch(page: &mut Page, kernel: &mut Compute, start: Instant) -> Result<u128> {
    let sum = kernel.project(4096, 7)?;
    page.call("publish", vec![json!(sum)])?;
    let batch = page.drain()?;
    let elapsed = start.elapsed().as_nanos();
    assert_eq!(effect(&batch), reference(4096, 7));
    Ok(elapsed)
}

fn trial(
    page: &mut Page,
    mode: Mode,
    ts: &str,
    image: &Image,
    resident: &mut Compute,
) -> Result<Sample> {
    let mut sample = Sample::default();
    // A source control only. Neither a resident request nor a fresh VM
    // opening the packaged image should ever need the TypeScript frontend.
    if !mode.prebuilt() {
        let start = Instant::now();
        let mut guest = mode.guest();
        sample.create = start.elapsed().as_nanos();
        guest.load("kernel.ts", ts)?;
        let timings = guest.load_timings();
        let mut source = Compute::bind(guest)?;
        sample.ready = start.elapsed().as_nanos();
        sample.compile = timings.compile.as_nanos();
        sample.setup = timings.jit.as_nanos();
        source.check_result(7)?;
    }
    {
        let start = Instant::now();
        let module = CompiledModule::from_bytes(image.bytes)?;
        sample.decode = start.elapsed().as_nanos();
        let mut cold = Compute::load(mode.guest(), &module)?;
        sample.cold_page = first_patch(page, &mut cold, start)?;
    }
    {
        let start = Instant::now();
        let mut fresh = Compute::load(mode.guest(), &image.module)?;
        sample.cached = start.elapsed().as_nanos();
        sample.cached_page = first_patch(page, &mut fresh, start)?;
    }
    sample.scalar_direct = direct("scalar", |count, tick| resident.scalar(count, tick))?;
    sample.project(page, false, |count, tick| resident.project(count, tick))?;
    sample.nested(page, "publishItems", |tick| {
        Ok(Value::String(resident.items(tick)?))
    })?;
    Ok(sample)
}

pub(super) fn stats<const N: usize>(mut samples: [u128; N]) -> String {
    assert!(N >= 2 && N.is_multiple_of(2));
    samples.sort_unstable();
    format!(
        "{} [{},{}]",
        (samples[N / 2 - 1] + samples[N / 2]) / 2,
        samples[0],
        samples[N - 1]
    )
}

pub(super) fn run() -> Result<()> {
    let images = Images::kernel()?;
    let mut services = Vec::with_capacity(MODES.len());
    for &mode in MODES {
        services.push(Compute::resident(mode, &images.get(mode).module)?);
    }
    let ts = typescript();
    let bridge = page_module();
    // Rotate both directions; each backend starts twice. Each new QuickJS
    // page reuses the same compute instances, never the previous page state.
    let mut rows = [[Sample::default(); BACKENDS]; ROUNDS];
    for (round, row) in rows.iter_mut().enumerate() {
        let mut page = Page::new(&bridge)?;
        let step = if round < BACKENDS { 1 } else { BACKENDS - 1 };
        for offset in 0..BACKENDS {
            let index = (round + offset * step) % BACKENDS;
            row[index] = if index == 0 {
                quick_js(&mut page)?
            } else {
                let mode = MODES[index - 1];
                trial(
                    &mut page,
                    mode,
                    &ts,
                    images.get(mode),
                    &mut services[index - 1],
                )?
            };
        }
    }
    println!("{ROUNDS} pages, rotated; {WARMUP} warmups + {CALLS} calls per resident batch; median [min,max] ns; no rendering");
    for index in 0..BACKENDS {
        let rounds = rows.each_ref().map(|row| &row[index]);
        if index == 0 {
            println!(
                "QuickJs: create={} source_ready={}",
                stats(rounds.map(|r| r.create)),
                stats(rounds.map(|r| r.ready))
            );
        } else {
            let mode = MODES[index - 1];
            println!(
                "Nshs({mode:?}): image={} bytes",
                images.get(mode).bytes.len()
            );
            if !mode.prebuilt() {
                println!(
                    "  create={} source_ready={} compile={} jit_setup={}",
                    stats(rounds.map(|r| r.create)),
                    stats(rounds.map(|r| r.ready)),
                    stats(rounds.map(|r| r.compile)),
                    stats(rounds.map(|r| r.setup))
                );
            }
            println!(
                "  decode={} cached_ready={}",
                stats(rounds.map(|r| r.decode)),
                stats(rounds.map(|r| r.cached))
            );
            println!(
                "  first_project_4096_to_page: image={} cached={}",
                stats(rounds.map(|r| r.cold_page)),
                stats(rounds.map(|r| r.cached_page))
            );
        }
        for (i, count) in SIZES.into_iter().enumerate() {
            println!(
                "  points={count} scalar_direct={} project_direct={} project_to_page={}",
                stats(rounds.map(|r| r.scalar_direct[i])),
                stats(rounds.map(|r| r.project_direct[i])),
                stats(rounds.map(|r| r.page[i]))
            );
        }
        println!("  nested_to_page={}", stats(rounds.map(|r| r.items)));
    }
    Ok(())
}
