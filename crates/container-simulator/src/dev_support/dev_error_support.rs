#[derive(Debug, thiserror::Error)]
pub enum DevError {
    #[error("project path is not a directory: {0}")]
    InvalidProject(PathBuf),
    #[error("I/O while starting development build: {0}")]
    Io(#[from] io::Error),
    #[error("development build exited unsuccessfully: {0}")]
    BuildExit(ExitStatus),
    #[error("simulator: {0}")]
    Simulator(#[from] SimulatorError),
    #[error("no workspace root contains tools/container-manifest/bin/container-pack.mjs")]
    PackerNotFound,
    #[error("development output directory must be separate from the watch output: {0}")]
    InvalidOutputDir(PathBuf),
    #[error("development supervisor has already shut down")]
    Shutdown,
    #[error(
        "ERR_ENGINE: the browser Worker pack consumer only accepts QuickJS; no watcher was started"
    )]
    BrowserEngineUnavailable,
    #[error("ERR_BROWSER_DEV_ARTIFACT: {0}")]
    BrowserRuntime(String),
}

/// Select the owner of application execution. The browser consumer performs
/// build/pack validation only; its eventual Worker owns the sole AppService.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DevPackConsumer {
    #[default]
    LocalRuntime,
    BrowserWorker,
    /// Validated packs are consumed by native device sessions. The supervisor
    /// owns the single compiler pipeline, never an extra AppService.
    ExternalDevice,
}

impl DevPackConsumer {
    fn is_external(self) -> bool {
        self != Self::LocalRuntime
    }
}

#[derive(Clone, Debug)]
pub struct DevConfig {
    pub project: PathBuf,
    pub wv_bin: PathBuf,
    pub node_bin: PathBuf,
    /// Tool checkout containing the packer and pinned compiler. Relative
    /// overrides are resolved against the launch directory. When omitted,
    /// discovery checks the launch checkout, executable ancestry, then the
    /// application project's ancestry.
    pub workspace_root: Option<PathBuf>,
    /// Explicit installed resources, with no source-checkout discovery.
    pub toolchain: Option<crate::development_toolchain::DevelopmentToolchain>,
    /// Explicit compiler identity claim recorded in every portable manifest.
    /// When omitted or blank, each successful receipt supplies its effective
    /// compiler identity; legacy receipts remain explicitly `unknown`.
    pub compiler_commit: Option<String>,
    pub output_dir: PathBuf,
    pub engine: EngineKind,
    pub pack_consumer: DevPackConsumer,
    /// Opt-in static runtime preparation for BrowserWorker embedders. No HTTP,
    /// Worker execution or presentation is enabled by this setting.
    pub browser_runtime: Option<BrowserRuntimePreparation>,
    /// Explicit owned watch/pack pipeline for browser embedders. This still
    /// enables neither a browser site nor Worker execution. Requires the fixed
    /// vendor compiler, a prepared runtime and a raw-only project.
    pub managed_browser_sources: bool,
    /// Admit consuming stage jobs in the SAME artifact ledger. Requires the
    /// managed fixed compiler/source pipeline. This grants no HTTP URL,
    /// Worker startup, publication or presentation authority.
    pub managed_browser_stages: bool,
    pub simulator: SimulatorConfig,
    /// Development history budget. `Full` is available for an explicit
    /// evidence capture; the default is bounded for long-running sessions.
    pub trace_retention: TraceRetention,
    pub poll_interval: Duration,
    /// Absolute budget for one pack subprocess, independently of surface I/O.
    pub pack_timeout: Duration,
}

impl DevConfig {
    pub fn new(project: impl AsRef<Path>, simulator: SimulatorConfig) -> Self {
        let project = project.as_ref().to_path_buf();
        Self {
            output_dir: project.join(".weapp-container").join("dev"),
            project,
            wv_bin: PathBuf::from("wv"),
            node_bin: PathBuf::from("node"),
            workspace_root: None,
            toolchain: None,
            compiler_commit: None,
            engine: simulator.engine,
            pack_consumer: DevPackConsumer::LocalRuntime,
            browser_runtime: None,
            managed_browser_sources: false,
            managed_browser_stages: false,
            simulator,
            trace_retention: TraceRetention::development(),
            poll_interval: Duration::from_millis(150),
            pack_timeout: Duration::from_secs(120),
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct DevDiagnostic {
    pub schema_version: u32,
    pub revision: u64,
    pub phase: String,
    pub severity: String,
    pub code: String,
    pub file: Option<String>,
    pub message: String,
    pub stack: Option<String>,
    #[serde(rename = "timestamp")]
    pub timestamp_ms: u128,
}

impl DevDiagnostic {
    fn new(revision: u64, phase: &str, code: &str, message: impl Into<String>) -> Self {
        Self {
            schema_version: 1,
            revision,
            phase: phase.to_owned(),
            severity: "error".to_owned(),
            code: code.to_owned(),
            file: None,
            message: message.into(),
            stack: None,
            timestamp_ms: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis(),
        }
    }
}

/// A verified portable build, not a runtime-readiness or presentation receipt.
/// The path is immutable within this supervisor's uniquely owned run namespace.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PortablePackReport {
    pub schema_version: u32,
    pub revision: u64,
    pub pack_directory: PathBuf,
    pub manifest_sha256: String,
    pub integrity_root: String,
    pub compiler_commit: String,
    pub routes: Vec<String>,
    pub requested_route: Option<String>,
    pub selected_route: Option<String>,
    /// Authorization to publish a site built from this pack. Pack bytes may
    /// stay valid while a newer source observation invalidates this token.
    pub publication_token: PortablePublicationToken,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PortablePublicationToken {
    pub source_revision: u64,
    pub compiler_receipt_sequence: u64,
}

/// Publication authority after an immediate source observation. Callers must
/// publish every returned diagnostic before considering a site replacement.
/// This is a point-in-time barrier, not a filesystem lock or runtime receipt.
#[derive(Debug)]
pub struct PortablePublicationCheck {
    pub authorized: bool,
    pub events: Vec<DevEvent>,
}

#[derive(Debug, Default)]
struct PortablePublicationFreshness {
    source_revision: u64,
    exhausted: bool,
}

impl PortablePublicationFreshness {
    fn invalidate(&mut self) {
        if let Some(next) = self.source_revision.checked_add(1) {
            self.source_revision = next;
        } else {
            // Never reuse an old token even at counter exhaustion.
            self.exhausted = true;
        }
    }

    fn token(&self, compiler_receipt_sequence: u64) -> PortablePublicationToken {
        PortablePublicationToken {
            source_revision: self.source_revision,
            compiler_receipt_sequence,
        }
    }
}

#[derive(Debug)]
pub enum DevEvent {
    BuildStarted,
    PackReady {
        revision: u64,
        reload: Option<DevReloadKind>,
        report: SimulatorReport,
    },
    /// Only validates a new pack. A browser build coordinator must separately
    /// stage assets, publish its generation, and observe real Worker startup.
    PortableReady {
        revision: u64,
        report: PortablePackReport,
    },
    /// An independently pinned static runtime has been retained. This is not
    /// a runtime-ready, staged application, or presented-frame notification.
    BrowserRuntimePrepared {
        report: BrowserRuntimePrepared,
    },
    RuntimeUpdated {
        revision: u64,
        batch: BridgeBatch,
        report: SimulatorReport,
    },
    Diagnostic(DevDiagnostic),
    Exited(ExitStatus),
}

// A supervisor can be embedded more than once in the same process (for
// example, a test runner may host a Web and a desktop surface side by side).
// Process id + revision alone is not unique in that case, so use a process
// local sequence when naming staging, run and input snapshot directories.
// Compiler/source preparation lives outside the watched project; atomic
// pack publication remains on the configured output filesystem.
static NEXT_SNAPSHOT_ID: AtomicU64 = AtomicU64::new(1);

#[derive(Debug)]
struct BuildOutput {
    line: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BuildReceipt {
    protocol_version: String,
    session_id: String,
    sequence: u64,
    kind: ReceiptKind,
    snapshot: Option<String>,
    #[serde(default, deserialize_with = "deserialize_compiler_commit")]
    compiler_commit: Option<String>,
    message: Option<String>,
}

fn deserialize_compiler_commit<'de, D>(deserializer: D) -> Result<Option<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let commit = String::deserialize(deserializer)?;
    if !matches!(commit.len(), 40 | 64)
        || !commit
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        return Err(serde::de::Error::custom(
            "receipt compilerCommit must be 40 or 64 lowercase hexadecimal characters",
        ));
    }
    Ok(Some(commit))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "lowercase")]
enum ReceiptKind {
    Building,
    Success,
    Error,
}

#[derive(Clone, Debug)]
struct ReadySnapshot {
    sequence: u64,
    path: PathBuf,
    compiler_commit: String,
    ready_at: Instant,
    // The latest raw compiler generation also owns this directory. Modern
    // source-only changes may therefore repack it without asking wv to emit
    // another build or reading its mutable output tree.
    _owner: Arc<SnapshotOwner>,
}

#[derive(Debug)]
struct SnapshotOwner(PathBuf);

impl Drop for SnapshotOwner {
    fn drop(&mut self) {
        remove_owned_directory(&self.0);
    }
}

#[derive(Debug)]
struct PreparationOwner {
    path: PathBuf,
    active: bool,
    preserve_on_drop: bool,
}

impl PreparationOwner {
    fn new(path: PathBuf) -> Self {
        Self {
            path,
            active: true,
            preserve_on_drop: false,
        }
    }

    fn try_release(&mut self) -> io::Result<()> {
        if self.active {
            match fs::remove_dir_all(&self.path) {
                Ok(()) => self.active = false,
                Err(error) if error.kind() == io::ErrorKind::NotFound => self.active = false,
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }

    fn release(&mut self) {
        if std::mem::replace(&mut self.active, false) {
            remove_owned_directory(&self.path);
        }
    }
}

impl Drop for PreparationOwner {
    fn drop(&mut self) {
        if self.active && self.preserve_on_drop {
            eprintln!(
                "weapp-simulator: managed watcher cleanup incomplete; retaining {}",
                self.path.display()
            );
        } else {
            self.release();
        }
    }
}

/// Owns preparation files on every early return, including spawn failures.
#[derive(Debug)]
struct PackFiles {
    snapshot: ReadySnapshot,
    staging: PathBuf,
    project_snapshot: Option<PathBuf>,
}

impl Drop for PackFiles {
    fn drop(&mut self) {
        remove_owned_directory(&self.staging);
        if let Some(project) = &self.project_snapshot {
            remove_owned_directory(project);
        }
    }
}

#[derive(Debug)]
struct PendingPack {
    child: OwnedProcess,
    files: PackFiles,
    generation: PathBuf,
    fingerprint: u64,
    revision: u64,
    deadline: Instant,
    obsolete: bool,
    modern_inputs: Option<u64>,
}

#[derive(Debug)]
struct AcceptedPackInputs {
    dependencies: BTreeSet<PathBuf>,
    modern_inputs: Option<u64>,
    build_identity: (u64, String),
    raw_source_inputs: Option<BTreeMap<PathBuf, u64>>,
}

#[derive(Debug)]
struct DeferredBrowserPack {
    generation: PathBuf,
    revision: u64,
    reload: Option<DevReloadKind>,
    previous_route: Option<String>,
    configured_route: Option<String>,
    inputs: AcceptedPackInputs,
}

fn portable_pack_report(
    staging: &Path,
    published: &Path,
    revision: u64,
    requested_route: Option<&str>,
    publication_token: PortablePublicationToken,
) -> Result<PortablePackReport, SimulatorError> {
    let validated = crate::read_validated_pack(staging)?;
    let selected_route = crate::route_for_manifest(requested_route, None, &validated.manifest);
    Ok(PortablePackReport {
        schema_version: 1,
        revision,
        pack_directory: published.to_owned(),
        manifest_sha256: container_ir::hex_digest(&validated.manifest_bytes),
        integrity_root: validated.manifest.integrity.root.clone(),
        compiler_commit: validated.manifest.compiler.commit.clone(),
        routes: validated
            .manifest
            .routes
            .iter()
            .map(|route| route.path.clone())
            .collect(),
        requested_route: requested_route.map(str::to_owned),
        selected_route,
        publication_token,
    })
}

fn portable_route_warning(report: &PortablePackReport) -> Option<DevDiagnostic> {
    let requested = report.requested_route.as_deref()?;
    let normalized = requested.trim().trim_start_matches('/');
    let normalized = normalized
        .split_once('#')
        .map(|(path, _)| path)
        .unwrap_or(normalized);
    let normalized = normalized
        .split_once('?')
        .map(|(path, _)| path)
        .unwrap_or(normalized);
    if report.routes.iter().any(|route| route == normalized) {
        return None;
    }
    let selected = report.selected_route.as_deref()?;
    let mut warning = DevDiagnostic::new(
        report.revision,
        "pack",
        "ROUTE_FALLBACK",
        format!(
            "configured route {requested:?} is unavailable; browser startup selects {selected:?}"
        ),
    );
    warning.severity = "warning".to_owned();
    Some(warning)
}

fn remove_owned_directory(path: &Path) {
    if let Err(error) = fs::remove_dir_all(path) {
        if error.kind() != io::ErrorKind::NotFound {
            eprintln!("weapp-simulator: cannot remove {}: {error}", path.display());
        }
    }
}

/// Owns the long-running `wv <project>` development process and the latest valid
/// portable pack.  Consumers call [`Self::poll`] from their event loop.
pub struct DevSupervisor {
    config: DevConfig,
    browser_runtime: Option<BrowserRuntimePreparationOwner>,
    child: Option<OwnedProcess>,
    managed_source: Option<ManagedSourceBuild>,
    build_output_rx: Receiver<BuildOutput>,
    output_readers: Vec<JoinHandle<()>>,
    output_drained: bool,
    watcher_exit_observed: bool,
    /// Compiler filesystem observations have their own cadence. The surface
    /// loop must remain free to service sockets, input, timers and deadlines.
    last_compiler_poll: Option<Instant>,
    simulator: Option<Simulator>,
    accepted_portable: Option<PortablePackReport>,
    portable_freshness: PortablePublicationFreshness,
    revision: u64,
    last_build_identity: Option<(u64, String)>,
    pending_snapshot: Option<ReadySnapshot>,
    latest_raw_snapshot: Option<ReadySnapshot>,
    raw_build_ready: bool,
    modern_inputs: Option<u64>,
    modern_input_error: Option<String>,
    modern_dependencies: BTreeSet<PathBuf>,
    modern_recovery_watch: bool,
    raw_source_inputs: Option<BTreeMap<PathBuf, u64>>,
    last_modern_poll: Instant,
    pending_pack: Option<PendingPack>,
    deferred_browser_pack: Option<DeferredBrowserPack>,
    workspace_root: PathBuf,
    // Atomically reserved for this supervisor and retained with its published
    // generations. Reusing --out-dir must never reuse an earlier run's paths.
    run_root: PathBuf,
    // Compiler artifacts contain complete app.json/WXML trees. They must
    // never become new inputs to the compiler's recursive source watchers,
    // including when --out-dir is inside the project (the default).
    preparation_root: PreparationOwner,
    build_output: PathBuf,
    compiler_commit: Option<String>,
    receipt_root: PathBuf,
    receipt_session: String,
    last_receipt_sequence: u64,
    receipt_required_reported: bool,
    diagnostic_active: bool,
    /// Fingerprint of the last malformed source app.json diagnostic. A watch
    /// compiler may keep the previous `dist/` tree when this file is invalid,
    /// so the output fingerprint alone cannot detect the failed rebuild.
    source_error_fingerprint: Option<u64>,
    /// A route can disappear while a watch build is otherwise valid. Keep the
    /// warning separate from fatal build diagnostics so the successful pack
    /// can be published first and the browser can show the fallback reason
    /// after its overlay is cleared by the reload event.
    route_warning: Option<DevDiagnostic>,
    stopped: bool,
}

impl std::fmt::Debug for DevSupervisor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DevSupervisor")
            .field("project", &self.config.project)
            .field("revision", &self.revision)
            .field("has_simulator", &self.simulator.is_some())
            .finish_non_exhaustive()
    }
}

include!("../dev_modules/dev_inputs.rs");
include!("../dev_modules/dev_pack_lifecycle.rs");
include!("../dev_modules/stop_compilation_methods.rs");

impl Drop for DevSupervisor {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Request immediate termination without waiting in the shared event loop.
/// `try_wait` reaps it on a later tick; Drop provides the final cleanup barrier.
fn signal_owned_process(child: &mut OwnedProcess) {
    child.terminate_now();
}

fn stop_owned_watch_process(child: &mut OwnedProcess) {
    child.stop();
}

fn spawn_pack_output(
    node_bin: &Path,
    packer: &Path,
    input: &Path,
    output: &Path,
    compiler_commit: &str,
    project_snapshot: Option<&Path>,
    resolve_root: &Path,
) -> Result<OwnedProcess, DevError> {
    if !packer.is_file() {
        return Err(DevError::PackerNotFound);
    }
    let mut command = Command::new(node_bin);
    command
        .env_remove("WEAPP_CONTAINER_METAL_HOST")
        .arg(packer)
        .arg(input)
        .arg("--out")
        .arg(output)
        .arg("--platform")
        .arg("weapp")
        .arg("--compiler-commit")
        .arg(compiler_commit)
        .arg("--diagnostic-json")
        .arg(output.join(".pack-error.json"))
        .current_dir(packer.parent().ok_or(DevError::PackerNotFound)?)
        .stdin(Stdio::null())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit());
    if let Some(project) = project_snapshot {
        command
            .arg("--project")
            .arg(project)
            .arg("--resolve-root")
            .arg(resolve_root)
            .arg("--watch-dependencies-json")
            .arg(output.join(".watch-dependencies.json"));
    }
    Ok(OwnedProcess::spawn(&mut command)?)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ModernWatchDependencies {
    schema_version: u32,
    sources: Vec<ModernWatchSource>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ModernWatchSource {
    path: PathBuf,
    sha256: String,
}

fn read_modern_dependencies(
    files: &PackFiles,
    project: &Path,
    discovered: &mut BTreeSet<PathBuf>,
    accepted: &mut BTreeMap<PathBuf, u64>,
) -> io::Result<BTreeSet<PathBuf>> {
    let Some(snapshot) = files.project_snapshot.as_deref() else {
        return Ok(BTreeSet::new());
    };
    let snapshot = fs::canonicalize(snapshot)?;
    let path = files.staging.join(".watch-dependencies.json");
    let metadata = fs::symlink_metadata(&path)?;
    if !metadata.is_file() || metadata.len() > 4 * 1024 * 1024 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid modern View watch dependency receipt",
        ));
    }
    let receipt: ModernWatchDependencies = serde_json::from_slice(&fs::read(&path)?)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    if receipt.schema_version != 1 || receipt.sources.len() > 65_536 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "unsupported modern View watch dependency receipt",
        ));
    }
    let mut dependencies = BTreeSet::new();
    for source in receipt.sources {
        if !source.path.is_absolute()
            || source.sha256.len() != 64
            || !source
                .sha256
                .bytes()
                .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid modern View watch source identity",
            ));
        }
        let path = source
            .path
            .strip_prefix(&snapshot)
            .map_or_else(|_| source.path.clone(), |relative| project.join(relative));
        discovered.insert(path.clone());
        let bytes = read_tracked_input(&path)?.ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "modern View source disappeared while packing: {}",
                    path.display()
                ),
            )
        })?;
        if container_ir::hex_digest(&bytes) != source.sha256 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "modern View source changed while packing: {}",
                    path.display()
                ),
            ));
        }
        accepted.insert(path.clone(), input_content_identity(Some(&bytes)));
        dependencies.insert(path);
    }
    fs::remove_file(files.staging.join(".watch-dependencies.json"))?;
    Ok(dependencies)
}

fn enrich_pack_diagnostic(diagnostic: &mut DevDiagnostic, files: &PackFiles, project: &Path) {
    let path = files.staging.join(".pack-error.json");
    let report = fs::symlink_metadata(&path)
        .ok()
        .filter(|metadata| metadata.is_file() && metadata.len() <= 1_048_576)
        .and_then(|_| fs::read(path).ok())
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok());
    let Some(report) = report else { return };
    let issue = report
        .get("diagnostics")
        .and_then(serde_json::Value::as_array)
        .and_then(|entries| {
            entries
                .iter()
                .find(|entry| {
                    entry.get("severity").and_then(serde_json::Value::as_str) == Some("error")
                })
                .or_else(|| entries.first())
        })
        .unwrap_or(&report);
    let remap = |value: &str| {
        files.project_snapshot.as_ref().map_or_else(
            || value.to_owned(),
            |snapshot| {
                let value = value.replace(
                    snapshot.to_string_lossy().as_ref(),
                    project.to_string_lossy().as_ref(),
                );
                fs::canonicalize(snapshot).map_or(value.clone(), |canonical| {
                    value.replace(
                        canonical.to_string_lossy().as_ref(),
                        project.to_string_lossy().as_ref(),
                    )
                })
            },
        )
    };
    if let Some(message) = issue.get("message").and_then(serde_json::Value::as_str) {
        diagnostic.message = remap(message);
    }
    diagnostic.stack = report
        .get("stack")
        .and_then(serde_json::Value::as_str)
        .map(remap);
    diagnostic.file = issue
        .get("path")
        .or_else(|| issue.get("file"))
        .and_then(serde_json::Value::as_str)
        .map(|path| {
            let path = Path::new(path);
            if path.is_absolute() {
                remap(path.to_string_lossy().as_ref())
            } else {
                project.join(path).to_string_lossy().into_owned()
            }
        });
}

fn spawn_output_reader<R>(reader: R, sender: mpsc::Sender<BuildOutput>) -> JoinHandle<()>
where
    R: Read + Send + 'static,
{
    std::thread::spawn(move || {
        for line in BufReader::new(reader).lines() {
            let Ok(line) = line else { break };
            if sender.send(BuildOutput { line }).is_err() {
                break;
            }
        }
    })
}

fn resolve_wv_bin(wv_bin: &Path, workspace_root: &Path) -> PathBuf {
    // A checkout normally exposes `wv` through the vendor workspace rather
    // than the user's global PATH. Prefer that fixed toolchain when present;
    // an explicit `--wv-bin` path still bypasses this discovery.
    let packaged_bin =
        workspace_root.join("vendor/weapp-vite/node_modules/weapp-vite/bin/weapp-vite.js");
    if wv_bin == Path::new("wv") && packaged_bin.is_file() {
        return packaged_bin;
    }
    let vendor_bin = workspace_root
        .join("vendor/weapp-vite/node_modules/.bin")
        .join(if cfg!(windows) { "wv.cmd" } else { "wv" });
    if wv_bin == Path::new("wv") && vendor_bin.is_file() {
        return vendor_bin;
    }
    if wv_bin == Path::new("wv")
        && workspace_root
            .join("vendor/weapp-vite/packages/weapp-vite/bin/weapp-vite.js")
            .is_file()
    {
        workspace_root.join("vendor/weapp-vite/packages/weapp-vite/bin/weapp-vite.js")
    } else {
        wv_bin.to_path_buf()
    }
}

/// `std::fs::canonicalize` returns verbatim (`\\?\\`) paths on Windows.
/// Node's path tooling treats that spelling as a POSIX-looking `/?/C:/...`
/// path when it crosses the process boundary, so pass a conventional Win32
/// spelling to the JavaScript compiler and watcher.
fn command_path(path: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        let value = path.to_string_lossy();
        if let Some(rest) = value.strip_prefix(r"\\?\UNC\") {
            return PathBuf::from(format!(r"\\{rest}"));
        }
        if let Some(rest) = value.strip_prefix(r"\\?\") {
            return PathBuf::from(rest);
        }
    }
    path.to_path_buf()
}

fn watch_adapter_command(
    node_bin: &Path,
    wv_bin: &Path,
    workspace_root: &Path,
    project: &Path,
    output: &Path,
    toolchain: Option<&crate::development_toolchain::DevelopmentToolchain>,
) -> Command {
    let mut command = Command::new(command_path(node_bin));
    command
        .env_remove("WEAPP_CONTAINER_METAL_HOST")
        .arg(
            toolchain
                .map(|value| command_path(&value.watch_adapter))
                .unwrap_or_else(|| {
                    command_path(&workspace_root.join("scripts/simulator-watch.ts"))
                }),
        )
        .arg("--project")
        .arg(command_path(project))
        .arg("--wv-bin")
        .arg(command_path(&resolve_wv_bin(wv_bin, workspace_root)))
        .arg("--output-root")
        .arg(command_path(output));
    command
}

/// Reserve an independent publication namespace. The directory itself remains
/// after shutdown, so neither PID reuse nor restarting revision numbering can
/// overwrite a historical pack. Atomic create_dir also isolates concurrent
/// supervisors that share an output directory; no "current" alias is followed.
fn allocate_run_namespace(output_root: &Path) -> io::Result<(String, PathBuf)> {
    let runs = output_root.join("runs");
    fs::create_dir_all(&runs)?;
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    loop {
        let sequence = NEXT_SNAPSHOT_ID.fetch_add(1, Ordering::Relaxed);
        let identity = format!("{}-{timestamp}-{sequence}", std::process::id());
        let root = runs.join(&identity);
        match fs::create_dir(&root) {
            Ok(()) => return Ok((identity, root)),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
}

/// Reserve disposable compiler/source preparation outside the watched app.
/// The publication namespace remains on the user's output filesystem for
/// atomic generation renames; this directory is owned until shutdown/Drop.
fn allocate_preparation_namespace(project: &Path) -> io::Result<PathBuf> {
    let temporary_root = fs::canonicalize(std::env::temp_dir())?;
    if temporary_root.starts_with(project) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "development preparation directory must be outside the watched project",
        ));
    }
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    loop {
        let sequence = NEXT_SNAPSHOT_ID.fetch_add(1, Ordering::Relaxed);
        let directory = temporary_root.join(format!(
            "weapp-simulator-preparation-{}-{timestamp}-{sequence}",
            std::process::id()
        ));
        match fs::create_dir(&directory) {
            Ok(()) => return Ok(directory),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
}

fn read_receipt(path: &Path, session: &str) -> io::Result<BuildReceipt> {
    let metadata = fs::symlink_metadata(path)?;
    if !metadata.is_file() || metadata.len() > 65_536 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "receipt must be a regular JSON file of at most 64 KiB",
        ));
    }
    let receipt: BuildReceipt = serde_json::from_slice(&fs::read(path)?)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    let sequence = path
        .file_stem()
        .and_then(|name| name.to_str())
        .and_then(|name| name.parse::<u64>().ok());
    if receipt.protocol_version != "1.0"
        || receipt.session_id != session
        || receipt.sequence == 0
        || Some(receipt.sequence) != sequence
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "receipt protocol, session or sequence mismatch",
        ));
    }
    Ok(receipt)
}

fn receipt_snapshot_path(root: &Path, snapshot: &str) -> io::Result<PathBuf> {
    use std::path::Component;
    let components = Path::new(snapshot).components().collect::<Vec<_>>();
    if !matches!(components.as_slice(), [Component::Normal(parent), Component::Normal(_)] if *parent == "snapshots")
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "snapshot must be a relative snapshots/<unique> directory",
        ));
    }
    let path = root.join(snapshot);
    for candidate in [root.join("snapshots"), path.clone()] {
        if !fs::symlink_metadata(candidate)?.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "snapshot must be an independent regular directory",
            ));
        }
    }
    Ok(path)
}

fn resolve_watch_output(project: &Path) -> PathBuf {
    let config = project.join("project.config.json");
    if let Ok(bytes) = fs::read(config) {
        if let Ok(value) = serde_json::from_slice::<serde_json::Value>(&bytes) {
            if let Some(root) = value
                .get("miniprogramRoot")
                .and_then(serde_json::Value::as_str)
            {
                if let Some(candidate) = safe_project_child(project, root) {
                    return candidate;
                }
            }
        }
    }
    project.join("dist")
}
