use std::env;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    let manifest_dir = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap());
    let repository_root = manifest_dir.parent().unwrap().parent().unwrap();
    let core_root = manifest_dir.parent().unwrap().join("container-core");
    let helper = core_root.join("build-support/strip-types.ts");
    let core_sources = core_root.join("src");
    let engine_sources = manifest_dir.join("src/bootstrap");
    let output_root = PathBuf::from(env::var_os("OUT_DIR").unwrap());

    println!("cargo:rerun-if-changed={}", helper.display());
    println!("cargo:rerun-if-changed={}", core_sources.display());
    println!("cargo:rerun-if-changed={}", engine_sources.display());

    let status = Command::new("node")
        .args(["--disable-warning=ExperimentalWarning"])
        .arg(&helper)
        .arg("--out-dir")
        .arg(&output_root)
        .arg("--source")
        .arg(&core_sources)
        .args(["--prefix", "container-core/src", "--bootstrap-prefix", "container-core/bootstrap", "--source"])
        .arg(&engine_sources)
        .args(["--prefix", "container-engine-v8/src/bootstrap"])
        .current_dir(repository_root)
        .status()
        .expect("Node.js 24 is required to generate embedded guest JavaScript");
    assert!(status.success(), "failed to strip TypeScript guest sources");
}
