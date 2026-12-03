const MAX_REQUEST_BYTES: usize = 2 * 1024 * 1024;
const MAX_RESULT_BYTES: usize = 16 * 1024 * 1024;
const MAX_ENTRY_BYTES: u64 = 1024 * 1024;
// Complete static Node import closure of the finite entry. Runtime/app inputs
// are separately byte-verified by these tools and never imported as Node code.
// Embed the trusted tool bytes in the simulator build, rather than executing a
// changing workspace script after its initial hash check.
const EMBEDDED_TOOL_FILES: &[(&str, &[u8])] = &[
    (
        "scripts/browser-dev-artifacts-cli.mjs",
        include_bytes!("../../../../scripts/browser-dev-artifacts-cli.mjs"),
    ),
    (
        "scripts/browser-dev-artifacts.mjs",
        include_bytes!("../../../../scripts/browser-dev-artifacts.mjs"),
    ),
    (
        "scripts/build-web-wasm.mjs",
        include_bytes!("../../../../scripts/build-web-wasm.mjs"),
    ),
    (
        "scripts/generated-package-closure.mjs",
        include_bytes!("../../../../scripts/generated-package-closure.mjs"),
    ),
    (
        "scripts/lib/showcase-policy.mjs",
        include_bytes!("../../../../scripts/lib/showcase-policy.mjs"),
    ),
    (
        "examples/hosts/web-wasm/renderer-dependency-pins.json",
        include_bytes!("../../../../examples/hosts/web-wasm/renderer-dependency-pins.json"),
    ),
];

#[derive(Debug, thiserror::Error)]
pub enum ArtifactJobError {
    #[error("ERR_BROWSER_DEV_ARTIFACT: {0}")]
    Invalid(&'static str),
    #[error("ERR_BROWSER_DEV_ARTIFACT: {0}")]
    Io(#[from] io::Error),
    #[error("ERR_BROWSER_DEV_ARTIFACT: {0}")]
    Json(#[from] serde_json::Error),
}

type Result<T> = std::result::Result<T, ArtifactJobError>;
type ConstructionResult<T> = std::result::Result<T, ArtifactConstructionError>;

/// Construction failed without relinquishing its actual cleanup owner.
/// Store this value with the caller's existing capacity reservation; only
/// retry_cleanup() == Ok(true) permits releasing that reservation. Formatting
/// the error or dropping it is not a successful cleanup receipt.
#[must_use = "retain this error and its reservation until retry_cleanup returns true"]
#[derive(Debug, thiserror::Error)]
#[error("{cause}")]
pub struct ArtifactConstructionError {
    #[source]
    cause: ArtifactJobError,
    recovery: ArtifactConstructionRecovery,
}

#[derive(Debug)]
enum ArtifactConstructionRecovery {
    None,
    // Configuration rejection must retain the tool lease it consumed.
    Config(Box<ArtifactJobConfig>),
    Files {
        files: Arc<ArtifactFiles>,
        tools: Option<ArtifactToolSnapshot>,
    },
    // Never replace this actual owner with a PID or recovery pathname.
    Job(Box<ArtifactJob>),
}

impl From<ArtifactJobError> for ArtifactConstructionError {
    fn from(cause: ArtifactJobError) -> Self {
        Self {
            cause,
            recovery: ArtifactConstructionRecovery::None,
        }
    }
}

impl ArtifactConstructionError {
    fn config(cause: ArtifactJobError, config: ArtifactJobConfig) -> Self {
        let recovery = if config.tool_snapshot.is_some() {
            ArtifactConstructionRecovery::Config(Box::new(config))
        } else {
            ArtifactConstructionRecovery::None
        };
        Self { cause, recovery }
    }

    fn files(
        cause: ArtifactJobError,
        files: Arc<ArtifactFiles>,
        tools: Option<ArtifactToolSnapshot>,
    ) -> Self {
        Self {
            cause,
            recovery: ArtifactConstructionRecovery::Files { files, tools },
        }
    }

    fn job(cause: ArtifactJobError, job: ArtifactJob) -> Self {
        Self {
            cause,
            recovery: ArtifactConstructionRecovery::Job(Box::new(job)),
        }
    }

    pub fn cause(&self) -> &ArtifactJobError {
        &self.cause
    }
    pub fn requires_cleanup(&self) -> bool {
        !matches!(&self.recovery, ArtifactConstructionRecovery::None)
    }
    pub fn retained_root(&self) -> Option<&Path> {
        match &self.recovery {
            ArtifactConstructionRecovery::None => None,
            ArtifactConstructionRecovery::Config(config) => config
                .tool_snapshot
                .as_ref()
                .map(ArtifactToolSnapshot::root),
            ArtifactConstructionRecovery::Files { files, .. } => Some(files.root()),
            ArtifactConstructionRecovery::Job(job) => Some(job.files.root()),
        }
    }
    pub fn retained_process_id(&self) -> Option<u32> {
        match &self.recovery {
            ArtifactConstructionRecovery::Job(job) => Some(job.process_id()),
            _ => None,
        }
    }
    pub fn retained_tool_root(&self) -> Option<&Path> {
        let tools = match &self.recovery {
            ArtifactConstructionRecovery::None => return None,
            ArtifactConstructionRecovery::Config(config) => &config.tool_snapshot,
            ArtifactConstructionRecovery::Files { tools, .. } => tools,
            ArtifactConstructionRecovery::Job(job) => &job._tool_snapshot,
        };
        tools.as_ref().map(ArtifactToolSnapshot::root)
    }

    /// Run outside an HTTP/socket turn: shutdown and directory removal can
    /// block. False/error retains recovery ownership and any cleanup progress.
    /// True proves this construction's private namespace is removed and its
    /// borrowed tools released. A shared tool directory may remain in use by
    /// another independent owner; this never claims its deletion.
    pub fn retry_cleanup(&mut self) -> Result<bool> {
        self.retry_cleanup_with(ArtifactFiles::cleanup, ArtifactJob::shutdown)
    }

    // Local dependency injection only: no process-global failure flags and no
    // configurable production I/O hooks. Tests may fail these real boundaries.
    fn retry_cleanup_with<C, S>(&mut self, mut cleanup: C, mut shutdown: S) -> Result<bool>
    where
        C: FnMut(&mut ArtifactFiles) -> io::Result<()>,
        S: FnMut(&mut ArtifactJob) -> Result<bool>,
    {
        let cleaned = match &mut self.recovery {
            ArtifactConstructionRecovery::None => true,
            ArtifactConstructionRecovery::Config(config) => {
                release_borrowed_tools(&mut config.tool_snapshot, &mut cleanup)?
            }
            ArtifactConstructionRecovery::Files { files, tools } => {
                if !cleanup_exclusive_files(files, &mut cleanup)? {
                    false
                } else {
                    release_borrowed_tools(tools, &mut cleanup)?
                }
            }
            ArtifactConstructionRecovery::Job(job) => {
                if !shutdown(job.as_mut())?
                    || !cleanup_exclusive_files(&mut job.files, &mut cleanup)?
                {
                    false
                } else {
                    release_borrowed_tools(&mut job._tool_snapshot, &mut cleanup)?
                }
            }
        };
        if cleaned {
            self.recovery = ArtifactConstructionRecovery::None;
        }
        Ok(cleaned)
    }
}

fn cleanup_exclusive_files<C>(files: &mut Arc<ArtifactFiles>, cleanup: &mut C) -> Result<bool>
where
    C: FnMut(&mut ArtifactFiles) -> io::Result<()>,
{
    let Some(owner) = Arc::get_mut(files) else {
        return Ok(false);
    };
    cleanup(owner)?;
    if owner.active {
        return Err(ArtifactJobError::Invalid(
            "cleanup returned without retiring its file owner",
        ));
    }
    Ok(true)
}

// The runtime owner serializes all lease mutation. Multiple failed jobs may
// borrow one tool snapshot: releasing a borrowed clone must not wait forever
// for every other failure to obtain exclusive access to the same Arc.
fn release_borrowed_tools<C>(
    tools: &mut Option<ArtifactToolSnapshot>,
    cleanup: &mut C,
) -> Result<bool>
where
    C: FnMut(&mut ArtifactFiles) -> io::Result<()>,
{
    let Some(snapshot) = tools.take() else {
        return Ok(true);
    };
    match Arc::try_unwrap(snapshot.files) {
        Err(shared) => {
            // Another serialized owner still holds the directory and its
            // independent shared-tool capacity charge. Release this borrow.
            drop(shared);
            Ok(true)
        }
        Ok(mut owner) => {
            let result = cleanup(&mut owner).map_err(ArtifactJobError::from).and({
                if owner.active {
                    Err(ArtifactJobError::Invalid(
                        "cleanup returned without retiring its tool owner",
                    ))
                } else {
                    Ok(())
                }
            });
            match result {
                Ok(()) => Ok(true),
                Err(error) => {
                    *tools = Some(ArtifactToolSnapshot {
                        files: Arc::new(owner),
                    });
                    Err(error)
                }
            }
        }
    }
}

#[derive(Clone, Debug)]
pub struct ArtifactJobConfig {
    node_bin: PathBuf,
    entrypoint: PathBuf,
    entrypoint_sha256: String,
    tool_snapshot: Option<ArtifactToolSnapshot>,
    /// Canonical private run directory, outside all producer/pack inputs.
    parent: PathBuf,
    /// Fresh exclusive directory component. Existing directories are rejected.
    job_name: String,
    timeout: Duration,
}
impl ArtifactJobConfig {
    pub fn new(
        node_bin: PathBuf,
        tools: ArtifactToolSnapshot,
        parent: PathBuf,
        job_name: String,
        timeout: Duration,
    ) -> Self {
        Self {
            node_bin,
            entrypoint: tools.files.root.join(EMBEDDED_TOOL_FILES[0].0),
            entrypoint_sha256: container_ir::hex_digest(EMBEDDED_TOOL_FILES[0].1),
            tool_snapshot: Some(tools),
            parent,
            job_name,
            timeout,
        }
    }

    /// Borrow actual constructor facts for bounded managed-request admission.
    /// This does not expose a configurable entrypoint or transfer tool ownership.
    pub(crate) fn namespace_request_parts(&self) -> (&Path, &str) {
        (&self.parent, &self.job_name)
    }
}

/// One exclusive copy of the exact tool closure compiled into this binary.
/// Clones hold the same private directory through every dependent child's
/// verified cleanup barrier. No application/source directory is served here.
#[derive(Clone, Debug)]
pub struct ArtifactToolSnapshot {
    files: Arc<ArtifactFiles>,
}
impl ArtifactToolSnapshot {
    pub fn stage(parent: &Path, name: &str) -> ConstructionResult<Self> {
        Self::stage_with(parent, name, Self::write_embedded)
    }
    fn stage_with(
        parent: &Path,
        name: &str,
        fill: impl FnOnce(&Arc<ArtifactFiles>) -> Result<()>,
    ) -> ConstructionResult<Self> {
        canonical_directory(parent)?;
        if !identifier(name) {
            return Err(ArtifactJobError::Invalid("invalid tool snapshot name").into());
        }
        let files = reserve_files(parent.join(name)).map_err(ArtifactJobError::from)?;
        match fill(&files) {
            Ok(()) => Ok(Self { files }),
            Err(cause) => Err(ArtifactConstructionError::files(cause, files, None)),
        }
    }
    fn write_embedded(files: &Arc<ArtifactFiles>) -> Result<()> {
        let mut inventory = Vec::new();
        for (path, bytes) in EMBEDDED_TOOL_FILES {
            let output = files.root.join(path);
            fs::create_dir_all(output.parent().expect("fixed tool parent"))?;
            private_file(&output)?.write_all(bytes)?;
            inventory.push(serde_json::json!({"path":path,"size":bytes.len(),"sha256":container_ir::hex_digest(bytes)}));
        }
        let descriptor = serde_json::to_vec(&serde_json::json!({"schemaVersion":1,
            "scope":"embedded-finite-artifact-tools","files":inventory}))?;
        private_file(&files.root.join("tool-snapshot.json"))?.write_all(&descriptor)?;
        Ok(())
    }
    pub fn root(&self) -> &Path {
        self.files.root()
    }
    pub(crate) fn try_cleanup(&mut self) -> io::Result<bool> {
        let Some(files) = Arc::get_mut(&mut self.files) else {
            return Ok(false);
        };
        files.cleanup()?;
        Ok(files.is_retired())
    }
    fn verify(&self) -> Result<()> {
        canonical_directory(&self.files.root)?;
        for (path, expected) in EMBEDDED_TOOL_FILES {
            let bytes =
                bounded_regular_file(&self.files.root.join(path), MAX_ENTRY_BYTES as usize)?;
            if bytes != *expected {
                return Err(ArtifactJobError::Invalid("embedded tool closure changed"));
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArtifactJobStop {
    Cancelled,
    Superseded,
    TimedOut,
}

/// Keeps the entire private job namespace alive while a candidate is inspected
/// or served through a separate resource lease. Do not retain a bare path after
/// dropping this handle. The owner must explicitly call cleanup for a fallible
/// cleanup barrier; Drop reports any remaining cleanup failure to the terminal.
#[derive(Debug)]
pub struct ArtifactFiles {
    root: PathBuf,
    active: bool,
    preserve_after_cleanup_failure: AtomicBool,
}

impl ArtifactFiles {
    pub fn root(&self) -> &Path {
        &self.root
    }
    pub fn output(&self) -> PathBuf {
        self.root.join("output")
    }
    /// Read the actual cleanup owner's state, not pathname existence.
    pub(crate) fn is_retired(&self) -> bool {
        !self.active
    }

    pub fn cleanup(&mut self) -> io::Result<()> {
        if !self.active {
            return Ok(());
        }
        if self.preserve_after_cleanup_failure.load(Ordering::Acquire) {
            return Err(io::Error::other(
                "artifact process cleanup is unresolved; preserve its files",
            ));
        }
        match fs::remove_dir_all(&self.root) {
            Ok(()) => {
                self.active = false;
                Ok(())
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                self.active = false;
                Ok(())
            }
            Err(error) => Err(error),
        }
    }
}

impl Drop for ArtifactFiles {
    fn drop(&mut self) {
        if self.preserve_after_cleanup_failure.load(Ordering::Acquire) {
            return;
        }
        if let Err(error) = self.cleanup() {
            eprintln!(
                "weapp-simulator: cannot remove owned artifact directory {}: {error}",
                self.root.display()
            );
        }
    }
}

/// A transport result only. The actual static receipt still needs byte/pin,
/// site/ticket and source-freshness validation before coordinator publication.
#[derive(Debug)]
pub struct ArtifactJobCompletion {
    pub files: Arc<ArtifactFiles>,
    pub request_id: String,
    pub operation: String,
    pub request_sha256: String,
    pub exit_status: ExitStatus,
    pub stopped: Option<ArtifactJobStop>,
    /// A failed/aborted child may leave no result, malformed JSON, or a complete
    /// late result. Retain that observation; never treat it as ready after stop.
    pub result: Result<Arc<Vec<u8>>>,
}

impl ArtifactJobCompletion {
    pub fn static_result(&self) -> Result<Value> {
        if self.stopped.is_some() {
            return Err(ArtifactJobError::Invalid("job was stopped"));
        }
        if !self.exit_status.success() {
            return Err(ArtifactJobError::Invalid("child exit was unsuccessful"));
        }
        let bytes = self
            .result
            .as_ref()
            .map_err(|_| ArtifactJobError::Invalid("child result is unavailable"))?;
        let value: Value = serde_json::from_slice(bytes)?;
        if value.get("schemaVersion").and_then(Value::as_u64) != Some(1)
            || value.get("requestId").and_then(Value::as_str) != Some(self.request_id.as_str())
            || value.get("op").and_then(Value::as_str) != Some(self.operation.as_str())
            || value.get("status").and_then(Value::as_str) != Some("staged-static")
            || value.get("runtimeReady").and_then(Value::as_bool) != Some(false)
            || value.get("presentedReady").and_then(Value::as_bool) != Some(false)
        {
            return Err(ArtifactJobError::Invalid(
                "child static receipt does not match the job",
            ));
        }
        Ok(value)
    }
}

#[derive(Debug)]
pub struct ArtifactJob {
    // Declaration order is intentional: process ownership drops before files.
    child: OwnedProcess,
    files: Arc<ArtifactFiles>,
    _tool_snapshot: Option<ArtifactToolSnapshot>,
    request_id: String,
    operation: String,
    request_sha256: String,
    deadline: Instant,
    stopped: Option<ArtifactJobStop>,
    finished: bool,
}

fn identifier(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value.as_bytes()[0].is_ascii_alphanumeric()
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._:-".contains(&byte))
}
fn canonical_directory(path: &Path) -> Result<()> {
    if !path.is_absolute()
        || fs::canonicalize(path)? != path
        || !fs::symlink_metadata(path)?.is_dir()
    {
        return Err(ArtifactJobError::Invalid(
            "job parent must be a canonical directory",
        ));
    }
    Ok(())
}
fn private_file(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}
fn reserve_files(root: PathBuf) -> io::Result<Arc<ArtifactFiles>> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new().mode(0o700).create(&root)?;
    }
    #[cfg(not(unix))]
    fs::create_dir(&root)?;
    Ok(Arc::new(ArtifactFiles {
        root,
        active: true,
        preserve_after_cleanup_failure: AtomicBool::new(false),
    }))
}
pub(crate) fn bounded_regular_file(path: &Path, maximum: usize) -> Result<Vec<u8>> {
    let before = fs::symlink_metadata(path)?;
    if !before.is_file() || before.len() > maximum as u64 || fs::canonicalize(path)? != path {
        return Err(ArtifactJobError::Invalid(
            "artifact file is not regular or exceeds its byte budget",
        ));
    }
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(nix::libc::O_NOFOLLOW);
    }
    let mut file = options.open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() || metadata.len() != before.len() {
        return Err(ArtifactJobError::Invalid(
            "artifact file changed before open",
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if before.dev() != metadata.dev() || before.ino() != metadata.ino() {
            return Err(ArtifactJobError::Invalid("artifact file identity changed"));
        }
    }
    let bytes = read_exact_snapshot(&mut file, metadata.len() as usize)?;
    let after = file.metadata()?;
    if bytes.len() > maximum
        || bytes.len() as u64 != metadata.len()
        || after.len() != metadata.len()
        || after.modified()? != metadata.modified()?
    {
        return Err(ArtifactJobError::Invalid(
            "artifact file changed while reading",
        ));
    }
    Ok(bytes)
}

struct PreparedArtifactRequest {
    root: PathBuf,
    bytes: Vec<u8>,
    request_id: String,
    operation: String,
    deadline: Instant,
}

// This phase creates no new namespace or child. Its caller retains the whole
// configuration on error, including the borrowed immutable tool input lease.
fn prepare_artifact_request(
    config: &ArtifactJobConfig,
    request: &mut Value,
) -> Result<PreparedArtifactRequest> {
    if !identifier(&config.job_name)
        || config.timeout.is_zero()
        || config.timeout > Duration::from_secs(1200)
    {
        return Err(ArtifactJobError::Invalid(
            "invalid finite job identity or deadline",
        ));
    }
    canonical_directory(&config.parent)?;
    if let Some(tools) = &config.tool_snapshot {
        tools.verify()?;
    }
    let entry = bounded_regular_file(&config.entrypoint, MAX_ENTRY_BYTES as usize)?;
    if container_ir::hex_digest(&entry) != config.entrypoint_sha256 {
        return Err(ArtifactJobError::Invalid("tool entrypoint pin mismatch"));
    }
    let request_id = request
        .get("requestId")
        .and_then(Value::as_str)
        .filter(|value| identifier(value))
        .ok_or(ArtifactJobError::Invalid("invalid request identity"))?
        .to_owned();
    let operation = request
        .get("op")
        .and_then(Value::as_str)
        .ok_or(ArtifactJobError::Invalid("missing artifact operation"))?
        .to_owned();
    let destination_field = match operation.as_str() {
        "retain-runtime" => "runtime",
        "stage-pack" => "stage",
        _ => return Err(ArtifactJobError::Invalid("unknown artifact operation")),
    };
    if request.get("schemaVersion").and_then(Value::as_u64) != Some(1) {
        return Err(ArtifactJobError::Invalid(
            "invalid artifact request version",
        ));
    }
    let destination = request
        .get_mut(destination_field)
        .and_then(Value::as_object_mut)
        .ok_or(ArtifactJobError::Invalid(
            "missing artifact operation parameters",
        ))?;
    let root = config.parent.join(&config.job_name);
    let output = root.join("output");
    destination.insert(
        "destination".to_owned(),
        Value::String(
            output
                .to_str()
                .ok_or(ArtifactJobError::Invalid("job directory must be UTF-8"))?
                .to_owned(),
        ),
    );
    let bytes = serde_json::to_vec(request)?;
    if bytes.len() > MAX_REQUEST_BYTES {
        return Err(ArtifactJobError::Invalid("request exceeds its byte budget"));
    }
    let deadline = Instant::now()
        .checked_add(config.timeout)
        .ok_or(ArtifactJobError::Invalid("job deadline overflow"))?;
    Ok(PreparedArtifactRequest {
        root,
        bytes,
        request_id,
        operation,
        deadline,
    })
}

fn write_private_bytes(path: &Path, bytes: &[u8]) -> Result<()> {
    private_file(path)?.write_all(bytes)?;
    Ok(())
}

impl ArtifactJob {
    /// The request is private owner input, never an unvalidated HTTP command.
    /// This function owns and overrides its output destination so cancellation
    /// cannot clean or publish a caller-selected directory. Every error after
    /// reservation returns the actual cleanup owner, never just its pathname.
    pub fn spawn(config: ArtifactJobConfig, request: Value) -> ConstructionResult<Self> {
        Self::spawn_with_writers(config, request, write_private_bytes, write_private_bytes)
    }

    fn spawn_with_writers(
        config: ArtifactJobConfig,
        mut request: Value,
        write_request: impl FnOnce(&Path, &[u8]) -> Result<()>,
        write_owner: impl FnOnce(&Path, &[u8]) -> Result<()>,
    ) -> ConstructionResult<Self> {
        let prepared = match prepare_artifact_request(&config, &mut request) {
            Ok(prepared) => prepared,
            Err(cause) => return Err(ArtifactConstructionError::config(cause, config)),
        };
        let PreparedArtifactRequest {
            root,
            bytes,
            request_id,
            operation,
            deadline,
        } = prepared;
        // create_dir, rather than create_dir_all, is an exclusive reservation.
        // No preexisting directory becomes this job's cleanup responsibility.
        let files = match reserve_files(root) {
            Ok(files) => files,
            Err(error) => return Err(ArtifactConstructionError::config(error.into(), config)),
        };
        let input = files.root.join("request.json");
        if let Err(cause) = write_request(&input, &bytes) {
            return Err(ArtifactConstructionError::files(
                cause,
                files,
                config.tool_snapshot,
            ));
        }
        let result = files.root.join("result.json");
        let mut command = Command::new(&config.node_bin);
        command
            .arg(&config.entrypoint)
            .arg("--request")
            .arg(&input)
            .arg("--result")
            .arg(result)
            .current_dir(&config.parent)
            .env_remove("NODE_OPTIONS")
            .env_remove("NODE_PATH")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let request_sha256 = container_ir::hex_digest(&bytes);
        let child = match OwnedProcess::spawn_finite(&mut command) {
            Ok(child) => child,
            Err(failure) => {
                let (source, owner) = failure.into_parts();
                if let Some(child) = owner {
                    let job = Self::from_owned_process(
                        *child,
                        files,
                        config.tool_snapshot,
                        request_id,
                        operation,
                        request_sha256,
                        deadline,
                    );
                    return Err(ArtifactConstructionError::job(source.into(), job));
                }
                return Err(ArtifactConstructionError::files(
                    source.into(),
                    files,
                    config.tool_snapshot,
                ));
            }
        };
        let job = Self::from_owned_process(
            child,
            files,
            config.tool_snapshot,
            request_id,
            operation,
            request_sha256,
            deadline,
        );
        // Construct the complete guard before the first fallible post-spawn
        // write, so a marker failure still uses the verified cleanup path.
        let owner = serde_json::to_vec(&serde_json::json!({"schemaVersion":1,
            "requestId":job.request_id,"requestSha256":job.request_sha256,
            "processId":job.process_id(),"entrypointSha256":config.entrypoint_sha256,
            "authority":"static-artifact-only","runtimeReady":false,"presentedReady":false}));
        let owner = match owner {
            Ok(owner) => owner,
            Err(error) => return Err(ArtifactConstructionError::job(error.into(), job)),
        };
        if let Err(cause) = write_owner(&job.files.root.join("owner.json"), &owner) {
            return Err(ArtifactConstructionError::job(cause, job));
        }
        Ok(job)
    }

    // Nonfallible assembly is shared by successful spawn and an initializer
    // failure that already owns a real child. Both retain the same bindings,
    // exact tool input lease, private files and finite cleanup implementation.
    fn from_owned_process(
        child: OwnedProcess,
        files: Arc<ArtifactFiles>,
        tools: Option<ArtifactToolSnapshot>,
        request_id: String,
        operation: String,
        request_sha256: String,
        deadline: Instant,
    ) -> Self {
        Self {
            child,
            files,
            _tool_snapshot: tools,
            request_id,
            operation,
            request_sha256,
            deadline,
            stopped: None,
            finished: false,
        }
    }

    pub fn process_id(&self) -> u32 {
        self.child.id()
    }
    pub fn files(&self) -> &Arc<ArtifactFiles> {
        &self.files
    }
    /// Original bytes' constructor binding; no JSON re-encoding or reread.
    /// Order is request identity, operation, original request SHA-256.
    pub(crate) fn request_binding(&self) -> (&str, &str, &str) {
        (&self.request_id, &self.operation, &self.request_sha256)
    }

    pub fn cancel(&mut self, reason: ArtifactJobStop) -> Result<()> {
        if self.finished {
            return Ok(());
        }
        self.stopped.get_or_insert(reason);
        self.child.terminate_finite()?;
        Ok(())
    }
    /// Nonblocking on process shutdown. Files remain charged/owned until the
    /// owned Unix group / Windows job is empty, including after its root exits.
    pub fn poll(&mut self) -> Result<Option<ArtifactJobCompletion>> {
        if self.finished {
            return Ok(None);
        }
        if Instant::now() >= self.deadline {
            self.cancel(ArtifactJobStop::TimedOut)?;
        }
        let Some(exit_status) = self.child.poll_finite_exit()? else {
            return Ok(None);
        };
        self.finished = true;
        let result = bounded_regular_file(&self.files.root.join("result.json"), MAX_RESULT_BYTES)
            .map(Arc::new);
        Ok(Some(ArtifactJobCompletion {
            files: self.files.clone(),
            request_id: self.request_id.clone(),
            operation: self.operation.clone(),
            request_sha256: self.request_sha256.clone(),
            exit_status,
            stopped: self.stopped,
            result,
        }))
    }
    /// Final shutdown barrier. Call outside the socket/event-loop turn.
    /// If false or error, keep this owner and its file reservation and retry.
    pub fn shutdown(&mut self) -> Result<bool> {
        if self.finished {
            return Ok(true);
        }
        self.cancel(ArtifactJobStop::Cancelled)?;
        Ok(self.child.stop_finite(Duration::from_millis(500))?)
    }
}

