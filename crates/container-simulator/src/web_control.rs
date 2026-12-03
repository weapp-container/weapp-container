//! Strict opt-in control framing and authentication. This module does not
//! register routes, enable control, select a ledger, bootstrap a preview or
//! authorize execution. The existing owner remains responsible for those steps.
//! The original owner constructs one trusted context before accepting requests;
//! retain it after stop so exact cleanup/replay/ACK remain possible.

use crate::browser_dev_control::{
    ControlRetirementReply, ControlRetirementRequest, FinalAckOutcome, MAX_CONTROL_REQUEST_BYTES,
    MAX_CONTROL_RETIREMENT_BYTES,
};
use crate::browser_dev_coordinator::{CoordinatorSnapshot, PreviewLease};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;

pub const MAX_CONTROL_HEADER_BYTES: usize = 16 * 1024;
pub const MAX_CONTROL_ACK_BYTES: usize = 2 * MAX_CONTROL_REQUEST_BYTES + 1024;
/// Observations do not enter the command ledger. Their fixed version request
/// and typed response are still independently bounded by the HTTP transport.
pub const MAX_CONTROL_OBSERVATION_REQUEST_BYTES: usize = 64;
const MAX_HEADERS: usize = 64;
const VERSION: &str = "1.0";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ControlHttpError {
    InvalidContext,
    InvalidFraming,
    UnsupportedMethod,
    UnknownEndpoint,
    Denied,
    TooLarge,
    Incomplete,
    InvalidAcknowledgement,
    InvalidRetirement,
    Unavailable,
}
type Result<T> = std::result::Result<T, ControlHttpError>;

/// Latched from the existing owner, NEVER derived from a request. This context
/// does not select/create a ledger. No Debug/Clone exposes or duplicates secret.
pub struct ControlHttpAuth {
    run_id: String,
    client_id: String,
    secret: String,
    host: String,
    origin: String,
    local_address: SocketAddr,
    is_http: bool,
}
impl ControlHttpAuth {
    pub fn new(
        run_id: String,
        client_id: String,
        secret: String,
        host: String,
        origin: String,
    ) -> Result<Self> {
        let id = |text: &str, limit| {
            !text.is_empty()
                && text.len() <= limit
                && text.as_bytes()[0].is_ascii_alphanumeric()
                && text
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"._:-".contains(&byte))
        };
        let (local_address, host, is_http) = trusted_authority(&host, &origin)?;
        if !id(&run_id, 128)
            || !id(&client_id, 64)
            || secret.is_empty()
            || secret.len() > 4096
            || !secret.bytes().all(|byte| (0x21..=0x7e).contains(&byte))
        {
            return Err(ControlHttpError::InvalidContext);
        }
        Ok(Self {
            run_id,
            client_id,
            secret,
            host,
            origin,
            local_address,
            is_http,
        })
    }
    pub fn run_id(&self) -> &str {
        &self.run_id
    }
    pub fn client_id(&self) -> &str {
        &self.client_id
    }
    /// The plain-HTTP surface must match the exact latched listening address.
    /// A TLS or proxy context cannot authorize this non-TLS surface.
    pub fn matches_local_http(&self, address: SocketAddr) -> bool {
        self.is_http && self.local_address == address
    }
    /// Exact original browser authority, never selected or normalized by GET.
    pub(crate) fn matches_dev_app_host(&self, host: &str) -> bool {
        self.host == host
    }

    /// Trusted startup only. This is the sole credential projection into an
    /// inert script element; never expose it through Debug, errors or logging.
    pub(crate) fn browser_dev_bootstrap_json(&self, preview: &PreviewLease) -> Result<String> {
        self.browser_dev_bootstrap_json_profile(preview, false)
    }

    /// Trusted startup advertises retirement only with the original owner's
    /// separate opt-in. Ordinary bootstrap retains its previous wire shape.
    pub(crate) fn browser_dev_bootstrap_json_with_retirement(
        &self,
        preview: &PreviewLease,
    ) -> Result<String> {
        self.browser_dev_bootstrap_json_profile(preview, true)
    }

    fn browser_dev_bootstrap_json_profile(
        &self,
        preview: &PreviewLease,
        retirement: bool,
    ) -> Result<String> {
        let preview_id = &preview.preview_id;
        if !self.is_http
            || !self.local_address.ip().is_loopback()
            || preview.version != VERSION
            || preview.run_id != self.run_id
            || preview.lease_revision.get() == 0
            || preview_id.is_empty()
            || preview_id.len() > 128
            || !preview_id.as_bytes()[0].is_ascii_alphanumeric()
            || !preview_id
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"._:-".contains(&byte))
        {
            return Err(ControlHttpError::InvalidContext);
        }
        let mut value = serde_json::json!({
            "bootstrap": {
                "version": VERSION, "baseUrl": format!("{}/", self.origin),
                "runId": self.run_id, "clientId": self.client_id, "preview": preview
            },
            "secret": self.secret
        });
        if retirement {
            value["bootstrap"]["retirementVersion"] = serde_json::Value::String(VERSION.to_owned());
        }
        let json = serde_json::to_string(&value).map_err(|_| ControlHttpError::InvalidContext)?;
        Ok(json
            .replace('&', "\\u0026")
            .replace('<', "\\u003c")
            .replace('>', "\\u003e"))
    }

    fn authenticates(&self, headers: &BTreeMap<String, &str>) -> bool {
        headers.get("host") == Some(&self.host.as_str())
            && headers.get("origin") == Some(&self.origin.as_str())
            && headers.get("x-weapp-run-id") == Some(&self.run_id.as_str())
            && headers.get("x-weapp-client-id") == Some(&self.client_id.as_str())
            && headers.get("x-weapp-dev-secret") == Some(&self.secret.as_str())
    }
}

/// Normalize only the owner's trusted bind address to browser authority spelling.
/// Incoming headers are never normalized. Explicit default ports disappear from
/// browser Host/Origin, so the supplied Origin must already use that canonical
/// spelling. Hostname/TLS proxy configuration needs a separate trusted entry point.
fn trusted_authority(host: &str, origin: &str) -> Result<(SocketAddr, String, bool)> {
    let (scheme, default_port, is_http) = if origin.starts_with("http://") {
        ("http", 80, true)
    } else if origin.starts_with("https://") {
        ("https", 443, false)
    } else {
        return Err(ControlHttpError::InvalidContext);
    };
    let address = host
        .parse::<SocketAddr>()
        .ok()
        .filter(|address| address.port() != 0 && address.to_string() == host)
        .or_else(|| {
            host.parse::<Ipv4Addr>()
                .ok()
                .filter(|address| address.to_string() == host)
                .map(|address| SocketAddr::new(IpAddr::V4(address), default_port))
        })
        .or_else(|| {
            host.strip_prefix('[')
                .and_then(|value| value.strip_suffix(']'))
                .and_then(|value| value.parse::<Ipv6Addr>().ok())
                .filter(|address| format!("[{address}]") == host)
                .map(|address| SocketAddr::new(IpAddr::V6(address), default_port))
        })
        .ok_or(ControlHttpError::InvalidContext)?;
    // Browsers reject IPv6 zones and spell IPv4-mapped hosts differently from
    // Rust's SocketAddr Display. Fail unsupported trusted addresses explicitly
    // instead of latching an authority no browser can authenticate against.
    if let SocketAddr::V6(address) = address {
        if address.scope_id() != 0 || address.ip().to_ipv4_mapped().is_some() {
            return Err(ControlHttpError::InvalidContext);
        }
    }
    let authority = if address.port() == default_port {
        match address.ip() {
            IpAddr::V4(address) => address.to_string(),
            IpAddr::V6(address) => format!("[{address}]"),
        }
    } else {
        address.to_string()
    };
    if origin != format!("{scheme}://{authority}") {
        return Err(ControlHttpError::InvalidContext);
    }
    Ok((address, authority, is_http))
}

/// Own the original HTTP buffer once. Body access borrows its exact bytes; no
/// copied request cache or normalized/reencoded command is manufactured here.
pub struct RetainedControlBytes {
    wire: Vec<u8>,
    body_start: usize,
}
impl RetainedControlBytes {
    pub fn bytes(&self) -> &[u8] {
        &self.wire[self.body_start..]
    }
    /// Retained allocation, including headers and spare buffer capacity.
    pub fn retained_capacity(&self) -> usize {
        self.wire.capacity()
    }
}
impl std::fmt::Debug for RetainedControlBytes {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("RetainedControlBytes")
            .field("body_bytes", &self.bytes().len())
            .finish_non_exhaustive()
    }
}
#[derive(Debug)]
pub enum WebControlRequest {
    Invoke(RetainedControlBytes),
    Replay(RetainedControlBytes),
    Acknowledge(ControlAcknowledgement),
    /// Negotiated prefix retirement, outside command/admission serials.
    Retire(ControlRetirementRequest),
    /// Authenticated read-only observation on the same original owner lane.
    /// No request serial, command admission, retained final, replay or ACK.
    Observe,
}
impl WebControlRequest {
    /// Heap bytes retained after parsing. Before parsing, the surface charges
    /// the original wire capacity; ACK parsing replaces that with these strings.
    pub fn retained_capacity(&self) -> usize {
        match self {
            Self::Invoke(bytes) | Self::Replay(bytes) => bytes.retained_capacity(),
            Self::Acknowledge(ack) => {
                ack.version.capacity()
                    + ack.original_request.capacity()
                    + ack.final_sha256.capacity()
            }
            Self::Retire(request) => request.version.capacity() + request.prefix_sha256.capacity(),
            Self::Observe => 0,
        }
    }
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ControlAcknowledgement {
    version: String,
    original_request: String,
    final_sha256: String,
}
impl ControlAcknowledgement {
    pub fn original_request_bytes(&self) -> &[u8] {
        self.original_request.as_bytes()
    }
    pub fn final_sha256(&self) -> &str {
        &self.final_sha256
    }
}
impl std::fmt::Debug for ControlAcknowledgement {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ControlAcknowledgement")
            .field("original_request_bytes", &self.original_request.len())
            .field("final_sha256", &self.final_sha256)
            .finish_non_exhaustive()
    }
}

/// WebSurface moves this original ledger Arc into its PendingResponse
/// body and retain it until actual write completion/failure/deadline/teardown.
/// Only the HTTP header gets a new allocation/charge. Never queue_response(),
/// Vec::clone(), serde reencoding or Arc::new(final_bytes.to_vec()) for a final.
pub enum WebControlResponse {
    Final(Arc<Vec<u8>>),
    Acknowledged(ControlAcknowledgementReply),
    Retired(ControlRetirementReply),
    /// The original owner's typed snapshot, bounded again while encoding.
    /// It is not a ledger final and must be charged to HTTP response memory.
    Observation(Box<CoordinatorSnapshot>),
    Refused(ControlHttpError),
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ControlAcknowledgementReply {
    pub version: &'static str,
    pub request_id: String,
    pub final_sha256: String,
    /// Must come from the original ledger's acknowledge_final result. Neither
    /// this DTO, delivery nor a disconnect decides compaction or Worker close.
    pub outcome: FinalAckOutcome,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ControlFrameProgress {
    Incomplete,
    Complete,
}
#[derive(Clone, Copy)]
enum Endpoint {
    Invoke,
    Replay,
    Acknowledge,
    Retire,
    Observe,
}
struct CompleteFrame {
    endpoint: Endpoint,
    body_start: usize,
}

/// Incremental check. Authentication and declared-size limits run as soon as
/// the complete header exists, before waiting for body bytes. Complete means
/// framing/auth complete, NOT valid ledger command/ACK JSON or permission to run.
pub fn inspect_control_frame(auth: &ControlHttpAuth, wire: &[u8]) -> Result<ControlFrameProgress> {
    Ok(if complete_frame(auth, wire)?.is_some() {
        ControlFrameProgress::Complete
    } else {
        ControlFrameProgress::Incomplete
    })
}

pub fn parse_control_request(auth: &ControlHttpAuth, wire: Vec<u8>) -> Result<WebControlRequest> {
    let frame = complete_frame(auth, &wire)?.ok_or(ControlHttpError::Incomplete)?;
    match frame.endpoint {
        Endpoint::Invoke => Ok(WebControlRequest::Invoke(RetainedControlBytes {
            wire,
            body_start: frame.body_start,
        })),
        Endpoint::Replay => Ok(WebControlRequest::Replay(RetainedControlBytes {
            wire,
            body_start: frame.body_start,
        })),
        Endpoint::Acknowledge => {
            let ack: ControlAcknowledgement = serde_json::from_slice(&wire[frame.body_start..])
                .map_err(|_| ControlHttpError::InvalidAcknowledgement)?;
            if ack.version != VERSION
                || ack.original_request.is_empty()
                || ack.original_request.len() > MAX_CONTROL_REQUEST_BYTES
                || ack.final_sha256.len() != 64
                || !ack
                    .final_sha256
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
            {
                return Err(ControlHttpError::InvalidAcknowledgement);
            }
            // Original JSON command semantics and exact identity/canonical
            // matching remain exclusively in the existing ControlLedger.
            Ok(WebControlRequest::Acknowledge(ack))
        }
        Endpoint::Retire => {
            let request: ControlRetirementRequest =
                serde_json::from_slice(&wire[frame.body_start..])
                    .map_err(|_| ControlHttpError::InvalidRetirement)?;
            request
                .validate()
                .map_err(|_| ControlHttpError::InvalidRetirement)?;
            Ok(WebControlRequest::Retire(request))
        }
        Endpoint::Observe => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct ObservationRequest<'a> {
                #[serde(borrow)]
                version: &'a str,
            }
            let request: ObservationRequest<'_> = serde_json::from_slice(&wire[frame.body_start..])
                .map_err(|_| ControlHttpError::InvalidFraming)?;
            if request.version != VERSION {
                return Err(ControlHttpError::InvalidFraming);
            }
            Ok(WebControlRequest::Observe)
        }
    }
}

fn complete_frame(auth: &ControlHttpAuth, wire: &[u8]) -> Result<Option<CompleteFrame>> {
    let prefix = &wire[..wire.len().min(MAX_CONTROL_HEADER_BYTES)];
    let Some(header_end) = prefix.windows(4).position(|part| part == b"\r\n\r\n") else {
        return if wire.len() >= MAX_CONTROL_HEADER_BYTES {
            Err(ControlHttpError::TooLarge)
        } else {
            Ok(None)
        };
    };
    let body_start = header_end + 4;
    if body_start > MAX_CONTROL_HEADER_BYTES {
        return Err(ControlHttpError::TooLarge);
    }
    let header =
        std::str::from_utf8(&wire[..header_end]).map_err(|_| ControlHttpError::InvalidFraming)?;
    let mut lines = header.split("\r\n");
    let mut parts = lines.next().unwrap_or_default().split(' ');
    let (Some(method), Some(path), Some("HTTP/1.1"), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(ControlHttpError::InvalidFraming);
    };
    if method != "POST" {
        return Err(ControlHttpError::UnsupportedMethod);
    }
    if !path.starts_with('/')
        || path
            .bytes()
            .any(|byte| !byte.is_ascii_graphic() || b"%?#\\".contains(&byte))
    {
        return Err(ControlHttpError::InvalidFraming);
    }
    let endpoint = match path {
        "/__weapp/control/invoke" => Endpoint::Invoke,
        "/__weapp/control/replay" => Endpoint::Replay,
        "/__weapp/control/acknowledge" => Endpoint::Acknowledge,
        "/__weapp/control/retire" => Endpoint::Retire,
        "/__weapp/control/observe" => Endpoint::Observe,
        _ => return Err(ControlHttpError::UnknownEndpoint),
    };
    let mut headers = BTreeMap::new();
    for line in lines {
        let (name, value) = line
            .split_once(':')
            .ok_or(ControlHttpError::InvalidFraming)?;
        if headers.len() >= MAX_HEADERS
            || name.is_empty()
            || !name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
            || !value.bytes().all(|byte| (0x20..=0x7e).contains(&byte))
            || headers
                .insert(name.to_ascii_lowercase(), value.trim_matches(' '))
                .is_some()
        {
            return Err(ControlHttpError::InvalidFraming);
        }
    }
    if ["transfer-encoding", "trailer", "expect", "upgrade"]
        .iter()
        .any(|name| headers.contains_key(*name))
    {
        return Err(ControlHttpError::InvalidFraming);
    }
    if !auth.authenticates(&headers) {
        return Err(ControlHttpError::Denied);
    }
    if !headers.get("content-type").is_some_and(|value| {
        value.eq_ignore_ascii_case("application/json")
            || value.eq_ignore_ascii_case("application/json; charset=utf-8")
    }) {
        return Err(ControlHttpError::InvalidFraming);
    }
    let text = headers
        .get("content-length")
        .ok_or(ControlHttpError::InvalidFraming)?;
    let length: usize = text.parse().map_err(|_| ControlHttpError::InvalidFraming)?;
    if length.to_string() != *text {
        return Err(ControlHttpError::InvalidFraming);
    }
    let limit = match endpoint {
        Endpoint::Acknowledge => MAX_CONTROL_ACK_BYTES,
        Endpoint::Observe => MAX_CONTROL_OBSERVATION_REQUEST_BYTES,
        Endpoint::Retire => MAX_CONTROL_RETIREMENT_BYTES,
        _ => MAX_CONTROL_REQUEST_BYTES,
    };
    if length > limit {
        return Err(ControlHttpError::TooLarge);
    }
    let total = body_start
        .checked_add(length)
        .ok_or(ControlHttpError::TooLarge)?;
    if wire.len() > total {
        return Err(ControlHttpError::InvalidFraming);
    }
    Ok((wire.len() == total).then_some(CompleteFrame {
        endpoint,
        body_start,
    }))
}

#[cfg(test)]
#[path = "web_control_tests.rs"]
mod tests;
