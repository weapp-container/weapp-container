use std::env;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    let manifest_dir = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap());
    let repository_root = manifest_dir.parent().unwrap().parent().unwrap();
    let helper = manifest_dir.join("build-support/strip-types.ts");
    let source_root = manifest_dir.join("src");
    let output_root = PathBuf::from(env::var_os("OUT_DIR").unwrap());

    println!("cargo:rerun-if-changed={}", helper.display());
    println!("cargo:rerun-if-changed={}", source_root.display());

    let status = Command::new("node")
        .args(["--disable-warning=ExperimentalWarning"])
        .arg(&helper)
        .arg("--out-dir")
        .arg(&output_root)
        .arg("--source")
        .arg(&source_root)
        .args(["--prefix", "container-core/src", "--bootstrap-prefix", "container-core/bootstrap"])
        .current_dir(repository_root)
        .status()
        .expect("Node.js 24 is required to generate embedded guest JavaScript");
    assert!(status.success(), "failed to strip TypeScript guest sources");
}
