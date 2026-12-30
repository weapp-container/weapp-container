const LIMIT: usize = 64;
const MAX_CAPTURE_AGE: Duration = Duration::from_secs(300);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct StrictU64(u64);

impl StrictU64 {
    pub const fn new(value: u64) -> Self {
        Self(value)
    }
    pub const fn get(self) -> u64 {
        self.0
    }
}
impl From<u64> for StrictU64 {
    fn from(value: u64) -> Self {
        Self(value)
    }
}
impl core::str::FromStr for StrictU64 {
    type Err = ConsentAuthorityError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        if value.is_empty()
            || (value.len() > 1 && value.starts_with('0'))
            || !value.bytes().all(|byte| byte.is_ascii_digit())
        {
            return Err(ConsentAuthorityError::InvalidInput);
        }
        value
            .parse()
            .map(Self)
            .map_err(|_| ConsentAuthorityError::InvalidInput)
    }
}
impl TryFrom<&str> for StrictU64 {
    type Error = ConsentAuthorityError;
    fn try_from(value: &str) -> Result<Self, Self::Error> {
        value.parse()
    }
}
impl Serialize for StrictU64 {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0.to_string())
    }
}
impl<'de> Deserialize<'de> for StrictU64 {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = String::deserialize(deserializer)?;
        Self::try_from(value.as_str()).map_err(serde::de::Error::custom)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ConsentKind {
    Profile,
    Phone,
}
impl ConsentKind {
    const fn index(self) -> usize {
        match self {
            Self::Profile => 0,
            Self::Phone => 1,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, try_from = "FenceWire")]
pub struct ConsentFence {
    pub protocol_version: String,
    pub scope_id: String,
    pub kind: ConsentKind,
    pub generation: StrictU64,
    pub revision: Option<StrictU64>,
    pub owner_revision: StrictU64,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct FenceWire {
    protocol_version: String,
    scope_id: String,
    kind: ConsentKind,
    generation: StrictU64,
    #[serde(deserialize_with = "required_revision")]
    revision: Option<StrictU64>,
    owner_revision: StrictU64,
}
fn required_revision<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<StrictU64>, D::Error> {
    Option::<StrictU64>::deserialize(deserializer)
}
impl TryFrom<FenceWire> for ConsentFence {
    type Error = ConsentAuthorityError;
    fn try_from(wire: FenceWire) -> Result<Self, Self::Error> {
        if wire.protocol_version != "1.0" || !container_ir::is_sha256(&wire.scope_id) {
            return Err(ConsentAuthorityError::InvalidInput);
        }
        Ok(Self {
            protocol_version: wire.protocol_version,
            scope_id: wire.scope_id,
            kind: wire.kind,
            generation: wire.generation,
            revision: wire.revision,
            owner_revision: wire.owner_revision,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ConsentState {
    pub revision: StrictU64,
    pub granted: bool,
    pub expires_in: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ConsentAuthorityError {
    #[error("invalid consent input")]
    InvalidInput,
    #[error("consent handle belongs to another authority")]
    WrongAuthority,
    #[error("consent owner has retired")]
    RetiredOwner,
    #[error("consent authority has no trusted baseline")]
    Uninitialized,
    #[error("consent is not granted or revocation is draining")]
    NotGranted,
    #[error("consent fence is stale")]
    StaleFence,
    #[error("consent authority requires explicit reconciliation")]
    ReconciliationRequired,
    #[error("consent observation, decision or grant expired")]
    Expired,
    #[error("consent authority bounded capacity reached")]
    Capacity,
    #[error("consent authority monotonic counter exhausted")]
    Exhausted,
    #[error("consent handle or operation was not found")]
    NotFound,
    #[error("consent receipt conflicts with the registered request")]
    Conflict,
    #[error("consent owner still has admitted disclosures")]
    NotDrained,
    #[error("consent authority mutex is poisoned")]
    Poisoned,
}
impl ConsentAuthorityError {
    pub const fn code(self) -> &'static str {
        match self {
            Self::InvalidInput | Self::WrongAuthority | Self::Conflict => "ERR_CONSENT_PROTOCOL",
            Self::RetiredOwner => "ERR_CONSENT_OWNER_RETIRED",
            Self::Uninitialized => "ERR_CONSENT_UNINITIALIZED",
            Self::NotGranted => "ERR_CONSENT_REVOKED",
            Self::StaleFence => "ERR_CONSENT_STALE",
            Self::ReconciliationRequired => "ERR_CONSENT_RECONCILIATION_REQUIRED",
            Self::Expired => "ERR_CONSENT_EXPIRED",
            Self::Capacity => "ERR_CONSENT_CAPACITY",
            Self::Exhausted => "ERR_CONSENT_EXHAUSTED",
            Self::NotFound => "ERR_CONSENT_NOT_FOUND",
            Self::NotDrained => "ERR_CONSENT_NOT_DRAINED",
            Self::Poisoned => "ERR_CONSENT_POISONED",
        }
    }
}
type Result<T, E = ConsentAuthorityError> = std::result::Result<T, E>;

#[derive(Clone, Debug)]
pub struct NativeConsentAuthority(Arc<Mutex<AuthorityState>>);
#[derive(Clone, Debug)]
pub struct ConsentOwner {
    authority: Weak<Mutex<AuthorityState>>,
    revision: u64,
    application: TrustedApplication,
    account: HostAccount,
    session_id: String,
    scope_id: String,
}
impl ConsentOwner {
    pub fn application(&self) -> &TrustedApplication {
        &self.application
    }
    pub fn account(&self) -> &HostAccount {
        &self.account
    }
    pub fn session_id(&self) -> &str {
        &self.session_id
    }
    pub fn owner_revision(&self) -> StrictU64 {
        self.revision.into()
    }
    pub fn scope_id(&self) -> &str {
        &self.scope_id
    }
}
#[derive(Clone, Debug)]
pub struct ConsentStamp {
    owner: ConsentOwner,
    fence: ConsentFence,
    captured_at: Instant,
}
impl ConsentStamp {
    pub fn fence(&self) -> &ConsentFence {
        &self.fence
    }
    pub fn owner(&self) -> &ConsentOwner {
        &self.owner
    }
}
#[derive(Clone, Debug)]
pub struct ConsentObservation {
    id: u64,
    stamp: ConsentStamp,
}
impl ConsentObservation {
    pub fn id(&self) -> StrictU64 {
        self.id.into()
    }
    pub fn fence(&self) -> &ConsentFence {
        self.stamp.fence()
    }
}
#[derive(Clone, Debug)]
pub struct ConsentDecisionAttempt {
    id: u64,
    stamp: ConsentStamp,
    call_id: String,
    decision_id: String,
}
impl ConsentDecisionAttempt {
    pub fn id(&self) -> StrictU64 {
        self.id.into()
    }
    pub fn call_id(&self) -> &str {
        &self.call_id
    }
    pub fn decision_id(&self) -> &str {
        &self.decision_id
    }
}
#[derive(Clone, Debug)]
pub struct ConsentRevocationAttempt {
    authority: Weak<Mutex<AuthorityState>>,
    operation_id: String,
    decision_id: String,
    attempt: u64,
}
impl ConsentRevocationAttempt {
    pub fn operation_id(&self) -> &str {
        &self.operation_id
    }
    pub fn decision_id(&self) -> &str {
        &self.decision_id
    }
    pub fn attempt(&self) -> StrictU64 {
        self.attempt.into()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ConsentOperationStatus {
    Pending,
    Complete,
    Failed,
    Superseded,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ConsentOperationPhase {
    Backend,
    Draining,
    Complete,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConsentOwnerReceipt {
    pub owner_revision: StrictU64,
    pub acknowledged: bool,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConsentOperationReceipt {
    pub operation_id: String,
    pub scope_id: String,
    pub kind: ConsentKind,
    pub generation: StrictU64,
    pub attempt: StrictU64,
    pub status: ConsentOperationStatus,
    pub phase: ConsentOperationPhase,
    pub backend_committed: bool,
    /// Unresolved decisions for this scope/kind, including older operations.
    pub backend_pending: StrictU64,
    pub revision: Option<StrictU64>,
    /// The highest verified backend revision known for the shared authority.
    pub authority_revision: Option<StrictU64>,
    pub owners: Vec<ConsentOwnerReceipt>,
    pub cleanup_pending: StrictU64,
    pub error: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AuthorityStatus {
    Uninitialized,
    Current,
    Fenced,
    ReconciliationRequired,
}
#[derive(Debug)]
struct KindState {
    generation: u64,
    revision: Option<u64>,
    granted: bool,
    expires_at: Option<Instant>,
    status: AuthorityStatus,
    active_operation: Option<String>,
    terminal_faults: BTreeSet<u64>,
}
impl Default for KindState {
    fn default() -> Self {
        Self {
            generation: 0,
            revision: None,
            granted: false,
            expires_at: None,
            status: AuthorityStatus::Uninitialized,
            active_operation: None,
            terminal_faults: BTreeSet::new(),
        }
    }
}
#[derive(Debug, Default)]
struct Scope {
    kinds: [KindState; 2],
}
#[derive(Debug)]
struct OwnerRecord {
    scope_id: String,
    active: bool,
    retired_drained: bool,
    installed: [Option<u64>; 2],
    cleaned: [Option<u64>; 2],
    permits: [u64; 2],
}
#[derive(Debug)]
struct ObservationRecord {
    stamp: ConsentStamp,
    deadline: Instant,
}
#[derive(Debug)]
struct DecisionRecord {
    handle: ConsentDecisionAttempt,
    deadline: Instant,
    result: Option<ConsentStamp>,
}
#[derive(Debug, PartialEq, Eq)]
enum RevocationRequester {
    Owner(u64),
    Native {
        version: String,
        pack_root: String,
        epoch: u64,
    },
}
#[derive(Debug)]
struct Operation {
    scope_id: String,
    kind: ConsentKind,
    generation: u64,
    decision_id: String,
    requester: RevocationRequester,
    expected_revision: Option<u64>,
    attempt: u64,
    backend_revision: Option<u64>,
    owners: BTreeMap<u64, bool>,
    status: ConsentOperationStatus,
    error: Option<String>,
}
#[derive(Debug, Default)]
struct AuthorityState {
    exhausted: bool,
    next_owner: u64,
    next_capture: u64,
    next_operation: u64,
    scopes: BTreeMap<String, Scope>,
    owners: BTreeMap<u64, OwnerRecord>,
    observations: BTreeMap<u64, ObservationRecord>,
    decisions: BTreeMap<u64, DecisionRecord>,
    operations: BTreeMap<String, Operation>,
    terminal_order: Vec<String>,
}

impl Default for NativeConsentAuthority {
    fn default() -> Self {
        Self::new()
    }
}
