//! Run with `cargo test --release -p weapp-container-runtime --features quickjs-native,v8-native --test js_engine_bench -- --include-ignored --nocapture --test-threads=1`.
#![cfg(all(feature = "quickjs-native", feature = "v8-native"))]

use container_core::{CallTarget, JsEngine};
use container_engine_quickjs::QuickJsEngine;
use container_engine_v8::V8Engine;
use serde_json::{json, Value};
use std::time::Instant;

const MODULE: &[u8] = include_bytes!("../../../examples/apps/js-engine-bench/workload.js");

fn expected(name: &str, count: i64, tick: i64) -> i64 {
    let mut sum = 0;
    for i in 0..count {
        if name == "matrix" {
            // Accumulate each cell's contribution directly, without guest arrays.
            for cell in 0..16 {
                for k in 0..4 {
                    let a = ((cell / 4 * 4 + k) * 17 + i + tick) % 31 - 15;
                    let b = ((4 * k + cell % 4) * 13 + 3 * i + tick) % 29 - 14;
                    sum += (cell + 1) * a * b;
                }
            }
        } else {
            let x = ((73 * i + 17 * tick) % 375) as u16;
            let y = ((47 * i + 13 * tick) % 667) as u16;
            let packed = u32::from(x) | (u32::from(y) << 16);
            for (j, byte) in packed.to_le_bytes().into_iter().enumerate() {
                sum += i64::from(byte) * ((4 * i + j as i64) % 7 + 1);
            }
        }
    }
    sum
}

fn exercise(label: &str, create: impl FnOnce() -> Box<dyn JsEngine>, timed: bool) {
    let start = Instant::now();
    let mut engine = create();
    let id = engine.load_module(MODULE).unwrap();
    let startup = start.elapsed().as_nanos();
    let mut call = |export: &str, args| {
        let mut out = engine
            .call(
                CallTarget::Module {
                    id,
                    export: export.into(),
                },
                args,
            )
            .unwrap();
        engine.drain_microtasks().unwrap();
        assert_eq!(out.len(), 1, "unexpected {label} output batch");
        out.pop().unwrap()
    };
    if !timed {
        for name in ["scalar", "project", "matrix"] {
            for (count, tick) in [(0, 0), (1, 7), (19, 14)] {
                let value = call(name, vec![json!(count), json!(tick)]);
                assert_eq!(
                    value.as_f64(),
                    Some(expected(name, count, tick) as f64),
                    "{label}: {name}"
                );
            }
        }
        return;
    }
    // The same guest clock and calibration run in DevTools. Host timing is
    // separate and includes transport, warmup, all batches and the checkpoint.
    let start = Instant::now();
    let suite = call("suite", Vec::new());
    let total = start.elapsed().as_nanos();
    for (name, count) in [("scalar", 4096), ("project", 4096), ("matrix", 256)] {
        let row = &suite[name];
        assert_eq!(row["count"], count);
        let sum: i64 = (7..15).map(|tick| expected(name, count, tick)).sum();
        assert_eq!(
            row["checksum"].as_f64(),
            Some(sum as f64),
            "{label}: {name}"
        );
        let samples = row["samplesMs"].as_array().unwrap();
        assert_eq!(samples.len(), 7);
        assert!(samples.iter().all(|v| v.as_f64().unwrap() >= 20.0));
        assert!(row["calls"]
            .as_u64()
            .is_some_and(|n| (8..=32_768).contains(&n) && n.is_power_of_two()));
    }
    let report: Value =
        json!({"engine":label, "startupNs":startup, "suiteNs":total, "suite":suite});
    println!("JS_ENGINE_BENCH {report}");
}

#[test]
fn empty_single_and_partial_batches_match_the_host_reference() {
    exercise("quickjs", || Box::<QuickJsEngine>::default(), false);
    exercise("v8", || Box::<V8Engine>::default(), false);
}

#[test]
#[ignore = "same-source CPU benchmark; run in release mode"]
fn benchmark_quickjs() {
    exercise("quickjs", || Box::<QuickJsEngine>::default(), true);
}

#[test]
#[ignore = "same-source CPU benchmark; run in release mode"]
fn benchmark_v8() {
    exercise("v8", || Box::<V8Engine>::default(), true);
}
