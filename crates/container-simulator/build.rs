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
    println!("cargo:rerun-if-changed={}", workspace_root.join("package.json").display());
    println!("cargo:rerun-if-changed={}", workspace_root.join("pnpm-lock.yaml").display());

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
    assert!(status.success(), "tsdown failed to bundle browser development control module");

    // tsdown cleans OUT_DIR, so native archives must be produced afterwards.
    #[cfg(feature = "native-webgl")]
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        for source in ["metal_window.m", "metal_overlay.h", "metal_overlay.m", "metal_layers.h", "metal_transport.h", "metal_sender.m"] {
            println!("cargo:rerun-if-changed=src/{source}");
        }
        cc::Build::new()
            .files(["src/metal_window.m", "src/metal_overlay.m", "src/metal_sender.m"])
            .flag("-fobjc-arc")
            .flag("-fblocks")
            .compile("weapp_metal_window");
        println!("cargo:rustc-link-lib=objc");
        println!("cargo:rustc-link-lib=bsm");
        println!("cargo:rustc-link-lib=framework=IOSurface");
        for framework in [
            "AppKit", "WebKit", "Metal", "QuartzCore", "Foundation", "CoreFoundation", "CoreGraphics",
        ] {
            println!("cargo:rustc-link-lib=framework={framework}");
        }
    }
}
