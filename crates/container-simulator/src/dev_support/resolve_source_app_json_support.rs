fn resolve_source_root(project: &Path) -> PathBuf {
    let config = project.join("project.config.json");
    if let Ok(bytes) = fs::read(&config) {
        if let Ok(value) = serde_json::from_slice::<serde_json::Value>(&bytes) {
            if let Some(root) = value
                .get("srcMiniprogramRoot")
                .and_then(serde_json::Value::as_str)
                .and_then(|root| safe_project_child(project, root))
            {
                return root;
            }
            if let Some(root) = value
                .get("miniprogramRoot")
                .and_then(serde_json::Value::as_str)
                .and_then(|root| safe_project_child(project, root))
            {
                return root;
            }
        }
    }
    project.to_path_buf()
}

fn project_is_game(project: &Path) -> bool {
    let config = project.join("project.config.json");
    if let Ok(bytes) = fs::read(config) {
        if let Ok(value) = serde_json::from_slice::<serde_json::Value>(&bytes) {
            if value.get("compileType").and_then(serde_json::Value::as_str) == Some("game") {
                return true;
            }
        }
    }
    let root = resolve_source_root(project);
    root.join("game.json").is_file() && !root.join("app.json").is_file()
}

fn resolve_source_game_json(project: &Path) -> PathBuf {
    resolve_source_root(project).join("game.json")
}

fn resolve_source_game_script(project: &Path) -> Option<PathBuf> {
    let root = resolve_source_root(project);
    ["game.js", "game.mjs", "game.cjs", "game.ts", "game.mts", "game.cts"]
        .into_iter()
        .map(|name| root.join(name))
        .find(|path| path.is_file())
}

fn resolve_source_app_json(project: &Path) -> PathBuf {
    let config = project.join("project.config.json");
    if let Ok(bytes) = fs::read(config) {
        if let Ok(value) = serde_json::from_slice::<serde_json::Value>(&bytes) {
            // `srcMiniprogramRoot` identifies the source tree while
            // `miniprogramRoot` identifies the generated tree consumed by
            // WeChat DevTools.  Prefer the source root here: when a watch
            // build keeps the previous dist/ tree after a malformed source
            // app.json, validating dist/app.json would incorrectly clear the
            // diagnostic and republish stale output.
            if let Some(root) = value
                .get("srcMiniprogramRoot")
                .and_then(serde_json::Value::as_str)
            {
                if let Some(root) = safe_project_child(project, root) {
                    // An explicit source root is authoritative even while
                    // its app.json is missing. Falling back to the generated
                    // root here would validate stale dist/app.json and hide
                    // the source deletion from the development diagnostic.
                    return root.join("app.json");
                }
            }
            if let Some(root) = value
                .get("miniprogramRoot")
                .and_then(serde_json::Value::as_str)
            {
                if let Some(root) = safe_project_child(project, root) {
                    let candidate = root.join("app.json");
                    if candidate.is_file() {
                        return candidate;
                    }
                }
            }
        }
    }
    project.join("app.json")
}

fn source_json_entry_error(path: &Path, label: &str) -> Option<(u64, PathBuf, String)> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) => {
            // A watch compiler can leave the previous generated tree in
            // place when the source entry is deleted (or becomes
            // temporarily unreadable).  Treat that as a source build
            // failure instead of silently reusing the stale output.  The
            // fingerprint is stable for the same filesystem error, so a
            // long lived watcher emits one diagnostic until the file is
            // restored or the error changes.
            let mut fingerprint_hasher = DefaultHasher::new();
            path.to_string_lossy().hash(&mut fingerprint_hasher);
            error.kind().hash(&mut fingerprint_hasher);
            let message = if error.kind() == io::ErrorKind::NotFound {
                format!("source {label} is missing")
            } else {
                format!("cannot read source {label}: {error}")
            };
            return Some((fingerprint_hasher.finish(), path.to_path_buf(), message));
        }
    };
    let mut fingerprint_hasher = DefaultHasher::new();
    bytes.hash(&mut fingerprint_hasher);
    serde_json::from_slice::<serde_json::Value>(&bytes)
        .err()
        .map(|error| (fingerprint_hasher.finish(), path.to_path_buf(), error.to_string()))
}

fn source_game_entry_error(project: &Path) -> Option<(u64, PathBuf, String)> {
    let path = resolve_source_game_json(project);
    if let Some(error) = source_json_entry_error(&path, "game.json") {
        return Some(error);
    }
    if resolve_source_game_script(project).is_none() {
        let script = resolve_source_root(project).join("game.js");
        let mut fingerprint_hasher = DefaultHasher::new();
        script.to_string_lossy().hash(&mut fingerprint_hasher);
        return Some((
            fingerprint_hasher.finish(),
            script,
            "source game.js is missing".to_owned(),
        ));
    }
    None
}

/// Resolve a project-relative output path without allowing an absolute path or
/// parent traversal to escape the project.  `Path::join` alone is not enough:
/// it accepts both `/` and `../outside`, and the supervisor may remove the
/// resulting tree before starting the watcher.
fn safe_project_child(project: &Path, root: &str) -> Option<PathBuf> {
    let relative = Path::new(root);
    if relative.is_absolute() {
        return None;
    }
    if relative.components().any(|component| {
        matches!(
            component,
            std::path::Component::ParentDir
                | std::path::Component::RootDir
                | std::path::Component::Prefix(_)
        )
    }) {
        return None;
    }
    Some(project.join(relative))
}

/// Return true when either path contains the other.  This keeps generated
/// generations out of the tree being fingerprinted and prevents a custom
/// `--out-dir` from being deleted when it is also the watch output.
fn paths_overlap(left: &Path, right: &Path) -> bool {
    let left = lexical_normalize(left);
    let right = lexical_normalize(right);
    left == right || left.starts_with(&right) || right.starts_with(&left)
}

fn lexical_normalize(path: &Path) -> PathBuf {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                let _ = normalized.pop();
            }
            component => normalized.push(component.as_os_str()),
        }
    }
    normalized
}

fn combined_build_fingerprint(raw: u64, modern: Option<u64>) -> u64 {
    match modern {
        None => raw,
        Some(modern) => {
            let mut hash = DefaultHasher::new();
            raw.hash(&mut hash);
            modern.hash(&mut hash);
            hash.finish()
        }
    }
}

fn modern_config_inputs(project: &Path) -> io::Result<BTreeSet<PathBuf>> {
    let mut paths = [
        "container.config.json",
        "package.json",
        "pnpm-lock.yaml",
        "package-lock.json",
        "yarn.lock",
        "bun.lock",
        "bun.lockb",
    ]
    .into_iter()
    .map(|path| project.join(path))
    .collect::<BTreeSet<_>>();
    let Some(bytes) = read_tracked_input(&project.join("container.config.json"))? else {
        return Ok(paths);
    };
    // Malformed JSON is still an observed input. Let the packer report its
    // structured diagnostic rather than suppressing the next source change.
    if let Ok(config) = serde_json::from_slice::<serde_json::Value>(&bytes) {
        if let Some(documents) = config
            .pointer("/view/documents")
            .and_then(serde_json::Value::as_object)
        {
            for document in documents.values() {
                if let Some(modules) = document
                    .get("modules")
                    .and_then(serde_json::Value::as_object)
                {
                    for module in modules.values().filter_map(serde_json::Value::as_str) {
                        let path = safe_project_child(project, module).ok_or_else(|| {
                            io::Error::new(
                                io::ErrorKind::InvalidData,
                                format!("modern View entry must stay inside the project: {module}"),
                            )
                        })?;
                        paths.insert(lexical_normalize(&path));
                    }
                }
            }
        }
    }
    Ok(paths)
}

fn read_tracked_input(path: &Path) -> io::Result<Option<Vec<u8>>> {
    // Paths from compiler receipts are canonical, while config entries may
    // still contain symlinks. Reject links before reading outside the snapshot.
    let mut ancestor = PathBuf::new();
    for component in path.components() {
        ancestor.push(component.as_os_str());
        if !matches!(component, std::path::Component::Normal(_)) {
            continue;
        }
        match fs::symlink_metadata(&ancestor) {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!(
                        "modern View watch input cannot be a symlink: {}",
                        ancestor.display()
                    ),
                ));
            }
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        }
    }
    if !fs::symlink_metadata(path)?.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "modern View watch input must be a regular file: {}",
                path.display()
            ),
        ));
    }
    fs::read(path).map(Some)
}

fn tracked_input_fingerprint(paths: &BTreeSet<PathBuf>) -> io::Result<u64> {
    let mut inputs = BTreeMap::new();
    for path in paths {
        inputs.insert(
            path.clone(),
            input_content_identity(read_tracked_input(path)?.as_deref()),
        );
    }
    Ok(input_identities_fingerprint(&inputs))
}

fn input_content_identity(bytes: Option<&[u8]>) -> u64 {
    // Local watch state only; dependency receipts still require SHA-256.
    // Reserve zero for a missing input, distinct from every present file.
    bytes.map_or(0, |bytes| xxhash_rust::xxh3::xxh3_64(bytes).max(1))
}

fn input_identities_fingerprint(inputs: &BTreeMap<PathBuf, u64>) -> u64 {
    let mut hash = DefaultHasher::new();
    inputs.hash(&mut hash);
    hash.finish()
}

/// Local modern modules can import ordinary .js/.ts/.json helpers, so watch
/// all source files rather than guessing the dependency graph from suffixes.
/// Compiler output and dependency installation trees are separate owners.
/// Lockfiles/package manifests remain inputs and trigger recompilation after
/// a dependency installation; the packer resolves bare packages from the
/// original project while freezing their actual compiled source hashes.
fn visit_project_inputs(
    root: &Path,
    directory: &Path,
    ignored: &[PathBuf],
    visit: &mut impl FnMut(&Path, &Path) -> io::Result<()>,
) -> io::Result<()> {
    let mut entries = fs::read_dir(directory)?.collect::<Result<Vec<_>, _>>()?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let path = entry.path();
        let name = entry.file_name();
        if ignored.iter().any(|ignored| path.starts_with(ignored))
            || [".git", ".weapp-container", ".weapp-vite", "node_modules"]
                .iter()
                .any(|ignored| name == *ignored)
        {
            continue;
        }
        let metadata = fs::symlink_metadata(&path)?;
        if metadata.is_dir() {
            visit_project_inputs(root, &path, ignored, visit)?;
        } else if metadata.is_file() {
            visit(&path, path.strip_prefix(root).expect("project child"))?;
        } else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "modern View source snapshot requires regular files: {}",
                    path.display()
                ),
            ));
        }
    }
    Ok(())
}

fn project_input_fingerprint(project: &Path, ignored: &[PathBuf]) -> io::Result<u64> {
    let mut hash = DefaultHasher::new();
    visit_project_inputs(project, project, ignored, &mut |path, relative| {
        relative.hash(&mut hash);
        let bytes = fs::read(path)?;
        bytes.len().hash(&mut hash);
        input_content_identity(Some(&bytes)).hash(&mut hash);
        Ok(())
    })?;
    Ok(hash.finish())
}

fn project_input_identities(
    project: &Path,
    ignored: &[PathBuf],
) -> io::Result<BTreeMap<PathBuf, u64>> {
    let mut inputs = BTreeMap::new();
    visit_project_inputs(project, project, ignored, &mut |path, relative| {
        let identity = input_content_identity(Some(&fs::read(path)?));
        inputs.insert(relative.to_owned(), identity);
        Ok(())
    })?;
    Ok(inputs)
}

fn copy_project_inputs(project: &Path, destination: &Path, ignored: &[PathBuf]) -> io::Result<()> {
    fs::create_dir(destination)?;
    visit_project_inputs(project, project, ignored, &mut |path, relative| {
        let target = destination.join(relative);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        // On macOS std::fs::copy may clone the source's APFS extents and emit
        // source rename/change notifications even though its bytes/mtime did
        // not change. A compiler watching that source would rebuild forever.
        // Read through a fixed buffer without asking the OS to clone files.
        let mut source = fs::File::open(path)?;
        let mut target = fs::File::create_new(target)?;
        let mut buffer = [0u8; 64 * 1024];
        loop {
            let read = source.read(&mut buffer)?;
            if read == 0 {
                break;
            }
            target.write_all(&buffer[..read])?;
        }
        Ok(())
    })
}

#[cfg(all(test, unix))]
fn copy_tree(source: &Path, destination: &Path) -> io::Result<()> {
    fs::create_dir_all(destination)?;
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let child = entry.path();
        let name = child.file_name().unwrap_or_default();
        if name == ".weapp-container" || name == "node_modules" {
            continue;
        }
        // Never follow links from compiler output while taking the snapshot.
        // A symlink can point outside the project (or back into the output
        // tree), making the supposedly isolated staging copy race with an
        // unrelated file or recurse forever.  The pack format is regular-file
        // based, so fail the generation and keep the previous pack live.
        let metadata = fs::symlink_metadata(&child)?;
        if metadata.file_type().is_symlink() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "watch output contains unsupported symlink: {}",
                    child.display()
                ),
            ));
        }
        let target = destination.join(name);
        if metadata.is_dir() {
            copy_tree(&child, &target)?;
        } else if metadata.is_file() {
            fs::copy(&child, target)?;
        }
    }
    Ok(())
}

fn find_workspace_root(start: &Path) -> Option<PathBuf> {
    let mut current = Some(start);
    while let Some(path) = current {
        if path
            .join("tools/container-manifest/bin/container-pack.mjs")
            .is_file()
        {
            return Some(path.to_path_buf());
        }
        current = path.parent();
    }
    None
}

fn resolve_workspace_root(
    explicit: Option<&Path>,
    launch_dir: &Path,
    executable: Option<&Path>,
    project: &Path,
) -> Option<PathBuf> {
    // The application is input to the tool, not its installation directory.
    // A standalone project must use the same packer and pinned compiler as
    // the launched simulator. Keep project ancestry as a final compatibility
    // fallback for callers that invoke a relocated executable from elsewhere.
    explicit
        .map(|path| launch_dir.join(path))
        .or_else(|| {
            executable.and_then(|path| {
                path.ancestors().find_map(|directory| {
                    (directory.join("weapp-devtools.json").is_file()
                        && directory
                            .join("tools/container-manifest/bin/container-pack.mjs")
                            .is_file())
                    .then(|| directory.to_path_buf())
                })
            })
        })
        .or_else(|| find_workspace_root(launch_dir))
        .or_else(|| {
            executable
                .and_then(Path::parent)
                .and_then(find_workspace_root)
        })
        .or_else(|| find_workspace_root(project))
}

fn tree_fingerprint(root: &Path) -> io::Result<u64> {
    if !root.is_dir() {
        return Ok(0);
    }
    let mut entries = Vec::new();
    collect_files(root, root, &mut entries)?;
    entries.sort();
    let mut hasher = DefaultHasher::new();
    for (relative, size, content_hash) in entries {
        relative.hash(&mut hasher);
        size.hash(&mut hasher);
        content_hash.hash(&mut hasher);
    }
    Ok(hasher.finish())
}

fn collect_files(root: &Path, path: &Path, output: &mut Vec<(String, u64, u64)>) -> io::Result<()> {
    for entry in fs::read_dir(path)? {
        let entry = entry?;
        let child = entry.path();
        let name = child.file_name().unwrap_or_default();
        if name == ".weapp-container" || name == "node_modules" {
            continue;
        }
        // Match copy_tree's isolation rule.  Fingerprinting through a link
        // and then copying its target would let the stability check approve a
        // tree that the snapshot cannot safely reproduce.
        let metadata = fs::symlink_metadata(&child)?;
        if metadata.file_type().is_symlink() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "watch output contains unsupported symlink: {}",
                    child.display()
                ),
            ));
        }
        if metadata.is_dir() {
            collect_files(root, &child, output)?;
        } else if metadata.is_file() {
            // Build tools commonly rewrite every output file on each watch
            // cycle, changing mtimes even when the bytes are identical. Use
            // content as the fingerprint so those cycles do not trigger
            // needless pack/reload generations or flood the SSE stream.
            let content_hash = input_content_identity(Some(&fs::read(&child)?));
            let relative = child
                .strip_prefix(root)
                .unwrap_or(&child)
                .to_string_lossy()
                .into_owned();
            output.push((relative, metadata.len(), content_hash));
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "../dev_tests.rs"]
mod tests;

#[cfg(test)]
mod game_source_tests {
    use super::*;

    #[test]
    fn game_projects_validate_game_json_and_entry_script() {
        let root = std::env::temp_dir().join(format!(
            "weapp-source-game-root-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        fs::write(
            root.join("project.config.json"),
            br#"{"compileType":"game","miniprogramRoot":"./"}"#,
        )
        .unwrap();
        assert!(project_is_game(&root));
        let missing = source_game_entry_error(&root).expect("missing game.json");
        assert_eq!(missing.2, "source game.json is missing");
        fs::write(root.join("game.json"), br#"{"deviceOrientation":"portrait"}"#).unwrap();
        let missing_script = source_game_entry_error(&root).expect("missing game.js");
        assert_eq!(missing_script.2, "source game.js is missing");
        fs::write(root.join("game.js"), b"wx.createCanvas()\n").unwrap();
        assert!(source_game_entry_error(&root).is_none());
        let _ = fs::remove_dir_all(root);
    }
}

