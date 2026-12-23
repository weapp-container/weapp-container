use std::env;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    let manifest_dir = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap());
    let workspace_root = manifest_dir.parent().unwrap().parent().unwrap();
    let helper = manifest_dir.join("build-support/compile-browser-control.ts");
    let source = manifest_dir.join("src/browser-dev-http-control.ts");
    let output = PathBuf::from(env::var_os("OUT_DIR").unwrap());

    println!("cargo:rerun-if-changed={}", helper.display());
    println!("cargo:rerun-if-changed={}", source.display());
    println!(
        "cargo:rerun-if-changed={}",
        workspace_root.join("package.json").display()
    );
    println!(
        "cargo:rerun-if-changed={}",
        workspace_root.join("pnpm-lock.yaml").display()
    );

    let status = Command::new("node")
        .args(["--disable-warning=ExperimentalWarning"])
        .arg(&helper)
        .arg("--out-dir")
        .arg(&output)
        .arg("--source")
        .arg(&source)
        .current_dir(workspace_root)
        .status()
        .expect("Node.js 24 is required to bundle the browser development control module");
    assert!(
        status.success(),
        "tsdown failed to bundle browser development control module"
    );
}
