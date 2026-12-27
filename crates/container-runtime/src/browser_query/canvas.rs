//! Only retained selector callbacks may hydrate a node. A page-wide selector
//! must not confer ownership of matching nodes inside a Component.
use super::*;

#[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
pub(super) fn validate_selection(
    session: &Session,
    node: ViewQueryNode<'_>,
    scope: Option<&str>,
) -> Result<(), BridgeError> {
    if let ViewQueryNode::Occurrence(node) = node {
        if node.ownership().event_owner.as_deref() == scope
            && session.browser_owns_canvas_node(node.occurrence_id(), scope)
        {
            return Ok(());
        }
    }
    Err(unsupported(
        "DOM node handles require an owned Canvas 2D declaration",
    ))
}

pub(super) fn project_handle(session: &Session, metadata: Option<&ViewTopologyNode>) -> Value {
    let Some(node) = metadata else {
        return Value::Null;
    };
    let Some(canvas) = session.canvas_descriptor_for_identity(&node.occurrence_id) else {
        return Value::Null;
    };
    let mut handle = json!({"type":"canvas", "id":node.public_id.as_deref().unwrap_or("")});
    handle["canvas2d"] = canvas;
    handle
}
