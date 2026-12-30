//! Browser declarations are staged from evaluated WXML and the candidate's
//! receiver proof. Only its final ACK may retire generations or enable draws.
use super::*;
use container_ir::{ViewDocument, ViewNode};
use container_render_skia::MAX_OWNED_CANVAS_BYTES;

#[derive(Clone)]
pub(super) struct BrowserNode {
    public_id: Option<String>,
    key: Option<String>,
    surface_bytes: usize,
    webgl_frame: Option<u64>,
}

pub(crate) struct BrowserBindings {
    page: u64,
    generation: u64,
    active: BTreeSet<u64>,
    additions: BTreeMap<(u64, String), Declaration>,
}

struct Node<'a> {
    occurrence: &'a str,
    scope: Option<&'a str>,
    key: Option<&'a str>,
    attrs: &'a BTreeMap<String, String>,
    typed: &'a BTreeMap<String, Value>,
}

impl<'a> Node<'a> {
    fn canvas_kind(&self) -> Option<&'static str> {
        match self.attr("type") {
            Some("2d") => Some("2d"),
            Some("webgl") => Some("webgl"),
            _ => None,
        }
    }

    fn attr(&self, name: &str) -> Option<&'a str> {
        self.typed
            .get(name)
            .and_then(Value::as_str)
            .or_else(|| self.attrs.get(name).map(String::as_str))
    }

    fn canvas_id(&self) -> Option<&'a str> {
        self.attr("canvas-id").filter(|id| !id.is_empty())
    }

    fn dimension(&self, name: &str, fallback: u32) -> Result<u32, BridgeError> {
        let invalid = || BridgeError::invalid("invalid Canvas intrinsic dimensions");
        if let Some(value) = self.typed.get(name).and_then(Value::as_u64) {
            return u32::try_from(value).map_err(|_| invalid());
        }
        self.attr(name)
            .map_or(Ok(fallback), |text| text.parse().map_err(|_| invalid()))
    }
}

fn visit_canvases(
    nodes: &[ViewNode],
    visit: &mut impl FnMut(Node<'_>) -> Result<(), BridgeError>,
) -> Result<(), BridgeError> {
    for node in nodes {
        let ViewNode::Element {
            occurrence_id,
            tag,
            ownership,
            key,
            attrs,
            typed_attrs,
            children,
            ..
        } = node
        else {
            continue;
        };
        if tag == "canvas" {
            let node = Node {
                occurrence: occurrence_id,
                scope: ownership.event_owner.as_deref(),
                key: key.as_deref(),
                attrs,
                typed: typed_attrs,
            };
            if node.canvas_kind().is_some() || node.canvas_id().is_some() {
                visit(node)?;
            }
        }
        visit_canvases(children, visit)?;
    }
    Ok(())
}

impl Session {
    #[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
    pub(crate) fn browser_canvas_scopes(
        &self,
        document: &ViewDocument,
    ) -> Result<Option<Vec<String>>, BridgeError> {
        if self.loaded_modules.is_empty() {
            return Ok(None);
        }
        let mut count = 0;
        let mut scopes = BTreeSet::new();
        visit_canvases(&document.nodes, &mut |node| {
            count += 1;
            if count > MAX_CONTEXTS {
                return Err(BridgeError::invalid(
                    "owned Canvas declaration count exceeded",
                ));
            }
            if let Some(scope) = node.scope {
                scopes.insert(scope.to_owned());
            }
            Ok(())
        })?;
        Ok((count > 0).then(|| scopes.into_iter().collect()))
    }

    pub(crate) fn prepare_browser_canvas_bindings(
        &self,
        document: &ViewDocument,
        receivers: Option<&Value>,
    ) -> Result<BrowserBindings, BridgeError> {
        let page = document.page_id;
        let state = &self.owned_canvases;
        let mut prepared = BrowserBindings {
            page,
            generation: state.generation,
            active: BTreeSet::new(),
            additions: BTreeMap::new(),
        };
        let Some(proof) = receivers.filter(|_| !self.loaded_modules.is_empty()) else {
            return Ok(prepared);
        };
        let other_pages = state
            .declarations
            .keys()
            .filter(|(id, _)| *id != page)
            .count();
        visit_canvases(&document.nodes, &mut |node| {
            if prepared.active.len() + other_pages >= MAX_CONTEXTS {
                return Err(BridgeError::invalid(
                    "owned Canvas declaration count exceeded",
                ));
            }
            let canvas_id = node.canvas_id();
            let public_id = node.attr("id");
            if canvas_id.is_some_and(|id| id.len() > 256)
                || node.occurrence.len() > 4096
                || node
                    .scope
                    .is_some_and(|scope| scope.is_empty() || scope.len() > 4096)
                || public_id.is_some_and(|id| id.len() > 4096)
                || node.key.is_some_and(|key| key.len() > 4096)
            {
                return Err(BridgeError::invalid(
                    "owned Canvas declaration identity exceeds its budget",
                ));
            }
            let node_kind = node.canvas_kind();
            let width = node.dimension("width", 300)?;
            let height = node.dimension("height", 150)?;
            let page_incarnation = token(proof, None)?;
            let scope_incarnation = node
                .scope
                .map(|scope| token(proof, Some(scope)))
                .transpose()?;
            let index = (page, node.occurrence.to_owned());
            let unchanged = state.declarations.get(&index).filter(|entry| {
                entry.canvas_id.as_deref() == canvas_id
                    && entry.node_kind == node_kind
                    && entry.width == width
                    && entry.height == height
                    && entry.key.page_incarnation == page_incarnation
                    && entry.key.scope_id.as_deref() == node.scope
                    && entry.key.scope_incarnation == scope_incarnation
                    && entry.browser.as_ref().is_some_and(|old| {
                        old.public_id.as_deref() == public_id && old.key.as_deref() == node.key
                    })
            });
            if let Some(previous) = unchanged {
                // The validated topology guarantees unique occurrences. Keep the
                // original entry (including its backing-store charge) in place.
                prepared.active.insert(previous.key.node_generation);
                return Ok(());
            }
            prepared.generation = prepared
                .generation
                .checked_add(1)
                .ok_or_else(|| BridgeError::invalid("owned Canvas node generation exhausted"))?;
            let entry = Declaration {
                key: CanvasOwnerKey {
                    page_id: page,
                    page_incarnation,
                    scope_id: node.scope.map(str::to_owned),
                    scope_incarnation,
                    node_identity: node.occurrence.to_owned(),
                    node_generation: prepared.generation,
                },
                browser: Some(BrowserNode {
                    public_id: public_id.map(str::to_owned),
                    key: node.key.map(str::to_owned),
                    surface_bytes: 0,
                    webgl_frame: None,
                }),
                canvas_id: canvas_id.map(str::to_owned),
                node_kind,
                width,
                height,
            };
            prepared.active.insert(prepared.generation);
            if prepared.additions.insert(index, entry).is_some() {
                return Err(BridgeError::invalid(
                    "duplicate evaluated Canvas node identity",
                ));
            }
            Ok(())
        })?;
        Ok(prepared)
    }

    pub(crate) fn accept_browser_canvas_bindings(&mut self, mut prepared: BrowserBindings) {
        let state = &mut self.owned_canvases;
        state.generation = prepared.generation;
        let live = |key: &CanvasOwnerKey| {
            key.page_id != prepared.page || prepared.active.contains(&key.node_generation)
        };
        state
            .contexts
            .retain(|_, context| context.binding.as_ref().is_none_or(live));
        state.declarations.retain(|_, entry| live(&entry.key));
        state.declarations.append(&mut prepared.additions);
        #[cfg(all(feature = "native-webgl", target_os = "macos"))]
        drop(state.take_retired_gpu_layer());
    }

    #[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
    pub(crate) fn browser_owns_canvas_node(&self, occurrence: &str, scope: Option<&str>) -> bool {
        let Some(page) = self.app_service.pages().current() else {
            return false;
        };
        self.owned_canvases
            .declarations
            .get(&(page.id.0, occurrence.to_owned()))
            .is_some_and(|entry| {
                entry.node_kind.is_some()
                    && entry.browser.is_some()
                    && entry.key.scope_id.as_deref() == scope
            })
    }

    /// A display replacement may carry a pending full-frame download only
    /// when this exact receiver and canvas generation survived the commit.
    pub fn retains_webgl_frame(&self, key: &container_ir::PresentationKey, id: u64) -> bool {
        self.presented_browser_key() == Some(key)
            && self.owned_canvases.declarations.values().any(|entry| {
                entry.key.page_id == key.page_id
                    && entry
                        .browser
                        .as_ref()
                        .is_some_and(|node| node.webgl_frame == Some(id))
            })
    }

    pub(super) fn submit_browser_canvas_draw(
        &mut self,
        owner: &CanvasOwnerKey,
        frame: CanvasFrame,
        payload: &mut Map<String, Value>,
    ) -> Result<Value, BridgeError> {
        let key = self
            .presented_browser_key()
            .filter(|key| key.page_id == owner.page_id)
            .ok_or_else(|| cancelled("owned Canvas has no accepted browser presentation"))?;
        let CanvasFrame {
            frame_id,
            width,
            height,
            reserve,
            canvas_id,
            ..
        } = frame;
        let bytes = browser_surface_bytes(width, height)?;
        let mut total = bytes;
        for entry in self.owned_canvases.declarations.values() {
            if entry.key != *owner {
                if let Some(node) = &entry.browser {
                    total = total.saturating_add(node.surface_bytes);
                }
            }
        }
        if total > MAX_OWNED_CANVAS_BYTES {
            return Err(BridgeError::invalid(
                "owned Canvas total byte budget exceeded",
            ));
        }
        let commands = payload
            .remove("commands")
            .expect("CanvasFrame validated commands");
        let mut event = json!({"version":"1.0", "key":key, "occurrenceId":owner.node_identity,
            "frameId":frame_id.to_string(), "width":width, "height":height, "reserve":reserve});
        event["commands"] = commands;
        event["bitmaps"] = payload
            .remove("bitmaps")
            .unwrap_or_else(|| Value::Array(Vec::new()));
        let declaration = self
            .owned_canvases
            .declarations
            .values_mut()
            .find(|entry| entry.key == *owner)
            .ok_or_else(|| cancelled("owned Canvas declaration was retired"))?;
        let node = declaration
            .browser
            .as_mut()
            .ok_or_else(|| cancelled("owned Canvas declaration was retired"))?;
        node.surface_bytes = bytes;
        if declaration.node_kind == Some("webgl") {
            node.webgl_frame = Some(frame_id);
            event["webgl"] = Value::Bool(true);
        }
        self.canvas_frame_sequence = frame_id;
        self.queue_browser_retirement_message(BridgeEnvelope::event(
            self.config.session_id.clone(),
            op::VIEW_CANVAS_DRAW,
            event,
        ));
        Ok(
            json!({"frameId":frame_id, "canvasId":canvas_id, "width":width, "height":height, "stride":width * 4, "format":"rgba8888"}),
        )
    }
}

// Match the native command and backing-store ceilings before CanvasFrame
// decodes and allocates per-command data for an untrusted bridge submission.
pub(super) fn admit_commands(payload: &Map<String, Value>) -> Result<(), BridgeError> {
    if let Some(commands) = payload.get("commands").and_then(Value::as_array) {
        if commands.len() > 16_384 || encoded_bytes(commands)? > 4 * 1024 * 1024 {
            return Err(BridgeError::invalid("Canvas command budget exceeded"));
        }
    }
    Ok(())
}

fn browser_surface_bytes(width: u32, height: u32) -> Result<usize, BridgeError> {
    let pixels = u64::from(width.max(1)) * u64::from(height.max(1));
    if width > 16_384 || height > 16_384 || pixels > 4 * 1024 * 1024 {
        return Err(BridgeError::invalid("Canvas surface byte budget exceeded"));
    }
    Ok(pixels as usize * 4)
}
