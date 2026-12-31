use super::*;
use container_ir::{AppInfo, CompilerInfo, ContainerManifestV1, Integrity};
use std::sync::atomic::{AtomicU64, Ordering};

#[path = "dev_fingerprint_tests.rs"]
mod fingerprint_tests;

struct WorkspaceDiscoveryFixture {
    root: PathBuf,
}

impl WorkspaceDiscoveryFixture {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let root = loop {
            let id = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "weapp-dev-workspace-discovery-{}-{id}",
                std::process::id()
            ));
            match fs::create_dir(&path) {
                Ok(()) => break path,
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => panic!("reserve discovery fixture: {error}"),
            }
        };
        Self { root }
    }

    fn checkout(&self, name: &str) -> PathBuf {
        let root = self.root.join(name);
        let packer = root.join("tools/container-manifest/bin/container-pack.mjs");
        fs::create_dir_all(packer.parent().unwrap()).unwrap();
        fs::write(packer, "// discovery marker").unwrap();
        root
    }
}

impl Drop for WorkspaceDiscoveryFixture {
    fn drop(&mut self) {
        remove_owned_directory(&self.root);
    }
}

#[test]
fn workspace_discovery_keeps_explicit_override_highest_priority() {
    let fixture = WorkspaceDiscoveryFixture::new();
    let launch = fixture.checkout("launch");
    let project = fixture.checkout("project");
    let executable = fixture
        .checkout("executable")
        .join("target/debug/weapp-simulator");
    let explicit = fixture.root.join("explicit");
    // An explicit override must not silently fall back to another
    // checkout, even when that override has not been installed correctly.
    assert_eq!(
        resolve_workspace_root(Some(&explicit), &launch, Some(&executable), &project),
        Some(explicit)
    );
    assert_eq!(
        resolve_workspace_root(
            Some(Path::new("local-tools")),
            &launch,
            Some(&executable),
            &project,
        ),
        Some(launch.join("local-tools"))
    );
}

#[test]
fn workspace_discovery_uses_launch_checkout_for_external_project() {
    let fixture = WorkspaceDiscoveryFixture::new();
    let launch = fixture.checkout("tool-checkout");
    let executable = fixture
        .checkout("other-checkout")
        .join("target/debug/weapp-simulator");
    let project = fixture.root.join("standalone-app");
    assert!(find_workspace_root(&project).is_none());
    assert_eq!(
        resolve_workspace_root(None, &launch.join("examples"), Some(&executable), &project),
        Some(launch)
    );
}

#[test]
fn workspace_discovery_uses_executable_before_project_compatibility_fallback() {
    let fixture = WorkspaceDiscoveryFixture::new();
    let launch = fixture.root.join("unrelated-launch-dir");
    let tools = fixture.checkout("tool-checkout");
    let project = fixture.checkout("application-checkout");
    let executable = tools.join("target/debug/weapp-simulator");
    assert_eq!(
        resolve_workspace_root(None, &launch, Some(&executable), &project.join("app")),
        Some(tools)
    );
    assert_eq!(
        resolve_workspace_root(None, &launch, None, &project.join("app")),
        Some(project)
    );
    assert_eq!(
        resolve_workspace_root(None, &launch, None, &fixture.root.join("standalone-app")),
        None
    );
}

#[test]
fn workspace_discovery_prefers_the_extracted_distribution_from_any_cwd() {
    let fixture = WorkspaceDiscoveryFixture::new();
    let distribution = fixture.root.join("distribution");
    let packer = distribution.join("tools/container-manifest/bin/container-pack.mjs");
    fs::create_dir_all(packer.parent().unwrap()).unwrap();
    fs::write(packer, "// packaged entry").unwrap();
    fs::write(distribution.join("weapp-devtools.json"), "{}\n").unwrap();
    let unrelated_checkout = fixture.checkout("unrelated-checkout");
    let project = fixture.root.join("application");
    fs::create_dir_all(&project).unwrap();
    let executable = distribution.join("bin/weapp-simulator");

    assert_eq!(
        resolve_workspace_root(None, &unrelated_checkout, Some(&executable), &project),
        Some(distribution)
    );
}

fn manifest() -> ContainerManifestV1 {
    ContainerManifestV1 {
        compiler: CompilerInfo {
            name: "weapp-vite".into(),
            commit: "a".into(),
            platform: "weapp".into(),
        },
        app: AppInfo {
            app_json: "app.json".into(),
            entry_module: "app.js".into(),
        },
        integrity: Integrity {
            algorithm: "sha256".into(),
            root: String::new(),
        },
        ..Default::default()
    }
}

#[test]
fn output_fingerprint_changes_when_file_changes() {
    let root = std::env::temp_dir().join(format!("weapp-dev-fingerprint-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("app.json"), b"{}").unwrap();
    let first = tree_fingerprint(&root).unwrap();
    // Rewriting identical bytes must not be treated as a new generation;
    // watch builders are allowed to update mtimes on every cycle.
    fs::write(root.join("app.json"), b"{}").unwrap();
    let same = tree_fingerprint(&root).unwrap();
    assert_eq!(first, same);
    fs::write(root.join("app.json"), b"{\"x\":1}").unwrap();
    let second = tree_fingerprint(&root).unwrap();
    assert_ne!(first, second);
    let _ = fs::remove_dir_all(root);
}

#[test]
fn modern_inputs_freeze_sources_and_ignore_compiler_output_and_caches() {
    let fixture = WorkspaceDiscoveryFixture::new();
    let project = fixture.root.join("project");
    for directory in ["view", "dist", "node_modules", ".weapp-container/dev"] {
        fs::create_dir_all(project.join(directory)).unwrap();
    }
    fs::write(project.join("container.config.json"), "{}").unwrap();
    fs::write(
        project.join("view/format.view.ts"),
        "export const value = 1",
    )
    .unwrap();
    fs::write(project.join("view/shared.js"), "export const shared = 1").unwrap();
    fs::write(project.join("dist/app.js"), "mutable output").unwrap();
    fs::write(project.join("node_modules/package.json"), "mutable install").unwrap();
    fs::write(project.join(".weapp-container/dev/state"), "mutable cache").unwrap();
    let ignored = [project.join("dist")];
    let initial = project_input_fingerprint(&project, &ignored).unwrap();
    let frozen = fixture.root.join("frozen");
    copy_project_inputs(&project, &frozen, &ignored).unwrap();
    assert_eq!(project_input_fingerprint(&frozen, &[]).unwrap(), initial);
    assert!(!frozen.join("dist").exists());
    assert!(!frozen.join("node_modules").exists());
    assert!(!frozen.join(".weapp-container").exists());

    for path in [
        "dist/app.js",
        "node_modules/package.json",
        ".weapp-container/dev/state",
    ] {
        fs::write(project.join(path), "changed generated bytes").unwrap();
    }
    assert_eq!(
        project_input_fingerprint(&project, &ignored).unwrap(),
        initial
    );
    fs::write(project.join("view/shared.js"), "export const shared = 2").unwrap();
    assert_ne!(
        project_input_fingerprint(&project, &ignored).unwrap(),
        initial
    );
    assert_eq!(
        fs::read_to_string(frozen.join("view/shared.js")).unwrap(),
        "export const shared = 1"
    );
    assert_ne!(
        combined_build_fingerprint(17, Some(initial)),
        combined_build_fingerprint(
            17,
            Some(project_input_fingerprint(&project, &ignored).unwrap())
        )
    );
    assert_eq!(combined_build_fingerprint(17, None), 17);
}

#[test]
fn modern_trigger_tracks_entries_helpers_and_lockfiles_without_appservice_edits() {
    let fixture = WorkspaceDiscoveryFixture::new();
    let project = fixture.root.join("project");
    fs::create_dir_all(project.join("view")).unwrap();
    let project = fs::canonicalize(project).unwrap();
    fs::write(project.join("container.config.json"),
            r#"{"view":{"documents":{"pages/home/index.wxml":{"mode":"modern","modules":{"fmt":"./view/format.view.ts"}}}}}"#).unwrap();
    fs::write(project.join("view/format.view.ts"), "export const a = 1").unwrap();
    fs::write(project.join("view/helper.js"), "export const b = 1").unwrap();
    fs::write(project.join("app.js"), "App({})").unwrap();
    let mut paths = modern_config_inputs(&project).unwrap();
    paths.insert(project.join("view/helper.js"));
    let original = tracked_input_fingerprint(&paths).unwrap();
    fs::write(project.join("app.js"), "App({onLaunch(){}})").unwrap();
    assert_eq!(tracked_input_fingerprint(&paths).unwrap(), original);
    fs::write(project.join("view/helper.js"), "export const b = 2").unwrap();
    let helper = tracked_input_fingerprint(&paths).unwrap();
    assert_ne!(helper, original);
    fs::write(project.join("pnpm-lock.yaml"), "lockfileVersion: '9.0'").unwrap();
    assert_ne!(tracked_input_fingerprint(&paths).unwrap(), helper);
    assert!(paths.contains(&project.join("view/format.view.ts")));
}

#[test]
fn modern_dependency_receipt_verifies_live_sources_and_maps_owned_snapshot_paths() {
    let fixture = WorkspaceDiscoveryFixture::new();
    let project = fixture.root.join("project");
    let frozen = fixture.root.join("source");
    let staging = fixture.root.join("staging");
    let raw = fixture.root.join("raw");
    for path in [&project, &frozen, &staging, &raw] {
        fs::create_dir(path).unwrap();
    }
    let project = fs::canonicalize(project).unwrap();
    let frozen = fs::canonicalize(frozen).unwrap();
    let source = "export const count = 1";
    fs::write(project.join("format.view.ts"), source).unwrap();
    fs::write(frozen.join("format.view.ts"), source).unwrap();
    let files = PackFiles {
        snapshot: ReadySnapshot {
            sequence: 1,
            path: raw.clone(),
            compiler_commit: "unknown".into(),
            ready_at: Instant::now(),
            _owner: Arc::new(SnapshotOwner(raw)),
        },
        staging: staging.clone(),
        project_snapshot: Some(frozen.clone()),
    };
    let receipt = serde_json::to_vec(&serde_json::json!({
            "schemaVersion": 1,
            "sources": [{ "path": frozen.join("format.view.ts"), "sha256": container_ir::hex_digest(source.as_bytes()) }]
        })).unwrap();
    fs::write(staging.join(".watch-dependencies.json"), &receipt).unwrap();
    let mut accepted = BTreeMap::new();
    assert_eq!(
        read_modern_dependencies(&files, &project, &mut BTreeSet::new(), &mut accepted).unwrap(),
        BTreeSet::from([project.join("format.view.ts")])
    );
    let paths = BTreeSet::from([project.join("format.view.ts")]);
    let accepted_identity = input_identities_fingerprint(&accepted);
    assert_eq!(
        tracked_input_fingerprint(&paths).unwrap(),
        accepted_identity
    );
    assert!(!staging.join(".watch-dependencies.json").exists());
    fs::write(staging.join(".watch-dependencies.json"), receipt).unwrap();
    fs::write(project.join("format.view.ts"), "export const count = 2").unwrap();
    assert_ne!(
        tracked_input_fingerprint(&paths).unwrap(),
        accepted_identity
    );
    let error =
        read_modern_dependencies(&files, &project, &mut BTreeSet::new(), &mut BTreeMap::new())
            .unwrap_err();
    assert!(error.to_string().contains("changed while packing"));
}

#[test]
fn modern_raw_snapshot_lifetime_extends_until_last_owner_releases_it() {
    let fixture = WorkspaceDiscoveryFixture::new();
    let path = fixture.root.join("raw");
    fs::create_dir(&path).unwrap();
    fs::write(path.join("app.json"), "{}").unwrap();
    let first = ReadySnapshot {
        sequence: 1,
        path: path.clone(),
        compiler_commit: "unknown".into(),
        ready_at: Instant::now(),
        _owner: Arc::new(SnapshotOwner(path.clone())),
    };
    let retained = first.clone();
    drop(first);
    assert!(path.join("app.json").is_file());
    drop(retained);
    assert!(!path.exists());
}

#[test]
fn modern_pack_diagnostics_map_snapshot_files_to_original_project() {
    let fixture = WorkspaceDiscoveryFixture::new();
    let raw = fixture.root.join("raw");
    let staging = fixture.root.join("pack");
    let source = fixture.root.join("source");
    let original = fixture.root.join("original-project");
    for path in [&raw, &staging, &source] {
        fs::create_dir(path).unwrap();
    }
    let snapshot = ReadySnapshot {
        sequence: 1,
        path: raw.clone(),
        compiler_commit: "unknown".into(),
        ready_at: Instant::now(),
        _owner: Arc::new(SnapshotOwner(raw)),
    };
    let files = PackFiles {
        snapshot,
        staging: staging.clone(),
        project_snapshot: Some(source.clone()),
    };
    let broken = source.join("view/broken.view.ts");
    fs::write(
        staging.join(".pack-error.json"),
        serde_json::to_vec(&serde_json::json!({
            "message": "pack failed",
            "stack": format!("Error in {}", broken.display()),
            "diagnostics": [{
                "severity": "error", "code": "ERR_MODERN_VIEW_SYNTAX",
                "message": "Unexpected token", "path": broken,
            }]
        }))
        .unwrap(),
    )
    .unwrap();
    let mut diagnostic = DevDiagnostic::new(7, "pack", "BUILD_FAILED", "child failed");
    enrich_pack_diagnostic(&mut diagnostic, &files, &original);
    assert_eq!(diagnostic.revision, 7);
    assert_eq!(diagnostic.message, "Unexpected token");
    assert_eq!(
        diagnostic.file,
        Some(
            original
                .join("view/broken.view.ts")
                .to_string_lossy()
                .into_owned()
        )
    );
    assert!(diagnostic
        .stack
        .unwrap()
        .contains(original.to_string_lossy().as_ref()));
}

#[test]
#[cfg(unix)]
fn modern_inputs_reject_symlinks_without_reading_outside_project() {
    let fixture = WorkspaceDiscoveryFixture::new();
    let project = fixture.root.join("project");
    fs::create_dir(&project).unwrap();
    let outside = fixture.root.join("outside.js");
    fs::write(&outside, "private input").unwrap();
    std::os::unix::fs::symlink(&outside, project.join("linked.view.js")).unwrap();
    assert_eq!(
        project_input_fingerprint(&project, &[]).unwrap_err().kind(),
        io::ErrorKind::InvalidData
    );
    let frozen = fixture.root.join("frozen");
    assert_eq!(
        copy_project_inputs(&project, &frozen, &[])
            .unwrap_err()
            .kind(),
        io::ErrorKind::InvalidData
    );
    assert!(!frozen.join("linked.view.js").exists());
    assert_eq!(fs::read_to_string(outside).unwrap(), "private input");
}

#[test]
#[cfg(unix)]
fn output_snapshot_rejects_symlink_without_following_it() {
    use std::os::unix::fs::symlink;

    let root = std::env::temp_dir().join(format!(
        "weapp-dev-symlink-{}-{}",
        std::process::id(),
        NEXT_SNAPSHOT_ID.fetch_add(1, Ordering::Relaxed)
    ));
    // Keep the destination outside the source tree, matching the
    // supervisor's paths_overlap guard.
    let destination = root.with_file_name(format!(
        "{}-snapshot",
        root.file_name().unwrap().to_string_lossy()
    ));
    let outside = root.join("outside.txt");
    fs::create_dir_all(&root).unwrap();
    fs::write(&outside, b"outside").unwrap();
    symlink(&outside, root.join("linked.txt")).unwrap();

    let fingerprint = tree_fingerprint(&root).expect_err("symlink must be rejected");
    assert_eq!(fingerprint.kind(), io::ErrorKind::InvalidData);
    let copy = copy_tree(&root, &destination).expect_err("symlink must not be copied");
    assert_eq!(copy.kind(), io::ErrorKind::InvalidData);
    assert!(!destination.join("linked.txt").exists());
    let _ = fs::remove_dir_all(root);
    let _ = fs::remove_dir_all(destination);
}

#[test]
fn reload_diagnostics_are_versioned() {
    let diagnostic = DevDiagnostic::new(3, "pack", "BUILD_FAILED", "bad output");
    assert_eq!(diagnostic.schema_version, 1);
    assert_eq!(diagnostic.revision, 3);
}

#[test]
fn receipt_compiler_identity_is_optional_but_validated_when_present() {
    let receipt = serde_json::json!({
        "protocolVersion": "1.0",
        "sessionId": "test",
        "sequence": 1,
        "kind": "success",
        "snapshot": "snapshot-1"
    });
    let legacy: BuildReceipt = serde_json::from_value(receipt.clone()).unwrap();
    assert!(legacy.compiler_commit.is_none());

    for commit in ["a".repeat(40), "b".repeat(64)] {
        let mut receipt = receipt.clone();
        receipt["compilerCommit"] = serde_json::json!(commit);
        let parsed: BuildReceipt = serde_json::from_value(receipt).unwrap();
        assert_eq!(parsed.compiler_commit.as_deref(), Some(commit.as_str()));
    }

    for invalid in [
        serde_json::Value::Null,
        serde_json::json!(42),
        serde_json::json!(""),
        serde_json::json!("a".repeat(39)),
        serde_json::json!("A".repeat(40)),
        serde_json::json!("g".repeat(40)),
    ] {
        let mut receipt = receipt.clone();
        receipt["compilerCommit"] = invalid.clone();
        assert!(
            serde_json::from_value::<BuildReceipt>(receipt).is_err(),
            "invalid compiler identity accepted: {invalid}"
        );
    }
}

#[test]
fn modern_preparation_namespace_is_outside_project_and_has_independent_ownership() {
    let temporary_root = fs::canonicalize(std::env::temp_dir()).unwrap();
    let project = temporary_root.join(format!(
        "weapp-modern-preparation-project-{}-{}",
        std::process::id(),
        NEXT_SNAPSHOT_ID.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir(&project).unwrap();
    let first = PreparationOwner::new(allocate_preparation_namespace(&project).unwrap());
    let second = PreparationOwner::new(allocate_preparation_namespace(&project).unwrap());
    assert_ne!(first.path, second.path);
    assert!(!first.path.starts_with(&project));
    assert!(!second.path.starts_with(&project));
    let released = first.path.clone();
    drop(first);
    assert!(!released.exists());
    assert!(second.path.is_dir());
    assert!(allocate_preparation_namespace(&temporary_root).is_err());
    drop(second);
    fs::remove_dir(&project).unwrap();
}

#[test]
fn concurrent_run_namespaces_publish_without_reusing_historical_paths() {
    let root = std::env::temp_dir().join(format!(
        "weapp-dev-run-allocation-{}-{}",
        std::process::id(),
        NEXT_SNAPSHOT_ID.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(root.join("generation-1")).unwrap();
    fs::write(root.join("generation-1/manifest.json"), b"historical").unwrap();
    fs::write(root.join("current"), b"generation-1").unwrap();
    let workers = (0..8)
        .map(|_| {
            let root = root.clone();
            std::thread::spawn(move || {
                let (identity, run) = allocate_run_namespace(&root).unwrap();
                fs::create_dir(run.join(".staging-1")).unwrap();
                fs::write(run.join(".staging-1/manifest.json"), identity.as_bytes()).unwrap();
                fs::rename(run.join(".staging-1"), run.join("generation-1")).unwrap();
                (identity, run)
            })
        })
        .collect::<Vec<_>>();
    let runs = workers
        .into_iter()
        .map(|worker| worker.join().unwrap())
        .collect::<Vec<_>>();
    let identities = runs
        .iter()
        .map(|(identity, _)| identity)
        .collect::<std::collections::HashSet<_>>();
    assert_eq!(identities.len(), runs.len());
    for (identity, run) in runs {
        assert_eq!(
            fs::read(run.join("generation-1/manifest.json")).unwrap(),
            identity.as_bytes()
        );
    }
    assert_eq!(
        fs::read(root.join("generation-1/manifest.json")).unwrap(),
        b"historical"
    );
    assert_eq!(fs::read(root.join("current")).unwrap(), b"generation-1");
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn watch_command_uses_public_api_receipt_adapter() {
    let command = watch_adapter_command(
        Path::new("node"),
        Path::new("/tmp/custom-wv"),
        Path::new("/tmp/workspace"),
        Path::new("/tmp/reference-app"),
        Path::new("/tmp/reference-app/dist"),
        None,
    );
    let args = command
        .get_args()
        .map(|arg| arg.to_os_string())
        .collect::<Vec<_>>();
    assert_eq!(
        args,
        vec![
            Path::new("/tmp/workspace")
                .join("scripts/simulator-watch.ts")
                .into_os_string(),
            "--project".into(),
            "/tmp/reference-app".into(),
            "--wv-bin".into(),
            "/tmp/custom-wv".into(),
            "--output-root".into(),
            "/tmp/reference-app/dist".into(),
        ]
    );
}

#[cfg(windows)]
#[test]
fn command_paths_strip_verbatim_windows_prefix_before_node_boundary() {
    assert_eq!(
        command_path(Path::new(r"\\?\C:\Users\runner\project")),
        PathBuf::from(r"C:\Users\runner\project")
    );
    assert_eq!(
        command_path(Path::new(r"\\?\UNC\server\share\project")),
        PathBuf::from(r"\\server\share\project")
    );
}

#[test]
fn project_output_resolution_rejects_absolute_and_parent_paths() {
    let project = Path::new("/tmp/weapp-project");
    assert_eq!(
        safe_project_child(project, "dist"),
        Some(project.join("dist"))
    );
    assert!(safe_project_child(project, "/tmp/outside").is_none());
    assert!(safe_project_child(project, "../outside").is_none());
    assert!(safe_project_child(project, "dist/../../outside").is_none());
}

#[test]
fn source_app_json_resolution_prefers_source_root_over_generated_root() {
    let root = std::env::temp_dir().join(format!("weapp-source-app-root-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("dist")).unwrap();
    fs::write(
        root.join("project.config.json"),
        br#"{"srcMiniprogramRoot":".","miniprogramRoot":"dist"}"#,
    )
    .unwrap();
    fs::write(root.join("app.json"), b"{}\n").unwrap();
    fs::write(root.join("dist/app.json"), b"{\"pages\":[]}").unwrap();
    assert_eq!(resolve_source_app_json(&root), root.join("app.json"));
    fs::remove_file(root.join("app.json")).unwrap();
    assert_eq!(resolve_source_app_json(&root), root.join("app.json"));
    let _ = fs::remove_dir_all(root);
}

#[test]
fn output_overlap_check_normalizes_parent_components() {
    let project = Path::new("/tmp/weapp-project");
    assert!(paths_overlap(
        &project.join("dist"),
        &project.join("tmp/../dist/generations")
    ));
    assert!(!paths_overlap(
        &project.join("dist"),
        &project.join(".weapp-container/dev")
    ));
}

#[allow(dead_code)]
fn _manifest_is_used_to_keep_test_imports_stable() {
    let _ = manifest();
}

// The development supervisor owns a real child process and therefore
// needs an integration-style fixture.  This tiny fake `wv` copies a
// known-good weapp-vite output into `dist/` and then stays alive until the
// supervisor drops it.  Tests mutate that output directly to model watch
// rebuilds without depending on a globally installed compiler.
#[cfg(unix)]
struct FakeWvProject {
    root: PathBuf,
    project: PathBuf,
    dist: PathBuf,
    output: PathBuf,
    pid: PathBuf,
    next_sequence: std::cell::Cell<u64>,
    source_app_json: PathBuf,
}

#[cfg(unix)]
impl FakeWvProject {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "weapp-dev-supervisor-{}-{}",
            std::process::id(),
            id
        ));
        let project = root.join("project");
        let dist = project.join("dist");
        let output = root.join("generations");
        let pid = root.join("wv-pid");
        let stopped = root.join("wv-stopped");
        fs::create_dir_all(&project).expect("create fake project");

        // Every test owns its compiler input. Reading the reference
        // project's generated dist would require a prior build and race
        // with the real watch/browser smoke clearing that same tree.
        let fixture = root.join("compiler-output");
        fs::create_dir_all(fixture.join("pages/home")).unwrap();
        for (path, contents) in [
            ("app.json", r#"{"pages":["pages/home/index"]}"#),
            ("app.js", "App({});"),
            ("app.wxss", "page { background: #f5f5f5; }"),
            ("pages/home/index.json", "{}"),
            ("pages/home/index.js", "Page({data:{title:'fixture'}});"),
            (
                "pages/home/index.wxml",
                "<view class=\"screen\"><text>{{title}}</text></view>",
            ),
            ("pages/home/index.wxss", ".screen { padding: 10px; }"),
        ] {
            fs::write(fixture.join(path), contents).unwrap();
        }
        let source_app_json = project.join("app.json");
        fs::copy(fixture.join("app.json"), &source_app_json).expect("copy fake source app.json");
        let script = root.join("fake-wv.sh");
        let fixture = shell_quote(&fixture);
        let pid_path = shell_quote(&pid);
        let stopped_path = shell_quote(&stopped);
        let script_source = format!(
            r#"#!/bin/sh
set -eu
printf '%s' "$$" > {pid}
seq=1
emit() {{
  name=$(printf '%020d' "$seq")
  printf '{{"protocolVersion":"1.0","sessionId":"%s","sequence":%s,"kind":"%s","snapshot":%s}}\n' "$WEAPP_CONTAINER_SIMULATOR_SESSION_ID" "$seq" "$1" "$2" > "$WEAPP_CONTAINER_SIMULATOR_RECEIPT_DIR/receipts/.$name.tmp"
  mv "$WEAPP_CONTAINER_SIMULATOR_RECEIPT_DIR/receipts/.$name.tmp" "$WEAPP_CONTAINER_SIMULATOR_RECEIPT_DIR/receipts/$name.json"
  seq=$((seq + 1))
}}
emit building null
mkdir -p "$PWD/dist"
cp -R {fixture}/. "$PWD/dist/"
mkdir -p "$WEAPP_CONTAINER_SIMULATOR_RECEIPT_DIR/snapshots/initial"
cp -R "$PWD/dist/." "$WEAPP_CONTAINER_SIMULATOR_RECEIPT_DIR/snapshots/initial/"
emit success '"snapshots/initial"'
trap 'printf stopped > {stopped}; exit 0' TERM INT EXIT
while :; do sleep 0.05; done
"#,
            fixture = fixture,
            pid = pid_path,
            stopped = stopped_path,
        );
        fs::write(&script, script_source).expect("write fake wv");
        let mut permissions = fs::metadata(&script)
            .expect("fake wv metadata")
            .permissions();
        use std::os::unix::fs::PermissionsExt;
        permissions.set_mode(0o755);
        fs::set_permissions(&script, permissions).expect("chmod fake wv");
        Self {
            root,
            project,
            dist,
            output,
            pid,
            next_sequence: std::cell::Cell::new(3),
            source_app_json,
        }
    }

    fn receipt(&self, supervisor: &DevSupervisor, kind: &str, message: Option<&str>) {
        self.receipt_with_compiler(supervisor, kind, message, None);
    }

    fn receipt_with_compiler(
        &self,
        supervisor: &DevSupervisor,
        kind: &str,
        message: Option<&str>,
        compiler_commit: Option<&str>,
    ) {
        let sequence = self.next_sequence.get();
        self.next_sequence.set(sequence + 1);
        let snapshot = if kind == "success" {
            let relative = format!("snapshots/test-{sequence}");
            copy_tree(&self.dist, &supervisor.receipt_root.join(&relative)).unwrap();
            Some(relative)
        } else {
            None
        };
        let mut receipt = serde_json::json!({
            "protocolVersion":"1.0", "sessionId":supervisor.receipt_session,
            "sequence":sequence, "kind":kind, "snapshot":snapshot, "message":message,
        });
        if let Some(compiler_commit) = compiler_commit {
            receipt["compilerCommit"] = serde_json::json!(compiler_commit);
        }
        let path = supervisor
            .receipt_root
            .join("receipts")
            .join(format!("{sequence:020}.json"));
        let temporary = path.with_extension("tmp");
        fs::write(&temporary, serde_json::to_vec(&receipt).unwrap()).unwrap();
        fs::rename(temporary, path).unwrap();
    }

    fn success(&self, supervisor: &DevSupervisor) {
        self.receipt(supervisor, "success", None);
    }

    fn config(&self) -> DevConfig {
        let workspace_root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        let mut config = DevConfig::new(
            &self.project,
            SimulatorConfig {
                // These fixtures exercise compiler receipts, publication
                // and reload semantics, not cold native View latency.
                // Keep a finite budget under parallel test contention;
                // production defaults and dedicated deadline gates stay unchanged.
                view_execution: container_runtime::ViewExecutionPolicy {
                    batch_timeout_ms: 2_000,
                },
                ..Default::default()
            },
        );
        config.wv_bin = self.root.join("fake-wv.sh");
        config.node_bin = PathBuf::from("node");
        config.workspace_root = Some(workspace_root);
        config.output_dir = self.output.clone();
        // Keep integration tests quick while still exercising the
        // supervisor's debounce state machine.
        config.poll_interval = Duration::from_millis(20);
        config
    }
}

#[cfg(unix)]
impl Drop for FakeWvProject {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[cfg(unix)]
fn shell_quote(path: &Path) -> String {
    format!("'{}'", path.to_string_lossy().replace('\'', "'\\''"))
}

#[cfg(unix)]
fn wait_for_portable(supervisor: &mut DevSupervisor) -> PortablePackReport {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        assert!(
            Instant::now() < deadline,
            "timed out waiting for portable pack"
        );
        match supervisor.poll().expect("poll pack-only supervisor") {
            Some(DevEvent::PortableReady { revision, report }) => {
                assert_eq!(revision, report.revision);
                return report;
            }
            Some(DevEvent::PackReady { .. } | DevEvent::RuntimeUpdated { .. }) => {
                panic!("pack-only consumer must not publish runtime events")
            }
            Some(DevEvent::Diagnostic(diagnostic)) => {
                panic!("unexpected portable diagnostic: {diagnostic:?}")
            }
            Some(DevEvent::Exited(status)) => {
                panic!("fake wv exited before portable pack: {status}")
            }
            Some(DevEvent::BuildStarted | DevEvent::BrowserRuntimePrepared { .. }) | None => {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    }
}

#[cfg(unix)]
fn wait_for_pack(supervisor: &mut DevSupervisor) -> (u64, Option<DevReloadKind>) {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        assert!(
            Instant::now() < deadline,
            "timed out waiting for fake wv pack"
        );
        match supervisor.poll().expect("poll fake wv") {
            Some(DevEvent::PackReady {
                revision, reload, ..
            }) => return (revision, reload),
            Some(DevEvent::PortableReady { .. }) => {
                panic!("local-runtime test received a pack-only publication")
            }
            Some(DevEvent::Diagnostic(diagnostic)) => {
                panic!("unexpected development diagnostic: {diagnostic:?}")
            }
            Some(DevEvent::Exited(status)) => {
                panic!("fake wv exited before a pack was ready: {status}")
            }
            Some(
                DevEvent::BuildStarted
                | DevEvent::RuntimeUpdated { .. }
                | DevEvent::BrowserRuntimePrepared { .. },
            )
            | None => {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    }
}

#[cfg(unix)]
fn wait_for_diagnostic(supervisor: &mut DevSupervisor) -> DevDiagnostic {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        assert!(
            Instant::now() < deadline,
            "timed out waiting for fake wv diagnostic"
        );
        match supervisor.poll().expect("poll fake wv") {
            Some(DevEvent::Diagnostic(diagnostic)) => return diagnostic,
            Some(DevEvent::PackReady { .. } | DevEvent::PortableReady { .. }) => {
                panic!("unexpected pack while waiting for diagnostic")
            }
            Some(DevEvent::Exited(status)) => {
                panic!("fake wv exited before diagnostic: {status}")
            }
            Some(
                DevEvent::BuildStarted
                | DevEvent::RuntimeUpdated { .. }
                | DevEvent::BrowserRuntimePrepared { .. },
            )
            | None => {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    }
}

#[cfg(unix)]
fn wait_for_fake_builder_handshake(supervisor: &mut DevSupervisor, pids: &[&Path]) {
    // This is process startup, not a View or pack execution deadline. Wait
    // for the existing atomic compiler receipt, which follows PID writes
    // and the complete fixture copy, without starting a pack/session.
    let deadline = Instant::now() + Duration::from_secs(15);
    let receipt_path = supervisor
        .receipt_root
        .join("receipts/00000000000000000002.json");
    loop {
        supervisor.poll_build_output();
        let status = supervisor
            .child
            .as_mut()
            .expect("owned fake builder")
            .try_wait()
            .expect("poll fake builder startup");
        if let Some(status) = status {
            // EOF can lag process exit. Keep a separate, bounded drain so
            // cargo retains child stderr when reporting the startup cause.
            let drain_deadline = Instant::now() + Duration::from_millis(100);
            while !supervisor.output_drained && Instant::now() < drain_deadline {
                supervisor.poll_build_output();
                std::thread::sleep(Duration::from_millis(1));
            }
            panic!(
                    "fake builder exited before handshake: {status}; output_drained={}; pid_markers={:?}",
                    supervisor.output_drained,
                    pids.iter().map(|path| path.is_file()).collect::<Vec<_>>()
                );
        }
        if receipt_path.is_file() {
            let receipt = read_receipt(&receipt_path, &supervisor.receipt_session)
                .expect("validate fake builder startup receipt");
            assert!(matches!(receipt.kind, ReceiptKind::Success));
            let snapshot = receipt_snapshot_path(
                &supervisor.receipt_root,
                receipt.snapshot.as_deref().expect("startup snapshot"),
            )
            .unwrap();
            assert!(snapshot.join("app.json").is_file());
            for path in pids {
                let pid = fs::read_to_string(path).expect("startup PID marker");
                let pid = pid.trim().parse::<u32>().expect("numeric startup PID");
                assert!(pid > 0);
                assert!(Command::new("kill")
                    .args(["-0", &pid.to_string()])
                    .status()
                    .expect("check started process")
                    .success());
            }
            return;
        }
        assert!(
                Instant::now() < deadline,
                "timed out waiting for fake builder receipt/PID handshake; output_drained={}; pid_markers={:?}",
                supervisor.output_drained,
                pids.iter().map(|path| path.is_file()).collect::<Vec<_>>()
            );
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[cfg(unix)]
fn wait_for_process_exit(pid_path: &Path) {
    let pid = fs::read_to_string(pid_path)
        .expect("fake wv pid marker")
        .trim()
        .to_owned();
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        let alive = Command::new("kill")
            .args(["-0", &pid])
            .status()
            .map(|status| status.success())
            .unwrap_or(false);
        if !alive {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("fake wv process {pid} survived supervisor shutdown");
}

#[test]
#[cfg(unix)]
fn receipt_compiler_identity_overrides_vendor_and_repackages_identical_output() {
    let fixture = FakeWvProject::new();
    let config = fixture.config();
    let receipt_commit = "a".repeat(40);
    let (mut supervisor, _) = DevSupervisor::spawn(config).unwrap();
    wait_for_pack(&mut supervisor);
    assert_eq!(
        supervisor.simulator().unwrap().manifest().compiler.commit,
        "unknown"
    );

    // Receipt metadata supplies the compiler identity independently of
    // the tool workspace's vendor; it does not certify clean bytes.
    // Identical output must still publish a corrected manifest identity.
    fixture.receipt_with_compiler(&supervisor, "success", None, Some(&receipt_commit));
    assert_eq!(
        wait_for_pack(&mut supervisor),
        (2, Some(DevReloadKind::InPlace))
    );
    assert_eq!(
        supervisor.simulator().unwrap().manifest().compiler.commit,
        receipt_commit
    );
    assert_eq!(
        supervisor
            .simulator()
            .unwrap()
            .report("ready")
            .compiler
            .commit,
        receipt_commit
    );
    let sha256_commit = "b".repeat(64);
    fixture.receipt_with_compiler(&supervisor, "success", None, Some(&sha256_commit));
    assert_eq!(
        wait_for_pack(&mut supervisor),
        (3, Some(DevReloadKind::InPlace))
    );
    assert_eq!(
        supervisor.simulator().unwrap().manifest().compiler.commit,
        sha256_commit
    );
    drop(supervisor);
    wait_for_process_exit(&fixture.pid);
}

#[test]
#[cfg(unix)]
fn explicit_compiler_claim_overrides_receipt_identity_and_controls_deduplication() {
    let fixture = FakeWvProject::new();
    let mut config = fixture.config();
    let explicit_commit = "c".repeat(40);
    config.compiler_commit = Some(explicit_commit.clone());
    let (mut supervisor, _) = DevSupervisor::spawn(config).unwrap();
    wait_for_pack(&mut supervisor);
    assert_eq!(
        supervisor.simulator().unwrap().manifest().compiler.commit,
        explicit_commit
    );
    fs::write(
        fixture.dist.join("app.wxss"),
        "page { background: #123456; }",
    )
    .unwrap();
    fixture.receipt_with_compiler(&supervisor, "success", None, Some(&"a".repeat(40)));
    assert_eq!(
        wait_for_pack(&mut supervisor),
        (2, Some(DevReloadKind::InPlace))
    );
    assert_eq!(
        supervisor.simulator().unwrap().manifest().compiler.commit,
        explicit_commit
    );

    // An ignored receipt identity cannot invalidate the explicit claim
    // or force a duplicate pack when recovering the exact same bytes.
    fixture.receipt(&supervisor, "error", Some("temporary compiler failure"));
    assert_eq!(wait_for_diagnostic(&mut supervisor).code, "BUILD_FAILED");
    fixture.receipt_with_compiler(&supervisor, "success", None, Some(&"b".repeat(64)));
    assert_eq!(wait_for_pack(&mut supervisor), (2, None));
    assert_eq!(
        supervisor.simulator().unwrap().manifest().compiler.commit,
        explicit_commit
    );
    drop(supervisor);
    wait_for_process_exit(&fixture.pid);
}

#[test]
#[cfg(unix)]
fn blank_compiler_claim_and_legacy_receipt_record_unknown() {
    let fixture = FakeWvProject::new();
    let mut config = fixture.config();
    config.compiler_commit = Some(" \t ".to_owned());
    let (mut supervisor, _) = DevSupervisor::spawn(config).unwrap();
    wait_for_pack(&mut supervisor);
    assert_eq!(
        supervisor.simulator().unwrap().manifest().compiler.commit,
        "unknown"
    );
    drop(supervisor);
    wait_for_process_exit(&fixture.pid);
}

#[test]
#[cfg(unix)]
fn invalid_compiler_receipt_preserves_previous_pack_and_runtime() {
    let fixture = FakeWvProject::new();
    let (mut supervisor, _) = DevSupervisor::spawn(fixture.config()).unwrap();
    wait_for_pack(&mut supervisor);
    let simulator = supervisor.simulator().unwrap();
    let session = simulator.session_id().to_owned();
    let pack = simulator.root().to_path_buf();
    fixture.receipt_with_compiler(&supervisor, "success", None, Some("not-a-git-commit"));
    let diagnostic = wait_for_diagnostic(&mut supervisor);
    assert_eq!(diagnostic.code, "BUILD_RECEIPT_INVALID");
    assert!(diagnostic.message.contains("compilerCommit"));
    assert_eq!(supervisor.revision(), 1);
    assert_eq!(supervisor.simulator().unwrap().root(), pack);
    assert_eq!(
        supervisor.simulator().unwrap().manifest().compiler.commit,
        "unknown"
    );
    assert_old_runtime_responds(&mut supervisor, &session);
    assert!(supervisor.pending_pack.is_none());
    assert!(!supervisor.run_root.join("generation-2").exists());
    drop(supervisor);
    wait_for_process_exit(&fixture.pid);
}

#[test]
#[cfg(unix)]
fn external_project_starts_without_workspace_override() {
    let fixture = FakeWvProject::new();
    assert!(find_workspace_root(&fixture.project).is_none());
    let mut config = fixture.config();
    config.workspace_root = None;
    let (mut supervisor, event) = DevSupervisor::spawn(config)
        .expect("an external app must discover the simulator's tool checkout");
    assert!(matches!(event, DevEvent::BuildStarted));
    assert_eq!(wait_for_pack(&mut supervisor), (1, None));
    let simulator = supervisor.simulator().unwrap();
    assert!(simulator.host().initialized());
    assert_eq!(
        simulator.report("ready").route.as_deref(),
        Some("pages/home/index")
    );
    assert_eq!(
        fs::canonicalize(&supervisor.workspace_root).unwrap(),
        fs::canonicalize(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")).unwrap()
    );
    drop(supervisor);
    wait_for_process_exit(&fixture.pid);
}

#[test]
#[cfg(unix)]
fn browser_request_invalidation_emits_update_without_a_render_commit() {
    let fixture = FakeWvProject::new();
    let mut config = fixture.config();
    config.simulator.browser_view_enabled = true;
    config.simulator.renderer_override = Some(container_ir::RendererProfile::WebView);
    let (mut supervisor, _) = DevSupervisor::spawn(config).unwrap();
    wait_for_pack(&mut supervisor);
    let original = supervisor
        .simulator()
        .unwrap()
        .browser_render_request()
        .unwrap()
        .revision
        .clone();
    assert!(supervisor.pump_runtime(0).unwrap().is_none());
    let batch = supervisor
            .simulator_mut()
            .unwrap()
            .dispatch_request(
                container_bridge::op::DATA_PATCH_BATCH,
                serde_json::json!({"pageId":1,"patches":[{"path":"title","op":"set","value":"changed"}]}),
            )
            .unwrap();
    assert_eq!(batch.messages[0].payload["ok"], true);
    assert!(supervisor
        .pump_runtime_with_render(0, false)
        .unwrap()
        .is_none());
    let DevEvent::RuntimeUpdated { batch, report, .. } = supervisor
        .pump_runtime_with_render(0, true)
        .unwrap()
        .expect("queued browser work is a runtime update")
    else {
        panic!("expected runtime update");
    };
    assert!(
        batch.messages.is_empty(),
        "DOM request scheduling has no render.commit response"
    );
    assert!(report.snapshot.is_none());
    assert_ne!(
        supervisor
            .simulator()
            .unwrap()
            .browser_render_request()
            .unwrap()
            .revision,
        original
    );
    assert!(supervisor.pump_runtime(0).unwrap().is_none());
    drop(supervisor);
    wait_for_process_exit(&fixture.pid);
}

#[test]
#[cfg(unix)]
fn browser_pack_ready_waits_for_exact_ack_and_rejection_keeps_accepted_inputs() {
    use container_bridge::op;
    use container_runtime::BrowserViewSubmission;

    fn prepare(simulator: &mut Simulator) -> BrowserViewSubmission {
        let mut request = simulator.browser_render_request().unwrap().clone();
        // Use the representation a browser sends back after JSON.stringify.
        for coordinate in ["x", "y", "width", "height"] {
            let value = &mut request.render["viewport"][coordinate];
            let number = value.as_f64().unwrap();
            assert_eq!(number.fract(), 0.0);
            *value = serde_json::json!(number as i64);
        }
        let result = simulator
            .dispatch_request(
                op::VIEW_PREPARE,
                serde_json::json!({
                    "version":"1.0", "surfaceGeneration":"1", "render":request.render,
                }),
            )
            .unwrap();
        assert_eq!(result.messages[0].payload["ok"], true);
        serde_json::from_value(result.messages[0].payload["submission"].clone()).unwrap()
    }
    fn acknowledge(simulator: &mut Simulator, submission: BrowserViewSubmission) {
        let mut pending: Vec<_> = submission.document.nodes.iter().collect();
        let mut nodes = Vec::new();
        while let Some(node) = pending.pop() {
            nodes.push(serde_json::json!({"occurrenceId":node.occurrence_id(),
                    "borderBox":{"x":0,"y":0,"width":100,"height":30},
                    "scrollOffset":{"x":0,"y":0}, "scrollExtent":{"width":100,"height":30},
                    "clientSize":{"width":100,"height":30}}));
            if let container_ir::ViewNode::Element { children, .. } = node {
                pending.extend(children);
            }
        }
        let result = simulator
            .dispatch_request(
                op::VIEW_PREPARE_COMMIT,
                serde_json::json!({
                    "version":"1.0", "key":submission.key, "epoch":"0",
                    "viewport":submission.viewport, "nodes":nodes,
                }),
            )
            .unwrap();
        assert_eq!(result.messages[0].payload["ok"], true);
        let result = simulator
            .dispatch_request(
                op::VIEW_PRESENTED,
                result.messages[0].payload["permit"].clone(),
            )
            .unwrap();
        assert_eq!(result.messages[0].payload["ok"], true);
    }
    for commit in [false, true] {
        let fixture = FakeWvProject::new();
        let mut config = fixture.config();
        config.simulator.browser_view_enabled = true;
        config.simulator.renderer_override = Some(container_ir::RendererProfile::WebView);
        let (mut supervisor, _) = DevSupervisor::spawn(config).unwrap();
        wait_for_pack(&mut supervisor);
        let initial = prepare(supervisor.simulator_mut().unwrap());
        acknowledge(supervisor.simulator_mut().unwrap(), initial);
        let accepted_root = supervisor.simulator().unwrap().root().to_owned();
        let accepted_identity = supervisor.last_build_identity.clone();
        let accepted_dependencies = supervisor.modern_dependencies.clone();
        let mut style = fs::read_to_string(fixture.dist.join("pages/home/index.wxss")).unwrap();
        style.push_str("\n.screen { opacity: 0.98; }\n");
        fs::write(fixture.dist.join("pages/home/index.wxss"), style).unwrap();
        fixture.success(&supervisor);
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            assert!(Instant::now() < deadline, "staged browser update deadline");
            match supervisor.poll().unwrap() {
                Some(DevEvent::RuntimeUpdated { report, .. }) if report.status == "staged" => break,
                Some(DevEvent::PackReady { .. }) => panic!("PackReady before browser ACK"),
                Some(DevEvent::Diagnostic(diagnostic)) => {
                    panic!("stage failed: {diagnostic:?}")
                }
                _ => std::thread::sleep(Duration::from_millis(5)),
            }
        }
        let generation = supervisor
            .deferred_browser_pack
            .as_ref()
            .unwrap()
            .generation
            .clone();
        assert!(supervisor.simulator().unwrap().browser_dev_pack_pending());
        assert_eq!(supervisor.simulator().unwrap().root(), accepted_root);
        assert_eq!(supervisor.last_build_identity, accepted_identity);
        assert_eq!(supervisor.modern_dependencies, accepted_dependencies);
        assert!(supervisor.poll().unwrap().is_none());
        if commit {
            fixture.receipt(&supervisor, "error", Some("newer source build failed"));
            let diagnostic = wait_for_diagnostic(&mut supervisor);
            assert!(
                diagnostic.message.contains("newer source build failed"),
                "{diagnostic:?}"
            );
            assert!(supervisor.diagnostic_active);
            assert!(!supervisor.raw_build_ready);
        }
        let candidate = prepare(supervisor.simulator_mut().unwrap());
        if commit {
            acknowledge(supervisor.simulator_mut().unwrap(), candidate);
        } else {
            let result = supervisor
                .simulator_mut()
                .unwrap()
                .dispatch_request(op::VIEW_ABORT, serde_json::to_value(candidate.key).unwrap())
                .unwrap();
            assert_eq!(result.messages[0].payload["ok"], true);
            assert_eq!(result.messages[0].payload["inputEnabled"], true);
        }
        assert_eq!(
            supervisor.last_build_identity, accepted_identity,
            "ACK observation alone is not supervisor publication"
        );
        let event = supervisor.poll().unwrap().expect("exact final publication");
        if commit {
            assert!(matches!(event, DevEvent::PackReady { revision: 2, .. }));
            assert_eq!(supervisor.simulator().unwrap().root(), generation);
            assert_ne!(supervisor.last_build_identity, accepted_identity);
            assert!(generation.is_dir());
            assert!(
                supervisor.diagnostic_active,
                "old candidate ACK must preserve newer source failure"
            );
        } else {
            let DevEvent::Diagnostic(diagnostic) = event else {
                panic!("abort must not publish PackReady")
            };
            assert_eq!(diagnostic.code, "RELOAD_FAILED");
            assert_eq!(supervisor.simulator().unwrap().root(), accepted_root);
            assert_eq!(supervisor.last_build_identity, accepted_identity);
            assert!(!generation.exists());
        }
        drop(supervisor);
        wait_for_process_exit(&fixture.pid);
    }
}

#[test]
#[cfg(unix)]
fn fake_wv_pack_switch_is_atomic_and_cleans_up_watcher() {
    let fixture = FakeWvProject::new();
    let (mut supervisor, first_event) = DevSupervisor::spawn(fixture.config()).unwrap();
    assert!(matches!(first_event, DevEvent::BuildStarted));
    let (revision, reload) = wait_for_pack(&mut supervisor);
    assert_eq!(revision, 1);
    assert_eq!(reload, None);
    assert_eq!(
        supervisor.simulator().unwrap().trace_summary().retention,
        TraceRetention::development()
    );
    assert!(supervisor
        .run_root
        .join("generation-1/manifest.json")
        .is_file());
    assert!(!fixture.output.join(".staging-1").exists());

    // A style-only write produces a complete second generation while the
    // first generation remains available for readers of the previous
    // snapshot.  The simulator classifies it as an in-place reload.
    let mut style = fs::read_to_string(fixture.dist.join("pages/home/index.wxss")).unwrap();
    style.push_str("\n.screen { opacity: 0.99; }\n");
    fs::write(fixture.dist.join("pages/home/index.wxss"), style).unwrap();
    fixture.success(&supervisor);
    let (revision, reload) = wait_for_pack(&mut supervisor);
    assert_eq!(revision, 2);
    assert_eq!(reload, Some(DevReloadKind::InPlace));
    assert_eq!(
        supervisor.simulator().unwrap().trace_summary().retention,
        TraceRetention::development()
    );
    assert!(supervisor
        .run_root
        .join("generation-1/manifest.json")
        .is_file());
    assert!(supervisor
        .run_root
        .join("generation-2/manifest.json")
        .is_file());
    assert!(!fixture.output.join(".staging-2").exists());

    drop(supervisor);
    wait_for_process_exit(&fixture.pid);
}

#[test]
#[cfg(unix)]
fn restarting_same_output_preserves_packs_and_rotates_runtime_identity() {
    let fixture = FakeWvProject::new();
    // Reproduce the previous layout left by a completed dev invocation.
    fs::create_dir_all(fixture.output.join("generation-1")).unwrap();
    fs::write(fixture.output.join("generation-1/manifest.json"), b"legacy").unwrap();
    fs::write(fixture.output.join("current"), b"generation-1").unwrap();

    let (mut first, _) = DevSupervisor::spawn(fixture.config()).unwrap();
    assert_eq!(wait_for_pack(&mut first), (1, None));
    let first_root = first.run_root.clone();
    let first_preparation = first.preparation_root.path.clone();
    let ownership: serde_json::Value =
        serde_json::from_slice(&fs::read(first_root.join("dev-session.json")).unwrap()).unwrap();
    assert_eq!(ownership["schemaVersion"], 1);
    assert_eq!(ownership["ownerPid"], std::process::id());
    assert_eq!(ownership["sessionId"], first.receipt_session);
    assert_eq!(
        ownership["compilerOutput"],
        serde_json::json!(fs::canonicalize(&first.build_output).unwrap())
    );
    let first_pack = fs::read(first_root.join("generation-1/manifest.json")).unwrap();
    let first_session = first.simulator().unwrap().session_id().to_owned();
    drop(first);
    wait_for_process_exit(&fixture.pid);
    assert!(!first_preparation.exists());

    let (mut second, _) = DevSupervisor::spawn(fixture.config()).unwrap();
    assert_eq!(wait_for_pack(&mut second), (1, None));
    let second_root = second.run_root.clone();
    let second_preparation = second.preparation_root.path.clone();
    let second_session = second.simulator().unwrap().session_id().to_owned();
    assert_ne!(first_root, second_root);
    assert_ne!(first_session, second_session);
    assert!(second_session.ends_with(&format!("-dev-{}", second.receipt_session)));
    assert!(second_root.join("generation-1/manifest.json").is_file());
    let stale = second
        .simulator_mut()
        .unwrap()
        .dispatch(container_bridge::BridgeEnvelope::request(
            first_session,
            "previous-run-input",
            container_bridge::op::DIAGNOSTIC,
            serde_json::json!({}),
        ))
        .unwrap();
    assert_eq!(stale.messages[0].op, container_bridge::op::ERROR);
    assert_eq!(stale.messages[0].payload["ok"], false);

    fs::write(
        fixture.dist.join("pages/home/index.wxss"),
        ".screen { opacity: 0.9; }",
    )
    .unwrap();
    fixture.success(&second);
    assert_eq!(
        wait_for_pack(&mut second),
        (2, Some(DevReloadKind::InPlace))
    );
    assert_eq!(second.simulator().unwrap().session_id(), second_session);
    assert!(second_root.join("generation-2/manifest.json").is_file());
    drop(second);
    wait_for_process_exit(&fixture.pid);
    assert!(!second_preparation.exists());
    assert!(second_root.join("generation-2/manifest.json").is_file());
    assert_eq!(
        fs::read(first_root.join("generation-1/manifest.json")).unwrap(),
        first_pack
    );
    assert_eq!(
        fs::read(fixture.output.join("generation-1/manifest.json")).unwrap(),
        b"legacy"
    );
    assert_eq!(
        fs::read(fixture.output.join("current")).unwrap(),
        b"generation-1"
    );
}

#[test]
#[cfg(unix)]
fn default_vendor_wv_cleanup_stops_wrapper_and_descendant() {
    use std::os::unix::fs::PermissionsExt;

    let fixture = FakeWvProject::new();
    let workspace = fixture.root.join("workspace");
    let vendor = workspace.join("vendor/weapp-vite");
    let bin = vendor.join("node_modules/.bin");
    fs::create_dir_all(&bin).unwrap();
    fs::create_dir_all(workspace.join("scripts")).unwrap();
    for script in [
        "simulator-watch.ts",
        "simulator-source-credit.ts",
        "simulator-watch-diagnostics.ts",
    ] {
        fs::copy(
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../scripts")
                .join(script),
            workspace.join("scripts").join(script),
        )
        .unwrap();
    }
    fs::write(vendor.join("package.json"), "{}").unwrap();
    let wrapper_pid = fixture.root.join("wrapper-pid");
    let wrapper = bin.join("wv");
    fs::write(&wrapper, format!(
            "#!/bin/sh\nset -eu\nprintf '%s' \"$$\" > {}\n{} \"$@\" &\nwatch_pid=$!\ntrap 'wait \"$watch_pid\" || true; exit 0' TERM INT\nwait \"$watch_pid\"\n",
            shell_quote(&wrapper_pid), shell_quote(&fixture.root.join("fake-wv.sh")),
        )).unwrap();
    fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o755)).unwrap();
    let mut config = fixture.config();
    // Exercise normal pinned-vendor discovery, with a shell wrapper and
    // a long-running descendant just like pnpm/Node compiler workers.
    config.wv_bin = PathBuf::from("wv");
    config.workspace_root = Some(workspace);
    config.compiler_commit = Some("test-pinned-commit".to_owned());
    let (mut supervisor, _) = DevSupervisor::spawn(config).unwrap();
    wait_for_fake_builder_handshake(&mut supervisor, &[&wrapper_pid, &fixture.pid]);
    assert_eq!(supervisor.revision(), 0);
    assert!(supervisor.simulator().is_none());
    drop(supervisor);
    wait_for_process_exit(&wrapper_pid);
    wait_for_process_exit(&fixture.pid);
}

#[test]
#[cfg(unix)]
fn invalid_pack_preserves_previous_generation_and_runtime() {
    let fixture = FakeWvProject::new();
    let (mut supervisor, _) = DevSupervisor::spawn(fixture.config()).unwrap();
    let (revision, _) = wait_for_pack(&mut supervisor);
    assert_eq!(revision, 1);
    let session_id = supervisor
        .simulator()
        .expect("initial simulator")
        .session_id()
        .to_owned();
    let generation = supervisor.run_root.join("generation-1/manifest.json");
    assert!(generation.is_file());

    // Invalid JSON makes container-pack fail.  The active generation and
    // session must continue serving while the compiler error is exposed.
    let app_json = fixture.dist.join("app.json");
    let original = fs::read(&app_json).unwrap();
    fs::write(&app_json, b"{\n").unwrap();
    fixture.success(&supervisor);
    let diagnostic = wait_for_diagnostic(&mut supervisor);
    assert_eq!(diagnostic.code, "BUILD_FAILED");
    assert_eq!(diagnostic.phase, "pack");
    assert!(generation.is_file());
    assert_eq!(
        supervisor.simulator().unwrap().session_id(),
        session_id.as_str()
    );

    // Restoring the source creates a new fingerprint and allows the
    // supervisor to recover without losing the previous runtime state.
    fs::write(app_json, original).unwrap();
    fixture.success(&supervisor);
    let (revision, reload) = wait_for_pack(&mut supervisor);
    assert_eq!(revision, 2);
    assert_eq!(reload, None);
    assert!(supervisor
        .run_root
        .join("generation-1/manifest.json")
        .is_file());
    assert!(!supervisor.run_root.join("generation-2").exists());
    assert_eq!(supervisor.simulator().unwrap().session_id(), session_id);
    drop(supervisor);
    wait_for_process_exit(&fixture.pid);
}

#[test]
#[cfg(unix)]
fn compiler_error_overlay_keeps_stale_output_until_new_generation() {
    let fixture = FakeWvProject::new();
    let (mut supervisor, _) = DevSupervisor::spawn(fixture.config()).unwrap();
    wait_for_pack(&mut supervisor);
    let session_id = supervisor.simulator().unwrap().session_id().to_owned();

    // The fake watcher reports a compiler error while leaving dist/ intact,
    // which is the failure mode of a real watcher after a malformed JSON
    // edit.  The previous generation must stay live and the error must not
    // be cleared by a stale success line.
    fixture.receipt(&supervisor, "error", Some("malformed app.json"));
    let diagnostic = wait_for_diagnostic(&mut supervisor);
    assert_eq!(diagnostic.code, "BUILD_FAILED");
    assert_eq!(diagnostic.phase, "build");
    assert!(supervisor
        .run_root
        .join("generation-1/manifest.json")
        .is_file());
    assert_eq!(supervisor.simulator().unwrap().session_id(), session_id);

    // Once a different, stable output tree appears, the gate opens and the
    // valid generation can replace the old one through an in-place reload.
    let path = fixture.dist.join("pages/home/index.wxss");
    let mut style = fs::read_to_string(&path).unwrap();
    style.push_str("\n.screen { opacity: 0.96; }\n");
    fs::write(path, style).unwrap();
    fixture.success(&supervisor);
    let (revision, reload) = wait_for_pack(&mut supervisor);
    assert_eq!(revision, 2);
    assert_eq!(reload, Some(DevReloadKind::InPlace));
    assert_eq!(supervisor.simulator().unwrap().session_id(), session_id);
    drop(supervisor);
    wait_for_process_exit(&fixture.pid);
}

#[test]
#[cfg(unix)]
fn idle_surface_ticks_reuse_compiler_observations_until_their_deadline() {
    let fixture = FakeWvProject::new();
    let (mut supervisor, _) = DevSupervisor::spawn(fixture.config()).unwrap();
    wait_for_pack(&mut supervisor);
    let session = supervisor.simulator().unwrap().session_id().to_owned();
    supervisor.config.poll_interval = Duration::from_secs(3600);
    let observed_at = Instant::now();
    supervisor.last_compiler_poll = Some(observed_at);
    supervisor.last_modern_poll = observed_at;
    let sequence = supervisor.last_receipt_sequence;

    // These observations belong to the compiler clock, not each socket,
    // input or timer tick. In particular a queued receipt is not consumed
    // by merely draining unrelated compiler logs.
    fs::write(&fixture.source_app_json, b"{\n").unwrap();
    fixture.receipt(&supervisor, "error", Some("new build failed"));
    for _ in 0..1_000 {
        assert!(supervisor.poll().unwrap().is_none());
    }
    assert_eq!(supervisor.last_compiler_poll, Some(observed_at));
    assert_eq!(supervisor.last_receipt_sequence, sequence);
    assert!(supervisor.source_error_fingerprint.is_none());
    assert_old_runtime_responds(&mut supervisor, &session);

    supervisor.last_compiler_poll = Some(observed_at - supervisor.config.poll_interval);
    let Some(DevEvent::Diagnostic(diagnostic)) = supervisor.poll().unwrap() else {
        panic!("due compiler observation missed malformed source");
    };
    assert_eq!(diagnostic.code, "BUILD_FAILED");
    assert!(supervisor.last_receipt_sequence > sequence);
    assert!(supervisor.source_error_fingerprint.is_some());
    assert_eq!(supervisor.simulator().unwrap().session_id(), session);
}

#[test]
#[cfg(unix)]
fn watcher_exit_forces_a_final_compiler_observation_without_waiting_for_the_deadline() {
    let fixture = FakeWvProject::new();
    let (mut supervisor, _) = DevSupervisor::spawn(fixture.config()).unwrap();
    wait_for_pack(&mut supervisor);
    let previous = supervisor.simulator().unwrap().root().to_path_buf();
    supervisor.config.poll_interval = Duration::from_secs(3600);
    supervisor.last_compiler_poll = Some(Instant::now());
    supervisor.last_modern_poll = Instant::now();
    let sequence = supervisor.last_receipt_sequence;
    fs::write(&fixture.source_app_json, b"{\n").unwrap();
    fixture.receipt(&supervisor, "building", None);
    signal_owned_process(supervisor.child.as_mut().unwrap());

    let diagnostic = wait_for_diagnostic(&mut supervisor);
    assert_eq!(diagnostic.code, "BUILD_FAILED");
    assert!(supervisor.watcher_exit_observed || supervisor.output_drained);
    assert!(supervisor.last_receipt_sequence > sequence);
    assert_eq!(supervisor.simulator().unwrap().root(), previous);
    wait_for_process_exit(&fixture.pid);
}

#[test]
#[cfg(unix)]
fn pack_start_rechecks_source_before_the_periodic_observation_is_due() {
    let fixture = FakeWvProject::new();
    let (mut supervisor, _) = DevSupervisor::spawn(fixture.config()).unwrap();
    wait_for_pack(&mut supervisor);
    let previous = supervisor.simulator().unwrap().root().to_path_buf();
    fs::write(
        fixture.dist.join("pages/home/index.wxss"),
        ".screen { opacity: 0.7; }",
    )
    .unwrap();
    fixture.success(&supervisor);
    assert!(supervisor.poll_compiler_inputs(true).is_none());
    supervisor.config.poll_interval = Duration::from_secs(3600);
    supervisor.pending_snapshot.as_mut().unwrap().ready_at =
        Instant::now() - supervisor.config.poll_interval;
    fs::remove_file(&fixture.source_app_json).unwrap();

    let Some(DevEvent::Diagnostic(diagnostic)) = supervisor.start_pending_pack().unwrap() else {
        panic!("pack start accepted a stale source observation");
    };
    assert_eq!(diagnostic.message, "source app.json is missing");
    assert!(supervisor.pending_pack.is_none());
    assert!(supervisor.pending_snapshot.is_none());
    assert_eq!(supervisor.revision(), 1);
    assert_eq!(supervisor.simulator().unwrap().root(), previous);
}

#[test]
#[cfg(unix)]
fn malformed_source_app_json_reports_without_packing_stale_output() {
    let fixture = FakeWvProject::new();
    let (mut supervisor, _) = DevSupervisor::spawn(fixture.config()).unwrap();
    wait_for_pack(&mut supervisor);

    let original = fs::read(&fixture.source_app_json).unwrap();
    fs::write(&fixture.source_app_json, b"{\n").unwrap();
    let diagnostic = wait_for_diagnostic(&mut supervisor);
    assert_eq!(diagnostic.code, "BUILD_FAILED");
    assert_eq!(diagnostic.phase, "build");
    let source_path = fixture.source_app_json.to_string_lossy().into_owned();
    assert!(diagnostic
        .file
        .as_deref()
        .is_some_and(|path| path.ends_with("project/app.json")));
    assert!(source_path.ends_with("project/app.json"));
    assert!(supervisor
        .run_root
        .join("generation-1/manifest.json")
        .is_file());
    assert_eq!(supervisor.revision(), 1);

    // Restoring the config clears the source diagnostic while retaining
    // the previous generation.  The state-only event does not create a
    // second pack; a real successful watcher cycle changes the output tree
    // and is modelled explicitly below.
    fs::write(&fixture.source_app_json, original).unwrap();
    fixture.success(&supervisor);
    let (revision, reload) = wait_for_pack(&mut supervisor);
    assert_eq!(revision, 1);
    assert_eq!(reload, None);
    let style = fixture.dist.join("pages/home/index.wxss");
    let mut contents = fs::read_to_string(&style).unwrap();
    contents.push_str("\n.screen { opacity: 0.95; }\n");
    fs::write(style, contents).unwrap();
    fixture.success(&supervisor);
    let (revision, reload) = wait_for_pack(&mut supervisor);
    assert_eq!(revision, 2);
    assert_eq!(reload, Some(DevReloadKind::InPlace));
    drop(supervisor);
    wait_for_process_exit(&fixture.pid);
}

#[test]
#[cfg(unix)]
fn missing_source_app_json_reports_without_packing_stale_output() {
    let fixture = FakeWvProject::new();
    let (mut supervisor, _) = DevSupervisor::spawn(fixture.config()).unwrap();
    wait_for_pack(&mut supervisor);
    let session_id = supervisor.simulator().unwrap().session_id().to_owned();
    let source = &fixture.source_app_json;
    let original = fs::read(source).unwrap();

    // The fake watcher intentionally leaves dist/ untouched.  Removing
    // the source entry must still surface a build diagnostic and keep the
    // previous generation/session live instead of treating stale output
    // as a successful rebuild.
    fs::remove_file(source).unwrap();
    let diagnostic = wait_for_diagnostic(&mut supervisor);
    assert_eq!(diagnostic.code, "BUILD_FAILED");
    assert_eq!(diagnostic.phase, "build");
    assert_eq!(diagnostic.message, "source app.json is missing");
    assert!(supervisor
        .run_root
        .join("generation-1/manifest.json")
        .is_file());
    assert_eq!(supervisor.revision(), 1);
    assert_eq!(supervisor.simulator().unwrap().session_id(), session_id);

    // Restoring the source clears the overlay without creating a duplicate
    // generation because the generated output has not changed.
    fs::write(source, original).unwrap();
    fixture.success(&supervisor);
    let (revision, reload) = wait_for_pack(&mut supervisor);
    assert_eq!(revision, 1);
    assert_eq!(reload, None);
    assert!(!supervisor.run_root.join("generation-2").exists());

    drop(supervisor);
    wait_for_process_exit(&fixture.pid);
}

#[test]
#[cfg(unix)]
fn recovered_source_clears_overlay_without_duplicate_generation() {
    let fixture = FakeWvProject::new();
    let (mut supervisor, _) = DevSupervisor::spawn(fixture.config()).unwrap();
    wait_for_pack(&mut supervisor);

    let source = &fixture.source_app_json;
    let original = fs::read(source).unwrap();
    fs::write(source, b"{\n").unwrap();
    let diagnostic = wait_for_diagnostic(&mut supervisor);
    assert_eq!(diagnostic.code, "BUILD_FAILED");
    assert_eq!(supervisor.revision(), 1);

    // The watcher keeps the previous dist tree when app.json is invalid.
    // Restoring the exact same source must clear the overlay without
    // creating a duplicate generation or resetting the running session.
    fs::write(source, original).unwrap();
    fixture.success(&supervisor);
    let (revision, reload) = wait_for_pack(&mut supervisor);
    assert_eq!(revision, 1);
    assert_eq!(reload, None);
    assert!(supervisor
        .run_root
        .join("generation-1/manifest.json")
        .is_file());
    assert!(!supervisor.run_root.join("generation-2").exists());

    drop(supervisor);
    wait_for_process_exit(&fixture.pid);
}

#[test]
#[cfg(unix)]
fn rapid_fake_wv_writes_are_debounced_into_one_generation() {
    let fixture = FakeWvProject::new();
    let (mut supervisor, _) = DevSupervisor::spawn(fixture.config()).unwrap();
    wait_for_pack(&mut supervisor);
    let path = fixture.dist.join("pages/home/index.wxss");
    let original = fs::read_to_string(&path).unwrap();

    // The first poll records a pending fingerprint.  A second write before
    // the debounce interval replaces that pending value; only the final
    // tree may become a generation.
    fs::write(&path, format!("{original}\n.screen {{ opacity: 0.98; }}\n")).unwrap();
    fixture.success(&supervisor);
    assert!(supervisor.poll().unwrap().is_none());
    fs::write(&path, format!("{original}\n.screen {{ opacity: 0.97; }}\n")).unwrap();
    fixture.success(&supervisor);
    assert!(supervisor.poll().unwrap().is_none());
    let (revision, reload) = wait_for_pack(&mut supervisor);
    assert_eq!(revision, 2);
    assert_eq!(reload, Some(DevReloadKind::InPlace));
    assert!(!supervisor.run_root.join("generation-3").exists());
    drop(supervisor);
    wait_for_process_exit(&fixture.pid);
}

#[test]
#[cfg(unix)]
fn paused_packable_mixed_output_never_publishes_without_success_receipt() {
    let fixture = FakeWvProject::new();
    let (mut supervisor, _) = DevSupervisor::spawn(fixture.config()).unwrap();
    wait_for_pack(&mut supervisor);
    let session = supervisor.simulator().unwrap().session_id().to_owned();
    fixture.receipt(&supervisor, "building", None);
    fs::write(
        fixture.dist.join("app.js"),
        "App({globalData:{partial:true}});",
    )
    .unwrap();
    // This is valid, packable output paused longer than the original
    // 150 ms heuristic. It has not completed the compiler generation.
    let deadline = Instant::now() + Duration::from_millis(220);
    while Instant::now() < deadline {
        assert!(supervisor.poll().unwrap().is_none());
        assert_eq!(supervisor.revision(), 1);
        std::thread::sleep(Duration::from_millis(5));
    }
    fs::write(
        fixture.dist.join("pages/home/index.wxss"),
        ".screen { opacity: 0.8; }",
    )
    .unwrap();
    fixture.receipt(&supervisor, "error", Some("late compiler failure"));
    assert_eq!(wait_for_diagnostic(&mut supervisor).code, "BUILD_FAILED");
    assert_eq!(supervisor.simulator().unwrap().session_id(), session);
    assert!(!supervisor.run_root.join("generation-2").exists());

    fixture.success(&supervisor);
    assert_eq!(wait_for_pack(&mut supervisor).0, 2);
    // A second explicit completion containing the same bytes is consumed
    // once without creating another generation or resetting the session.
    fixture.success(&supervisor);
    let deadline = Instant::now() + Duration::from_millis(80);
    while Instant::now() < deadline {
        assert!(supervisor.poll().unwrap().is_none());
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(supervisor.revision(), 2);
    assert!(!supervisor.run_root.join("generation-3").exists());
}

#[test]
#[cfg(unix)]
fn custom_builder_without_receipts_reports_contract_and_never_loads_output() {
    let fixture = FakeWvProject::new();
    // This test owns the untrusted output bytes. The custom child models
    // only a live builder that never speaks the receipt protocol; its
    // startup/copy latency is not part of the receipt acceptance contract.
    fs::write(
            fixture.root.join("fake-wv.sh"),
            format!(
                "#!/bin/sh\nset -eu\nprintf '%s' \"$$\" > {}\ntrap 'exit 0' TERM INT\nwhile :; do sleep 0.05; done\n",
                shell_quote(&fixture.pid),
            ),
        )
        .unwrap();
    let (mut supervisor, _) = DevSupervisor::spawn(fixture.config()).unwrap();
    let compiler_output = fixture.root.join("compiler-output");
    assert!(compiler_output.join("app.json").is_file());
    assert!(compiler_output.join("pages/home/index.wxml").is_file());
    copy_tree(&compiler_output, &supervisor.build_output).unwrap();
    assert_eq!(
        fs::read(supervisor.build_output.join("app.json")).unwrap(),
        fs::read(compiler_output.join("app.json")).unwrap(),
    );
    assert!(supervisor
        .build_output
        .join("pages/home/index.wxml")
        .is_file());
    assert_eq!(supervisor.last_receipt_sequence, 0);
    assert!(fs::read_dir(supervisor.receipt_root.join("receipts"))
        .unwrap()
        .next()
        .is_none());

    // A complete mutable output without a receipt remains untrusted.
    // Polling also drains child diagnostics and detects early process exit
    // rather than hiding either behind an unrelated file readiness loop.
    let diagnostic = wait_for_diagnostic(&mut supervisor);
    assert_eq!(diagnostic.code, "BUILD_RECEIPT_REQUIRED");
    assert_eq!(diagnostic.phase, "build");
    assert!(supervisor.build_output.join("app.json").is_file());
    assert_eq!(supervisor.revision(), 0);
    assert!(supervisor.simulator().is_none());
    let deadline = Instant::now() + Duration::from_millis(180);
    while Instant::now() < deadline {
        assert!(supervisor.poll().unwrap().is_none());
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(supervisor.revision(), 0);
    assert!(supervisor.simulator().is_none());
    assert!(!supervisor.run_root.join("generation-1").exists());
}

#[test]
#[cfg(unix)]
fn short_lived_builder_drains_final_receipt_before_watcher_exit() {
    let fixture = FakeWvProject::new();
    let script = fixture.root.join("fake-wv.sh");
    let source = fs::read_to_string(&script).unwrap().replace(
        "while :; do sleep 0.05; done",
        "printf 'final compiler output\\n'; exit 0",
    );
    fs::write(script, source).unwrap();
    let (mut supervisor, _) = DevSupervisor::spawn(fixture.config()).unwrap();
    assert_eq!(wait_for_pack(&mut supervisor).0, 1);
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        assert!(Instant::now() < deadline);
        if let Some(DevEvent::Exited(status)) = supervisor.poll().unwrap() {
            assert!(status.success());
            assert!(supervisor.output_drained);
            assert!(supervisor
                .output_readers
                .iter()
                .all(JoinHandle::is_finished));
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(supervisor
        .run_root
        .join("generation-1/manifest.json")
        .is_file());
}

#[test]
#[cfg(unix)]
fn invalid_receipt_cannot_replace_a_running_pack() {
    let fixture = FakeWvProject::new();
    let (mut supervisor, _) = DevSupervisor::spawn(fixture.config()).unwrap();
    wait_for_pack(&mut supervisor);
    let session = supervisor.simulator().unwrap().session_id().to_owned();
    let receipt = serde_json::json!({
        "protocolVersion":"2.0", "sessionId":supervisor.receipt_session,
        "sequence":3, "kind":"success", "snapshot":"../outside",
    });
    fs::write(
        supervisor
            .receipt_root
            .join("receipts/00000000000000000003.json"),
        serde_json::to_vec(&receipt).unwrap(),
    )
    .unwrap();
    assert_eq!(
        wait_for_diagnostic(&mut supervisor).code,
        "BUILD_RECEIPT_INVALID"
    );
    assert_old_runtime_responds(&mut supervisor, &session);
    assert_eq!(supervisor.revision(), 1);
    assert!(!supervisor.run_root.join("generation-2").exists());
    assert!(receipt_snapshot_path(&supervisor.receipt_root, "../outside").is_err());
}

#[cfg(unix)]
fn install_slow_packer(
    fixture: &FakeWvProject,
    supervisor: &mut DevSupervisor,
) -> (PathBuf, PathBuf) {
    use std::os::unix::fs::PermissionsExt;
    let script = fixture.root.join("slow-node.sh");
    let pid = fixture.root.join("pack-pid");
    let release = fixture.root.join("pack-release");
    let stop_order = fixture.root.join("pack-stop-order");
    fs::write(&script, format!(
            "#!/bin/sh\nset -eu\nstop_order={}\ntrap 'if kill -0 {} 2>/dev/null; then printf watcher-alive > \"$stop_order\"; else printf watcher-stopped > \"$stop_order\"; fi; exit 0' TERM\nprintf '%s' \"$$\" > {}\nwhile [ ! -f {} ]; do sleep 0.05; done\nexec node \"$@\"\n",
            shell_quote(&stop_order), supervisor.child.as_ref().unwrap().id(),
            shell_quote(&pid), shell_quote(&release),
        )).unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
    supervisor.config.node_bin = script;
    let style = fixture.dist.join("pages/home/index.wxss");
    fs::write(style, ".screen { opacity: 0.7; }").unwrap();
    fixture.success(supervisor);
    let deadline = Instant::now() + Duration::from_secs(5);
    while !pid.is_file() {
        assert!(Instant::now() < deadline, "slow packer did not start");
        let started = Instant::now();
        assert!(supervisor.poll().unwrap().is_none());
        assert!(
            started.elapsed() < Duration::from_millis(200),
            "pack spawn blocked the shared loop"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    (pid, release)
}

#[cfg(unix)]
fn assert_old_runtime_responds(supervisor: &mut DevSupervisor, session: &str) {
    let started = Instant::now();
    let batch = supervisor
        .simulator_mut()
        .unwrap()
        .dispatch_request(
            container_bridge::op::APP_LIFECYCLE,
            serde_json::json!({"event":"show"}),
        )
        .unwrap();
    assert_eq!(batch.messages[0].payload["ok"], true);
    supervisor.pump_runtime(1).unwrap();
    assert!(started.elapsed() < Duration::from_millis(200));
    assert_eq!(supervisor.simulator().unwrap().session_id(), session);
}

#[test]
#[cfg(all(unix, feature = "quickjs-native"))]
fn modern_view_only_edits_repack_frozen_raw_output_and_preserve_failed_generation() {
    use container_render_skia::Renderer;

    fn text(simulator: &Simulator) -> String {
        fn collect(node: &container_render_skia::RenderNode) -> String {
            let mut value = node.text.clone().unwrap_or_default();
            for child in &node.children {
                value.push_str(&collect(child));
            }
            value
        }
        collect(
            &simulator
                .host()
                .session()
                .unwrap()
                .renderer()
                .last_frame()
                .unwrap()
                .root,
        )
    }

    let fixture = FakeWvProject::new();
    fs::write(
        fixture.root.join("compiler-output/pages/home/index.wxml"),
        "<view><text>{{fmt.label(title)}}</text></view>",
    )
    .unwrap();
    fs::create_dir(fixture.project.join("view")).unwrap();
    let module = fixture.project.join("view/format.view.ts");
    let source = |version: &str| {
        format!("export function label(value: string): string {{return value + ' {version}';}}")
    };
    fs::write(&module, source("v1")).unwrap();
    fs::write(
            fixture.project.join("container.config.json"),
            r#"{"view":{"documents":{"pages/home/index.wxml":{"mode":"modern","modules":{"fmt":"./view/format.view.ts"}}}}}"#,
        )
        .unwrap();
    let (mut supervisor, _) = DevSupervisor::spawn(fixture.config()).unwrap();
    let preparation = supervisor.preparation_root.path.clone();
    assert!(!preparation.starts_with(&fixture.project));
    assert!(!preparation.starts_with(&supervisor.run_root));
    assert_eq!(wait_for_pack(&mut supervisor), (1, None));
    assert_eq!(text(supervisor.simulator().unwrap()), "fixture v1");
    let raw_sequence = supervisor.last_receipt_sequence;
    let first_session = supervisor.simulator().unwrap().session_id().to_owned();

    // No raw success receipt is issued: the coordinator reuses the last
    // compiler-owned immutable snapshot for the modern-only change.
    fs::write(&module, source("v2")).unwrap();
    assert_eq!(
        wait_for_pack(&mut supervisor),
        (2, Some(DevReloadKind::Restart))
    );
    assert_eq!(supervisor.last_receipt_sequence, raw_sequence);
    assert_eq!(text(supervisor.simulator().unwrap()), "fixture v2");
    assert_ne!(supervisor.simulator().unwrap().session_id(), first_session);
    let accepted_session = supervisor.simulator().unwrap().session_id().to_owned();
    let accepted_pack = supervisor.simulator().unwrap().root().to_path_buf();

    fs::write(&module, "export const broken = ;").unwrap();
    let diagnostic = wait_for_diagnostic(&mut supervisor);
    assert_eq!(diagnostic.code, "BUILD_FAILED");
    assert_eq!(diagnostic.phase, "pack");
    assert_eq!(supervisor.simulator().unwrap().root(), accepted_pack);
    assert_eq!(text(supervisor.simulator().unwrap()), "fixture v2");
    assert_old_runtime_responds(&mut supervisor, &accepted_session);

    fs::write(&module, source("v3")).unwrap();
    assert_eq!(
        wait_for_pack(&mut supervisor),
        (4, Some(DevReloadKind::Restart))
    );
    assert_eq!(text(supervisor.simulator().unwrap()), "fixture v3");
    assert_eq!(supervisor.last_receipt_sequence, raw_sequence);

    // Resolution failures have no successful closure receipt. Creating
    // the missing transitive module, then fixing only that module, must
    // both retry without changing the entry or receiving a raw build.
    fs::write(&module, "import { suffix } from './future'; export function label(value: string): string { return value + ' ' + suffix }").unwrap();
    assert_eq!(wait_for_diagnostic(&mut supervisor).code, "BUILD_FAILED");
    let helper = fixture.project.join("view/future.ts");
    fs::write(&helper, "export const suffix = ;").unwrap();
    assert_eq!(wait_for_diagnostic(&mut supervisor).code, "BUILD_FAILED");
    fs::write(&helper, "export const suffix: string = 'v4'").unwrap();
    assert_eq!(wait_for_pack(&mut supervisor).0, 7);
    assert_eq!(text(supervisor.simulator().unwrap()), "fixture v4");
    assert!(!supervisor.modern_recovery_watch);

    // A raw source edit can arrive before its compiler START receipt.
    // Even a simultaneous modern edit must wait for the raw generation.
    fs::write(fixture.project.join("app.js"), "App({onLaunch(){}})").unwrap();
    fs::write(&module, source("v5")).unwrap();
    let deadline = Instant::now() + Duration::from_secs(2);
    while supervisor.raw_build_ready {
        assert!(Instant::now() < deadline);
        assert!(supervisor.poll().unwrap().is_none());
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(supervisor.revision(), 8);
    assert!(supervisor.pending_pack.is_none());
    assert!(!supervisor.run_root.join("generation-8").exists());
    assert_eq!(text(supervisor.simulator().unwrap()), "fixture v4");
    fixture.success(&supervisor);
    assert_eq!(wait_for_pack(&mut supervisor).0, 9);
    assert_eq!(text(supervisor.simulator().unwrap()), "fixture v5");

    // Complete an older child before the periodic watcher has noticed
    // the edit. Publication itself must reject the outdated executable.
    let previous = supervisor.simulator().unwrap().root().to_path_buf();
    let (pid, release) = install_slow_packer(&fixture, &mut supervisor);
    // A recursive watch rooted above the output must not discover the
    // frozen project as a second app while a slow pack owns those files.
    let frozen = supervisor
        .pending_pack
        .as_ref()
        .unwrap()
        .files
        .project_snapshot
        .clone()
        .unwrap();
    assert!(frozen.join("app.json").is_file());
    let visible = project_input_identities(
        &preparation,
        &[
            supervisor.build_output.clone(),
            supervisor.receipt_root.clone(),
        ],
    )
    .unwrap();
    assert!(
        visible.is_empty(),
        "pack files escaped the watch exclusions: {visible:?}"
    );
    supervisor.config.node_bin = PathBuf::from("node");
    supervisor.config.poll_interval = Duration::from_secs(30);
    supervisor.last_modern_poll = Instant::now();
    fs::write(&module, source("v6")).unwrap();
    fs::write(release, b"release").unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while supervisor.pending_pack.is_some() {
        assert!(Instant::now() < deadline, "older pack did not finish");
        assert!(supervisor.poll().unwrap().is_none());
        std::thread::sleep(Duration::from_millis(5));
    }
    wait_for_process_exit(&pid);
    assert_eq!(supervisor.simulator().unwrap().root(), previous);
    assert!(!supervisor.run_root.join("generation-10").exists());
    supervisor.config.poll_interval = fixture.config().poll_interval;
    assert_eq!(wait_for_pack(&mut supervisor).0, 11);
    assert_eq!(text(supervisor.simulator().unwrap()), "fixture v6");
    assert!(!frozen.exists(), "superseded pack retained its source copy");
    assert!(fs::read_dir(&supervisor.receipt_root).unwrap().all(|entry| {
        !entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".source-")
    }));
    supervisor.shutdown();
    wait_for_process_exit(&fixture.pid);
    assert!(!supervisor.receipt_root.exists());
    assert!(!preparation.exists());
}

#[test]
#[cfg(unix)]
fn completed_pack_rechecks_source_before_the_periodic_observation_is_due() {
    let fixture = FakeWvProject::new();
    let (mut supervisor, _) = DevSupervisor::spawn(fixture.config()).unwrap();
    wait_for_pack(&mut supervisor);
    let previous = supervisor.simulator().unwrap().root().to_path_buf();
    let session = supervisor.simulator().unwrap().session_id().to_owned();
    let (pid, release) = install_slow_packer(&fixture, &mut supervisor);
    supervisor.config.poll_interval = Duration::from_secs(3600);
    supervisor.last_compiler_poll = Some(Instant::now());
    supervisor.last_modern_poll = Instant::now();
    fs::write(&fixture.source_app_json, b"{\n").unwrap();
    fs::write(release, b"release").unwrap();

    let diagnostic = wait_for_diagnostic(&mut supervisor);
    assert_eq!(diagnostic.code, "BUILD_FAILED");
    assert_eq!(diagnostic.phase, "build");
    assert_eq!(supervisor.simulator().unwrap().root(), previous);
    assert!(!supervisor.run_root.join("generation-2").exists());
    assert_old_runtime_responds(&mut supervisor, &session);
    wait_for_process_exit(&pid);
}

#[test]
#[cfg(unix)]
fn completed_pack_drains_new_receipts_before_publication() {
    let fixture = FakeWvProject::new();
    let (mut supervisor, _) = DevSupervisor::spawn(fixture.config()).unwrap();
    wait_for_pack(&mut supervisor);
    let previous = supervisor.simulator().unwrap().root().to_path_buf();
    let (pid, release) = install_slow_packer(&fixture, &mut supervisor);
    supervisor.config.poll_interval = Duration::from_secs(3600);
    supervisor.last_compiler_poll = Some(Instant::now());
    supervisor.last_modern_poll = Instant::now();
    let sequence = supervisor.last_receipt_sequence;
    fixture.receipt(&supervisor, "building", None);
    fs::write(release, b"release").unwrap();

    let deadline = Instant::now() + Duration::from_secs(15);
    while supervisor.pending_pack.is_some() {
        assert!(Instant::now() < deadline, "completed child was not reaped");
        assert!(supervisor.poll().unwrap().is_none());
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(supervisor.last_receipt_sequence > sequence);
    assert!(!supervisor.raw_build_ready);
    assert_eq!(supervisor.simulator().unwrap().root(), previous);
    assert!(!supervisor.run_root.join("generation-2").exists());
    wait_for_process_exit(&pid);
}

#[test]
#[cfg(unix)]
fn slow_pack_keeps_shared_loop_and_previous_runtime_responsive() {
    let fixture = FakeWvProject::new();
    let (mut supervisor, _) = DevSupervisor::spawn(fixture.config()).unwrap();
    wait_for_pack(&mut supervisor);
    let session = supervisor.simulator().unwrap().session_id().to_owned();
    let (pid, release) = install_slow_packer(&fixture, &mut supervisor);
    for _ in 0..4 {
        let started = Instant::now();
        assert!(supervisor.poll().unwrap().is_none());
        assert!(started.elapsed() < Duration::from_millis(200));
        assert_old_runtime_responds(&mut supervisor, &session);
    }
    assert!(supervisor
        .run_root
        .join("generation-1/manifest.json")
        .is_file());
    assert!(!supervisor.run_root.join("generation-2").exists());
    fs::write(release, b"release").unwrap();
    assert_eq!(wait_for_pack(&mut supervisor).0, 2);
    wait_for_process_exit(&pid);
    assert_eq!(supervisor.simulator().unwrap().session_id(), session);
}

#[test]
#[cfg(unix)]
fn hung_pack_drop_reaps_process_tree_and_removes_all_preparation_files() {
    let fixture = FakeWvProject::new();
    let (mut supervisor, _) = DevSupervisor::spawn(fixture.config()).unwrap();
    wait_for_pack(&mut supervisor);
    let (pid, _) = install_slow_packer(&fixture, &mut supervisor);
    let pending = supervisor.pending_pack.as_ref().unwrap();
    let staging = pending.files.staging.clone();
    let snapshot = pending.files.snapshot.path.clone();
    let receipt_root = supervisor.receipt_root.clone();
    let generation = supervisor.run_root.join("generation-1/manifest.json");
    assert!(staging.is_dir() && snapshot.is_dir());
    drop(supervisor);
    wait_for_process_exit(&pid);
    wait_for_process_exit(&fixture.pid);
    assert!(!staging.exists() && !snapshot.exists() && !receipt_root.exists());
    assert!(generation.is_file());
}

#[test]
#[cfg(unix)]
fn explicit_shutdown_orders_process_cleanup_and_is_idempotent() {
    let fixture = FakeWvProject::new();
    let (mut supervisor, _) = DevSupervisor::spawn(fixture.config()).unwrap();
    wait_for_pack(&mut supervisor);
    let (pack_pid, _) = install_slow_packer(&fixture, &mut supervisor);
    let receipt_root = supervisor.receipt_root.clone();
    let build_output = supervisor.build_output.clone();
    let preparation = supervisor.preparation_root.path.clone();
    let generation = supervisor.run_root.join("generation-1/manifest.json");

    supervisor.shutdown();
    wait_for_process_exit(&fixture.pid);
    wait_for_process_exit(&pack_pid);
    assert_eq!(
        fs::read_to_string(fixture.root.join("pack-stop-order")).unwrap(),
        "watcher-stopped",
        "the packer's TERM handler must observe an already-reaped watcher"
    );
    assert!(supervisor.stopped);
    assert!(supervisor.output_readers.is_empty());
    assert!(supervisor.pending_pack.is_none());
    assert!(supervisor.pending_snapshot.is_none());
    assert!(!receipt_root.exists() && !build_output.exists());
    assert!(generation.is_file());
    assert!(supervisor.poll().unwrap().is_none());
    assert!(supervisor.pump_runtime(u64::MAX).unwrap().is_none());
    assert!(matches!(
        supervisor.run_until_exit(|_| {}),
        Err(DevError::Shutdown)
    ));

    // Resources created at the same paths after the cleanup barrier no
    // longer belong to this supervisor. A repeated shutdown or Drop must
    // not signal its old process group or delete these replacements.
    fs::create_dir_all(&receipt_root).unwrap();
    fs::create_dir_all(&build_output).unwrap();
    fs::write(receipt_root.join("replacement"), b"retain").unwrap();
    fs::write(build_output.join("replacement"), b"retain").unwrap();
    supervisor.shutdown();
    drop(supervisor);
    assert!(receipt_root.join("replacement").is_file());
    assert!(build_output.join("replacement").is_file());
    // The replacement trees belong to this test after the cleanup
    // barrier; the released supervisor must never reclaim them.
    fs::remove_dir_all(preparation).unwrap();
}

#[test]
#[cfg(unix)]
fn newer_error_cancels_inflight_pack_and_cannot_be_cleared_by_its_result() {
    let fixture = FakeWvProject::new();
    let (mut supervisor, _) = DevSupervisor::spawn(fixture.config()).unwrap();
    wait_for_pack(&mut supervisor);
    let session = supervisor.simulator().unwrap().session_id().to_owned();
    let (pid, _) = install_slow_packer(&fixture, &mut supervisor);
    let staging = supervisor
        .pending_pack
        .as_ref()
        .unwrap()
        .files
        .staging
        .clone();
    fixture.receipt(&supervisor, "error", Some("newer rebuild failed"));
    assert_eq!(
        wait_for_diagnostic(&mut supervisor).message,
        "newer rebuild failed"
    );
    let deadline = Instant::now() + Duration::from_secs(2);
    while supervisor.pending_pack.is_some() {
        assert!(Instant::now() < deadline);
        assert!(supervisor.poll().unwrap().is_none());
    }
    wait_for_process_exit(&pid);
    assert!(supervisor.diagnostic_active);
    assert!(!staging.exists() && !supervisor.run_root.join("generation-2").exists());
    assert_old_runtime_responds(&mut supervisor, &session);
    supervisor.config.node_bin = PathBuf::from("node");
    fixture.success(&supervisor);
    assert_eq!(wait_for_pack(&mut supervisor).0, 3);
}

#[test]
#[cfg(unix)]
fn pack_deadline_reports_timeout_and_keeps_previous_generation() {
    let fixture = FakeWvProject::new();
    let (mut supervisor, _) = DevSupervisor::spawn(fixture.config()).unwrap();
    wait_for_pack(&mut supervisor);
    let session = supervisor.simulator().unwrap().session_id().to_owned();
    let (pid, _) = install_slow_packer(&fixture, &mut supervisor);
    // Start the deadline after the fixture's executable has entered its
    // wait loop, independently of process scheduling under parallel tests.
    supervisor.pending_pack.as_mut().unwrap().deadline =
        Instant::now() + Duration::from_millis(150);
    let diagnostic = wait_for_diagnostic(&mut supervisor);
    assert_eq!(diagnostic.code, "ERR_TIMEOUT");
    assert_eq!(diagnostic.phase, "pack");
    let deadline = Instant::now() + Duration::from_secs(2);
    while supervisor.pending_pack.is_some() {
        assert!(Instant::now() < deadline);
        assert!(supervisor.poll().unwrap().is_none());
    }
    wait_for_process_exit(&pid);
    assert_old_runtime_responds(&mut supervisor, &session);
    assert!(!supervisor.run_root.join("generation-2").exists());
}

#[test]
#[cfg(unix)]
fn style_reload_after_navigation_does_not_warn_about_available_startup_route() {
    for configured_route in ["pages/home/index", "/pages/home/index"] {
        let fixture = FakeWvProject::new();
        let initial_output = fixture.root.join("compiler-output");
        fs::create_dir_all(initial_output.join("pages/other")).unwrap();
        for extension in ["js", "json", "wxml", "wxss"] {
            fs::copy(
                initial_output.join(format!("pages/home/index.{extension}")),
                initial_output.join(format!("pages/other/index.{extension}")),
            )
            .unwrap();
        }
        let app_json = r#"{"pages":["pages/home/index","pages/other/index"]}"#;
        fs::write(initial_output.join("app.json"), app_json).unwrap();
        fs::write(&fixture.source_app_json, app_json).unwrap();
        let mut config = fixture.config();
        config.simulator.route = Some(configured_route.to_owned());
        let (mut supervisor, _) = DevSupervisor::spawn(config).unwrap();
        wait_for_pack(&mut supervisor);
        assert!(supervisor.take_route_warning().is_none());
        let simulator = supervisor.simulator_mut().unwrap();
        let session = simulator.session_id().to_owned();
        let response = simulator
            .dispatch_request(
                container_bridge::op::PAGE_PUSH,
                serde_json::json!({"path":"pages/other/index","data":{}}),
            )
            .unwrap();
        assert_eq!(response.messages[0].payload["ok"], true);
        assert_eq!(
            simulator.report("ready").route.as_deref(),
            Some("pages/other/index")
        );

        fs::write(
            fixture.dist.join("app.wxss"),
            "page { background: #123456; }",
        )
        .unwrap();
        fixture.success(&supervisor);
        assert_eq!(
            wait_for_pack(&mut supervisor),
            (2, Some(DevReloadKind::InPlace))
        );
        let simulator = supervisor.simulator().unwrap();
        assert_eq!(simulator.session_id(), session);
        assert_eq!(
            simulator.report("ready").route.as_deref(),
            Some("pages/other/index")
        );
        assert!(simulator
            .manifest()
            .routes
            .iter()
            .any(|route| route.path == "pages/home/index"));
        assert!(supervisor.take_route_warning().is_none());
        drop(supervisor);
        wait_for_process_exit(&fixture.pid);
    }
}

#[test]
#[cfg(unix)]
fn route_removal_keeps_pack_live_and_records_fallback_warning() {
    let fixture = FakeWvProject::new();
    let (mut supervisor, _) = DevSupervisor::spawn(fixture.config()).unwrap();
    wait_for_pack(&mut supervisor);
    assert_eq!(
        supervisor
            .simulator()
            .unwrap()
            .report("ready")
            .route
            .as_deref(),
        Some("pages/home/index")
    );

    // Keep the build valid while removing the currently visible route.
    // The manifest remains usable because the simulator falls back to the
    // first declared route, but the surface must expose why the route
    // changed so an HMR update cannot look like a silent navigation.
    let app_json = fixture.dist.join("app.json");
    let mut source = fs::read_to_string(&app_json).unwrap();
    source = source.replace("pages/home/index", "pages/other/index");
    fs::write(app_json, source).unwrap();
    fs::create_dir_all(fixture.dist.join("pages/other")).unwrap();
    for extension in ["js", "json", "wxml", "wxss"] {
        fs::copy(
            fixture.dist.join(format!("pages/home/index.{extension}")),
            fixture.dist.join(format!("pages/other/index.{extension}")),
        )
        .unwrap();
    }
    fixture.success(&supervisor);
    let (revision, reload) = wait_for_pack(&mut supervisor);
    assert_eq!(revision, 2);
    assert_eq!(reload, Some(DevReloadKind::Restart));
    assert_eq!(
        supervisor
            .simulator()
            .unwrap()
            .report("ready")
            .route
            .as_deref(),
        Some("pages/other/index")
    );

    let warning = supervisor
        .take_route_warning()
        .expect("route fallback warning");
    assert_eq!(warning.code, "ROUTE_FALLBACK");
    assert_eq!(warning.severity, "warning");
    assert!(warning.message.contains("pages/home/index"));
    assert!(warning.message.contains("pages/other/index"));
    assert!(supervisor.take_route_warning().is_none());
    drop(supervisor);
    wait_for_process_exit(&fixture.pid);
}

#[test]
#[cfg(unix)]
fn javascript_change_restarts_supervisor_session() {
    let fixture = FakeWvProject::new();
    let (mut supervisor, _) = DevSupervisor::spawn(fixture.config()).unwrap();
    wait_for_pack(&mut supervisor);
    let initial_session = supervisor
        .simulator()
        .expect("initial simulator")
        .session_id()
        .to_owned();

    // A script edit changes a module digest. The supervisor must classify
    // that generation as a restart so AppService state cannot leak across
    // JavaScript evaluation boundaries.
    let app_js = fixture.dist.join("app.js");
    let mut source = fs::read_to_string(&app_js).unwrap();
    source.push_str("\n// simulator restart smoke\n");
    fs::write(app_js, source).unwrap();
    fixture.success(&supervisor);
    let (revision, reload) = wait_for_pack(&mut supervisor);
    assert_eq!(revision, 2);
    assert_eq!(reload, Some(DevReloadKind::Restart));
    let reloaded_session = supervisor
        .simulator()
        .expect("reloaded simulator")
        .session_id();
    assert_ne!(reloaded_session, initial_session);
    assert!(reloaded_session.ends_with("-reload-1"));
    drop(supervisor);
    wait_for_process_exit(&fixture.pid);
}

#[test]
#[cfg(unix)]
fn native_device_consumer_builds_without_executing_a_local_appservice() {
    let fixture = FakeWvProject::new();
    fs::write(
        fixture.root.join("compiler-output/app.js"),
        "App({onLaunch(){throw new Error('device code must not execute on the build computer')}});",
    )
    .unwrap();
    let mut config = fixture.config();
    config.pack_consumer = DevPackConsumer::ExternalDevice;
    let (mut supervisor, _) = DevSupervisor::spawn(config).unwrap();
    let first = wait_for_portable(&mut supervisor);
    assert_eq!(first.revision, 1);
    assert!(supervisor.simulator().is_none());
    assert!(supervisor.check_portable_publication(&first).authorized);
    assert!(supervisor.pump_runtime(1_000_000).unwrap().is_none());
    fixture.receipt(&supervisor, "error", Some("device build failure"));
    assert_eq!(wait_for_diagnostic(&mut supervisor).code, "BUILD_FAILED");
    assert_eq!(
        supervisor.portable_pack().unwrap().manifest_sha256,
        first.manifest_sha256
    );
    assert!(!supervisor.check_portable_publication(&first).authorized);
    assert!(first.pack_directory.join("manifest.json").is_file());
    drop(supervisor);
    wait_for_process_exit(&fixture.pid);
}

#[test]
#[cfg(unix)]
fn browser_pack_consumer_never_executes_appservice_and_keeps_failed_build_separate() {
    let fixture = FakeWvProject::new();
    fs::write(
        fixture.root.join("compiler-output/app.js"),
        "App({onLaunch(){throw new Error('native AppService must not run')}});",
    )
    .unwrap();
    let mut config = fixture.config();
    config.pack_consumer = DevPackConsumer::BrowserWorker;
    let (mut supervisor, _) = DevSupervisor::spawn(config).unwrap();
    let first = wait_for_portable(&mut supervisor);
    assert_eq!(first.revision, 1);
    assert_eq!(first.selected_route.as_deref(), Some("pages/home/index"));
    assert_eq!(first.routes, vec!["pages/home/index".to_owned()]);
    assert!(supervisor.simulator().is_none());
    assert!(supervisor.pump_runtime(1_000_000).unwrap().is_none());
    let manifest_bytes = fs::read(first.pack_directory.join("manifest.json")).unwrap();
    assert_eq!(
        first.manifest_sha256,
        container_ir::hex_digest(&manifest_bytes)
    );
    let metadata = serde_json::to_value(&first).unwrap();
    for name in [
        "runtimeReady",
        "lifecycleState",
        "traceCount",
        "gpuStatus",
        "inputEnabled",
    ] {
        assert!(
            metadata.get(name).is_none(),
            "portable validation must not invent {name}"
        );
    }
    fixture.receipt(&supervisor, "error", Some("intentional compiler error"));
    let diagnostic = wait_for_diagnostic(&mut supervisor);
    assert_eq!(diagnostic.code, "BUILD_FAILED");
    assert_eq!(
        supervisor.portable_pack().unwrap().manifest_sha256,
        first.manifest_sha256
    );
    assert!(first.pack_directory.join("manifest.json").is_file());
    assert!(supervisor.simulator().is_none());
    drop(supervisor);
    wait_for_process_exit(&fixture.pid);
}

#[test]
#[cfg(unix)]
fn browser_pack_consumer_rejects_v8_before_spawning_any_watcher() {
    let fixture = FakeWvProject::new();
    let mut config = fixture.config();
    config.pack_consumer = DevPackConsumer::BrowserWorker;
    config.engine = EngineKind::V8;
    let error = DevSupervisor::spawn(config).unwrap_err();
    assert!(matches!(error, DevError::BrowserEngineUnavailable));
    assert!(error.to_string().starts_with("ERR_ENGINE:"));
    assert!(!fixture.pid.exists());
    assert!(!fixture.output.exists());
}

#[test]
#[cfg(unix)]
fn browser_pack_consumer_recovers_overlay_without_creating_another_generation() {
    let fixture = FakeWvProject::new();
    let mut config = fixture.config();
    config.pack_consumer = DevPackConsumer::BrowserWorker;
    let (mut supervisor, _) = DevSupervisor::spawn(config).unwrap();
    let first = wait_for_portable(&mut supervisor);
    fixture.receipt(&supervisor, "error", Some("temporary watch error"));
    wait_for_diagnostic(&mut supervisor);
    fixture.success(&supervisor);
    let recovered = wait_for_portable(&mut supervisor);
    assert_eq!(recovered.revision, first.revision);
    assert_eq!(recovered.pack_directory, first.pack_directory);
    assert_eq!(recovered.manifest_sha256, first.manifest_sha256);
    assert_ne!(recovered.publication_token, first.publication_token);
    assert!(!supervisor.check_portable_publication(&first).authorized);
    assert!(supervisor.check_portable_publication(&recovered).authorized);
    assert!(!supervisor.run_root.join("generation-2").exists());
    assert!(supervisor.simulator().is_none());
    drop(supervisor);
    wait_for_process_exit(&fixture.pid);
}

#[test]
#[cfg(unix)]
fn browser_pack_validator_rejects_corrupt_blob_and_warns_about_requested_route() {
    let fixture = FakeWvProject::new();
    let mut config = fixture.config();
    config.pack_consumer = DevPackConsumer::BrowserWorker;
    config.simulator.route = Some("/pages/missing/index".into());
    let (mut supervisor, _) = DevSupervisor::spawn(config).unwrap();
    let first = wait_for_portable(&mut supervisor);
    let warning = supervisor
        .take_route_warning()
        .expect("missing route warning");
    assert_eq!(warning.code, "ROUTE_FALLBACK");
    assert_eq!(warning.severity, "warning");
    assert_eq!(first.selected_route.as_deref(), Some("pages/home/index"));
    let candidate = fixture.root.join("corrupt-portable-candidate");
    copy_tree(&first.pack_directory, &candidate).unwrap();
    let blob = fs::read_dir(candidate.join("blobs/sha256"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    fs::write(blob, b"corrupt content").unwrap();
    let error = portable_pack_report(
        &candidate,
        &fixture.root.join("unpublished"),
        2,
        None,
        first.publication_token.clone(),
    )
    .expect_err("corrupt blob cannot authorize a portable generation");
    assert!(matches!(error, SimulatorError::BlobDigest { .. }));
    assert_eq!(
        supervisor.portable_pack().unwrap().manifest_sha256,
        first.manifest_sha256
    );
    assert!(!fixture.root.join("unpublished").exists());
    assert!(supervisor.simulator().is_none());
    drop(supervisor);
    wait_for_process_exit(&fixture.pid);
}

#[test]
#[cfg(unix)]
fn browser_portable_publication_tokens_expire_after_new_pack_or_shutdown() {
    let fixture = FakeWvProject::new();
    let mut config = fixture.config();
    config.pack_consumer = DevPackConsumer::BrowserWorker;
    let (mut supervisor, _) = DevSupervisor::spawn(config).unwrap();
    let first = wait_for_portable(&mut supervisor);
    assert!(supervisor.check_portable_publication(&first).authorized);
    fs::write(
        fixture.dist.join("app.wxss"),
        "page { background: #012345; }",
    )
    .unwrap();
    fixture.success(&supervisor);
    let second = wait_for_portable(&mut supervisor);
    assert_eq!(second.revision, 2);
    assert_ne!(first.manifest_sha256, second.manifest_sha256);
    assert!(!supervisor.check_portable_publication(&first).authorized);
    assert!(supervisor.check_portable_publication(&second).authorized);
    assert!(first.pack_directory.join("manifest.json").is_file());
    assert!(second.pack_directory.join("manifest.json").is_file());
    supervisor.shutdown();
    assert!(!supervisor.check_portable_publication(&second).authorized);
    assert!(second.pack_directory.join("manifest.json").is_file());
    wait_for_process_exit(&fixture.pid);
}

#[test]
#[cfg(unix)]
fn late_browser_site_cannot_overwrite_new_source_diagnostic_or_reuse_recovery_token() {
    let fixture = FakeWvProject::new();
    let mut config = fixture.config();
    config.pack_consumer = DevPackConsumer::BrowserWorker;
    let (mut supervisor, _) = DevSupervisor::spawn(config).unwrap();
    let first = wait_for_portable(&mut supervisor);
    let late_site_completion = first.clone();
    assert!(
        supervisor
            .check_portable_publication(&late_site_completion)
            .authorized
    );

    // A receipt has arrived but the debounced supervisor poll has not run.
    // The completion guard must fail closed without consuming that receipt
    // or losing the last valid pack that an existing Worker may still run.
    fixture.receipt(&supervisor, "building", None);
    assert!(
        !supervisor
            .check_portable_publication(&late_site_completion)
            .authorized
    );
    assert_eq!(supervisor.portable_pack().unwrap(), &first);
    assert!(supervisor.poll_compiler_inputs(true).is_none());
    assert!(
        !supervisor
            .check_portable_publication(&late_site_completion)
            .authorized
    );
    assert_eq!(supervisor.portable_pack().unwrap(), &first);

    fixture.receipt(&supervisor, "error", Some("newer source failed"));
    let diagnostic = wait_for_diagnostic(&mut supervisor);
    assert_eq!(diagnostic.code, "BUILD_FAILED");
    assert!(supervisor.diagnostic_active);
    let diagnostic_observation = supervisor.portable_freshness.source_revision;
    assert!(
        !supervisor
            .check_portable_publication(&late_site_completion)
            .authorized
    );
    assert!(
        supervisor.diagnostic_active,
        "late site completion cannot clear the overlay"
    );
    assert_eq!(
        supervisor.portable_freshness.source_revision,
        diagnostic_observation
    );
    assert_eq!(
        supervisor.portable_pack().unwrap().pack_directory,
        first.pack_directory
    );
    assert_eq!(
        supervisor.portable_pack().unwrap().manifest_sha256,
        first.manifest_sha256
    );
    assert!(first.pack_directory.join("manifest.json").is_file());

    // Success for identical bytes renews authorization without a new pack
    // generation. Only this success clears the newer error; the original
    // asynchronous site completion remains permanently unauthorized.
    fixture.success(&supervisor);
    let recovered = wait_for_portable(&mut supervisor);
    assert_eq!(recovered.revision, first.revision);
    assert_eq!(recovered.pack_directory, first.pack_directory);
    assert_eq!(recovered.manifest_sha256, first.manifest_sha256);
    assert_ne!(recovered.publication_token, first.publication_token);
    assert!(recovered.publication_token.source_revision > first.publication_token.source_revision);
    assert!(
        recovered.publication_token.compiler_receipt_sequence
            > first.publication_token.compiler_receipt_sequence
    );
    assert!(!supervisor.diagnostic_active);
    assert!(
        !supervisor
            .check_portable_publication(&late_site_completion)
            .authorized
    );
    assert!(supervisor.check_portable_publication(&recovered).authorized);
    assert!(supervisor.simulator().is_none());
    assert!(!supervisor.run_root.join("generation-2").exists());
    drop(supervisor);
    wait_for_process_exit(&fixture.pid);
}

#[test]
#[cfg(unix)]
fn renderer_only_config_reloads_without_another_raw_build() {
    use container_ir::RendererProfile;

    let fixture = FakeWvProject::new();
    let file = fixture.project.join("container.config.json");
    fs::write(&file, r#"{"renderer":{"default":"webview"}}"#).unwrap();
    let mut config = fixture.config();
    config.pack_consumer = DevPackConsumer::BrowserWorker;
    let (mut supervisor, _) = DevSupervisor::spawn(config).unwrap();
    let profile = |report: &PortablePackReport| {
        let bytes = fs::read(report.pack_directory.join("manifest.json")).unwrap();
        let manifest: ContainerManifestV1 = serde_json::from_slice(&bytes).unwrap();
        manifest.renderer_profile_for_route("pages/home/index")
    };

    let first = wait_for_portable(&mut supervisor);
    assert_eq!(profile(&first), RendererProfile::WebView);
    let receipt = supervisor.last_receipt_sequence;
    fs::write(&file, r#"{"renderer":{"default":"invalid"}}"#).unwrap();
    let error = wait_for_diagnostic(&mut supervisor);
    assert_eq!(error.phase, "pack");
    assert_eq!(supervisor.portable_pack(), Some(&first));

    fs::write(&file, r#"{"renderer":{"default":"skia"}}"#).unwrap();
    let updated = wait_for_portable(&mut supervisor);
    assert_eq!(profile(&updated), RendererProfile::Skia);
    assert_eq!(supervisor.last_receipt_sequence, receipt);
    assert!(supervisor.check_portable_publication(&updated).authorized);
}

#[test]
#[cfg(unix)]
fn browser_publication_barrier_observes_modern_edits_inside_watch_debounce() {
    let fixture = FakeWvProject::new();
    fs::write(fixture.project.join("container.config.json"), "{}").unwrap();
    let mut config = fixture.config();
    config.pack_consumer = DevPackConsumer::BrowserWorker;
    let (mut supervisor, _) = DevSupervisor::spawn(config).unwrap();
    let first = wait_for_portable(&mut supervisor);
    assert!(supervisor.check_portable_publication(&first).authorized);
    let receipt = supervisor.last_receipt_sequence;
    supervisor.config.poll_interval = Duration::from_secs(3600);
    supervisor.last_compiler_poll = Some(Instant::now());
    supervisor.last_modern_poll = Instant::now();
    fs::write(
        fixture.project.join("container.config.json"),
        r#"{"view":{}}"#,
    )
    .unwrap();
    assert!(supervisor.poll().unwrap().is_none());
    assert!(
        supervisor.portable_publication_matches(&first),
        "ordinary poll is debounced"
    );
    let check = supervisor.check_portable_publication(&first);
    assert!(!check.authorized);
    assert!(check.events.is_empty());
    assert_eq!(
        supervisor.last_receipt_sequence, receipt,
        "modern edits need no raw receipt"
    );
    assert!(supervisor.pending_snapshot.is_some());
    assert_eq!(supervisor.portable_pack(), Some(&first));
    assert!(supervisor.simulator().is_none());
    // Restoring bytes cannot restore the old publication observation.
    fs::write(fixture.project.join("container.config.json"), "{}").unwrap();
    assert!(!supervisor.check_portable_publication(&first).authorized);
    drop(supervisor);
    wait_for_process_exit(&fixture.pid);
}

#[test]
#[cfg(unix)]
fn browser_publication_barrier_returns_new_source_errors_without_touching_last_pack() {
    let fixture = FakeWvProject::new();
    let mut config = fixture.config();
    config.pack_consumer = DevPackConsumer::BrowserWorker;
    let (mut supervisor, _) = DevSupervisor::spawn(config).unwrap();
    let first = wait_for_portable(&mut supervisor);
    supervisor.config.poll_interval = Duration::from_secs(3600);
    supervisor.last_compiler_poll = Some(Instant::now());
    supervisor.last_modern_poll = Instant::now();
    fs::write(
        resolve_source_app_json(&fixture.project),
        "invalid source app config",
    )
    .unwrap();
    let check = supervisor.check_portable_publication(&first);
    assert!(!check.authorized);
    assert!(
        matches!(&check.events[..], [DevEvent::Diagnostic(diagnostic)]
            if diagnostic.code == "BUILD_FAILED" && diagnostic.file.is_some())
    );
    assert!(supervisor.diagnostic_active);
    assert_eq!(supervisor.portable_pack(), Some(&first));
    assert!(first.pack_directory.join("manifest.json").is_file());
    assert!(supervisor.simulator().is_none());
    drop(supervisor);
    wait_for_process_exit(&fixture.pid);
}

#[test]
#[cfg(unix)]
fn browser_publication_barrier_waits_for_receipt_after_valid_raw_source_edit() {
    let fixture = FakeWvProject::new();
    let mut config = fixture.config();
    config.pack_consumer = DevPackConsumer::BrowserWorker;
    let (mut supervisor, _) = DevSupervisor::spawn(config).unwrap();
    let first = wait_for_portable(&mut supervisor);
    assert!(supervisor.check_portable_publication(&first).authorized);
    let path = resolve_source_app_json(&fixture.project);
    let original = fs::read(&path).unwrap();
    let mut changed: serde_json::Value = serde_json::from_slice(&original).unwrap();
    changed["debug"] = serde_json::json!(true);
    supervisor.config.poll_interval = Duration::from_secs(3600);
    supervisor.last_compiler_poll = Some(Instant::now());
    supervisor.last_modern_poll = Instant::now();
    fs::write(&path, serde_json::to_vec(&changed).unwrap()).unwrap();
    assert!(supervisor.poll().unwrap().is_none());
    let check = supervisor.check_portable_publication(&first);
    assert!(!check.authorized);
    assert!(
        check.events.is_empty(),
        "valid raw edits await the compiler, not a fabricated error"
    );
    assert!(!supervisor.raw_build_ready);
    assert!(
        supervisor.pending_snapshot.is_none(),
        "old raw output cannot repackage the source edit"
    );
    assert!(supervisor.pending_pack.is_none());
    assert_eq!(supervisor.portable_pack(), Some(&first));
    fs::write(path, original).unwrap();
    assert!(!supervisor.check_portable_publication(&first).authorized);
    supervisor.config.poll_interval = fixture.config().poll_interval;
    fixture.success(&supervisor);
    let recovered = wait_for_portable(&mut supervisor);
    assert_eq!(first.pack_directory, recovered.pack_directory);
    assert_ne!(first.publication_token, recovered.publication_token);
    assert!(supervisor.check_portable_publication(&recovered).authorized);
    assert!(!supervisor.check_portable_publication(&first).authorized);
    drop(supervisor);
    wait_for_process_exit(&fixture.pid);
}
#[cfg(unix)]
fn browser_preparation_input(path: PathBuf) -> BrowserRuntimePreparation {
    use crate::browser_dev_runtime_receipt::{ProducerExpected, RuntimeBundleRenderer};
    BrowserRuntimePreparation {
        producer_directory: path,
        expected: ProducerExpected {
            report_sha256: "a".repeat(64),
            source_commit: "b".repeat(40),
            source_sha256: "c".repeat(64),
            renderer: RuntimeBundleRenderer::Software,
        },
    }
}

#[test]
#[cfg(unix)]
fn browser_runtime_preparation_rejects_wrong_consumer_before_watcher() {
    let fixture = FakeWvProject::new();
    let mut config = fixture.config();
    config.browser_runtime = Some(browser_preparation_input(fixture.root.join("producer")));
    assert!(matches!(
        DevSupervisor::spawn(config),
        Err(DevError::BrowserRuntime(_))
    ));
    assert!(!fixture.pid.exists());
    assert!(!fixture.output.exists());
}

#[test]
#[cfg(unix)]
fn browser_runtime_preparation_failure_retains_owner_and_pack_consumer() {
    let fixture = FakeWvProject::new();
    let mut config = fixture.config();
    config.pack_consumer = DevPackConsumer::BrowserWorker;
    let producer = fixture.root.join("producer");
    fs::create_dir(&producer).unwrap();
    fs::write(producer.join("build-report.json"), b"{}").unwrap();
    config.browser_runtime = Some(browser_preparation_input(
        fs::canonicalize(&producer).unwrap(),
    ));
    let (mut supervisor, _) = DevSupervisor::spawn(config).unwrap();
    let root = supervisor.run_root.join("browser-artifacts");
    assert!(!root.exists(), "spawn owns metadata; first poll owns files");
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        match supervisor.poll().unwrap() {
            Some(DevEvent::Diagnostic(d)) if d.phase == "browser-runtime" => {
                assert_eq!(d.code, "ERR_BROWSER_DEV_ARTIFACT");
                break;
            }
            Some(DevEvent::BrowserRuntimePrepared { .. }) => {
                panic!("invalid producer accepted")
            }
            _ => {}
        }
        assert!(Instant::now() < deadline, "missing runtime failure");
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(root.join("producer/build-report.json").is_file());
    assert!(root.join("tools").is_dir());
    assert!(supervisor.simulator().is_none());
    assert!(supervisor.browser_runtime().is_none());
    // The independent app pack remains available even when runtime
    // preparation fails; a second poll of the failed lane is quiet.
    if supervisor.portable_pack().is_none() {
        wait_for_portable(&mut supervisor);
    }
    assert!(supervisor.portable_pack().is_some());
    assert!(supervisor.try_shutdown().unwrap());
    assert!(!root.exists());
    assert_eq!(fs::read(producer.join("build-report.json")).unwrap(), b"{}");
    assert!(supervisor.try_shutdown().unwrap());
    wait_for_process_exit(&fixture.pid);
}

#[test]
#[cfg(unix)]
fn browser_runtime_preparation_shutdown_before_first_poll_creates_no_files() {
    let fixture = FakeWvProject::new();
    let mut config = fixture.config();
    config.pack_consumer = DevPackConsumer::BrowserWorker;
    let producer = fixture.root.join("producer");
    fs::create_dir(&producer).unwrap();
    config.browser_runtime = Some(browser_preparation_input(
        fs::canonicalize(producer).unwrap(),
    ));
    let (mut supervisor, _) = DevSupervisor::spawn(config).unwrap();
    let root = supervisor.run_root.join("browser-artifacts");
    assert!(supervisor.try_shutdown().unwrap());
    assert!(!root.exists());
    assert!(supervisor.poll().unwrap().is_none());
    assert!(supervisor
        .browser_runtime_resource("runtime-config.json")
        .unwrap()
        .is_none());
}

#[test]
#[cfg(unix)]
#[ignore = "requires independently pinned real Worker producer and Node; static consumer only"]
fn browser_runtime_preparation_real_producer_static_only() {
    use crate::browser_dev_runtime_receipt::{ProducerExpected, RuntimeBundleRenderer};
    let required = |name| {
        std::env::var(format!("WEAPP_CONTAINER_RETAINED_RUNTIME_{name}"))
            .unwrap_or_else(|_| panic!("required independent input {name}"))
    };
    let renderer = match required("RENDERER").as_str() {
        "software" => RuntimeBundleRenderer::Software,
        "canvaskit" => RuntimeBundleRenderer::Canvaskit,
        _ => panic!("invalid independent renderer"),
    };
    assert!(!required("PIN_AUTHORITY").is_empty());
    let producer = fs::canonicalize(required("BUILD_SITE")).unwrap();
    let expected = ProducerExpected {
        report_sha256: required("REPORT_SHA256"),
        source_commit: required("SOURCE_COMMIT"),
        source_sha256: required("SOURCE_SHA256"),
        renderer,
    };
    let original = fs::read(producer.join("build-report.json")).unwrap();
    assert_eq!(container_ir::hex_digest(&original), expected.report_sha256);
    let fixture = FakeWvProject::new();
    let mut config = fixture.config();
    config.node_bin = PathBuf::from(required("NODE_BIN"));
    config.pack_consumer = DevPackConsumer::BrowserWorker;
    config.browser_runtime = Some(BrowserRuntimePreparation {
        producer_directory: producer.clone(),
        expected: expected.clone(),
    });
    let (mut supervisor, _) = DevSupervisor::spawn(config).unwrap();
    let root = supervisor.run_root.join("browser-artifacts");
    let deadline = Instant::now() + Duration::from_secs(60);
    let report = loop {
        match supervisor.poll().unwrap() {
            Some(DevEvent::BrowserRuntimePrepared { report }) => break report,
            Some(DevEvent::Diagnostic(d)) if d.phase == "browser-runtime" => {
                panic!("{}", d.message)
            }
            _ => {}
        }
        assert!(
            Instant::now() < deadline,
            "static runtime preparation timed out"
        );
        std::thread::sleep(Duration::from_millis(10));
    };
    assert_eq!(report.pins.producer_report_sha256, expected.report_sha256);
    assert_eq!(report.pins.source_commit, expected.source_commit);
    assert_eq!(report.pins.source_inventory_sha256, expected.source_sha256);
    assert!(!report.runtime_ready && !report.presented_ready);
    assert!(supervisor.browser_runtime().is_some());
    assert!(supervisor.simulator().is_none());
    assert!(supervisor
        .browser_runtime_resource("source/Cargo.toml")
        .unwrap()
        .is_none());
    assert!(supervisor
        .browser_runtime_resource("build-report.json")
        .unwrap()
        .is_none());
    let mut bodies = Vec::new();
    for _ in 0..64 {
        bodies.push(
            supervisor
                .browser_runtime_resource("runtime-config.json")
                .unwrap()
                .unwrap(),
        );
    }
    assert_eq!(bodies[0].bytes().as_ptr(), bodies[1].bytes().as_ptr());
    assert!(supervisor
        .browser_runtime_resource("runtime-config.json")
        .is_err());
    bodies.pop();
    bodies.push(
        supervisor
            .browser_runtime_resource("runtime-config.json")
            .unwrap()
            .unwrap(),
    );
    assert!(!supervisor.try_shutdown().unwrap());
    assert!(root.join("producer").is_dir());
    assert!(root.join("tools").is_dir());
    assert!(root.join("retain-runtime/output").is_dir());
    assert!(supervisor.browser_runtime().is_none());
    assert!(supervisor.poll().unwrap().is_none());
    let body_hash = container_ir::hex_digest(bodies[0].bytes());
    drop(bodies);
    assert!(supervisor.try_shutdown().unwrap());
    assert!(!root.exists());
    assert_eq!(
        fs::read(producer.join("build-report.json")).unwrap(),
        original
    );
    assert!(supervisor.try_shutdown().unwrap());
    eprintln!(
        "{}",
        serde_json::json!({"schemaVersion":1,"scope":"actual-dev-supervisor-static-runtime-preparation", "report":report,"bodySha256":body_hash,"borrowerCount":64,"sameOriginalBodyPointer":true,"cleanupBlockedBeforeBorrowersDropped":true,"ownedRootAbsentAfterRetry":!root.exists(),"producerUnchanged":true,"workerExecuted":false,"browserExecuted":false,"gpu":"unknown"})
    );
}
#[test]
#[cfg(unix)]
fn browser_runtime_preparation_rejects_overlapping_producer_before_watcher_or_output() {
    let fixture = FakeWvProject::new();
    let mut config = fixture.config();
    config.pack_consumer = DevPackConsumer::BrowserWorker;
    config.browser_runtime = Some(browser_preparation_input(
        fs::canonicalize(&fixture.project).unwrap(),
    ));
    let source = fs::read(&fixture.source_app_json).unwrap();
    assert!(matches!(
        DevSupervisor::spawn(config),
        Err(DevError::BrowserRuntime(_))
    ));
    assert!(!fixture.pid.exists());
    assert!(!fixture.output.exists());
    assert_eq!(fs::read(&fixture.source_app_json).unwrap(), source);
}
