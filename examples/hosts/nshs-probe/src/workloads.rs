use nshs::{ExecMode, VmConfig};

pub const FUEL: u64 = 20_000_000;

pub fn config(mode: ExecMode) -> VmConfig {
    VmConfig {
        exec_mode: mode,
        jit_lazy: true,
        jit_background: true,
        max_heap: Some(64 << 20),
        fuel: Some(FUEL),
        host_runs_jobs: true,
        ..VmConfig::default()
    }
}

// Only the signatures and exports differ. In this fixed fixture the closing
// brace of each top-level function is on its own line at column zero.
fn coordinate_bodies() -> (&'static str, &'static str) {
    const JS: &str = include_str!("../../../apps/js-engine-bench/workload.js");
    let body = |header: &str| {
        JS.split_once(header)
            .and_then(|(_, rest)| rest.split_once("\n}\n"))
            .unwrap_or_else(|| panic!("missing workload.js kernel: {header}"))
            .0
    };
    (
        body("function scalar(count, tick) {\n"),
        body("function project(count, tick) {\n"),
    )
}

const MODEL: &str = r#"
    const labels = ['item-' + tick];
    for (let i = 1; i < 64; i++) labels.push('item-' + (tick + i));
    const model = { title: 'items', position: { x: tick, y: tick * 2 }, labels: labels };
"#;

pub fn javascript() -> String {
    let (scalar, project) = coordinate_bodies();
    format!(
        "function scalar(count, tick) {{\n{scalar}\n}}\n\
         function project(count, tick) {{\n{project}\n}}\n\
         function items(tick) {{ {MODEL} return model; }}"
    )
}

pub fn typescript() -> String {
    let (scalar, project) = coordinate_bodies();
    format!(
        "export function scalar(count: number, tick: number): number {{\n{scalar}\n}}\n\
         export function project(count: number, tick: number): number {{\n{project}\n}}\n\
         export function items(tick: number): string {{ {MODEL} return JSON.stringify(model); }}"
    )
}
