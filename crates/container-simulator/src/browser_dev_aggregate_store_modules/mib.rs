const MIB: u64 = 1024 * 1024;
const MAX_NAMESPACES: usize = 2;
const MAX_BODY_LEASES: usize = 64;
const MAX_INPUT_PATH_BYTES: usize = 4096;
static NEXT_STORE: AtomicU64 = AtomicU64::new(1);

/// One class-specific reservation, held in full until explicit final cleanup.
/// Metadata, scratch and request allowances are policy, not measured maxima.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Capacity {
    pub(crate) memory_bytes: u64,
    pub(crate) disk_bytes: u64,
    pub(crate) files: u32,
    pub(crate) directories: u32,
    pub(crate) namespaces: u16,
    pub(crate) finite_jobs: u16,
}

const RUNTIME_CHARGE: Capacity = Capacity {
    memory_bytes: 1024 * MIB,
    disk_bytes: 512 * MIB,
    files: 16_392,
    directories: 2050,
    namespaces: 1,
    finite_jobs: 1,
};
const LIMIT: Capacity = Capacity {
    memory_bytes: 2048 * MIB,
    disk_bytes: 1024 * MIB,
    files: 32_784,
    directories: 4100,
    namespaces: 2,
    finite_jobs: 1,
};

// Explicit source-watch profile; retain-only callers keep LIMIT unchanged.
// Logical admission recipes, not RSS/allocator or filesystem quotas. A stage
// or previous browser site is NOT admitted by this profile.
const SOURCE_LIMIT: Capacity = Capacity {
    memory_bytes: 3072 * MIB,
    disk_bytes: 3072 * MIB,
    files: 81_984,
    directories: 10_286,
    namespaces: 6,
    finite_jobs: 1,
};
const SOURCE_ROOT_CHARGE: Capacity = Capacity {
    memory_bytes: 512 * MIB,
    disk_bytes: 512 * MIB,
    files: 16_416,
    directories: 2080,
    namespaces: 1,
    finite_jobs: 0,
};

// Opt-in consuming-stage profile: one runtime, one control root, two raw
// generations, two portable generations, and two actual stage/site slots.
// Retired sites still count until their last body/input borrower is gone.
// This is a logical admission recipe, not measured RSS or a hard disk quota.
const STAGE_LIMIT: Capacity = Capacity {
    memory_bytes: 4096 * MIB,
    disk_bytes: 4096 * MIB,
    files: 114_768,
    directories: 14_386,
    namespaces: 8,
    finite_jobs: 1,
};

impl Capacity {
    fn checked_add(self, other: Self) -> Option<Self> {
        Some(Self {
            memory_bytes: self.memory_bytes.checked_add(other.memory_bytes)?,
            disk_bytes: self.disk_bytes.checked_add(other.disk_bytes)?,
            files: self.files.checked_add(other.files)?,
            directories: self.directories.checked_add(other.directories)?,
            namespaces: self.namespaces.checked_add(other.namespaces)?,
            finite_jobs: self.finite_jobs.checked_add(other.finite_jobs)?,
        })
    }

    fn checked_sub(self, other: Self) -> Option<Self> {
        Some(Self {
            memory_bytes: self.memory_bytes.checked_sub(other.memory_bytes)?,
            disk_bytes: self.disk_bytes.checked_sub(other.disk_bytes)?,
            files: self.files.checked_sub(other.files)?,
            directories: self.directories.checked_sub(other.directories)?,
            namespaces: self.namespaces.checked_sub(other.namespaces)?,
            finite_jobs: self.finite_jobs.checked_sub(other.finite_jobs)?,
        })
    }

    fn within(self, limit: Self) -> bool {
        self.memory_bytes <= limit.memory_bytes
            && self.disk_bytes <= limit.disk_bytes
            && self.files <= limit.files
            && self.directories <= limit.directories
            && self.namespaces <= limit.namespaces
            && self.finite_jobs <= limit.finite_jobs
    }
}

/// Copyable identity only. It cannot mint an owner or reservation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct NamespaceId {
    store: u64,
    serial: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub(crate) enum AdmissionError {
    #[error("invalid bounded retain-runtime input")]
    InvalidInput,
    #[error("static runtime capacity is occupied")]
    Capacity,
    #[error("static runtime identity space exhausted")]
    IdentityExhausted,
}

/// Retain-only, fixed grammar. No arbitrary Value/JSON intake from HTTP.
#[derive(Debug)]
pub(crate) struct RetainRuntimeInput {
    pub(crate) request_id: String,
    pub(crate) built_site_directory: PathBuf,
    pub(crate) expected: ProducerExpected,
}

fn identifier(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value.as_bytes()[0].is_ascii_alphanumeric()
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._:-".contains(&byte))
}

fn lower_hex(value: &str, length: usize) -> bool {
    value.len() == length
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

impl RetainRuntimeInput {
    fn validate(&self, config: &ArtifactJobConfig) -> bool {
        let (parent, job_name) = config.namespace_request_parts();
        let Some(parent) = parent.to_str() else {
            return false;
        };
        let Some(producer) = self.built_site_directory.to_str() else {
            return false;
        };
        identifier(&self.request_id)
            && identifier(job_name)
            && parent.len() <= MAX_INPUT_PATH_BYTES
            && producer.len() <= MAX_INPUT_PATH_BYTES
            && self.built_site_directory.is_absolute()
            && lower_hex(&self.expected.report_sha256, 64)
            && lower_hex(&self.expected.source_sha256, 64)
            && lower_hex(&self.expected.source_commit, 40)
    }

    // Called only AFTER reserve(). Fixed strings and bounded UTF-8 path inputs
    // keep even 6x JSON escaping far below the transport's 2 MiB request cap.
    fn request(&self) -> Value {
        let renderer = match self.expected.renderer {
            RuntimeBundleRenderer::Software => "software",
            RuntimeBundleRenderer::Canvaskit => "canvaskit",
        };
        serde_json::json!({
            "schemaVersion": 1,
            "requestId": self.request_id,
            "op": "retain-runtime",
            "runtime": {
                "builtSiteDirectory": self.built_site_directory,
                "expected": {
                    "reportSha256": self.expected.report_sha256,
                    "sourceCommit": self.expected.source_commit,
                    "sourceSha256": self.expected.source_sha256,
                    "renderer": renderer,
                },
            },
        })
    }
}

/// Admission rejection returns the actual unconsumed config/tool borrower.
/// A caller must retain/retry or explicitly clean that owner; a string is not
/// a replacement for this value. Rejection acquired no runtime reservation.
#[must_use]
#[derive(Debug)]
pub(crate) struct StartRejection {
    pub(crate) cause: AdmissionError,
    pub(crate) config: ArtifactJobConfig,
    pub(crate) input: RetainRuntimeInput,
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum StoreFailure {
    #[error("{0}")]
    Job(ArtifactJobError),
    #[error("{0}")]
    Receipt(ReceiptError),
    #[error("{0}")]
    StageReceipt(crate::browser_dev_stage_receipt::StageReceiptError),
    #[error("{0}")]
    Cleanup(io::Error),
    #[error("{0}")]
    Invariant(&'static str),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub(crate) enum AccessError {
    #[error("namespace does not belong to this store or was already released")]
    UnknownNamespace,
    #[error("namespace is not a captured static runtime")]
    NotCaptured,
    #[error("namespace runtime borrower quota is occupied")]
    BorrowerCapacity,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Step {
    Running,
    CapturedStatic,
    Retiring,
    CleanupPending,
    Released,
}

#[derive(Debug)]
struct Reservation {
    id: NamespaceId,
    remaining: Capacity,
    active: bool,
}

impl Drop for Reservation {
    fn drop(&mut self) {
        if self.active {
            // No refund in Drop. The live store ledger entry stays charged
            // on accidental loss; normal shutdown must drain every owner.
            eprintln!(
                "weapp-simulator: abandoned charged static namespace {:?}",
                self.id
            );
        }
    }
}

#[derive(Debug)]
struct NamespaceCharge {
    reservation: Reservation,
}

#[derive(Debug)]
struct Ledger {
    store: u64,
    next_serial: u64,
    used: Capacity,
    limit: Capacity,
}

impl Ledger {
    fn reserve(&mut self) -> Result<Reservation, AdmissionError> {
        let used = self
            .used
            .checked_add(RUNTIME_CHARGE)
            .ok_or(AdmissionError::Capacity)?;
        if !used.within(self.limit) {
            return Err(AdmissionError::Capacity);
        }
        let serial = self
            .next_serial
            .checked_add(1)
            .ok_or(AdmissionError::IdentityExhausted)?;
        self.next_serial = serial;
        self.used = used;
        Ok(Reservation {
            id: NamespaceId {
                store: self.store,
                serial,
            },
            remaining: RUNTIME_CHARGE,
            active: true,
        })
    }

    fn retire_process(&mut self, charge: &mut Arc<NamespaceCharge>) -> Result<(), StoreFailure> {
        let owner = Arc::get_mut(charge).ok_or(StoreFailure::Invariant(
            "running charge unexpectedly borrowed",
        ))?;
        let token = &mut owner.reservation;
        if !token.active || token.id.store != self.store || token.remaining.finite_jobs != 1 {
            return Err(StoreFailure::Invariant(
                "finite slot was not owned exactly once",
            ));
        }
        let jobs = self
            .used
            .finite_jobs
            .checked_sub(1)
            .ok_or(StoreFailure::Invariant("finite slot ledger underflow"))?;
        // All checks precede either mutation: errors retain unchanged charge.
        self.used.finite_jobs = jobs;
        token.remaining.finite_jobs = 0;
        Ok(())
    }

    fn refund(&mut self, mut token: Reservation) -> Result<(), Reservation> {
        if !token.active || token.id.store != self.store {
            return Err(token);
        }
        let Some(used) = self.used.checked_sub(token.remaining) else {
            return Err(token);
        };
        self.used = used;
        token.active = false;
        Ok(())
    }
}

#[derive(Debug)]
struct ChargedJob {
    actual: ArtifactJob,
    pending: PendingRuntimeReceipt,
    charge: Arc<NamespaceCharge>,
}

#[derive(Debug)]
struct RetiringJob {
    actual: ArtifactJob,
    // A terminal completion retained on an invariant error is never discarded
    // merely because it could not be accepted. No caller can supply this.
    completion: Option<Box<ArtifactJobCompletion>>,
    charge: Arc<NamespaceCharge>,
}

#[derive(Debug)]
struct ChargedConstructionFailure {
    actual: ArtifactConstructionError,
    charge: Arc<NamespaceCharge>,
}

#[derive(Debug)]
struct ChargedRuntime {
    receipt: Arc<StaticRuntimeReceipt>,
    charge: Arc<NamespaceCharge>,
}

/// Private original Arc<RuntimeBody>, not another read or Vec allocation.
/// No Clone/Deref/raw Arc/files/receipt/charge extraction is provided.
pub(crate) struct BodyLease {
    // Field order matters: a borrower's bytes/files drop before its charge Arc.
    body: Arc<RuntimeBody>,
    charge: Arc<NamespaceCharge>,
}

impl std::fmt::Debug for BodyLease {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("BodyLease")
            .field("namespace", &self.namespace())
            .field("length", &self.bytes().len())
            .finish()
    }
}

impl BodyLease {
    pub(crate) fn bytes(&self) -> &[u8] {
        self.body.bytes()
    }

    pub(crate) fn namespace(&self) -> NamespaceId {
        self.charge.reservation.id
    }
}

#[derive(Debug)]
enum RetiredResources {
    Completion(Box<ArtifactJobCompletion>),
    Files(Arc<ArtifactFiles>),
    // Unreachable for today's private actual.poll path. Preserve BOTH actual
    // owners if an invariant changes, rather than dropping the unexpected one.
    Split {
        job_files: Arc<ArtifactFiles>,
        completion: Box<ArtifactJobCompletion>,
    },
}

fn cleanup_files(files: &mut Arc<ArtifactFiles>) -> Result<bool, StoreFailure> {
    let Some(owner) = Arc::get_mut(files) else {
        return Ok(false);
    };
    owner.cleanup().map_err(StoreFailure::Cleanup)?;
    if !owner.is_retired() {
        return Err(StoreFailure::Invariant(
            "cleanup did not retire the actual file owner",
        ));
    }
    Ok(true)
}

impl RetiredResources {
    fn cleanup(&mut self) -> Result<bool, StoreFailure> {
        match self {
            Self::Completion(completion) => cleanup_files(&mut completion.files),
            Self::Files(files) => cleanup_files(files),
            Self::Split {
                job_files,
                completion,
            } => {
                if !cleanup_files(job_files)? {
                    return Ok(false);
                }
                cleanup_files(&mut completion.files)
            }
        }
    }
}

#[derive(Debug)]
struct RetiredNamespace {
    resources: RetiredResources,
    charge: Arc<NamespaceCharge>,
}

#[derive(Debug)]
enum State {
    Running(Box<ChargedJob>),
    Construction(Box<ChargedConstructionFailure>),
    RetiringJob(Box<RetiringJob>),
    Captured(Box<ChargedRuntime>),
    // New lookup is revoked. Owned runtime inputs retain the original receipt
    // and files under this same namespace charge until their complete drop.
    RetiringCaptured(Box<ChargedRuntime>),
    Retired(Box<RetiredNamespace>),
    // Actual cleanup and byte-owner drop already succeeded, but a conservative
    // charge can remain if an impossible internal ownership invariant fails.
    Cleaned(Arc<NamespaceCharge>),
    RefundPending(Reservation),
}

#[derive(Debug)]
struct Entry {
    id: NamespaceId,
    state: State,
    diagnostic: Option<StoreFailure>,
}

/// Owns every admitted state in a pre-sized bounded slot array. No naked
/// completion/receipt/reservation is accepted. No current/publication pointer
/// exists: the future coordinator owns that decision independently.
#[must_use = "explicitly retire and drain this store before owner-lane shutdown"]
pub(crate) struct StaticRuntimeStore {
    ledger: Ledger,
    entries: Vec<Option<Entry>>,
    sources: Option<source_credit::SourceCredits>,
    source_root: Option<Reservation>,
    stages: Option<stage_store::StageStore>,
}

impl std::fmt::Debug for StaticRuntimeStore {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("StaticRuntimeStore")
            .field("used", &self.ledger.used)
            .field(
                "occupied",
                &self.entries.iter().filter(|entry| entry.is_some()).count(),
            )
            .finish()
    }
}

