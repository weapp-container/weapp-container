//! Session-owned scrolling. Render frames contain published offsets; this
//! registry retains them across fresh WXML/layout generations and hidden pages.
use super::*;
use container_render_skia::ScrollOffset;

#[derive(Clone, Debug, Default)]
pub(super) struct ScrollRegistry {
    pages: BTreeMap<Option<PageId>, BTreeMap<String, ScrollState>>,
    pending: Vec<ScrollChange>,
    touch_positions: BTreeMap<i64, (f32, f32)>,
}

#[derive(Clone, Debug)]
struct ScrollState {
    target: String,
    x: bool,
    y: bool,
    offset: ScrollOffset,
    max_left: f32,
    max_top: f32,
    width: f32,
    height: f32,
    declared_left: Option<f32>,
    declared_top: Option<f32>,
    declared_into: Option<String>,
    pending_left: Option<f32>,
    pending_top: Option<f32>,
    pending_into: Option<String>,
    page: bool,
}

#[derive(Clone, Debug)]
struct ScrollChange {
    page: Option<PageId>,
    target: String,
    offset: ScrollOffset,
    delta_left: f32,
    delta_top: f32,
    width: f32,
    height: f32,
    page_scroll: bool,
    reach_bottom: bool,
}

fn enabled(node: &RenderNode, name: &str) -> bool {
    enabled_attribute(&node.attributes, name)
}

fn enabled_attribute(attributes: &BTreeMap<String, String>, name: &str) -> bool {
    attributes
        .get(name)
        .is_some_and(|value| value.is_empty() || value == "true" || value == "1")
}

fn declared_number(node: &RenderNode, name: &str) -> Result<Option<f32>, BridgeError> {
    node.attributes
        .get(name)
        .map(|value| {
            let value = value.parse::<f32>().map_err(|_| {
                BridgeError::invalid(format!("{name} must be finite numeric pixels"))
            })?;
            if !value.is_finite() {
                return Err(BridgeError::invalid(format!(
                    "{name} must be finite numeric pixels"
                )));
            }
            Ok(value.max(0.0))
        })
        .transpose()
}

fn identity(node: &RenderNode, parent: &str, parent_event: Option<&str>, index: usize) -> String {
    let local_event = node.event_identity.as_deref().and_then(|event| {
        parent_event
            .and_then(|parent| {
                event
                    .strip_prefix(parent)
                    .and_then(|tail| tail.strip_prefix('.'))
            })
            .or_else(|| {
                event
                    .strip_prefix("event:")
                    .filter(|_| parent_event.is_none())
            })
    });
    if let Some(key) = &node.key {
        // Generated keyed segments include their repeat-site namespace. Keep
        // the entire length-prefixed segment (keys may themselves contain
        // dots) instead of splitting an opaque occurrence address.
        if let Some(local) = local_event.filter(|local| local.starts_with('k')) {
            return format!("{parent}/{}:{local}", local.len());
        }
        let segment =
            serde_json::to_string(&(node.tag.as_deref(), key)).expect("string tuple serialization");
        return format!("{parent}/{}:{segment}", segment.len());
    }
    match local_event {
        Some(local) if parent_event.is_some() => format!("{parent}/{}:{local}", local.len()),
        _ => format!("{parent}/{index}"),
    }
}

impl ScrollRegistry {
    /// A replacement presentation surface starts fresh pointer deltas while
    /// retaining page offsets, deferred commands, layout and notifications.
    /// This pure retirement never dispatches scroll/touch callbacks.
    pub(super) fn retire_touch_positions(&mut self) {
        self.touch_positions.clear();
    }

    pub(super) fn release_touch(&mut self, id: i64) {
        self.touch_positions.remove(&id);
    }
    pub(super) fn release_page(&mut self, page: PageId) {
        self.pages.remove(&Some(page));
        self.pending.retain(|change| change.page != Some(page));
    }

    /// Work on a cloned registry and frame. The caller publishes both only
    /// after renderer validation/painting succeeds.
    pub(super) fn reconcile(
        &mut self,
        page: Option<PageId>,
        frame: &mut RenderFrame,
        generated: bool,
    ) -> Result<(), BridgeError> {
        // A resolved host frame owns its explicit offsets. Only WXML
        // generations need reconciliation against retained user positions.
        let previous = if generated {
            self.pages.get(&page).cloned().unwrap_or_default()
        } else {
            BTreeMap::new()
        };
        let mut next = BTreeMap::new();
        self.reconcile_node(
            page,
            &mut frame.root,
            "root",
            None,
            0,
            generated,
            frame.viewport,
            &previous,
            &mut next,
        )?;
        self.pages.insert(page, next);
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn reconcile_node(
        &mut self,
        page: Option<PageId>,
        node: &mut RenderNode,
        parent: &str,
        parent_event: Option<&str>,
        index: usize,
        generated: bool,
        host_viewport: Rect,
        previous: &BTreeMap<String, ScrollState>,
        next: &mut BTreeMap<String, ScrollState>,
    ) -> Result<(), BridgeError> {
        let key = identity(node, parent, parent_event, index);
        let is_page = generated && node.tag.as_deref() == Some("page");
        let is_view = generated && node.tag.as_deref() == Some("scroll-view");
        let x = if is_view {
            enabled(node, "scroll-x")
        } else {
            node.scroll_container && !is_page
        };
        let y = if is_page {
            node.scroll_container
        } else if is_view {
            enabled(node, "scroll-y")
        } else {
            node.scroll_container
        };
        if generated && (is_page || is_view) {
            node.scroll_container = x || y;
        }
        for (index, child) in node.children.iter_mut().enumerate() {
            self.reconcile_node(
                page,
                child,
                &key,
                node.event_identity.as_deref(),
                index,
                generated,
                host_viewport,
                previous,
                next,
            )?;
        }
        if !node.scroll_container {
            return Ok(());
        }
        let viewport = if is_page {
            host_viewport
        } else {
            node.scroll_viewport()
        };
        let (width, height) = node.scroll_content_extent();
        let (width, height) = if is_page {
            (width.max(node.bounds.width), height.max(node.bounds.height))
        } else {
            (width, height)
        };
        let max_left = if x {
            (width - viewport.width).max(0.0)
        } else {
            0.0
        };
        let max_top = if y {
            (height - viewport.height).max(0.0)
        } else {
            0.0
        };
        let left = if generated {
            declared_number(node, "scroll-left")?
        } else {
            None
        };
        let top = if generated {
            declared_number(node, "scroll-top")?
        } else {
            None
        };
        let into = node
            .attributes
            .get("scroll-into-view")
            .filter(|value| !value.is_empty())
            .filter(|_| generated)
            .cloned();
        let old = previous.get(&key);
        let mut offset = old
            .map(|state| state.offset)
            .unwrap_or_else(|| node.scroll_offset.unwrap_or_default());
        let before = offset;
        let mut pending_left = old.and_then(|state| state.pending_left);
        let mut pending_top = old.and_then(|state| state.pending_top);
        let mut pending_into = old.and_then(|state| state.pending_into.clone());
        if old.is_none_or(|state| state.declared_left != left) {
            if let Some(left) = left {
                pending_left = Some(left);
            }
        }
        if old.is_none_or(|state| state.declared_top != top) {
            if let Some(top) = top {
                pending_top = Some(top);
            }
        }
        if old.is_none_or(|state| state.declared_into != into) {
            pending_into = into.clone();
        }
        if let Some(left) = pending_left {
            offset.scroll_left = left;
        }
        if let Some(top) = pending_top {
            offset.scroll_top = top;
        }
        if let Some(target) = &pending_into {
            if let Some(target) = find_descendant_public_id(node, target) {
                if let Some(target_offset) = node.scroll_target_offset(target) {
                    if x {
                        offset.scroll_left = target_offset.scroll_left;
                    }
                    if y {
                        offset.scroll_top = target_offset.scroll_top;
                    }
                    pending_into = None;
                }
            }
        }
        if generated && enabled(node, "scroll-with-animation") && before != offset {
            return Err(BridgeError::new(BridgeErrorCode::UnsupportedCapability, "animated scroll-view commands are not implemented; use scroll-with-animation=false"));
        }
        if generated {
            offset.scroll_left = offset.scroll_left.clamp(0.0, max_left);
            offset.scroll_top = offset.scroll_top.clamp(0.0, max_top);
        }
        if pending_left.is_some_and(|value| value <= max_left) {
            pending_left = None;
        }
        if pending_top.is_some_and(|value| value <= max_top) {
            pending_top = None;
        }
        node.scroll_offset = Some(offset);
        let state = ScrollState {
            target: node.event_identity.as_ref().unwrap_or(&node.id).clone(),
            x,
            y,
            offset,
            max_left,
            max_top,
            width,
            height,
            declared_left: left,
            declared_top: top,
            declared_into: into,
            pending_left,
            pending_top,
            pending_into,
            page: is_page,
        };
        self.record_change(page, &state, before);
        if next.insert(key, state).is_some() {
            return Err(BridgeError::invalid(
                "duplicate scrolling occurrence; wx:key must be unique within its repeat site",
            ));
        }
        Ok(())
    }

    fn record_change(&mut self, page: Option<PageId>, state: &ScrollState, before: ScrollOffset) {
        if before == state.offset {
            return;
        }
        self.pending.push(ScrollChange {
            page,
            target: state.target.clone(),
            offset: state.offset,
            delta_left: state.offset.scroll_left - before.scroll_left,
            delta_top: state.offset.scroll_top - before.scroll_top,
            width: state.width,
            height: state.height,
            page_scroll: state.page,
            reach_bottom: state.y
                && state.max_top > 0.0
                && before.scroll_top < state.max_top
                && state.offset.scroll_top >= state.max_top,
        });
    }

    fn set_offset(
        &mut self,
        page: Option<PageId>,
        target: &str,
        left: Option<f32>,
        top: Option<f32>,
        frame: &mut RenderFrame,
    ) -> bool {
        let Some(states) = self.pages.get_mut(&page) else {
            return false;
        };
        let Some(state) = states.values_mut().find(|state| state.target == target) else {
            return false;
        };
        let before = state.offset;
        if let Some(left) = left {
            state.pending_left = None;
            state.pending_into = None;
            state.offset.scroll_left = if state.x {
                left.clamp(0.0, state.max_left)
            } else {
                0.0
            };
        }
        if let Some(top) = top {
            state.pending_top = None;
            state.pending_into = None;
            state.offset.scroll_top = if state.y {
                top.clamp(0.0, state.max_top)
            } else {
                0.0
            };
        }
        if before == state.offset {
            return false;
        }
        let state = state.clone();
        if let Some(node) = find_node_mut(&mut frame.root, target) {
            node.scroll_offset = Some(state.offset);
        }
        self.record_change(page, &state, before);
        true
    }

    fn delta(
        &mut self,
        page: Option<PageId>,
        target: &str,
        mut dx: f32,
        mut dy: f32,
        frame: &mut RenderFrame,
    ) -> Result<bool, BridgeError> {
        let Some(path) = find_render_path(&frame.root, target) else {
            return Ok(false);
        };
        let geometries = frame.node_geometries();
        let targets: Vec<(String, Transform2D)> = path
            .iter()
            .rev()
            .map(|node| {
                (
                    node.event_identity.as_ref().unwrap_or(&node.id).clone(),
                    geometries
                        .iter()
                        .find(|geometry| std::ptr::eq(geometry.node, *node))
                        .map(|geometry| geometry.world_transform)
                        .unwrap_or_default(),
                )
            })
            .collect();
        let mut changed = false;
        for (target, transform) in targets {
            let Some(state) = self
                .pages
                .get(&page)
                .and_then(|states| states.values().find(|state| state.target == target))
                .cloned()
            else {
                continue;
            };
            let inverse = transform.inverse().ok_or_else(|| {
                BridgeError::new(
                    BridgeErrorCode::UnsupportedCapability,
                    "cannot scroll a singular transformed viewport",
                )
            })?;
            let local_dx = inverse.a * dx + inverse.c * dy;
            let local_dy = inverse.b * dx + inverse.d * dy;
            let left = if state.x {
                Some(state.offset.scroll_left + local_dx)
            } else {
                None
            };
            let top = if state.y {
                Some(state.offset.scroll_top + local_dy)
            } else {
                None
            };
            let applied_x = left
                .map(|left| left.clamp(0.0, state.max_left) - state.offset.scroll_left)
                .unwrap_or_default();
            let applied_y = top
                .map(|top| top.clamp(0.0, state.max_top) - state.offset.scroll_top)
                .unwrap_or_default();
            changed |= self.set_offset(page, &target, left, top, frame);
            dx -= transform.a * applied_x + transform.c * applied_y;
            dy -= transform.b * applied_x + transform.d * applied_y;
            if dx == 0.0 && dy == 0.0 {
                break;
            }
        }
        Ok(changed)
    }
}

fn find_descendant_public_id<'a>(node: &'a RenderNode, id: &str) -> Option<&'a RenderNode> {
    node.children.iter().find_map(|child| {
        if child.attributes.get("id").is_some_and(|value| value == id) {
            Some(child)
        } else {
            find_descendant_public_id(child, id)
        }
    })
}

fn find_node_mut<'a>(node: &'a mut RenderNode, identity: &str) -> Option<&'a mut RenderNode> {
    if node.event_identity.as_ref().unwrap_or(&node.id) == identity {
        return Some(node);
    }
    node.children
        .iter_mut()
        .find_map(|child| find_node_mut(child, identity))
}

pub(super) fn default_prevented(result: Option<&Value>) -> bool {
    match result {
        Some(Value::Array(values)) => values.iter().any(|value| default_prevented(Some(value))),
        Some(Value::Object(object)) => {
            object.get("handler").is_some()
                && object.get("defaultPrevented") == Some(&Value::Bool(true))
        }
        _ => false,
    }
}

pub(super) fn client_coordinates(point: &Map<String, Value>) -> Option<(f32, f32)> {
    let x = point.get("clientX")?.as_f64()? as f32;
    let y = point.get("clientY")?.as_f64()? as f32;
    (x.is_finite() && y.is_finite()).then_some((x, y))
}

pub(super) fn coordinate(value: &Value) -> Option<(f32, f32)> {
    let x = value.get("x").or_else(|| value.get("clientX"))?.as_f64()? as f32;
    let y = value.get("y").or_else(|| value.get("clientY"))?.as_f64()? as f32;
    (x.is_finite() && y.is_finite()).then_some((x, y))
}

impl Session {
    pub(super) fn page_scroll_enabled(
        &self,
        template_id: &str,
        blobs: &BTreeMap<String, Vec<u8>>,
    ) -> Result<bool, BridgeError> {
        let config = |path: &str| crate::chrome::configuration_json(&self.manifest, blobs, path);
        let app = config(&self.manifest.app.app_json)?;
        let page_path = self
            .app_service
            .pages()
            .current()
            .and_then(|page| {
                self.manifest
                    .routes
                    .iter()
                    .find(|route| route.path == page.path)
            })
            .and_then(|route| route.config.clone())
            .unwrap_or_else(|| template_owner_config(template_id));
        let page = config(&page_path)?;
        let disabled = page
            .as_ref()
            .and_then(|page| page.get("disableScroll"))
            .or_else(|| {
                app.as_ref()
                    .and_then(|app| app.get("window"))
                    .and_then(|window| window.get("disableScroll"))
            });
        match disabled {
            None => Ok(true),
            Some(Value::Bool(disabled)) => Ok(!disabled),
            _ => Err(BridgeError::invalid(
                "disableScroll configuration must be boolean",
            )),
        }
    }

    pub(super) fn apply_scroll_default(
        &mut self,
        value: &Value,
        event: &EventInput,
        dispatches: &[EventDispatch],
        result: Option<&Value>,
        captured: Option<&TouchRoute>,
    ) -> Result<(), BridgeError> {
        let kind = event.event_type.as_str();
        let changed_touch = value
            .get("changedTouches")
            .and_then(Value::as_array)
            .filter(|touches| touches.len() == 1)
            .and_then(|touches| touches.first());
        let touch_id = changed_touch
            .and_then(|touch| touch.get("identifier"))
            .or_else(|| value.get("touchId"))
            .or_else(|| value.get("contactId"))
            .or_else(|| value.get("pointerId"))
            .and_then(Value::as_i64);
        let mut touch_delta = None;
        if let Some(id) = touch_id {
            // Canvas x/y follow the painted element, not the scrolling viewport.
            let position = coordinate(value).or_else(|| {
                let point = changed_touch?;
                client_coordinates(point.as_object()?).or_else(|| coordinate(point))
            });
            if let Some(position) = position {
                match kind {
                    "touchstart" => {
                        self.scrolling.touch_positions.insert(id, position);
                    }
                    "touchmove" => {
                        if let Some(previous) = self.scrolling.touch_positions.insert(id, position)
                        {
                            touch_delta = Some((previous.0 - position.0, previous.1 - position.1));
                        }
                    }
                    "touchend" | "touchcancel" => {
                        self.scrolling.touch_positions.remove(&id);
                    }
                    _ => {}
                }
            }
        }
        if default_prevented(result)
            || (kind == "touchmove"
                && (self.canvas_disables_scroll(&event.target, captured)
                    || self.catch_touch_move_consumed(result, dispatches, captured)))
        {
            return Ok(());
        }
        if kind != "wheel" && touch_delta.is_none() {
            return Ok(());
        }
        let page = self.app_service.pages().current().map(|page| page.id);
        if !self.observer_frame_valid || page != self.observer_frame_page {
            return Ok(());
        }
        let Some(mut frame) = self.skia_backend.renderer.last_frame().cloned() else {
            return Ok(());
        };
        let (dx, dy) = if let Some(delta) = touch_delta {
            delta
        } else {
            let delta = |key: &str| -> Result<f32, BridgeError> {
                let value = match value.get(key) {
                    Some(value) => value
                        .as_f64()
                        .ok_or_else(|| BridgeError::invalid("wheel deltas must be numeric"))?
                        as f32,
                    None => 0.0,
                };
                if !value.is_finite() {
                    return Err(BridgeError::invalid("wheel deltas must be finite"));
                }
                Ok(value)
            };
            let mode = value.get("deltaMode");
            if mode.is_some_and(|mode| {
                !matches!(mode.as_u64(), Some(0..=2))
                    && !matches!(mode.as_str(), Some("pixel" | "line" | "page"))
            }) {
                return Err(BridgeError::invalid(
                    "wheel deltaMode must be pixel/line/page or 0/1/2",
                ));
            }
            let (scale_x, scale_y) =
                if mode == Some(&json!(1)) || mode.and_then(Value::as_str) == Some("line") {
                    (16.0, 16.0)
                } else if mode == Some(&json!(2)) || mode.and_then(Value::as_str) == Some("page") {
                    (frame.viewport.width, frame.viewport.height)
                } else {
                    (1.0, 1.0)
                };
            (delta("deltaX")? * scale_x, delta("deltaY")? * scale_y)
        };
        if !dx.is_finite() || !dy.is_finite() {
            return Err(BridgeError::invalid("scroll deltas exceed finite pixels"));
        }
        let mut candidate = self.scrolling.clone();
        if self.view_deadline_ns.get().is_some_and(deadline_expired) {
            return Err(BridgeError::new(
                BridgeErrorCode::Timeout,
                "scroll input deadline expired before publication",
            ));
        }
        if candidate.delta(page, &event.target, dx, dy, &mut frame)? {
            self.publish_scrolled_frame(frame, candidate)?;
        }
        Ok(())
    }

    fn canvas_disables_scroll(&self, target: &str, captured: Option<&TouchRoute>) -> bool {
        if let Some(route) = captured {
            return route.nodes.last().is_some_and(|node| {
                node.tag.as_deref() == Some("canvas")
                    && enabled_attribute(&node.attributes, "disable-scroll")
            });
        }
        self.skia_backend
            .renderer
            .last_frame()
            .and_then(|frame| find_render_node(&frame.root, target))
            .is_some_and(|node| node.tag.as_deref() == Some("canvas") && enabled(node, "disable-scroll"))
    }

    fn catch_touch_move_consumed(
        &self,
        result: Option<&Value>,
        dispatches: &[EventDispatch],
        captured: Option<&TouchRoute>,
    ) -> bool {
        match result {
            Some(Value::Array(values)) => values
                .iter()
                .any(|value| self.catch_touch_move_consumed(Some(value), dispatches, captured)),
            Some(Value::Object(record)) => {
                let Some(handler) = record.get("handler").and_then(Value::as_str) else {
                    return false;
                };
                let Some(dispatch) = event_control_dispatch_index(record, dispatches)
                    .and_then(|index| dispatches.get(index))
                else {
                    return false;
                };
                self.wxml_event_binding(
                    captured,
                    &dispatch.current_target,
                    "touchmove",
                    dispatch.phase == container_core::EventPhase::Capture,
                )
                .is_some_and(|(binding, catches)| catches && binding == handler)
            }
            _ => false,
        }
    }

    fn publish_scrolled_frame(
        &mut self,
        mut frame: RenderFrame,
        candidate: ScrollRegistry,
    ) -> Result<(), BridgeError> {
        frame.frame_id = frame.frame_id.saturating_add(1);
        let frame_id = frame.frame_id;
        let authority = self.current_skia_frame_authority().cloned();
        let page_input = self
            .last_frame_input(self.skia_backend.renderer.snapshot_revision())
            .cloned();
        #[cfg(all(feature = "native-webgl", target_os = "macos"))]
        self.commit_scrolled_canvas_frame(frame)?;
        #[cfg(not(all(feature = "native-webgl", target_os = "macos")))]
        self.skia_backend
            .renderer
            .ensure_mut()
            .commit_retained_page_frame(frame)
            .map_err(render_bridge_error)?;
        // Scrolling repaints retained layout; it consumes no newer page data.
        self.record_last_frame_input(page_input);
        self.carry_retained_skia_frame_authority(authority);
        self.scrolling = candidate;
        self.view.last_frame_id = Some(frame_id);
        self.observer_observation_pending = true;
        Ok(())
    }

    pub(super) fn page_scroll_to(
        &mut self,
        payload: &Map<String, Value>,
        deadline: Option<u64>,
        cancel_token: Option<&str>,
    ) -> Result<Value, BridgeError> {
        if self.effective_capability("wx.pageScrollTo") == CapabilitySupport::Unsupported {
            return Err(BridgeError::new(
                BridgeErrorCode::UnsupportedCapability,
                "wx.pageScrollTo is unsupported on this session",
            ));
        }
        if deadline.is_some_and(deadline_expired) {
            return Err(BridgeError::new(
                BridgeErrorCode::Timeout,
                "pageScrollTo deadline expired",
            ));
        }
        if cancel_token.is_some_and(|token| self.is_cancelled(token)) {
            return Err(BridgeError::new(
                BridgeErrorCode::Cancelled,
                "pageScrollTo cancelled",
            ));
        }
        if let Some(duration) = payload.get("duration") {
            let duration = duration
                .as_f64()
                .filter(|duration| duration.is_finite() && *duration >= 0.0)
                .ok_or_else(|| {
                    BridgeError::invalid(
                        "pageScrollTo duration must be finite nonnegative milliseconds",
                    )
                })?;
            if duration != 0.0 {
                return Err(BridgeError::new(
                    BridgeErrorCode::UnsupportedCapability,
                    "animated pageScrollTo is not implemented; use duration: 0",
                ));
            }
        }
        let page = self
            .app_service
            .pages()
            .current()
            .map(|page| page.id)
            .ok_or_else(|| {
                BridgeError::new(BridgeErrorCode::Render, "pageScrollTo requires a live page")
            })?;
        if !self.observer_frame_valid || self.observer_frame_page != Some(page) {
            return Err(BridgeError::new(
                BridgeErrorCode::Render,
                "pageScrollTo requires this page's committed frame",
            ));
        }
        // Selector scrolling consumes layout geometry and needs the same
        // presentation authority as selector queries. Numeric scrollTop is an
        // application intent; keep accepting it against the retained viewport
        // even while a developer preview is disconnected or awaiting a draw.
        if payload.contains_key("selector") && !self.is_current_frame_presented() {
            return Err(BridgeError::new(
                BridgeErrorCode::Render,
                "pageScrollTo selector awaits current frame presentation",
            ));
        }
        let mut frame = self
            .skia_backend
            .renderer
            .last_frame()
            .cloned()
            .ok_or_else(|| {
                BridgeError::new(
                    BridgeErrorCode::Render,
                    "pageScrollTo requires a committed frame",
                )
            })?;
        let target = frame
            .root
            .event_identity
            .as_ref()
            .unwrap_or(&frame.root.id)
            .clone();
        if !frame.root.scroll_container {
            return Err(BridgeError::new(
                BridgeErrorCode::UnsupportedCapability,
                "page scrolling is disabled by page/app configuration",
            ));
        }
        let top = if let Some(selector) = payload.get("selector") {
            let selector = selector
                .as_str()
                .ok_or_else(|| BridgeError::invalid("pageScrollTo selector must be a string"))?;
            let selected = frame
                .query(selector, false)
                .map_err(|error| BridgeError::invalid(error.to_string()))?;
            let selected = selected.first().ok_or_else(|| {
                BridgeError::invalid("pageScrollTo selector did not match a node")
            })?;
            // Geometry is in the current viewport. Add the page offset to
            // recover document coordinates; nested scroll transforms remain.
            let geometries = frame.node_geometries();
            let bounds = geometries
                .iter()
                .find(|geometry| std::ptr::eq(geometry.node, *selected))
                .map(|geometry| geometry.bounds)
                .unwrap_or(selected.bounds);
            let offset = payload
                .get("offsetTop")
                .map(|offset| {
                    offset.as_f64().ok_or_else(|| {
                        BridgeError::invalid("pageScrollTo offsetTop must be numeric")
                    })
                })
                .transpose()?
                .unwrap_or_default() as f32;
            bounds.y - frame.viewport.y
                + frame.root.scroll_offset.unwrap_or_default().scroll_top
                + offset
        } else {
            payload
                .get("scrollTop")
                .and_then(Value::as_f64)
                .ok_or_else(|| {
                    BridgeError::invalid("pageScrollTo requires scrollTop or selector")
                })? as f32
        };
        if !top.is_finite() {
            return Err(BridgeError::invalid(
                "pageScrollTo scrollTop/offsetTop must be finite",
            ));
        }
        let mut candidate = self.scrolling.clone();
        if candidate.set_offset(Some(page), &target, None, Some(top.max(0.0)), &mut frame) {
            self.publish_scrolled_frame(frame, candidate)?;
        } else if !self.scrolling.pages.get(&Some(page)).is_some_and(|states| {
            states
                .values()
                .any(|state| state.target == target && state.page)
        }) {
            return Err(BridgeError::new(
                BridgeErrorCode::Render,
                "committed page is not a scrolling viewport",
            ));
        }
        Ok(json!({"errMsg":"pageScrollTo:ok"}))
    }

    pub(super) fn append_scroll_notifications(&mut self, messages: &mut Vec<BridgeEnvelope>) {
        let changed = !self.scrolling.pending.is_empty();
        let changes = std::mem::take(&mut self.scrolling.pending);
        for change in changes {
            let result = if change.page_scroll {
                change
                    .page
                    .map(|page| {
                        self.invoke_page_hook_for_id(
                            page,
                            "onPageScroll",
                            vec![json!({"scrollTop":change.offset.scroll_top})],
                        )
                    })
                    .transpose()
                    .map(|_| ())
            } else {
                let path = self
                    .skia_backend
                    .renderer
                    .last_frame()
                    .and_then(|frame| find_render_path(&frame.root, &change.target))
                    .map(|path| {
                        path.iter()
                            .map(|node| node.event_identity.as_ref().unwrap_or(&node.id).clone())
                            .collect::<Vec<_>>()
                    });
                if let Some(path) = path {
                    self.dispatch_view_event(json!({"type":"scroll","target":change.target,"path":path,"bubbles":false,"detail":{"scrollLeft":change.offset.scroll_left,"scrollTop":change.offset.scroll_top,"scrollWidth":change.width,"scrollHeight":change.height,"deltaX":change.delta_left,"deltaY":change.delta_top}}), None).map(|_| ())
                } else {
                    Ok(())
                }
            };
            if let Err(error) = result {
                let mut message = self.error_envelope(&error, String::new(), op::ERROR);
                message.payload["committed"] = json!(true);
                message.payload["phase"] = json!("scroll");
                messages.push(message);
            }
            if change.page_scroll && change.reach_bottom {
                if let Some(page) = change.page {
                    if let Err(error) =
                        self.invoke_page_hook_for_id(page, "onReachBottom", Vec::new())
                    {
                        let mut message = self.error_envelope(&error, String::new(), op::ERROR);
                        message.payload["committed"] = json!(true);
                        message.payload["phase"] = json!("reachBottom");
                        messages.push(message);
                    }
                }
            }
        }
        if changed {
            // A callback can throw after publication. Keep the visible frame
            // and expose the error without converting a successful mutation
            // into a failed bridge request.
            if let Err(error) = self.notify_observers(messages) {
                let mut message = self.error_envelope(&error, String::new(), op::ERROR);
                message.payload["committed"] = json!(true);
                message.payload["phase"] = json!("scroll-observers");
                messages.push(message);
            }
        }
    }
}

#[cfg(test)]
#[path = "scrolling_tests.rs"]
mod tests;
