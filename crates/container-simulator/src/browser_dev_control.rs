//! Bounded correlation and final receipts for the browser development owner.
//!
//! No clock, filesystem, socket, process, thread, callback or coordinator mutation.
//! `std::io::Write` below writes only into a capped in-memory Vec. The owner loop
//! supplies deadlines, source barriers, authenticated run/client identity and actual
//! coordinator results. Never call a coordinator operation again to recover a reply.

use crate::browser_dev_coordinator::{
    ActivationPermit, BeginActivation, CloseTicket, CoordinatorSnapshot, EvidenceOrigin, OwnerKey,
    OwnerStartPermit, OwnerTuple, PresentedReceipt, PreviewLease, RpcIdentity, RuntimeReadyReceipt,
    StartTicket, WireU64, BROWSER_DEV_VERSION,
};
use serde::ser::{SerializeMap, SerializeSeq};
use serde::{Deserialize, Serialize, Serializer};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io::Write;
use std::sync::Arc;

pub const MAX_CONTROL_REQUEST_BYTES: usize = 64 * 1024;
pub const MAX_CONTROL_FINAL_BYTES: usize = 256 * 1024;
pub const MAX_CONTROL_RETIREMENT_BYTES: usize = 4096;
pub const MAX_CONTROL_RETIREMENT_ENTRIES: usize = 64;
pub const BROWSER_WORKER_CLOSE_VERSION: &str = "1.0";
const MAX_JSON_DEPTH: usize = 32;
const MAX_JSON_NODES: usize = 4096;
// Per-entry fixed accounting includes small DTO strings, hashes and map metadata.
// This is a conservative logical retained-byte charge, not an allocator/RSS claim.
const ENTRY_OVERHEAD: usize = 4096;

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ControlError {
    #[error("ERR_PROTOCOL_VERSION: invalid {0}")]
    Invalid(&'static str),
    #[error("ERR_PERMISSION_DENIED: wrong control run/client")]
    WrongIdentity,
    #[error("ERR_PROTOCOL_VERSION: requestId reused with different command/payload")]
    Conflict,
    #[error("ERR_CANCELLED: old unseen/retired request; mutation replay is forbidden")]
    RetiredOrUnseen,
    #[error("ERR_CANCELLED: control capacity exhausted before execution")]
    Capacity,
    #[error("ERR_CANCELLED: request is not queued")]
    NotQueued,
    #[error("ERR_CANCELLED: execution ticket is stale or no longer executing")]
    NotExecuting,
    #[error("ERR_PROTOCOL_VERSION: control value exceeds its retained-byte bound")]
    TooLarge,
    #[error("ERR_CANCELLED: final acknowledgement does not match retained bytes")]
    AckMismatch,
}
type Result<T> = std::result::Result<T, ControlError>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ControlCommand {
    Snapshot,
    IssueActivation,
    CancelActivation,
    BeginActivation,
    FinishClose,
    AbandonStart,
    StartOwner,
    FailOwner,
    RuntimeReady,
    PresentedReady,
    RetryClose,
    Stop,
}
impl ControlCommand {
    fn lane(self) -> Lane {
        match self {
            Self::CancelActivation
            | Self::FinishClose
            | Self::AbandonStart
            | Self::FailOwner
            | Self::RetryClose
            | Self::Stop => Lane::Cleanup,
            _ => Lane::Normal,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Lane {
    Normal,
    Cleanup,
}
impl Lane {
    fn namespace(self) -> &'static str {
        match self {
            Self::Normal => "control",
            Self::Cleanup => "cleanup",
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct IncomingRequest {
    version: String,
    request_id: String,
    command: ControlCommand,
    payload: Value,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EmptyPayload {}
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct IssueActivationPayload {
    pub preview: PreviewLease,
    pub site_id: WireU64,
    pub expected_control_revision: WireU64,
}
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CancelActivationPayload {
    pub preview: PreviewLease,
    pub permit: ActivationPermit,
}
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BeginActivationPayload {
    pub permit: ActivationPermit,
}
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StartOwnerPayload {
    pub ticket: StartTicket,
    pub client_owner_id: String,
}
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AbandonStartPayload {
    pub ticket: StartTicket,
}
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FailOwnerPayload {
    pub owner_key: OwnerKey,
    pub message: String,
}
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RetryClosePayload {
    pub preview: PreviewLease,
    pub expected_control_revision: WireU64,
    pub expected_terminal_cleanup_revision: WireU64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ErrorFact {
    pub code: String,
    pub message: String,
}
impl ErrorFact {
    pub fn new(code: &str, message: &str) -> Result<Self> {
        if code.is_empty() || code.len() > 128 || message.is_empty() || message.len() > 2048 {
            return Err(ControlError::Invalid("bounded error fact"));
        }
        Ok(Self {
            code: code.to_owned(),
            message: message.to_owned(),
        })
    }
    fn validate(&self) -> Result<()> {
        Self::new(&self.code, &self.message).map(|_| ())
    }
}

/// Shape only. A report of the SAME wrapper's actual close barrier, including
/// RPC allocation before pack admission. These fields cannot prove cleanup or
/// grant authority. The integrating owner must retain the actual local barrier.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BrowserWorkerCloseReceipt {
    pub version: String,
    pub closed: bool,
    pub worker_closed: bool,
    pub owned_mount_removed: bool,
    #[serde(deserialize_with = "required_nullable")]
    pub owner: Option<OwnerTuple>,
    #[serde(deserialize_with = "required_nullable")]
    pub rpc_identity: Option<RpcIdentity>,
    #[serde(deserialize_with = "required_nullable")]
    pub worker_final: Option<Value>,
}

// deserialize_with deliberately makes these fields REQUIRED even though null
// is valid. Serde's default Option handling would accept a missing identity.
fn required_nullable<'de, D, T>(deserializer: D) -> std::result::Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer)
}

impl BrowserWorkerCloseReceipt {
    fn validate_shape(&self) -> Result<()> {
        if self.version != BROWSER_WORKER_CLOSE_VERSION
            || !self.closed
            || !self.worker_closed
            || !self.owned_mount_removed
        {
            return Err(ControlError::Invalid("worker close receipt"));
        }
        if let Some(rpc) = &self.rpc_identity {
            rpc.validate()
                .map_err(|_| ControlError::Invalid("worker close RPC identity"))?;
            if !self
                .worker_final
                .as_ref()
                .and_then(Value::as_object)
                .is_some_and(|result| result.get("closed") == Some(&Value::Bool(true)))
            {
                return Err(ControlError::Invalid("worker close final"));
            }
        } else if self.worker_final.is_some() {
            return Err(ControlError::Invalid("worker final without RPC allocation"));
        }
        if let Some(owner) = &self.owner {
            owner
                .validate()
                .map_err(|_| ControlError::Invalid("worker close owner tuple"))?;
            let Some(rpc) = &self.rpc_identity else {
                return Err(ControlError::Invalid(
                    "worker close owner without RPC identity",
                ));
            };
            if owner.worker_epoch != rpc.worker_epoch || owner.session_id != rpc.session_id {
                return Err(ControlError::Invalid("worker close identity mismatch"));
            }
        }
        Ok(())
    }
}

/// Shape only. These are untrusted browser reports. The actual HTTP owner adapter
/// must correlate the exact registered intent/local barrier before deriving the
/// boolean passed to coordinator.finish_close. This DTO grants no JS authority.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BrowserCloseReport {
    pub evidence_origin: EvidenceOrigin,
    pub success: bool,
    pub pending_actual: bool,
    pub owner_key: Option<OwnerKey>,
    pub outcome: Option<String>,
    pub receipt: Option<BrowserWorkerCloseReceipt>,
    pub worker_closed: Option<bool>,
    pub owned_mount_removed: Option<bool>,
    pub error: Option<ErrorFact>,
}
impl BrowserCloseReport {
    fn validate_shape(&self, ticket: &CloseTicket) -> Result<()> {
        if !self.success {
            if self.owner_key.is_some()
                || self.outcome.is_some()
                || self.receipt.is_some()
                || self.worker_closed.is_some()
                || self.owned_mount_removed.is_some()
            {
                return Err(ControlError::Invalid("failure close report"));
            }
            return self
                .error
                .as_ref()
                .ok_or(ControlError::Invalid("close error"))?
                .validate();
        }
        if self.pending_actual
            || self.owner_key.as_ref() != Some(&ticket.owner)
            || self.error.is_some()
        {
            return Err(ControlError::Invalid("success close report"));
        }
        match self.outcome.as_deref() {
            Some("closed")
                if self.worker_closed.is_none() && self.owned_mount_removed.is_none() =>
            {
                self.receipt
                    .as_ref()
                    .ok_or(ControlError::Invalid("worker close receipt missing"))?
                    .validate_shape()
            }
            Some("never-constructed")
                if self.receipt.is_none()
                    && self.worker_closed == Some(true)
                    && self.owned_mount_removed == Some(true) =>
            {
                Ok(())
            }
            _ => Err(ControlError::Invalid("close outcome")),
        }
    }
}
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FinishClosePayload {
    pub ticket: CloseTicket,
    pub close_final: BrowserCloseReport,
}

#[derive(Clone, Debug)]
pub enum ControlOperation {
    Snapshot(EmptyPayload),
    IssueActivation(IssueActivationPayload),
    CancelActivation(CancelActivationPayload),
    BeginActivation(BeginActivationPayload),
    FinishClose(FinishClosePayload),
    AbandonStart(AbandonStartPayload),
    StartOwner(StartOwnerPayload),
    FailOwner(FailOwnerPayload),
    RuntimeReady(RuntimeReadyReceipt),
    PresentedReady(PresentedReceipt),
    RetryClose(RetryClosePayload),
    Stop(EmptyPayload),
}
fn decode_payload(command: ControlCommand, payload: Value) -> Result<ControlOperation> {
    fn decode<T: serde::de::DeserializeOwned>(value: Value) -> Result<T> {
        serde_json::from_value(value).map_err(|_| ControlError::Invalid("typed control payload"))
    }
    let operation = match command {
        ControlCommand::Snapshot => ControlOperation::Snapshot(decode(payload)?),
        ControlCommand::IssueActivation => ControlOperation::IssueActivation(decode(payload)?),
        ControlCommand::CancelActivation => ControlOperation::CancelActivation(decode(payload)?),
        ControlCommand::BeginActivation => ControlOperation::BeginActivation(decode(payload)?),
        ControlCommand::FinishClose => ControlOperation::FinishClose(decode(payload)?),
        ControlCommand::AbandonStart => ControlOperation::AbandonStart(decode(payload)?),
        ControlCommand::StartOwner => ControlOperation::StartOwner(decode(payload)?),
        ControlCommand::FailOwner => ControlOperation::FailOwner(decode(payload)?),
        ControlCommand::RuntimeReady => ControlOperation::RuntimeReady(decode(payload)?),
        ControlCommand::PresentedReady => ControlOperation::PresentedReady(decode(payload)?),
        ControlCommand::RetryClose => ControlOperation::RetryClose(decode(payload)?),
        ControlCommand::Stop => ControlOperation::Stop(decode(payload)?),
    };
    match &operation {
        ControlOperation::FinishClose(value) => value.close_final.validate_shape(&value.ticket)?,
        ControlOperation::FailOwner(value)
            if value.message.is_empty() || value.message.len() > 2048 =>
        {
            return Err(ControlError::Invalid("owner failure message"));
        }
        ControlOperation::StartOwner(value) => valid_identifier(&value.client_owner_id, 128)?,
        _ => {}
    }
    Ok(operation)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ControlIdentity {
    pub version: &'static str,
    pub run_id: String,
    pub request_id: String,
    pub command: ControlCommand,
    pub payload_sha256: String,
    // Local identity used for ordering; no new commandId field on the JS wire.
    #[serde(skip)]
    serial: WireU64,
}
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QueuedReceipt {
    #[serde(flatten)]
    pub identity: ControlIdentity,
    pub status: &'static str,
}
#[derive(Clone, Debug)]
struct BoundRequest {
    identity: ControlIdentity,
    canonical: Arc<[u8]>,
}
impl BoundRequest {
    fn decode(&self) -> Result<ControlOperation> {
        let request: IncomingRequest = serde_json::from_slice(&self.canonical)
            .map_err(|_| ControlError::Invalid("retained request"))?;
        decode_payload(request.command, request.payload)
    }
    fn queued(&self) -> QueuedReceipt {
        QueuedReceipt {
            identity: self.identity.clone(),
            status: "queued",
        }
    }
}

/// Exact result DTOs; each variant is serialized as its inner DTO (or null), not
/// as an invented enum wrapper. `Unit` matches only operations returning null.
#[derive(Clone, Debug)]
pub enum ControlResult {
    Snapshot(Box<CoordinatorSnapshot>),
    IssueActivation(ActivationPermit),
    BeginActivation(BeginActivation),
    FinishClose(Option<StartTicket>),
    StartOwner(OwnerStartPermit),
    FailOwner(CloseTicket),
    RetryClose(CloseTicket),
    Stop(Option<CloseTicket>),
    Unit,
}
impl ControlResult {
    fn matches(&self, command: ControlCommand) -> bool {
        matches!(
            (self, command),
            (Self::Snapshot(_), ControlCommand::Snapshot)
                | (Self::IssueActivation(_), ControlCommand::IssueActivation)
                | (Self::BeginActivation(_), ControlCommand::BeginActivation)
                | (Self::FinishClose(_), ControlCommand::FinishClose)
                | (Self::StartOwner(_), ControlCommand::StartOwner)
                | (Self::FailOwner(_), ControlCommand::FailOwner)
                | (Self::RetryClose(_), ControlCommand::RetryClose)
                | (Self::Stop(_), ControlCommand::Stop)
                | (
                    Self::Unit,
                    ControlCommand::CancelActivation
                        | ControlCommand::AbandonStart
                        | ControlCommand::RuntimeReady
                        | ControlCommand::PresentedReady
                )
        )
    }
}
impl Serialize for ControlResult {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        match self {
            Self::Snapshot(value) => value.serialize(serializer),
            Self::IssueActivation(value) => value.serialize(serializer),
            Self::BeginActivation(value) => value.serialize(serializer),
            Self::FinishClose(value) => value.serialize(serializer),
            Self::StartOwner(value) => value.serialize(serializer),
            Self::FailOwner(value) | Self::RetryClose(value) => value.serialize(serializer),
            Self::Stop(value) => value.serialize(serializer),
            Self::Unit => serializer.serialize_unit(),
        }
    }
}
#[derive(Clone, Debug)]
pub enum FinalOutcome {
    Ok(Box<ControlResult>),
    Error(ErrorFact),
}
#[derive(Clone, Debug)]
pub struct FinalDraft {
    pub snapshot: CoordinatorSnapshot,
    pub outcome: FinalOutcome,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct FinalEnvelope<'a> {
    version: &'static str,
    request_id: &'a str,
    command: ControlCommand,
    status: &'static str,
    snapshot: &'a CoordinatorSnapshot,
    #[serde(skip_serializing_if = "Option::is_none")]
    result: Option<&'a ControlResult>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<&'a ErrorFact>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum TombstoneKind {
    NeverExecuted,
    ExecutionUncertain,
    FinalCompacted,
}
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ControlTombstone {
    pub identity: ControlIdentity,
    pub kind: TombstoneKind,
    pub error: ErrorFact,
    pub final_sha256: Option<String>,
}
#[derive(Clone, Debug)]
pub enum ControlLookup {
    Queued(QueuedReceipt),
    Executing(QueuedReceipt),
    Final(Arc<Vec<u8>>),
    Tombstone(ControlTombstone),
}
#[derive(Clone, Debug)]
enum EntryState {
    Queued,
    Executing,
    Prepared(Arc<Vec<u8>>),
    Final(Arc<Vec<u8>>),
    Tombstone(ControlTombstone),
}
#[derive(Clone, Debug)]
struct Entry {
    request: BoundRequest,
    state: EntryState,
    charge: usize,
}
impl Entry {
    fn lookup(&self) -> ControlLookup {
        match &self.state {
            EntryState::Queued => ControlLookup::Queued(self.request.queued()),
            EntryState::Executing | EntryState::Prepared(_) => {
                ControlLookup::Executing(self.request.queued())
            }
            EntryState::Final(bytes) => ControlLookup::Final(Arc::clone(bytes)),
            EntryState::Tombstone(value) => ControlLookup::Tombstone(value.clone()),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct LaneLimit {
    pub max_entries: usize,
    pub max_bytes: usize,
}
#[derive(Clone, Copy, Debug)]
pub struct ControlLimits {
    pub normal: LaneLimit,
    pub cleanup: LaneLimit,
}
impl Default for ControlLimits {
    fn default() -> Self {
        Self {
            normal: LaneLimit {
                max_entries: 4096,
                max_bytes: 16 * 1024 * 1024,
            },
            cleanup: LaneLimit {
                max_entries: 16_416,
                max_bytes: 8 * 1024 * 1024,
            },
        }
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LaneUsage {
    pub entries: usize,
    pub bytes: usize,
}

#[derive(Clone, Debug)]
pub struct ExecutionTicket {
    identity: ControlIdentity,
}
impl ExecutionTicket {
    pub fn identity(&self) -> &ControlIdentity {
        &self.identity
    }
}
#[derive(Debug)]
pub struct BegunControl {
    pub ticket: ExecutionTicket,
    pub operation: ControlOperation,
}
#[derive(Debug)]
#[must_use = "commit the retained final, or recover it using the exact execution ticket"]
pub struct PreparedFinal {
    ticket: ExecutionTicket,
}
/// An authenticated acknowledgement compacts an original retained final only.
/// Retired/unseen IDs are errors: their original final hash is no longer known.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum FinalAckOutcome {
    Compacted,
    AlreadyCompacted,
}

#[derive(Clone, Debug)]
pub struct FinalAcknowledgement {
    pub identity: ControlIdentity,
    pub final_sha256: String,
}

/// An explicitly negotiated retirement transaction, outside mutation serials.
/// All decimal fields use the same canonical string encoding as control IDs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ControlRetirementRequest {
    pub version: String,
    pub lane: Lane,
    pub previous_through: WireU64,
    pub through_serial: WireU64,
    pub prefix_sha256: String,
}
impl ControlRetirementRequest {
    pub fn validate(&self) -> Result<()> {
        if self.version != BROWSER_DEV_VERSION
            || self.through_serial.get() <= self.previous_through.get()
            || self.prefix_sha256.len() != 64
            || !self
                .prefix_sha256
                .bytes()
                .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'))
        {
            return Err(ControlError::Invalid("retirement request"));
        }
        Ok(())
    }
}

/// The original success is retained once per lane. Exact lost-reply retries
/// return this same value; no new mutation or recursive final ACK is created.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ControlRetirementReply {
    pub version: &'static str,
    pub run_id: String,
    pub client_id: String,
    pub lane: Lane,
    pub previous_through: WireU64,
    pub through_serial: WireU64,
    pub prefix_sha256: String,
    pub retired_count: usize,
    pub outcome: &'static str,
}

#[derive(Debug, Default)]
struct RetirementState {
    through: u64,
    // Fixed count: one bounded request/reply per lane, never a growing ledger.
    latest: Option<(ControlRetirementRequest, ControlRetirementReply)>,
}

/// One run + one authenticated/elected manager client. A replacement client
/// requires the owner adapter's lease transfer/cleanup protocol and a NEW ledger;
/// never reset this ledger to make an ambiguous old request appear new.
#[derive(Debug)]
pub struct ControlLedger {
    run_id: String,
    client_id: String,
    normal_highest: WireU64,
    cleanup_highest: WireU64,
    entries: BTreeMap<(Lane, u64), Entry>,
    limits: ControlLimits,
    normal: LaneUsage,
    cleanup: LaneUsage,
    normal_retirement: RetirementState,
    cleanup_retirement: RetirementState,
}
include!("control_ledger.rs");

fn valid_identifier(value: &str, max: usize) -> Result<()> {
    if value.is_empty()
        || value.len() > max
        || !value.as_bytes()[0].is_ascii_alphanumeric()
        || !value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._:-".contains(&b))
    {
        Err(ControlError::Invalid("identifier"))
    } else {
        Ok(())
    }
}
fn check_json(value: &Value, depth: usize, nodes: &mut usize) -> Result<()> {
    *nodes += 1;
    if depth > MAX_JSON_DEPTH || *nodes > MAX_JSON_NODES {
        return Err(ControlError::TooLarge);
    }
    match value {
        Value::Array(values) => {
            for value in values {
                check_json(value, depth + 1, nodes)?;
            }
        }
        Value::Object(values) => {
            for value in values.values() {
                check_json(value, depth + 1, nodes)?;
            }
        }
        _ => {}
    }
    Ok(())
}
/// Unlike serde_json::Value's default map decoding, control input rejects
/// duplicate object keys at every depth rather than silently choosing a value.
struct UniqueValue(Value);
impl<'de> Deserialize<'de> for UniqueValue {
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        struct UniqueVisitor;
        impl<'de> serde::de::Visitor<'de> for UniqueVisitor {
            type Value = UniqueValue;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("JSON with unique object keys")
            }
            fn visit_bool<E: serde::de::Error>(
                self,
                value: bool,
            ) -> std::result::Result<Self::Value, E> {
                Ok(UniqueValue(Value::Bool(value)))
            }
            fn visit_i64<E: serde::de::Error>(
                self,
                value: i64,
            ) -> std::result::Result<Self::Value, E> {
                Ok(UniqueValue(Value::from(value)))
            }
            fn visit_u64<E: serde::de::Error>(
                self,
                value: u64,
            ) -> std::result::Result<Self::Value, E> {
                Ok(UniqueValue(Value::from(value)))
            }
            fn visit_f64<E: serde::de::Error>(
                self,
                value: f64,
            ) -> std::result::Result<Self::Value, E> {
                serde_json::Number::from_f64(value)
                    .map(|value| UniqueValue(Value::Number(value)))
                    .ok_or_else(|| E::custom("nonfinite JSON number"))
            }
            fn visit_str<E: serde::de::Error>(
                self,
                value: &str,
            ) -> std::result::Result<Self::Value, E> {
                Ok(UniqueValue(Value::String(value.to_owned())))
            }
            fn visit_string<E: serde::de::Error>(
                self,
                value: String,
            ) -> std::result::Result<Self::Value, E> {
                Ok(UniqueValue(Value::String(value)))
            }
            fn visit_none<E: serde::de::Error>(self) -> std::result::Result<Self::Value, E> {
                Ok(UniqueValue(Value::Null))
            }
            fn visit_unit<E: serde::de::Error>(self) -> std::result::Result<Self::Value, E> {
                Ok(UniqueValue(Value::Null))
            }
            fn visit_seq<A: serde::de::SeqAccess<'de>>(
                self,
                mut sequence: A,
            ) -> std::result::Result<Self::Value, A::Error> {
                let mut values = Vec::new();
                while let Some(value) = sequence.next_element::<UniqueValue>()? {
                    values.push(value.0);
                }
                Ok(UniqueValue(Value::Array(values)))
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut map: A,
            ) -> std::result::Result<Self::Value, A::Error> {
                use serde::de::Error;
                let mut values = serde_json::Map::new();
                while let Some(key) = map.next_key::<String>()? {
                    if values.contains_key(&key) {
                        return Err(A::Error::custom("duplicate control JSON key"));
                    }
                    values.insert(key, map.next_value::<UniqueValue>()?.0);
                }
                Ok(UniqueValue(Value::Object(values)))
            }
        }
        deserializer.deserialize_any(UniqueVisitor)
    }
}
struct CanonicalValue<'a>(&'a Value);
impl Serialize for CanonicalValue<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        match self.0 {
            Value::Array(values) => {
                let mut sequence = serializer.serialize_seq(Some(values.len()))?;
                for value in values {
                    sequence.serialize_element(&CanonicalValue(value))?;
                }
                sequence.end()
            }
            Value::Object(values) => {
                let mut entries: Vec<_> = values.iter().collect();
                entries.sort_unstable_by(|a, b| a.0.cmp(b.0));
                let mut map = serializer.serialize_map(Some(entries.len()))?;
                for (key, value) in entries {
                    map.serialize_entry(key, &CanonicalValue(value))?;
                }
                map.end()
            }
            value => value.serialize(serializer),
        }
    }
}
struct CappedMemory {
    bytes: Vec<u8>,
    limit: usize,
    exceeded: bool,
}
impl Write for CappedMemory {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if bytes.len() > self.limit.saturating_sub(self.bytes.len()) {
            self.exceeded = true;
            return Err(std::io::Error::other("bounded memory encoding"));
        }
        self.bytes.extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
fn encode_bounded<T: Serialize + ?Sized>(value: &T, limit: usize) -> Result<Vec<u8>> {
    let mut writer = CappedMemory {
        bytes: Vec::new(),
        limit,
        exceeded: false,
    };
    let result = serde_json::to_writer(&mut writer, value);
    if writer.exceeded {
        return Err(ControlError::TooLarge);
    }
    result.map_err(|_| ControlError::Invalid("bounded JSON encoding"))?;
    Ok(writer.bytes)
}

#[cfg(test)]
#[cfg(test)]
#[path = "browser_dev_control_tests.rs"]
mod tests;
