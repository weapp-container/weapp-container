use nshs::{ExecMode, Vm};
use std::{
    env,
    error::Error,
    fs,
    path::{Path, PathBuf},
};

#[path = "src/game.rs"]
mod game;
#[path = "src/workloads.rs"]
pub mod workloads;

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
    println!("cargo::rerun-if-changed=src/game.rs");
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
    play.add_source("board.ts", game::BOARD)?;
    compile(&out, &mut play, "play", game::PLAY)
}
