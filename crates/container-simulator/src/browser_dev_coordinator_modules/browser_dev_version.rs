pub const BROWSER_DEV_VERSION: &str = "1.0";
const MAX_MESSAGE: usize = 2048;
// Match the real Worker product and admission loader, not the blob budget.
const MAX_INDEX_BYTES: u64 = 2 * 1024 * 1024;

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum CoordinatorError {
    #[error("ERR_PROTOCOL_VERSION: {0}")]
    Invalid(&'static str),
    #[error("ERR_CANCELLED: stale {0}")]
    Stale(&'static str),
    #[error("ERR_PERMISSION_DENIED: publication is not authorized")]
    Unauthorized,
    #[error("ERR_CANCELLED: another owner transition must finish first")]
    Busy,
    #[error("ERR_RENDER: owner close is unresolved; no second AppService may start")]
    CloseUncertain,
    #[error("ERR_CANCELLED: coordinator stopped or sequence exhausted")]
    Stopped,
}
type Result<T> = std::result::Result<T, CoordinatorError>;

/// JSON counters are always canonical decimal strings, including u64::MAX.
/// Numeric JSON, leading zeroes, signs, whitespace and overflow are rejected.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct WireU64(u64);
impl WireU64 {
    pub const fn new(value: u64) -> Self {
        Self(value)
    }
    pub const fn get(self) -> u64 {
        self.0
    }
}
impl Serialize for WireU64 {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0.to_string())
    }
}
impl<'de> Deserialize<'de> for WireU64 {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        use serde::de::Error;
        let text = String::deserialize(deserializer)?;
        let value = text.parse::<u64>().map_err(D::Error::custom)?;
        if value.to_string() != text {
            return Err(D::Error::custom("noncanonical u64 string"));
        }
        Ok(Self(value))
    }
}

fn version(value: &str) -> Result<()> {
    if value == BROWSER_DEV_VERSION {
        Ok(())
    } else {
        Err(CoordinatorError::Invalid("version"))
    }
}
fn identifier(value: &str) -> Result<()> {
    if !value.is_empty()
        && value.len() <= 128
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._:-".contains(&b))
        && value.as_bytes()[0].is_ascii_alphanumeric()
    {
        Ok(())
    } else {
        Err(CoordinatorError::Invalid("identifier"))
    }
}
fn hash(value: &str) -> Result<()> {
    if value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        Ok(())
    } else {
        Err(CoordinatorError::Invalid("sha256"))
    }
}
fn commit(value: &str) -> Result<()> {
    if matches!(value.len(), 40 | 64)
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        Ok(())
    } else {
        Err(CoordinatorError::Invalid("source commit"))
    }
}
fn route(value: &str) -> Result<()> {
    if value.is_empty()
        || value.len() > 1024
        || value.starts_with('/')
        || value
            .split('/')
            .any(|part| part.is_empty() || matches!(part, "." | ".."))
        || value
            .bytes()
            .any(|b| b.is_ascii_control() || b"\\?#%".contains(&b))
    {
        Err(CoordinatorError::Invalid("route"))
    } else {
        Ok(())
    }
}
fn message(value: &str) -> Result<()> {
    if value.is_empty() || value.len() > MAX_MESSAGE {
        Err(CoordinatorError::Invalid("message"))
    } else {
        Ok(())
    }
}
fn digest<T: Serialize>(value: &T) -> Result<String> {
    let bytes =
        serde_json::to_vec(value).map_err(|_| CoordinatorError::Invalid("binding encoding"))?;
    Ok(container_ir::hex_digest(&bytes))
}
fn valid_pack(report: &PortablePackReport) -> Result<()> {
    if report.schema_version != 1
        || report.revision == 0
        || !report.pack_directory.is_absolute()
        || report.routes.is_empty()
        || report.routes.len() > 65_536
    {
        return Err(CoordinatorError::Invalid("portable report"));
    }
    hash(&report.manifest_sha256)?;
    hash(&report.integrity_root)?;
    commit(&report.compiler_commit)?;
    for item in &report.routes {
        route(item)?;
    }
    let selected = report
        .selected_route
        .as_deref()
        .ok_or(CoordinatorError::Invalid("selected route"))?;
    if !report.routes.iter().any(|item| item == selected) {
        return Err(CoordinatorError::Invalid("selected route"));
    }
    Ok(())
}

/// Pins provided by the existing runtime-bundle producer and loader. These
/// identify retained bytes; they do not mint missing toolchain/sourcemap/GPU
/// evidence. Shape validation never substitutes for byte verification.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RuntimePins {
    /// SHA-256 of exact runtime-bundle.json bytes, not its logical bundleId.
    pub bundle_sha256: String,
    /// SHA-256 of the unchanged producer build-report.json bytes.
    pub producer_report_sha256: String,
    pub source_commit: String,
    /// Existing producer sourceSha256: UTF-8 JSON.stringify(sourceFiles).
    /// The pinned Node helper verifies this recipe; do not reserialize a Rust
    /// Value or hash source-snapshot.json and treat it as the same identity.
    pub source_inventory_sha256: String,
}
impl RuntimePins {
    fn validate(&self) -> Result<()> {
        commit(&self.source_commit)?;
        for value in [
            &self.bundle_sha256,
            &self.producer_report_sha256,
            &self.source_inventory_sha256,
        ] {
            hash(value)?;
        }
        Ok(())
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StartupIntentPin {
    pub revision: WireU64,
    /// Exact UTF-8 startup intent bytes, before adding the generated pack index.
    /// Its hash cannot depend on the output of this stage job.
    pub sha256: String,
    pub metrics_revision: WireU64,
}
impl StartupIntentPin {
    fn validate(&self) -> Result<()> {
        hash(&self.sha256)?;
        if self.revision.get() == 0 {
            return Err(CoordinatorError::Invalid("startup revision"));
        }
        Ok(())
    }
}

/// The exact startup JSON bytes produced by the existing product config
/// serializer. Its index-dependent hash is known only after staging succeeds.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StartupPin {
    pub revision: WireU64,
    pub sha256: String,
    pub metrics_revision: WireU64,
}

/// Not Clone, Deserialize or Serialize: every stage publication and activation
/// consumes a distinct immediate supervisor check. The trusted owner loop must
/// obtain a NEW check immediately before each mint, with no await in between.
/// This is an in-process sequencing API, not a capability against dishonest Rust.
#[derive(Debug)]
pub struct PublicationApproval {
    report: PortablePackReport,
    expected_control_revision: WireU64,
}
impl PublicationApproval {
    pub fn from_supervisor_check(
        report: &PortablePackReport,
        expected_control_revision: WireU64,
        check: &PortablePublicationCheck,
    ) -> Result<Self> {
        if !check.authorized || !check.events.is_empty() {
            return Err(CoordinatorError::Unauthorized);
        }
        valid_pack(report)?;
        Ok(Self {
            report: report.clone(),
            expected_control_revision,
        })
    }
}

/// Safe wire projection. Complete PortablePackReport, including its native
/// pack_directory, remains private in every stage and owner binding.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PortableDescriptor {
    pub version: &'static str,
    pub pack_generation: WireU64,
    pub source_revision: WireU64,
    pub compiler_receipt_sequence: WireU64,
    pub manifest_sha256: String,
    pub integrity_root: String,
    pub compiler_commit: String,
    pub selected_route: String,
}
impl From<&PortablePackReport> for PortableDescriptor {
    fn from(value: &PortablePackReport) -> Self {
        Self {
            version: BROWSER_DEV_VERSION,
            pack_generation: WireU64(value.revision),
            source_revision: WireU64(value.publication_token.source_revision),
            compiler_receipt_sequence: WireU64(value.publication_token.compiler_receipt_sequence),
            manifest_sha256: value.manifest_sha256.clone(),
            integrity_root: value.integrity_root.clone(),
            compiler_commit: value.compiler_commit.clone(),
            selected_route: value.selected_route.clone().unwrap_or_default(),
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TransportBackend {
    BrowserView,
    ExternalFrame,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct IndexPin {
    pub sha256: String,
    pub size: WireU64,
}
impl IndexPin {
    fn validate(&self) -> Result<()> {
        hash(&self.sha256)?;
        if self.size.get() == 0 || self.size.get() > MAX_INDEX_BYTES {
            return Err(CoordinatorError::Invalid("index size"));
        }
        Ok(())
    }
}
/// Returned only after the actual immutable site builder/admission verified bytes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StageArtifact {
    pub version: String,
    pub site_id: WireU64,
    pub input_binding_sha256: String,
    pub manifest_sha256: String,
    pub integrity_root: String,
    pub index: IndexPin,
    /// Hash of the verified builder-owned site.json; the coordinator offer is
    /// a separate projection and is not recursively hashed into this file.
    pub descriptor_sha256: String,
    pub runtime_bundle_sha256: String,
    pub startup_intent_sha256: String,
    pub startup_sha256: String,
    pub transport_backend: TransportBackend,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SiteDescriptor {
    pub version: &'static str,
    pub run_id: String,
    pub site_id: WireU64,
    pub token_id: String,
    pub portable: PortableDescriptor,
    pub runtime: RuntimePins,
    pub startup: StartupPin,
    pub index: IndexPin,
    pub descriptor_sha256: String,
    pub transport_backend: TransportBackend,
    pub runtime_base_url: String,
    pub index_url: String,
    pub descriptor_url: String,
}

/// Opaque stage job identity. Clone is for the owned job's correlation only;
/// the coordinator accepts at most one completion. Never send this to clients.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StageTicket {
    run_id: String,
    site_id: WireU64,
    input_binding_sha256: String,
    source_epoch: WireU64,
    configuration_epoch: WireU64,
    report: PortablePackReport,
    runtime: RuntimePins,
    startup: StartupIntentPin,
}
impl StageTicket {
    pub fn run_id(&self) -> &str {
        &self.run_id
    }

    pub fn site_id(&self) -> WireU64 {
        self.site_id
    }
    pub fn input_binding_sha256(&self) -> &str {
        &self.input_binding_sha256
    }
    pub fn pack_report(&self) -> &PortablePackReport {
        &self.report
    }
    pub fn runtime_pins(&self) -> &RuntimePins {
        &self.runtime
    }
    pub fn startup_intent_pin(&self) -> &StartupIntentPin {
        &self.startup
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
struct StagedSite {
    ticket: StageTicket,
    descriptor: SiteDescriptor,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PreviewLease {
    pub version: String,
    pub run_id: String,
    pub preview_id: String,
    pub lease_revision: WireU64,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ActivationBinding {
    pub version: String,
    pub run_id: String,
    pub site_id: WireU64,
    pub token_id: String,
    pub activation_id: WireU64,
    pub preview: PreviewLease,
    pub startup_revision: WireU64,
    pub runtime_bundle_sha256: String,
    pub index_sha256: String,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ActivationPermit {
    pub binding: ActivationBinding,
    pub control_revision: WireU64,
}
/// A server-registered wrapper identity exists BEFORE constructing/loading the
/// actual WorkerWebSession. Even partial startup must close this exact wrapper.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OwnerKey {
    pub activation_id: WireU64,
    pub owner_serial: WireU64,
    pub client_owner_id: String,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StartTicket {
    pub binding: ActivationBinding,
    pub start_revision: WireU64,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OwnerStartPermit {
    pub binding: ActivationBinding,
    pub owner: OwnerKey,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CloseTicket {
    pub version: String,
    pub close_revision: WireU64,
    pub terminal_cleanup_revision: WireU64,
    pub preview: PreviewLease,
    pub owner: OwnerKey,
    pub replaces_with_activation: Option<WireU64>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", content = "instruction", rename_all = "kebab-case")]
pub enum BeginActivation {
    Close(CloseTicket),
    Start(StartTicket),
}

/// The actual RPC allocation can exist before pack admission creates an
/// OwnerTuple. It does not imply application load or runtime readiness.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RpcIdentity {
    pub worker_epoch: String,
    pub session_id: String,
}
impl RpcIdentity {
    pub(crate) fn validate(&self) -> Result<()> {
        identifier(&self.worker_epoch)?;
        identifier(&self.session_id)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OwnerTuple {
    pub worker_epoch: String,
    pub session_id: String,
    /// Existing WorkerWebSession uses the pack INDEX SHA, not manifest SHA.
    pub pack_sha256: String,
    pub transport_backend: TransportBackend,
}
impl OwnerTuple {
    pub(crate) fn validate(&self) -> Result<()> {
        identifier(&self.worker_epoch)?;
        identifier(&self.session_id)?;
        hash(&self.pack_sha256)
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum EvidenceOrigin {
    BrowserReported,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RuntimeReadyReceipt {
    pub version: String,
    pub evidence_origin: EvidenceOrigin,
    pub binding: ActivationBinding,
    pub owner_key: OwnerKey,
    pub owner: OwnerTuple,
    pub engine_provider: String,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum PresentedPublication {
    BrowserView { page_id: String, revision: WireU64 },
    ExternalFrame { render_revision: WireU64 },
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PresentedReceipt {
    pub version: String,
    pub evidence_origin: EvidenceOrigin,
    pub binding: ActivationBinding,
    pub owner_key: OwnerKey,
    pub owner: OwnerTuple,
    pub presentation_revision: WireU64,
    pub surface_generation: WireU64,
    pub metrics_revision: WireU64,
    pub page_id: String,
    pub route_path: String,
    pub template_revision: WireU64,
    pub publication: PresentedPublication,
    pub input_enabled: bool,
    pub accepted_current: bool,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CoordinatorDiagnostic {
    pub version: &'static str,
    pub control_revision: WireU64,
    pub terminal_cleanup_revision: WireU64,
    pub code: String,
    pub message: String,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum OwnerPhase {
    Starting,
    RuntimeReady,
    Presented,
    Closing,
    CloseUncertain,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum SitePhase {
    Absent,
    Staging,
    Ready,
    Failed,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum RuntimePhase {
    Absent,
    Starting,
    Ready,
    Retiring,
    CloseUncertain,
    Failed,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum PresentationPhase {
    Absent,
    WaitingForRuntime,
    WaitingForPresentation,
    Ready,
    Retiring,
    CloseUncertain,
    Failed,
}
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CoordinatorSnapshot {
    pub version: &'static str,
    pub run_id: String,
    pub control_revision: WireU64,
    /// Cleanup may continue after authority sequence exhaustion. Clients order
    /// snapshots by this pair, never by controlRevision alone.
    pub terminal_cleanup_revision: WireU64,
    pub stopped: bool,
    pub portable: Option<PortableDescriptor>,
    pub portable_current: bool,
    pub site_phase: SitePhase,
    pub offered_site: Option<SiteDescriptor>,
    pub preview: Option<PreviewLease>,
    pub owner_key: Option<OwnerKey>,
    pub owner_phase: Option<OwnerPhase>,
    pub owner_matches_source: bool,
    pub runtime_phase: RuntimePhase,
    pub presentation_phase: PresentationPhase,
    pub activation_id: Option<WireU64>,
    pub activation_phase: Option<&'static str>,
    /// A correlated report of a past load, not an independent current-ready bit.
    pub runtime_ready: Option<RuntimeReadyReceipt>,
    pub presented_ready: Option<PresentedReceipt>,
    pub source_diagnostic: Option<CoordinatorDiagnostic>,
    pub site_diagnostic: Option<CoordinatorDiagnostic>,
    pub owner_diagnostic: Option<CoordinatorDiagnostic>,
    /// True only after a successful exact close; never claims a JS rollback.
    pub previous_owner_closed: bool,
}
#[derive(Clone, Debug)]
struct OwnerRecord {
    key: OwnerKey,
    site: StagedSite,
    binding: ActivationBinding,
    phase: OwnerPhase,
    runtime: Option<RuntimeReadyReceipt>,
    presented: Option<PresentedReceipt>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
enum ActivationPhase {
    Granted,
    Closing,
    StartAllowed(WireU64),
}
#[derive(Clone, Debug)]
struct Activation {
    permit: ActivationPermit,
    site: StagedSite,
    previous_owner: Option<OwnerKey>,
    phase: ActivationPhase,
}

/// One executing-or-possibly-executing owner slot. Work is bounded to one stage,
/// one offer, one activation and one close. External resources/history have
/// separate owners; this state machine never frees files or closes a Worker.
#[derive(Debug)]
pub struct BrowserDevCoordinator {
    run_id: String,
    control_revision: WireU64,
    terminal_cleanup_revision: WireU64,
    source_epoch: WireU64,
    configuration_epoch: WireU64,
    runtime: RuntimePins,
    startup: StartupIntentPin,
    stopped: bool,
    portable: Option<PortablePackReport>,
    portable_current: bool,
    stage: Option<StageTicket>,
    offer: Option<StagedSite>,
    site_phase: SitePhase,
    preview: Option<PreviewLease>,
    activation: Option<Activation>,
    owner: Option<OwnerRecord>,
    close: Option<CloseTicket>,
    source_diagnostic: Option<CoordinatorDiagnostic>,
    site_diagnostic: Option<CoordinatorDiagnostic>,
    owner_diagnostic: Option<CoordinatorDiagnostic>,
    previous_owner_closed: bool,
}
