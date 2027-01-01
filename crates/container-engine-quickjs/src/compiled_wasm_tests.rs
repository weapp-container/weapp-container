use super::*;
use std::time::Instant;

// One fixed page and run(count: i32, seed: i32) -> i32. For positive counts
// the loop below performs the same wrapping arithmetic as the Rust oracle.
const KERNEL: &[u8] = &[
    0, 97, 115, 109, 1, 0, 0, 0, 1, 7, 1, 96, 2, 127, 127, 1, 127, 3, 2, 1, 0, 5, 4, 1, 1, 1, 1, 7,
    16, 2, 6, 109, 101, 109, 111, 114, 121, 2, 0, 3, 114, 117, 110, 0, 0, 10, 34, 1, 32, 0, 3,
    64, // loop
    32, 1, 65, 31, 108, 32, 0, 106, 32, 1, 65, 16, 118, 115, 33, 1, // mix
    32, 0, 65, 1, 107, 34, 0, 13, 0, // br_if --count
    11, 32, 1, 11,
];

fn expected(count: u32, mut seed: u32) -> i32 {
    for i in (1..=count).rev() {
        seed = seed.wrapping_mul(31).wrapping_add(i) ^ (seed >> 16);
    }
    seed as i32
}

fn arguments<'js>(ctx: &Ctx<'js>, count: u32, seed: u32) -> Array<'js> {
    let args = Array::new(ctx.clone()).unwrap();
    args.set(0, count).unwrap();
    args.set(1, seed).unwrap();
    args
}

#[test]
fn cache_requires_the_same_bytes_vm_and_profile() {
    let rt = rquickjs::Runtime::new().unwrap();
    let js = rquickjs::Context::full(&rt).unwrap();
    js.with(|ctx| {
        let binary = ArrayBuffer::new_copy(ctx.clone(), KERNEL).unwrap();
        let copy = ArrayBuffer::new_copy(ctx.clone(), KERNEL).unwrap();
        let fixed = Compiler::new(Profile::Fixed, true);
        let original = fixed.compile(&binary).unwrap();
        assert!(Module::same(&original, &fixed.compile(&copy).unwrap()));
        for profile in [Profile::Fixed, Profile::Linked] {
            let separate = Compiler::new(profile, true).compile(&binary).unwrap();
            assert!(!Engine::same(original.engine(), separate.engine()));
        }
        let disabled = Compiler::new(Profile::Fixed, false);
        assert!(!Module::same(
            &disabled.compile(&binary).unwrap(),
            &disabled.compile(&binary).unwrap()
        ));

        // Mutate the same ArrayBuffer without changing length or export names.
        ctx.globals().set("input", binary.clone()).unwrap();
        ctx.eval::<(), _>("const b = new Uint8Array(input); b[b.indexOf(31)] = 30")
            .unwrap();
        let changed = fixed.compile(&binary).unwrap();
        assert!(Engine::same(original.engine(), changed.engine()));
        assert!(!Module::same(&original, &changed));
        ctx.eval::<(), _>("new Uint8Array(input)[input.byteLength - 1] = 0")
            .unwrap();
        assert!(fixed.compile(&binary).is_none());
        assert!(Module::same(&original, &fixed.compile(&copy).unwrap()));
    });
}

#[test]
fn cache_evicts_by_count_and_image_bytes_and_bypasses_oversize_entries() {
    let rt = rquickjs::Runtime::new().unwrap();
    let js = rquickjs::Context::full(&rt).unwrap();
    js.with(|ctx| {
        let compiler = Compiler::new(Profile::Fixed, true);
        let binary = ArrayBuffer::new_copy(ctx.clone(), KERNEL).unwrap();
        let original = compiler.compile(&binary).unwrap();
        for tag in 0..MAX_MODULES {
            let mut variant = KERNEL.to_vec();
            variant.extend_from_slice(&[0, 2, 0, tag as u8]); // trailing custom section
            let input = ArrayBuffer::new(ctx.clone(), variant).unwrap();
            compiler.compile(&input).unwrap();
        }
        assert!(!Module::same(
            &original,
            &compiler.compile(&binary).unwrap()
        ));

        let image = original.image_range();
        let budget = KERNEL.len() + (image.end.addr() - image.start.addr());
        let mut cache = Cache::default();
        cache.insert(KERNEL, &original, budget - 1);
        assert!(cache.entries.is_empty());
        cache.insert(KERNEL, &original, budget);
        let recompiled = compiler.compile(&binary).unwrap();
        cache.insert(KERNEL, &recompiled, budget);
        assert_eq!(cache.bytes, budget);
        assert_eq!(cache.entries.len(), 1);
        assert!(Module::same(&cache.entries[0].module, &recompiled));
    });
}

#[test]
fn cached_opens_keep_distinct_memory_fuel_and_live_slots() {
    let rt = rquickjs::Runtime::new().unwrap();
    let js = rquickjs::Context::full(&rt).unwrap();
    js.with(|ctx| {
        let compiler = Compiler::new(Profile::Fixed, true);
        let binary = ArrayBuffer::new_copy(ctx.clone(), KERNEL).unwrap();
        let live = Rc::new(Cell::new(MAX_INSTANCES - 2));
        let mirror = || ArrayBuffer::new(ctx.clone(), vec![0u8; 65536]).unwrap();
        let a = mirror();
        let b = mirror();
        let open = |buffer| Machine::open(&compiler, &binary, buffer, &live, false);
        let mut first = open(&a).unwrap();
        first.memory.data_mut(&mut first.store)[0] = 42;
        let mut second = open(&b).unwrap();
        assert_eq!(second.memory.data(&second.store)[0], 0);
        assert_eq!(first.memory.data(&first.store)[0], 42);
        assert!(open(&a).is_none());
        first.call_budget = 1;
        let args = arguments(&ctx, 256, 9);
        assert!(first.invoke(&ctx, 1, args.clone(), a.clone()).is_none());
        drop(first);
        assert!(open(&a).is_some());
        assert_eq!(
            second.invoke(&ctx, 1, args, b).unwrap().as_number(),
            Some(f64::from(expected(256, 9)))
        );
        drop(second);
        assert_eq!(live.get(), MAX_INSTANCES - 2);
    });
}

#[test]
#[ignore = "macOS Wasmtime microbenchmark; run in release mode with --nocapture"]
fn wasmtime_module_reuse_bench() {
    const COUNT: u32 = 4096;
    const CALLS: u32 = 24;
    const SAMPLES: usize = 7;
    const LABELS: [&str; 4] = [
        "engine_compile",
        "cold_open_call",
        "cached_open_call",
        "resident_call",
    ];
    let rt = rquickjs::Runtime::new().unwrap();
    let js = rquickjs::Context::full(&rt).unwrap();
    js.with(|ctx| {
        let binary = ArrayBuffer::new_copy(ctx.clone(), KERNEL).unwrap();
        let cold = Compiler::new(Profile::Fixed, false);
        let cached = Compiler::new(Profile::Fixed, true);
        let live = Rc::new(Cell::new(0));
        let mirror = ArrayBuffer::new(ctx.clone(), vec![0u8; 65536]).unwrap();
        let resident_mirror = ArrayBuffer::new(ctx.clone(), vec![0u8; 65536]).unwrap();
        let mut resident = Machine::open(&cached, &binary, &resident_mirror, &live, false).unwrap();
        let inputs: Vec<_> = (1..=CALLS)
            .map(|seed| (arguments(&ctx, COUNT, seed), expected(COUNT, seed)))
            .collect();
        let mut samples = [[0u128; SAMPLES]; LABELS.len()];
        // Rotate order, discarding one warmup round. Excludes JS array / mirror
        // allocation; includes production open, sync, fuel, invoke and teardown.
        for round in 0..=SAMPLES {
            for step in 0..LABELS.len() {
                let lane = (round + step) % LABELS.len();
                let start = Instant::now();
                for (args, answer) in &inputs {
                    if lane == 0 {
                        let module = cold.compile(&binary).unwrap();
                        assert!(module.get_export_index("run").is_some());
                        continue;
                    }
                    let mut fresh;
                    let (vm, buffer) = if lane == 3 {
                        (&mut resident, &resident_mirror)
                    } else {
                        let compiler = if lane == 1 { &cold } else { &cached };
                        fresh = Machine::open(compiler, &binary, &mirror, &live, false).unwrap();
                        (&mut fresh, &mirror)
                    };
                    let result = vm.invoke(&ctx, 1, args.clone(), buffer.clone()).unwrap();
                    assert_eq!(result.as_number(), Some(f64::from(*answer)));
                }
                let elapsed = start.elapsed();
                assert_eq!(live.get(), 1);
                if round > 0 {
                    samples[lane][round - 1] = elapsed.as_nanos() / u128::from(CALLS);
                }
            }
        }
        assert_eq!(resident.calls, (SAMPLES as u64 + 1) * u64::from(CALLS));
        let checksum: i64 = inputs.iter().map(|(_, answer)| i64::from(*answer)).sum();
        eprintln!("wasmtime: count={COUNT} calls={CALLS} checksum={checksum} samples={SAMPLES}");
        for (label, mut ns) in LABELS.into_iter().zip(samples) {
            eprintln!("{label} ns/op={ns:?}");
            ns.sort_unstable();
            eprintln!(
                "{label} median={} min={} max={}",
                ns[SAMPLES / 2],
                ns[0],
                ns[SAMPLES - 1]
            );
        }
    });
}
