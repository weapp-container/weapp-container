//! Owner-thread DOM presentation transactions. No browser observation is a
//! replacement for the runtime's evaluated declarations or component owners.
use super::*;
use crate::view_topology::{ViewTopology, ViewTopologyNode};
use container_ir::{
    BrowserGeometryBatch, PresentationKey, RendererProfile, ViewDocument, ViewViewport,
    VIEW_PRESENTATION_VERSION,
};

#[path = "browser_live.rs"]
mod live;
pub use live::{BrowserDocumentPermit, BrowserLiveTransactionRetention, BrowserLiveViewSubmission};
use live::{LiveCandidate, LiveDocumentState};
#[path = "browser_animation.rs"]
mod animation;
#[path = "browser_dev_presentation.rs"]
mod development;
use development::{DevBrowserPresentation, DevBrowserRestoration};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BrowserViewSubmission {
    pub version: String,
    pub key: PresentationKey,
    pub viewport: ViewViewport,
    pub document: ViewDocument,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub animation: Option<Value>,
}

/// Root page data actually consumed by one evaluated document, shared by
/// browser submissions and generated external frames. This local scheduling
/// snapshot is not a presentation permit or observation lease.
/// Explicit render data and detached development previews have no such proof.
#[derive(Clone, Debug, PartialEq)]
pub struct BrowserPageInput {
    pub page_id: PageId,
    pub route_path: String,
    pub template_revision: u64,
    pub viewport: Rect,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BrowserCommitPermit {
    pub version: String,
    pub key: PresentationKey,
    /// The browser geometry epoch is carried without a JavaScript Number cast.
    pub epoch: String,
    pub permit_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct BrowserEventBatch {
    version: String,
    key: PresentationKey,
    epoch: String,
    events: Vec<BrowserEvent>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct BrowserEvent {
    #[serde(rename = "type")]
    event_type: String,
    target_occurrence_id: String,
    #[serde(default)]
    detail: Value,
    #[serde(default)]
    time_stamp: Option<f64>,
    #[serde(default)]
    touches: Option<Vec<BrowserTouch>>,
    #[serde(default)]
    changed_touches: Option<Vec<BrowserTouch>>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct BrowserTouch {
    identifier: i64,
    x: f64,
    y: f64,
    client_x: f64,
    client_y: f64,
    page_x: f64,
    page_y: f64,
}

impl BrowserEvent {
    fn validate_facts(&self) -> Result<(), BridgeError> {
        if self.time_stamp.is_some_and(|time| !time.is_finite()) {
            return Err(invalid("browser timeStamp must be finite"));
        }
        for touches in [&self.touches, &self.changed_touches].into_iter().flatten() {
            let mut identifiers = BTreeSet::new();
            if touches.len() > 1024
                || touches.iter().any(|touch| {
                    touch.identifier.unsigned_abs() > 9_007_199_254_740_991
                        || !identifiers.insert(touch.identifier)
                        || ![
                            touch.x,
                            touch.y,
                            touch.client_x,
                            touch.client_y,
                            touch.page_x,
                            touch.page_y,
                        ]
                        .iter()
                        .all(|number| number.is_finite())
                })
            {
                return Err(invalid("invalid browser touch facts"));
            }
        }
        Ok(())
    }

    fn disabled(target: &ViewTopologyNode) -> Result<bool, BridgeError> {
        Ok(match target.typed_attrs.get("disabled") {
            Some(Value::Null | Value::Bool(false)) => false,
            Some(Value::Bool(true)) => true,
            Some(Value::Number(value)) => value.as_f64() != Some(0.0),
            Some(Value::String(value)) => value != "false",
            Some(Value::Array(_) | Value::Object(_)) => {
                return Err(invalid("control disabled attribute must be a scalar"));
            }
            None => target
                .attrs
                .get("disabled")
                .is_some_and(|value| value != "false"),
        })
    }

    /// Editing facts are host observations, never permission to bypass the
    /// evaluated native control state. Other element/event combinations retain
    /// their ordinary application detail contract.
    fn validate_text_control(&self, target: &ViewTopologyNode) -> Result<(), BridgeError> {
        if !matches!(target.tag.as_deref(), Some("input" | "textarea")) {
            return Ok(());
        }
        if Self::disabled(target)? {
            return Err(invalid("disabled text control cannot emit browser events"));
        }
        if !matches!(
            self.event_type.as_str(),
            "input" | "focus" | "blur" | "confirm"
        ) {
            return Ok(());
        }
        let detail = self
            .detail
            .as_object()
            .ok_or_else(|| invalid("text control detail must be an object"))?;
        const FIELDS: &[&str] = &[
            "value",
            "cursor",
            "selectionStart",
            "selectionEnd",
            "x",
            "y",
            "pointerId",
            "scrollTop",
            "scrollLeft",
        ];
        if detail.keys().any(|field| !FIELDS.contains(&field.as_str())) {
            return Err(invalid("unknown text control detail field"));
        }
        let value = detail
            .get("value")
            .and_then(Value::as_str)
            .ok_or_else(|| invalid("text control value must be a string"))?;
        // A local transport budget, not a claim about the official maxlength
        // contract. It also bounds the UTF-16 position scan for every event.
        if value.len() > 64 * 1024 {
            return Err(invalid("text control value exceeds 64 KiB UTF-8 budget"));
        }
        let length = value.encode_utf16().count() as f64;
        for field in ["cursor", "selectionStart", "selectionEnd"] {
            if let Some(position) = detail.get(field) {
                let position = position.as_f64().ok_or_else(|| {
                    invalid(format!(
                        "text control {field} must be an integer UTF-16 offset"
                    ))
                })?;
                if !position.is_finite()
                    || position.fract() != 0.0
                    || position < 0.0
                    || position > length
                {
                    return Err(invalid(format!(
                        "text control {field} is outside the UTF-16 value"
                    )));
                }
            }
        }
        if let (Some(start), Some(end)) = (detail.get("selectionStart"), detail.get("selectionEnd"))
        {
            if start.as_f64() > end.as_f64() {
                return Err(invalid("text control selectionStart exceeds selectionEnd"));
            }
        }
        for field in ["x", "y", "scrollTop", "scrollLeft"] {
            if let Some(value) = detail.get(field) {
                if !value.as_f64().is_some_and(f64::is_finite) {
                    return Err(invalid(format!(
                        "legacy text control {field} must be finite"
                    )));
                }
            }
        }
        if let Some(pointer) = detail.get("pointerId").filter(|value| !value.is_null()) {
            if !pointer.as_f64().is_some_and(|value| {
                value.is_finite() && value.fract() == 0.0 && value.abs() <= 9_007_199_254_740_991.0
            }) {
                return Err(invalid(
                    "legacy text control pointerId must be a safe integer or null",
                ));
            }
        }
        Ok(())
    }
}

struct Candidate {
    submission: BrowserViewSubmission,
    page_input: Option<BrowserPageInput>,
    topology: ViewTopology,
    resources: RenderResources,
    geometry: Option<BrowserGeometryBatch>,
    permit: Option<BrowserCommitPermit>,
    live: Option<LiveCandidate>,
    observer_receivers: Option<Box<Value>>,
    animations: Option<PreparedAnimations>,
    animation_baseline: Option<Value>,
    development: Option<DevBrowserPresentation>,
}

struct Presented {
    submission: BrowserViewSubmission,
    page_input: Option<BrowserPageInput>,
    topology: ViewTopology,
    resources: RenderResources,
    geometry: BrowserGeometryBatch,
    permit: BrowserCommitPermit,
    // Native identities belong to the accepted document, never to a later
    // prepare or an application-writable scope table. V1 retains its existing
    // dispatch boundary; negotiated live documents always carry this proof.
    receiver_snapshot: Option<Arc<Value>>,
    // Opt-in v1 observations bind at evaluation without changing v1 input.
    // Live documents already carry the full receiver proof above.
    observer_receivers: Option<Box<Value>>,
}

/// Captured only when a down event is consumed. Cancellation retains the
/// declaration snapshot rather than resolving a receiver against newer pixels.
#[derive(Clone)]
struct BrowserContact {
    key: PresentationKey,
    target: String,
    cancel_event: Value,
    scopes: BTreeSet<String>,
    latest: BrowserTouch,
    time_stamp: Option<f64>,
    receiver_snapshot: Option<Arc<Value>>,
}

struct ResolvedBrowserInput {
    event: Value,
    starts: Vec<BrowserContact>,
    updates: Vec<BrowserTouch>,
    ends: Vec<i64>,
    time_stamp: Option<f64>,
    ignored: bool,
}

#[derive(Default)]
pub(super) struct BrowserViewState {
    sequence: u64,
    generation: u64,
    pending: Option<Candidate>,
    presented: Option<Presented>,
    suspended: bool,
    retired_through: u64,
    contacts: BTreeMap<i64, BrowserContact>,
    retirement_messages: Vec<BridgeEnvelope>,
    live: LiveDocumentState,
    sample_pending: Option<animation::SampleCandidate>,
    sample_final: Option<animation::SampleFinal>,
    sample_aborted: Option<PresentationKey>,
    template_final: Option<BrowserCommitPermit>,
    template_aborted: Option<PresentationKey>,
    development: Option<DevBrowserPresentation>,
    development_abort: Option<DevBrowserRestoration>,
}

fn invalid(message: impl Into<String>) -> BridgeError {
    BridgeError::invalid(message)
}
fn stale(message: impl Into<String>) -> BridgeError {
    BridgeError::new(BridgeErrorCode::Cancelled, message)
}

include!("browser_view_modules/browser_admission.rs");
include!("browser_view_modules/browser_presentation.rs");

fn resolve_browser_event(
    topology: &ViewTopology,
    key: &PresentationKey,
    event: &BrowserEvent,
) -> Result<(Value, BTreeSet<String>), BridgeError> {
    let route = topology
        .event_route(&event.target_occurrence_id, &event.event_type)
        .map_err(|error| invalid(error.to_string()))?;
    event.validate_text_control(route.target)?;
    let mut mark = BTreeMap::new();
    let mut scopes = BTreeSet::new();
    for node in &route.path {
        mark.extend(node.mark.clone());
        scopes.extend(
            [
                &node.ownership.event_owner,
                &node.ownership.component_scope,
                &node.ownership.slot_owner,
            ]
            .into_iter()
            .filter_map(|scope| scope.clone()),
        );
    }
    let dispatches: Vec<Value> = route.listeners.iter().map(|listener| json!({
        "type":event.event_type,"target":route.target.occurrence_id,"current_target":listener.node.occurrence_id,
        "phase":listener.phase,"dataset":listener.node.dataset,"mark":mark,"detail":event.detail,
        "publicCurrentTargetId":listener.node.public_id.as_deref().unwrap_or(""),
        "publicTargetId":route.target.public_id.as_deref().unwrap_or(""),
        "handler":listener.binding.handler,"catch":listener.binding.catch,
        "ownerScopeId":listener.node.ownership.event_owner,
    })).collect();
    let mut value = json!({"type":event.event_type,"target":route.target.occurrence_id,
        "dataset":route.target.dataset,"mark":mark,"detail":event.detail,"dispatches":dispatches,
        "pageId":key.page_id,"bubbles":true,"capture":true,"declaredCatch":route.propagation_stopped});
    // Only the acknowledged WXML ancestry can authorize a share. Never use
    // open-type, target id or dataset supplied in the browser's event detail.
    if event.event_type == "tap" {
        if let Some(button) = route
            .path
            .iter()
            .rev()
            .find(|node| node.tag.as_deref() == Some("button"))
        {
            if BrowserEvent::disabled(button)? {
                return Err(invalid("disabled button cannot emit a tap"));
            }
            let open_type = match button.typed_attrs.get("open-type") {
                Some(value) => value.as_str(),
                None => button.attrs.get("open-type").map(String::as_str),
            };
            if open_type == Some("share") {
                value["shareTarget"] = json!({
                    "id": button.public_id.as_deref().unwrap_or(""),
                    "dataset": button.dataset,
                });
            }
        }
    }
    if let Some(time_stamp) = event.time_stamp {
        value["timeStamp"] = json!(time_stamp);
    }
    if let Some(touches) = &event.touches {
        value["touches"] = json!(touches);
    }
    if let Some(touches) = &event.changed_touches {
        value["changedTouches"] = json!(touches);
    }
    Ok((value, scopes))
}

pub(super) fn validate_geometry(
    submission: &BrowserViewSubmission,
    topology: &ViewTopology,
    geometry: &BrowserGeometryBatch,
) -> Result<(), BridgeError> {
    if geometry.key != submission.key || geometry.viewport != submission.viewport {
        return Err(stale("browser geometry identity or viewport mismatch"));
    }
    let mut expected = BTreeSet::new();
    let mut nodes: Vec<_> = submission.document.nodes.iter().collect();
    while let Some(node) = nodes.pop() {
        expected.insert(node.occurrence_id());
        if let container_ir::ViewNode::Element { children, .. } = node {
            nodes.extend(children);
        }
    }
    if geometry.nodes.len() != expected.len()
        || geometry.nodes.iter().any(|node| {
            !expected.contains(node.occurrence_id.as_str())
                || topology.node(&node.occurrence_id).is_none()
        })
    {
        return Err(invalid(
            "browser geometry must cover exactly the authoritative View occurrences",
        ));
    }
    Ok(())
}

impl Session {
    /// A digest identifies bytes; this exact descriptor path also identifies
    /// the live Session lease. Every request rechecks revocation/retirement.
    pub fn browser_view_resource_at_path(
        &self,
        key: &container_ir::PresentationKey,
        sha256: &str,
        path: &str,
    ) -> Result<Vec<u8>, BridgeError> {
        let Some(url) = container_core::BufferUrlStore::resource_url(path) else {
            return self.browser_view_resource(key, sha256).map(<[u8]>::to_vec);
        };
        if !self.browser_key_is_current(key) {
            return Err(invalid(
                "BufferURL resource belongs to a retired browser surface",
            ));
        }
        let document = self
            .browser_view
            .pending
            .as_ref()
            .filter(|value| &value.submission.key == key)
            .map(|value| &value.submission.document)
            .or_else(|| {
                self.browser_view
                    .presented
                    .as_ref()
                    .filter(|value| &value.submission.key == key)
                    .map(|value| &value.submission.document)
            })
            .ok_or_else(|| invalid("BufferURL request has no retained View owner"))?;
        let asset = document
            .resources
            .iter()
            .find(|asset| asset.path == path && asset.sha256 == sha256)
            .ok_or_else(|| invalid("BufferURL descriptor is not declared by the retained View"))?;
        let bytes = self.buffer_urls.resolve(&url).map_err(invalid)?;
        if bytes.len() as u64 != asset.size || container_ir::hex_digest(&bytes) != asset.sha256 {
            return Err(invalid("BufferURL descriptor size or hash mismatch"));
        }
        Ok(bytes.to_vec())
    }
}

#[cfg(test)]
#[cfg(test)]
#[path = "browser_view_input_lifetime_tests.rs"]
mod input_lifetime_tests;
