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

pub fn javascript() -> String {
    format!("function project(count, tick) {{ {PROJECT} }}\nfunction items(tick) {{ {MODEL} return model; }}")
}

pub fn typescript() -> String {
    format!("export function project(count: number, tick: number): number {{ {PROJECT} }}\nexport function items(tick: number): string {{ {MODEL} return JSON.stringify(model); }}")
}
