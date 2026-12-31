use nshs::{ExecMode, Vm};
use std::{
    env,
    error::Error,
    fs,
    path::{Path, PathBuf},
};

#[path = "src/workloads.rs"]
pub mod workloads;

const BOARD: &str = include_str!("../../apps/xing-tang-xiao/src/games/match/board.ts");
const PLAY: &str = r#"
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
"#;

fn compile(out: &Path, vm: &mut Vm, name: &str, source: &str) -> Result<(), Box<dyn Error>> {
    let mut module = vm.compile(&format!("{name}.ts"), source)?;
    fs::write(out.join(format!("{name}.nshsc")), module.to_bytes()?)?;
    if cfg!(feature = "jit") {
        vm.make_native(&mut module, usize::MAX, &|_| 0)?;
        fs::write(out.join(format!("{name}-native.nshsc")), module.to_bytes()?)?;
    }
    Ok(())
}

fn main() -> Result<(), Box<dyn Error>> {
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rerun-if-changed=Cargo.toml");
    println!("cargo::rerun-if-changed=Cargo.lock");
    println!("cargo::rerun-if-changed=src/workloads.rs");
    println!("cargo::rerun-if-changed=../../apps/js-engine-bench/workload.js");
    println!("cargo::rerun-if-changed=../../apps/xing-tang-xiao/src/games/match/board.ts");
    if cfg!(feature = "jit") && env::var("HOST")? != env::var("TARGET")? {
        return Err(
            "nshs make_native emits host code; cross-compile without the jit feature".into(),
        );
    }

    let out = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo sets OUT_DIR"));
    let config = workloads::config(ExecMode::Interpreter);
    compile(
        &out,
        &mut Vm::with_config(config),
        "kernel",
        &workloads::typescript(),
    )?;
    let mut play = Vm::with_config(config);
    play.add_source("board.ts", BOARD)?;
    compile(&out, &mut play, "play", PLAY)
}
