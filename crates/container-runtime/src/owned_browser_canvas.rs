use super::*;

struct BrowserCanvasDecl<'a> {
    occurrence_id: &'a str,
    canvas_id: Option<&'a str>,
    node_kind: Option<&'static str>,
    width: u32,
    height: u32,
    scope_id: Option<&'a str>,
}

fn view_document_canvas_nodes<'a>(
    nodes: &'a [container_ir::ViewNode],
    out: &mut Vec<BrowserCanvasDecl<'a>>,
) -> Result<(), BridgeError> {
    for node in nodes {
        let container_ir::ViewNode::Element {
            occurrence_id,
            tag,
            attrs,
            typed_attrs,
            ownership,
            children,
            ..
        } = node
        else {
            continue;
        };
        if tag == "canvas" {
            let attr_str = |name: &str| -> Option<&str> {
                typed_attrs
                    .get(name)
                    .and_then(Value::as_str)
                    .or_else(|| attrs.get(name).map(String::as_str))
            };
            // The DOM presenter only implements 2D; WebGL nodes require the native surface path.
            let node_kind = (attr_str("type") == Some("2d")).then_some("2d");
            let canvas_id = attr_str("canvas-id").filter(|id| !id.is_empty());
            if node_kind.is_some() || canvas_id.is_some() {
                let dimension = |name: &str, fallback: u32| -> Result<u32, BridgeError> {
                    if let Some(value) = typed_attrs.get(name) {
                        if let Some(n) = value.as_u64() {
                            return u32::try_from(n).map_err(|_| {
                                BridgeError::invalid("invalid Canvas intrinsic dimensions")
                            });
                        }
                        if let Some(s) = value.as_str() {
                            return s.parse::<u32>().map_err(|_| {
                                BridgeError::invalid("invalid Canvas intrinsic dimensions")
                            });
                        }
                    }
                    attrs.get(name).map_or(Ok(fallback), |value| {
                        value.parse::<u32>().map_err(|_| {
                            BridgeError::invalid("invalid Canvas intrinsic dimensions")
                        })
                    })
                };
                let width = dimension("width", 300)?;
                let height = dimension("height", 150)?;
                out.push(BrowserCanvasDecl {
                    occurrence_id: occurrence_id.as_str(),
                    canvas_id,
                    node_kind,
                    width,
                    height,
                    scope_id: ownership.event_owner.as_deref(),
                });
            }
        }
        view_document_canvas_nodes(children, out)?;
    }
    Ok(())
}

impl Session {
    pub(crate) fn prepare_browser_owned_canvas_bindings(
        &mut self,
        document: &container_ir::ViewDocument,
    ) -> Result<PreparedCanvasBindings, BridgeError> {
        let mut declarations = self.owned_canvases.declarations.clone();
        let mut generation = self.owned_canvases.generation;
        let page = document.page_id;
        let mut keys = Vec::new();
        declarations.retain(|(owner, _), _| *owner != page);
        if self.engine_provider_available() && !self.loaded_modules.is_empty() {
            let mut nodes = Vec::new();
            view_document_canvas_nodes(&document.nodes, &mut nodes)?;
            if !nodes.is_empty() {
                let scopes = nodes
                    .iter()
                    .filter_map(|node| node.scope_id.map(str::to_owned))
                    .collect::<BTreeSet<_>>()
                    .into_iter()
                    .collect::<Vec<_>>();
                let proof = self.owned_canvas_receiver_snapshot(page, &scopes)?;
                let page_incarnation = token(&proof, None)?;
                for node in nodes {
                    if node.canvas_id.is_some_and(|id| id.len() > 256)
                        || node.occurrence_id.len() > 4096
                    {
                        return Err(BridgeError::invalid(
                            "owned Canvas declaration identity exceeds its budget",
                        ));
                    }
                    let identity = node.occurrence_id.to_owned();
                    let scope_id = node.scope_id.map(str::to_owned);
                    let scope_incarnation = scope_id
                        .as_deref()
                        .map(|scope| token(&proof, Some(scope)))
                        .transpose()?;
                    let previous = self
                        .owned_canvases
                        .declarations
                        .get(&(page, identity.clone()));
                    let unchanged = previous.filter(|entry| {
                        entry.canvas_id.as_deref() == node.canvas_id
                            && entry.node_kind == node.node_kind
                            && entry.width == node.width
                            && entry.height == node.height
                            && entry.key.page_incarnation == page_incarnation
                            && entry.key.scope_id == scope_id
                            && entry.key.scope_incarnation == scope_incarnation
                    });
                    let key = if let Some(previous) = unchanged {
                        previous.key.clone()
                    } else {
                        generation = generation.checked_add(1).ok_or_else(|| {
                            BridgeError::invalid("owned Canvas node generation exhausted")
                        })?;
                        CanvasOwnerKey {
                            page_id: page,
                            page_incarnation,
                            scope_id,
                            scope_incarnation,
                            node_identity: identity.clone(),
                            node_generation: generation,
                        }
                    };
                    if declarations
                        .insert(
                            (page, identity),
                            Declaration {
                                key: key.clone(),
                                canvas_id: node.canvas_id.map(str::to_owned),
                                node_kind: node.node_kind,
                                width: node.width,
                                height: node.height,
                            },
                        )
                        .is_some()
                    {
                        return Err(BridgeError::invalid(
                            "duplicate evaluated Canvas node identity",
                        ));
                    }
                    keys.push(key);
                }
            }
        }
        self.finish_owned_canvas_bindings(declarations, generation, keys)
    }
}
