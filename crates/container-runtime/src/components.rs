//! Session-owned, batched component graph. Template ownership (usingComponents)
//! and listener ownership travel with slot content, independently of its host.
use super::node_metadata::{project_dataset, project_mark};
use super::*;
use crate::animation_bindings::{
    OwnerKey as AnimationOwner, ScopeSnapshot as AnimationScope, WriteSnapshot as AnimationWrites,
};
use container_core::ViewRenderTask;
use std::sync::Arc;

#[path = "render_work.rs"]
mod render_work;
pub(super) use render_work::RenderWork;
use render_work::{RenderRead, RenderTicket};

#[derive(Clone, Copy)]
enum ViewScopeCleanup {
    AcknowledgedRelease,
    FinalSessionRetirement,
}

#[cfg(test)]
#[path = "declarative_tests.rs"]
mod declarative_tests;

/// Exact private component incarnation and completed mutation prefix sampled
/// before its snapshot was cloned. Neither ACK nor a repaint refreshes this.
#[derive(Clone, Debug)]
#[cfg_attr(
    not(any(feature = "quickjs-native", feature = "v8-native")),
    allow(dead_code)
)]
struct ComponentInputIdentity {
    token: u64,
    revision: u64,
}

#[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
impl ComponentInputIdentity {
    fn parse(value: &Value) -> Option<Self> {
        let value = value.as_object()?;
        if value.len() != 2 {
            return None;
        }
        let decimal = |key| {
            let text = value.get(key)?.as_str()?;
            let parsed = text.parse::<u64>().ok()?;
            (parsed.to_string() == text).then_some(parsed)
        };
        let token = decimal("instanceToken")?;
        (token != 0).then_some(Self {
            token,
            revision: decimal("mutationRevision")?,
        })
    }
}

#[cfg_attr(
    not(any(feature = "quickjs-native", feature = "v8-native")),
    allow(dead_code)
)]
pub(super) struct ConsumedComponentInputs {
    render_revision: u64,
    page: PageId,
    scopes: BTreeMap<String, ComponentInputIdentity>,
}

#[derive(Clone, Debug, Default)]
pub(super) struct ManagedPage {
    instances: Vec<Value>,
    selection_nodes: Vec<Value>,
    event_nodes: Vec<Value>,
    selection_index_active: bool,
    snapshots: BTreeMap<String, Value>,
    // A native mutation receipt invalidates presentation without cloning the
    // new component data. Detached previews cannot consume that pending data
    // until a normal render or an immutable mutation receipt refreshes them.
    snapshots_dirty: BTreeSet<String>,
    component_inputs: BTreeMap<String, ComponentInputIdentity>,
    pending_page_ready: Option<usize>,
    render_work: RenderWork,
    // A mutation can finish inside the engine before result serialization or
    // microtask draining fails. Such a page has no trustworthy live topology;
    // keep its scope/work ownership for teardown, but never replay discovery.
    reconciliation_failure: Option<BridgeError>,
    // Own even occurrences whose prepare call failed before returning a
    // snapshot. A missing receipt cannot prove that construction did not run.
    scope_leases: Vec<String>,
    // Scope IDs are opaque. Retain the typed physical parent and the latest
    // prepared preorder so disposal never infers ancestry from their bytes.
    scope_parents: BTreeMap<String, Option<String>>,
    scope_frontier: Vec<String>,
    // Exact parent binding inputs from successful prepare receipts. These are
    // distinct from normalized/defaulted properties and component-local data.
    prepared_bindings: BTreeMap<String, Value>,
    // Rejected new occurrences are disposed immediately, including their View
    // module caches. Retain one bounded input/error memo outside those scopes
    // so idle rendering cannot construct and execute the same failed frontier.
    rejected_frontier: Option<(RejectedFrontierInput, BridgeError)>,
}

#[derive(Clone, Debug, PartialEq)]
struct RejectedFrontierInput {
    root_epoch: (u64, Option<(u64, u64)>),
    root: WxmlAst,
    survivors: BTreeMap<String, Value>,
    prepared_bindings: BTreeMap<String, Value>,
}

impl ManagedPage {
    pub(super) fn contains_observer_scope(&self, scope: &str) -> bool {
        self.reconciliation_failure.is_none()
            && self
                .instances
                .iter()
                .any(|instance| instance.get("scopeId").and_then(Value::as_str) == Some(scope))
    }
    fn frontier_input(&self, page: PageId, ast: &WxmlAst) -> RejectedFrontierInput {
        RejectedFrontierInput {
            root_epoch: self.render_work.input_epoch(&format!("page:{}", page.0)),
            root: ast.clone(),
            survivors: self
                .instances
                .iter()
                .filter_map(|instance| {
                    let scope = instance.get("scopeId")?.as_str()?;
                    let snapshot = self.snapshots.get(scope)?;
                    Some((
                        scope.into(),
                        json!({
                            "data": snapshot.get("data"),
                            "properties": snapshot.get("properties"),
                        }),
                    ))
                })
                .collect(),
            prepared_bindings: self.prepared_bindings.clone(),
        }
    }

    fn lease_frontier(&mut self, specs: &[Value]) -> Result<(), BridgeError> {
        let mut seen = self.scope_leases.iter().cloned().collect::<BTreeSet<_>>();
        let mut frontier = Vec::with_capacity(specs.len());
        for spec in specs {
            let scope = spec
                .get("scopeId")
                .and_then(Value::as_str)
                .ok_or_else(|| Self::ownership_error("prepared component has no scope ID"))?;
            let parent = match spec.get("parentScopeId") {
                Some(Value::Null) => None,
                Some(Value::String(parent)) => Some(parent.clone()),
                _ => {
                    return Err(Self::ownership_error(
                        "prepared component has no typed parent",
                    ))
                }
            };
            if self
                .scope_parents
                .get(scope)
                .is_some_and(|previous| *previous != parent)
            {
                return Err(Self::ownership_error(
                    "prepared component changed its parent",
                ));
            }
            self.scope_parents.insert(scope.into(), parent);
            if seen.insert(scope.into()) {
                self.scope_leases.push(scope.into());
            }
            frontier.push(scope.into());
        }
        self.scope_frontier = frontier;
        // Validate the entire ownership graph before crossing an engine
        // boundary. A missing/cyclic parent cannot be safely torn down.
        self.ordered_scopes(self.scope_leases.iter().cloned())?;
        Ok(())
    }

    fn ownership_error(message: &str) -> BridgeError {
        BridgeError::new(
            BridgeErrorCode::Engine,
            format!("component ownership invariant: {message}"),
        )
    }

    /// The engine consumes disposal scopes in reverse. Supply physical
    /// preorder, retaining current-frontier sibling order and then accepted
    /// order for retired branches. The lease list owns unacknowledged creates.
    fn ordered_scopes(
        &self,
        requested: impl IntoIterator<Item = String>,
    ) -> Result<Vec<String>, BridgeError> {
        let mut remaining = requested.into_iter().collect::<BTreeSet<_>>();
        let mut seen = BTreeSet::new();
        let mut order = Vec::new();
        for scope in self
            .scope_frontier
            .iter()
            .map(String::as_str)
            .chain(
                self.instances
                    .iter()
                    .filter_map(|entry| entry.get("scopeId").and_then(Value::as_str)),
            )
            .chain(self.scope_leases.iter().map(String::as_str))
            .chain(self.snapshots.keys().map(String::as_str))
            .chain(remaining.iter().map(String::as_str))
        {
            if seen.insert(scope.to_owned()) {
                order.push(scope.to_owned());
            }
        }
        let mut children = BTreeMap::<Option<String>, Vec<String>>::new();
        for scope in &order {
            let parent = self
                .scope_parents
                .get(scope)
                .ok_or_else(|| Self::ownership_error("owned component has no parent metadata"))?;
            if parent.as_ref().is_some_and(|parent| !seen.contains(parent)) {
                return Err(Self::ownership_error(
                    "owned component parent is unavailable",
                ));
            }
            children
                .entry(parent.clone())
                .or_default()
                .push(scope.clone());
        }
        let mut visited = BTreeSet::new();
        let mut output = Vec::with_capacity(remaining.len());
        let mut pending = children.get(&None).cloned().unwrap_or_default();
        pending.reverse();
        while let Some(scope) = pending.pop() {
            if !visited.insert(scope.clone()) {
                return Err(Self::ownership_error(
                    "owned component graph contains a cycle",
                ));
            }
            if remaining.remove(&scope) {
                output.push(scope.clone());
            }
            if let Some(descendants) = children.get(&Some(scope)) {
                pending.extend(descendants.iter().rev().cloned());
            }
        }
        if visited.len() != order.len() || !remaining.is_empty() {
            return Err(Self::ownership_error(
                "owned component graph contains a cycle",
            ));
        }
        Ok(output)
    }

    fn release_scope_leases(&mut self, scopes: &[String]) {
        let removed = scopes.iter().collect::<BTreeSet<_>>();
        self.scope_leases.retain(|scope| !removed.contains(scope));
        self.scope_frontier.retain(|scope| !removed.contains(scope));
        self.scope_parents
            .retain(|scope, _| !removed.contains(scope));
        self.prepared_bindings
            .retain(|scope, _| !removed.contains(scope));
    }

    fn acknowledge_frontier(&mut self, specs: &[Value]) {
        for spec in specs {
            if let Some(scope) = spec.get("scopeId").and_then(Value::as_str) {
                self.prepared_bindings
                    .insert(scope.into(), spec["properties"].clone());
            }
        }
    }
}

struct ComponentReceipt {
    animation_writes: BTreeMap<String, AnimationWrites>,
    snapshots: BTreeMap<String, Value>,
    component_inputs: BTreeMap<String, ComponentInputIdentity>,
}

/// A successful engine transport is not itself a mutation acknowledgement.
/// Validate the whole batch before publishing any snapshot or releasing leases.
fn component_receipt(
    values: Vec<Value>,
    expected: BTreeSet<String>,
    phase: &str,
    disposal: bool,
) -> Result<ComponentReceipt, BridgeError> {
    let invalid = |detail: &str| {
        BridgeError::new(
            BridgeErrorCode::Engine,
            format!("component {phase} returned an invalid acknowledgement: {detail}"),
        )
    };
    if values.len() != 1 {
        return Err(invalid("expected exactly one batch result"));
    }
    let response = &values[0];
    let instances = response
        .get("instances")
        .and_then(Value::as_array)
        .ok_or_else(|| invalid("missing instances array"))?;
    if disposal {
        let scopes = response
            .get("acknowledgedScopeIds")
            .and_then(Value::as_array)
            .ok_or_else(|| invalid("missing disposal scope acknowledgement"))?;
        let mut acknowledged = BTreeSet::new();
        for scope in scopes {
            let scope = scope
                .as_str()
                .ok_or_else(|| invalid("invalid disposal scope acknowledgement"))?;
            if !acknowledged.insert(scope.to_owned()) {
                return Err(invalid("duplicate disposal scope acknowledgement"));
            }
        }
        if acknowledged != expected {
            return Err(invalid(
                "disposal scope acknowledgement does not match the request",
            ));
        }
    }
    let mut snapshots = BTreeMap::new();
    let mut indexes = BTreeSet::new();
    for instance in instances {
        let scope = instance
            .get("scopeId")
            .and_then(Value::as_str)
            .ok_or_else(|| invalid("instance has no scope ID"))?;
        if !expected.contains(scope) || snapshots.contains_key(scope) {
            return Err(invalid("unexpected or duplicate instance scope"));
        }
        let index = instance
            .get("index")
            .and_then(Value::as_u64)
            .ok_or_else(|| invalid("instance has no nonnegative index"))?;
        if !indexes.insert(index) {
            return Err(invalid("different scopes share one instance index"));
        }
        let snapshot = instance
            .get("snapshot")
            .filter(|value| {
                value.get("data").is_some_and(Value::is_object)
                    && value.get("properties").is_some_and(Value::is_object)
            })
            .ok_or_else(|| invalid("instance has no complete data/properties snapshot"))?;
        if disposal && snapshot.get("detached").and_then(Value::as_bool) != Some(true) {
            return Err(invalid("disposed instance is not detached"));
        }
        snapshots.insert(scope.to_owned(), snapshot.clone());
    }
    if !disposal && snapshots.keys().cloned().collect::<BTreeSet<_>>() != expected {
        return Err(invalid("instance scopes do not match the complete request"));
    }
    Ok(ComponentReceipt {
        animation_writes: BTreeMap::new(),
        snapshots,
        component_inputs: BTreeMap::new(),
    })
}

fn component_scope_ids(instances: &[Value]) -> BTreeSet<String> {
    instances
        .iter()
        .filter_map(|entry| entry.get("scopeId").and_then(Value::as_str))
        .map(str::to_owned)
        .collect()
}

/// Fingerprint the actual documents and their lexical module programs once at
/// an operation boundary. Presentation-only styles/assets do not invalidate
/// executable results. Template aliases are retained exactly as supplied to
/// the evaluator so an import/include change cannot reuse stale expansion.
pub(super) fn render_program_fingerprint(
    manifest: &ContainerManifestV1,
    templates: &BTreeMap<String, WxmlAst>,
) -> Result<String, BridgeError> {
    let bindings = manifest
        .templates
        .iter()
        .map(|template| (&template.id, &template.wxs_modules))
        .collect::<BTreeMap<_, _>>();
    let bytes = serde_json::to_vec(&(
        templates,
        bindings,
        &manifest.view_scripts,
        &manifest.view_compilation,
        &manifest.modern_view,
    ))
    .map_err(|error| {
        BridgeError::new(
            BridgeErrorCode::Render,
            format!("cannot fingerprint View program: {error}"),
        )
    })?;
    Ok(container_ir::hex_digest(&bytes))
}

#[derive(Clone)]
struct PendingViewRender {
    ticket: RenderTicket,
    task: ViewRenderTask,
}

fn read_scope_template(
    work: &mut RenderWork,
    scope: &str,
    template: &str,
    data: &Value,
    pending: &mut Vec<PendingViewRender>,
) -> Result<Option<WxmlAst>, BridgeError> {
    match work.read(scope, template, data) {
        RenderRead::Ready(result) => result.map(Some),
        RenderRead::Pending(ticket) => {
            if !pending.iter().any(|job| job.ticket == ticket) {
                pending.push(PendingViewRender {
                    ticket,
                    task: ViewRenderTask {
                        task_id: scope.into(),
                        scope_id: scope.into(),
                        document_id: template
                            .strip_prefix("template:")
                            .unwrap_or(template)
                            .into(),
                        data: data.clone(),
                    },
                });
            }
            Ok(None)
        }
    }
}

#[derive(Clone, Debug, Default)]
pub(super) struct RenderOwnership {
    pub event_owner: Option<String>,
    /// Declaration document of the event owner, before lexical include/import
    /// provenance is applied. Retained even when declarative hosts are removed.
    pub event_owner_document: Option<String>,
    pub component_scope: Option<String>,
    /// Resolved component template for a host, independent of lexical origin
    /// and composed ancestry (which can change through template/slot expansion).
    pub component_document: Option<String>,
    /// Lexical source document, retained through component and slot projection.
    pub template: String,
}

#[derive(Clone)]
struct OwnedNode {
    node: WxmlNode,
    template: String,
    owner: Option<String>,
    component_scope: Option<String>,
    component_document: Option<String>,
    // Keep declaration ancestry when light content is projected into a slot.
    // Physical render ancestry and component reference ownership can differ.
    selection_ancestors: Vec<Value>,
    children: Vec<OwnedNode>,
}

/// Both execution modes plan the same declaration-owned occurrence graph.
/// Declarative documents have no AppService registrations; their host wrapper
/// stays transparent for the existing headless presentation contract.
#[derive(Clone, Copy)]
enum ComponentExpansion<'a> {
    Managed {
        snapshots: &'a BTreeMap<String, Value>,
        prepared_bindings: &'a BTreeMap<String, Value>,
    },
    Declarative,
}

fn own_nodes(nodes: &[WxmlNode], template: &str, owner: Option<&str>) -> Vec<OwnedNode> {
    own_nodes_with_ancestors(nodes, template, owner, &[])
}

fn selection_node(node: &WxmlNode) -> Option<Value> {
    match node {
        WxmlNode::Element { tag, attrs, .. } if tag != "block" => Some(json!({
            "tag": tag,
            "id": attrs.get("id").map(String::as_str).unwrap_or(""),
            "classes": attrs.get("class").map(|classes| classes.split_whitespace().collect::<Vec<_>>()).unwrap_or_default(),
        })),
        _ => None,
    }
}

fn own_nodes_with_ancestors(
    nodes: &[WxmlNode],
    template: &str,
    owner: Option<&str>,
    ancestors: &[Value],
) -> Vec<OwnedNode> {
    nodes
        .iter()
        .map(|node| {
            let mut shell = node.clone();
            if let WxmlNode::Element { children, .. } = &mut shell {
                children.clear();
            }
            let mut child_ancestors = ancestors.to_vec();
            if let Some(selector) = selection_node(node) {
                child_ancestors.push(selector);
            }
            OwnedNode {
                children: match node {
                    WxmlNode::Element { children, .. } => {
                        own_nodes_with_ancestors(children, template, owner, &child_ancestors)
                    }
                    _ => Vec::new(),
                },
                node: shell,
                template: template.into(),
                owner: owner.map(str::to_owned),
                component_scope: None,
                component_document: None,
                selection_ancestors: ancestors.to_vec(),
            }
        })
        .collect()
}

fn node_path(node: &WxmlNode, parent: &str, index: usize) -> String {
    let segment = match node {
        WxmlNode::Element {
            key: Some(key),
            key_scope,
            ..
        } => keyed_wxml_path_segment(key_scope.as_deref(), key),
        _ => index.to_string(),
    };
    if parent.is_empty() {
        segment
    } else {
        format!("{parent}.{segment}")
    }
}

/// Project already evaluated light nodes, preserving their declaration data,
/// template and listener owner. Unused light nodes never become occurrences.
fn project_slots(nodes: Vec<OwnedNode>, light: &[OwnedNode], multiple: bool) -> Vec<OwnedNode> {
    let mut output = Vec::new();
    for mut node in nodes {
        if let WxmlNode::Element { tag, attrs, .. } = &node.node {
            if tag == "slot" {
                let name = attrs.get("name").map(|name| name.trim()).unwrap_or("");
                let mut selected = light
                    .iter()
                    .filter(|child| {
                        let slot = match &child.node {
                            WxmlNode::Element { attrs, .. } => {
                                attrs.get("slot").map(String::as_str).unwrap_or("")
                            }
                            _ => "",
                        };
                        if multiple {
                            slot.trim() == name
                        } else {
                            name.is_empty()
                        }
                    })
                    .cloned()
                    .collect::<Vec<_>>();
                if selected.is_empty() {
                    selected = project_slots(node.children, light, multiple);
                } else {
                    for child in &mut selected {
                        if let WxmlNode::Element {
                            attrs,
                            bound_values,
                            ..
                        } = &mut child.node
                        {
                            attrs.remove("slot");
                            bound_values.remove("slot");
                        }
                    }
                }
                output.extend(selected);
                continue;
            }
        }
        node.children = project_slots(node.children, light, multiple);
        output.push(node);
    }
    output
}

fn flatten(
    nodes: Vec<OwnedNode>,
    path: &str,
    ownership: &mut BTreeMap<String, RenderOwnership>,
) -> Vec<WxmlNode> {
    nodes
        .into_iter()
        .enumerate()
        .map(|(index, mut owned)| {
            let path = node_path(&owned.node, path, index);
            ownership.insert(
                path.clone(),
                RenderOwnership {
                    event_owner_document: owned.owner.as_ref().map(|_| owned.template.clone()),
                    event_owner: owned.owner,
                    component_scope: owned.component_scope,
                    component_document: owned.component_document,
                    template: match &owned.node {
                        WxmlNode::Element {
                            lexical_origin: Some(origin),
                            ..
                        } => origin.document_id.clone(),
                        _ => owned.template,
                    },
                },
            );
            if let WxmlNode::Element { children, .. } = &mut owned.node {
                *children = flatten(owned.children, &path, ownership);
            }
            owned.node
        })
        .collect()
}

/// Publish ordinary nodes too: selecting the first matching native node must
/// not skip ahead to a later custom component with the same public selector.
fn collect_selection_nodes(nodes: &[OwnedNode], instances: &mut [Value]) -> Vec<Value> {
    fn visit(nodes: &[OwnedNode], output: &mut Vec<Value>, orders: &mut BTreeMap<String, usize>) {
        for node in nodes {
            if let Some(mut selection) = selection_node(&node.node) {
                let order = output.len();
                selection["ancestors"] = json!(node.selection_ancestors);
                selection["order"] = json!(order);
                if let Some(scope) = &node.component_scope {
                    orders.insert(scope.clone(), order);
                }
                output.push(json!({
                    "ownerScopeId": node.owner,
                    "componentScopeId": node.component_scope,
                    "selection": selection,
                }));
            }
            visit(&node.children, output, orders);
        }
    }
    let mut nodes_output = Vec::new();
    let mut orders = BTreeMap::new();
    visit(nodes, &mut nodes_output, &mut orders);
    for instance in instances {
        if let Some(order) = instance
            .get("scopeId")
            .and_then(Value::as_str)
            .and_then(|scope| orders.get(scope))
        {
            instance["selection"]["order"] = json!(order);
        }
    }
    nodes_output
}

/// Listener topology follows the composed render tree, while owner scopes
/// preserve the declaration boundary of projected slot content. The keys use
/// the same keyed paths as `flatten` and the renderer's event identity.
fn collect_event_nodes(nodes: &[OwnedNode]) -> Result<Vec<Value>, BridgeError> {
    fn visit(
        nodes: &[OwnedNode],
        path: &str,
        parent_key: Option<&str>,
        output: &mut Vec<Value>,
        keys: &mut BTreeSet<String>,
    ) -> Result<(), BridgeError> {
        for (index, owned) in nodes.iter().enumerate() {
            let path = node_path(&owned.node, path, index);
            let mut next_parent = parent_key.map(str::to_owned);
            if let WxmlNode::Element {
                tag,
                attrs,
                bound_values,
                ..
            } = &owned.node
            {
                // WXML block has no render/event node. Its descendants keep
                // their keyed source paths and the nearest physical parent.
                if tag != "block" {
                    let key = format!("event:{path}");
                    if !keys.insert(key.clone()) {
                        return Err(BridgeError::new(
                            BridgeErrorCode::Render,
                            "duplicate keyed event identity",
                        ));
                    }
                    output.push(json!({
                        "key":key,"parentKey":parent_key,
                        "ownerScopeId":owned.owner,"componentScopeId":owned.component_scope,
                        "attributes":attrs,
                        "dataset":project_dataset(attrs,bound_values),
                        "mark":project_mark(attrs,bound_values),
                    }));
                    next_parent = Some(key);
                }
            }
            visit(&owned.children, &path, next_parent.as_deref(), output, keys)?;
        }
        Ok(())
    }
    let mut nodes_output = Vec::new();
    visit(nodes, "", None, &mut nodes_output, &mut BTreeSet::new())?;
    Ok(nodes_output)
}

include!("components_modules/component_evaluation.rs");
include!("components_modules/component_snapshots.rs");
include!("components_modules/component_lifecycle.rs");

fn component_properties(
    attrs: &BTreeMap<String, String>,
    bound: &BTreeMap<String, Value>,
) -> Value {
    Value::Object(
        attrs
            .iter()
            .filter(|(name, _)| !component_metadata_attribute(name))
            .map(|(name, value)| {
                (
                    name.clone(),
                    bound
                        .get(name)
                        .cloned()
                        .unwrap_or_else(|| Value::String(value.clone())),
                )
            })
            .collect(),
    )
}

pub(super) fn component_metadata_attribute(name: &str) -> bool {
    name == "slot"
        || name.starts_with("wx:")
        || name.starts_with("bind")
        || name.starts_with("catch")
        || name.starts_with("capture-bind")
        || name.starts_with("capture-catch")
}

#[cfg(test)]
#[cfg(test)]
#[path = "component_lifecycle_tests.rs"]
mod tests;
