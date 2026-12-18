//! Explicit installed development resources. Paths are relative to the manifest.
use serde::Deserialize;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DevelopmentToolchain {
    schema_version: u32,
    pub packer: PathBuf,
    pub watch_adapter: PathBuf,
    pub compiler: PathBuf,
    pub renderer_assets: Option<PathBuf>,
    #[serde(skip)]
    root: PathBuf,
}

impl DevelopmentToolchain {
    pub fn load(path: &Path) -> io::Result<Self> {
        let path = fs::canonicalize(path)?;
        let mut value: Self = serde_json::from_slice(&fs::read(&path)?)?;
        if value.schema_version != 1 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "unsupported development toolchain schema",
            ));
        }
        value.root = path.parent().expect("manifest has a parent").to_path_buf();
        for resource in [
            &mut value.packer,
            &mut value.watch_adapter,
            &mut value.compiler,
        ] {
            *resource = fs::canonicalize(value.root.join(&*resource))?;
            if !resource.is_file() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "development tool must be a file",
                ));
            }
        }
        if let Some(resource) = &mut value.renderer_assets {
            *resource = fs::canonicalize(value.root.join(&*resource))?;
            if !resource.is_dir() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "renderer assets must be a directory",
                ));
            }
        }
        Ok(value)
    }

    pub fn root(&self) -> &Path {
        &self.root
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);

    #[test]
    fn installed_resources_are_resolved_from_the_manifest_and_validated() {
        let root = std::env::temp_dir().join(format!(
            "weapp-toolchain-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&root).unwrap();
        let run = || {
            for name in ["packer.mjs", "watch.ts", "compiler.js"] {
                fs::write(root.join(name), "").unwrap();
            }
            let path = root.join("toolchain.json");
            let manifest = serde_json::json!({ "schemaVersion": 1, "packer": "packer.mjs", "watchAdapter": "watch.ts", "compiler": "compiler.js" });
            fs::write(&path, manifest.to_string()).unwrap();
            let tools = DevelopmentToolchain::load(&path).unwrap();
            assert_eq!(
                tools.compiler,
                fs::canonicalize(root.join("compiler.js")).unwrap()
            );
            fs::remove_file(root.join("watch.ts")).unwrap();
            assert!(DevelopmentToolchain::load(&path).is_err());
            let mut invalid = manifest;
            invalid["schemaVersion"] = 2.into();
            fs::write(&path, invalid.to_string()).unwrap();
            assert_eq!(
                DevelopmentToolchain::load(&path).unwrap_err().kind(),
                io::ErrorKind::InvalidData
            );
        };
        let result = std::panic::catch_unwind(run);
        fs::remove_dir_all(root).unwrap();
        result.unwrap();
    }
}
