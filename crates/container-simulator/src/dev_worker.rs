//! Ordinary mini-program Workers. Only the developer session can supply a
//! verified in-memory pack. No script path is ever interpreted as a host path.
use container_ir::{ContainerManifestV1, ModuleFormat};
use container_runtime::ProviderError;
#[cfg(feature = "quickjs-native")]
use serde_json::json;
use serde_json::Value;
use std::{collections::BTreeMap, fmt, sync::Arc};

#[cfg(feature = "quickjs-native")]
#[path = "dev_worker_runtime.rs"]
mod native;

const MAX_FILES: usize = 256;
const MAX_PACKAGE_BYTES: usize = 4 * 1024 * 1024;
const MAX_PATH: usize = 512;

#[derive(Default)]
pub(super) struct DevWorkers {
    pack: Option<Arc<WorkerPack>>,
    #[cfg(feature = "quickjs-native")]
    active: Option<native::Worker>,
}

impl fmt::Debug for DevWorkers {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DevWorkers")
            .field("available", &self.available())
            .field("source_bytes", &self.total_source_bytes())
            .finish_non_exhaustive()
    }
}

struct WorkerPack {
    prefix: String,
    files: BTreeMap<String, Script>,
}

struct Script {
    source: String,
    format: ModuleFormat,
}

fn safe_path(path: &str) -> bool {
    path.len() <= MAX_PATH
        && path
            .split('/')
            .all(|part| !matches!(part, "" | "." | "..") && part.trim() == part)
        && !path
            .chars()
            .any(|c| c.is_control() || matches!(c, '\\' | ':' | '?' | '#' | '%'))
}

fn verified<'a>(blobs: &'a BTreeMap<String, Vec<u8>>, hash: &str) -> Result<&'a [u8], String> {
    let bytes = blobs
        .get(&format!("sha256:{hash}"))
        .ok_or("missing worker package blob")?;
    if container_ir::hex_digest(bytes) != hash {
        return Err("invalid worker package digest".into());
    }
    Ok(bytes)
}

impl DevWorkers {
    pub(super) fn from_pack(
        manifest: &ContainerManifestV1,
        blobs: &BTreeMap<String, Vec<u8>>,
    ) -> Result<Self, String> {
        if !cfg!(feature = "quickjs-native") || manifest.is_game() {
            return Ok(Self::default());
        }
        let config = &manifest.app.app_json;
        let hash = manifest
            .modules
            .iter()
            .find(|m| {
                m.format == ModuleFormat::Json
                    && m.id.strip_prefix("module:") == Some(config.as_str())
            })
            .map(|m| &m.sha256)
            .or_else(|| {
                manifest
                    .assets
                    .iter()
                    .find(|a| a.path == *config)
                    .map(|a| &a.sha256)
            });
        let Some(hash) = hash else {
            return Ok(Self::default());
        };
        let bytes = verified(blobs, hash)?;
        if bytes.len() > 256 * 1024 {
            return Err("app.json exceeds configuration limit".into());
        }
        let app: Value =
            serde_json::from_slice(bytes).map_err(|e| format!("invalid app.json: {e}"))?;
        let Some(workers) = app.get("workers") else {
            return Ok(Self::default());
        };
        let root = workers
            .as_str()
            .or_else(|| workers.get("path").and_then(Value::as_str))
            .ok_or("invalid app.json workers path")?;
        let root = root.strip_prefix("./").unwrap_or(root);
        let root = root.strip_suffix('/').unwrap_or(root);
        if !safe_path(root) {
            return Err("unsafe app.json workers path".into());
        }

        let mut pack = WorkerPack {
            prefix: format!("{root}/"),
            files: BTreeMap::new(),
        };
        // The packer erases TypeScript in modules, not in opaque assets. A
        // source map or a declaration file is never an executable entry.
        let modules = manifest.modules.iter().filter_map(|m| {
            let path = m.id.strip_prefix("module:")?;
            Some((path, &m.sha256, Some(m.format)))
        });
        let assets = manifest
            .assets
            .iter()
            .map(|a| (a.path.as_str(), &a.sha256, None));
        let mut remaining = MAX_PACKAGE_BYTES;
        for (path, hash, declared) in modules.chain(assets) {
            if !path.starts_with(&pack.prefix) || !safe_path(path) {
                continue;
            }
            let Some((stem, extension)) = path.rsplit_once('.') else {
                continue;
            };
            let format = match (extension, declared) {
                ("json", None | Some(ModuleFormat::Json)) => ModuleFormat::Json,
                ("js" | "cjs" | "mjs", Some(format)) if format != ModuleFormat::Json => format,
                ("ts" | "cts" | "mts", Some(format))
                    if format != ModuleFormat::Json && !stem.ends_with(".d") =>
                {
                    format
                }
                ("mjs", None) => ModuleFormat::Esm,
                ("js", None) if stem.ends_with(".esm") => ModuleFormat::Esm,
                ("js" | "cjs", None) => ModuleFormat::Commonjs,
                _ => continue,
            };
            let bytes = verified(blobs, hash)?;
            if bytes.len() > remaining || pack.files.len() >= MAX_FILES {
                // Retain the reservation even when this pack cannot be run:
                // worker entries are never legacy eager AppService roots.
                pack.files.clear();
                break;
            }
            let Ok(text) = std::str::from_utf8(bytes) else {
                continue;
            };
            let std::collections::btree_map::Entry::Vacant(slot) =
                pack.files.entry(path.to_owned())
            else {
                return Err("duplicate worker package path".into());
            };
            remaining -= bytes.len();
            slot.insert(Script {
                source: text.to_owned(),
                format,
            });
        }
        Ok(Self {
            pack: Some(Arc::new(pack)),
            #[cfg(feature = "quickjs-native")]
            active: None,
        })
    }

    pub(super) fn owns_module(&self, id: &str) -> bool {
        self.pack.as_ref().is_some_and(|pack| {
            id.strip_prefix("module:")
                .is_some_and(|path| path.starts_with(&pack.prefix))
        })
    }

    pub(super) fn available(&self) -> bool {
        self.pack.as_ref().is_some_and(|pack| {
            pack.files
                .values()
                .any(|file| file.format != ModuleFormat::Json)
        })
    }

    pub(super) fn total_source_bytes(&self) -> usize {
        self.pack.as_ref().map_or(0, |pack| {
            pack.files
                .values()
                .filter(|file| file.format != ModuleFormat::Json)
                .map(|file| file.source.len())
                .sum()
        })
    }

    pub(super) fn call(&mut self, options: &Value) -> Result<Value, ProviderError> {
        #[cfg(not(feature = "quickjs-native"))]
        {
            let _ = options;
            Err(ProviderError::invalid("QuickJS workers unavailable"))
        }
        #[cfg(feature = "quickjs-native")]
        {
            let id = options["workerId"]
                .as_u64()
                .filter(|n| (1..=9_007_199_254_740_991).contains(n))
                .ok_or_else(|| ProviderError::invalid("invalid worker ID"))?;
            match options["command"].as_str() {
                Some("create") => {
                    if self.active.is_some() {
                        return Err(ProviderError::invalid("terminate the active worker first"));
                    }
                    let pack = self.pack.as_ref().ok_or_else(|| {
                        ProviderError::invalid("app.json does not declare workers")
                    })?;
                    let path = options["scriptPath"]
                        .as_str()
                        .filter(|s| safe_path(s))
                        .and_then(|s| pack.lookup(s))
                        .filter(|path| pack.files[*path].format != ModuleFormat::Json)
                        .ok_or_else(|| {
                            ProviderError::invalid("invalid or unavailable worker script")
                        })?;
                    self.active = Some(native::Worker::spawn(id, pack.clone(), path.to_owned())?);
                }
                Some(command @ ("postMessage" | "terminate")) => {
                    let worker = self
                        .active
                        .as_ref()
                        .filter(|w| w.id == id)
                        .ok_or_else(|| ProviderError::cancelled("worker no longer active"))?;
                    if command == "terminate" {
                        self.active = None;
                    } else {
                        let message = options
                            .get("message")
                            .ok_or_else(|| ProviderError::invalid("worker message is required"))?;
                        worker.post(message)?;
                    }
                }
                _ => return Err(ProviderError::invalid("invalid worker command")),
            }
            Ok(json!({"errMsg":"createWorker:ok"}))
        }
    }

    pub(super) fn drain(&mut self) -> Vec<Value> {
        #[cfg(feature = "quickjs-native")]
        if let Some(worker) = self.active.as_mut() {
            let (events, finished) = worker.drain();
            if finished {
                self.active = None;
            }
            return events;
        }
        Vec::new()
    }
}

#[cfg(feature = "quickjs-native")]
impl WorkerPack {
    fn exact(&self, path: &str) -> Option<&str> {
        self.files
            .get_key_value(path)
            .map(|(name, _)| name.as_str())
    }

    fn lookup(&self, path: &str) -> Option<&str> {
        if let Some(name) = self.exact(path) {
            return Some(name);
        }
        // Match the packer's script twins and extensionless resolution.
        let file = path.rsplit('/').next()?;
        if let Some((_, ext)) = file.rsplit_once('.') {
            let twin = match ext {
                "js" => "ts",
                "mjs" => "mts",
                "cjs" => "cts",
                _ => return None,
            };
            return self.exact(&format!("{}{twin}", &path[..path.len() - ext.len()]));
        }
        for stem in ["", "/index"] {
            for ext in ["js", "mjs", "cjs", "ts", "mts", "cts", "json"] {
                if let Some(name) = self.exact(&format!("{path}{stem}.{ext}")) {
                    return Some(name);
                }
            }
        }
        None
    }

    // CommonJS and ESM resolve against the same closed set. A relative
    // import may climb to the worker root, but cannot leave and re-enter it.
    fn resolve(&self, base: &str, request: &str) -> Option<&str> {
        if request.len() > MAX_PATH {
            return None;
        }
        if !request.starts_with('.') {
            return self.lookup(request);
        }
        let mut dir = base
            .strip_prefix(&self.prefix)?
            .rsplit_once('/')
            .map_or("", |p| p.0);
        let mut rest = request;
        while let Some(parent) = rest.strip_prefix("../") {
            if dir.is_empty() {
                return None;
            }
            dir = dir.rsplit_once('/').map_or("", |p| p.0);
            rest = parent;
        }
        let rest = rest.strip_prefix("./").unwrap_or(rest);
        if !safe_path(rest) {
            return None;
        }
        let slash = if dir.is_empty() { "" } else { "/" };
        self.lookup(&format!("{}{dir}{slash}{rest}", self.prefix))
    }
}

#[cfg(all(test, feature = "quickjs-native"))]
#[path = "dev_worker_tests.rs"]
mod tests;
