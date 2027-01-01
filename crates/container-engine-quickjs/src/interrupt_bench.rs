//! Test-only counterfactuals on a fixed, bounded repository fixture. Never
//! remove an interrupt handler on an AppService or accept external scripts.
use super::ExecutionControl;
use container_core::EngineExecutionBudget;
use rquickjs::{Context, Function, Object, Runtime};
use serde_json::json;
use std::sync::{
    atomic::{AtomicBool, AtomicUsize, Ordering},
    Arc,
};
use std::time::{Duration, Instant};

const WORKLOAD: &str = include_str!("../../../examples/apps/js-engine-bench/workload.js");
const CASES: [(&str, i32); 3] = [("scalar", 4096), ("project", 4096), ("matrix", 256)];
const MODES: [&str; 3] = ["interpreter", "count", "budget"];
const CALLS: i32 = 8;

fn sample(mode: &str, name: &str, count: i32) -> (u128, usize, i32) {
    let rt = Runtime::new().unwrap();
    rt.set_memory_limit(64 << 20);
    let ctx = Context::full(&rt).unwrap();
    let probes = Arc::new(AtomicUsize::new(0));
    let control = ExecutionControl::default();
    let turn = control
        .begin(EngineExecutionBudget {
            timeout: Some(Duration::from_secs(10)),
            cancellation: Some(Arc::new(AtomicBool::new(false))),
        })
        .unwrap();
    if mode != "interpreter" {
        let hits = probes.clone();
        let check = mode == "budget";
        rt.set_interrupt_handler(Some(Box::new(move || {
            hits.fetch_add(1, Ordering::Relaxed);
            check && control.check().is_err()
        })));
    }
    let result = ctx.with(|ctx| {
        let exports: Object = ctx
            .eval(format!("const exports = {{}};\n{WORKLOAD}\nexports"))
            .unwrap();
        let run: Function = exports.get("run").unwrap();
        let args = (name, count, CALLS, 7);
        let warm: i32 = run.call(args).unwrap();
        probes.store(0, Ordering::Relaxed);
        let start = Instant::now();
        let value: i32 = run.call(args).unwrap();
        let ns = start.elapsed().as_nanos();
        assert_eq!(value, warm);
        let calls = probes.load(Ordering::Relaxed);
        assert_eq!(calls == 0, mode == "interpreter");
        (ns, calls, value)
    });
    turn.finish().unwrap();
    result
}

#[test]
#[ignore = "differential interrupt cost; run with --release --test-threads=1"]
fn benchmark_interrupt_cost() {
    for (name, count) in CASES {
        let mut reference = None;
        for round in 0..6 {
            let step = if round < 3 { 1 } else { 2 };
            for index in 0..3 {
                let mode = MODES[(round + step * index) % 3];
                let (ns, probes, checksum) = sample(mode, name, count);
                assert_eq!(*reference.get_or_insert(checksum), checksum);
                println!(
                    "JS_INTERRUPT_BENCH {}",
                    json!({
                        "name":name, "mode":mode, "round":round, "ns":ns, "calls":CALLS,
                        "probes":probes, "checksum":checksum,
                    })
                );
            }
        }
    }
}
