use super::*;

impl Session {
    /// One listener/control implementation serves current-tree events and
    /// immutable contact routes, including lifecycle-triggered cancellation.
    pub(super) fn dispatch_view_event(
        &mut self,
        value: Value,
        captured: Option<&TouchRoute>,
    ) -> Result<(EventInput, Vec<EventDispatch>, Option<Value>), BridgeError> {
        self.dispatch_view_event_with_error_policy(value, captured, EventHandlerErrorPolicy::Report)
    }

    pub(super) fn dispatch_view_event_with_error_policy(
        &mut self,
        value: Value,
        captured: Option<&TouchRoute>,
        error_policy: EventHandlerErrorPolicy,
    ) -> Result<(EventInput, Vec<EventDispatch>, Option<Value>), BridgeError> {
        #[cfg(not(any(feature = "quickjs-native", feature = "v8-native")))]
        let _ = error_policy;
        #[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
        let mut hook_result = None;
        #[cfg(not(any(feature = "quickjs-native", feature = "v8-native")))]
        let hook_result = None;
        let mut event: EventInput = serde_json::from_value(value.clone())
            .map_err(|error| BridgeError::invalid(format!("invalid event: {error}")))?;
        // Listener declarations belong to the committed View, not to the
        // host's pointer payload. A native input only needs coordinates;
        // capture listeners must still activate the same core route.
        event.capture |= event.path.iter().any(|id| {
            self.wxml_event_binding(captured, id, &event.event_type, true)
                .is_some()
        }) || self
            .wxml_event_binding(captured, &event.target, &event.event_type, true)
            .is_some();
        let mut event_dispatches = dispatch_event(&event)
            .map_err(|error| BridgeError::invalid(format!("invalid event route: {error}")))?;
        if self
            .wxml_event_binding(captured, &event.target, &event.event_type, true)
            .is_some()
        {
            if let Some(index) = event_dispatches
                .iter()
                .position(|dispatch| dispatch.phase == container_core::EventPhase::Target)
            {
                let mut capture = event_dispatches[index].clone();
                capture.phase = container_core::EventPhase::Capture;
                event_dispatches.insert(index, capture);
            }
        }
        self.enrich_event_dispatches(captured, &mut event, &mut event_dispatches);

        // Keep the original event fields (including the optional
        // `handler`, `handlers`, `pageIndex` and `pageId` hints) and add
        // normalized capture/target/bubble dispatches.  This is one
        // engine call per input event, while handlers themselves observe
        // the complete dispatch order in JavaScript.
        #[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
        if self.engine_provider_available() && !self.loaded_modules.is_empty() {
            let mut event_object = object_payload(&value)?.clone();
            if !event.dataset.is_empty() {
                event_object.insert("dataset".into(), Value::Object(event.dataset.clone()));
            }
            if !event.mark.is_empty() {
                event_object.insert("mark".into(), Value::Object(event.mark.clone()));
            }
            let mut resolved_dispatches =
                serde_json::to_value(&event_dispatches).map_err(|error| {
                    BridgeError::invalid(format!("event dispatch serialization failed: {error}"))
                })?;
            for (dispatch, value) in event_dispatches.iter().zip(
                resolved_dispatches
                    .as_array_mut()
                    .expect("serialized event dispatch vector"),
            ) {
                let value = value
                    .as_object_mut()
                    .expect("serialized event dispatch object");
                if let Some(node) = self.event_route_node(captured, &dispatch.current_target) {
                    if let Some(id) = node.public_id {
                        value.insert("publicCurrentTargetId".into(), json!(id));
                    }
                }
                if let Some(node) = self.event_route_node(captured, &dispatch.target) {
                    if let Some(id) = node.public_id {
                        value.insert("publicTargetId".into(), json!(id));
                    }
                }
                let capture = dispatch.phase == container_core::EventPhase::Capture;
                if let Some((handler, catches)) = self.wxml_event_binding(
                    captured,
                    &dispatch.current_target,
                    &event.event_type,
                    capture,
                ) {
                    value.insert("handler".into(), Value::String(handler.to_owned()));
                    value.insert("catch".into(), Value::Bool(catches));
                    if let Some(owner) = self
                        .event_route_node(captured, &dispatch.current_target)
                        .and_then(|node| node.owner)
                    {
                        value.insert("ownerScopeId".into(), Value::String(owner));
                    }
                }
            }
            event_object.insert("dispatches".into(), resolved_dispatches);
            let page_index = self.event_page_registration_index(&value);
            let result = self.invoke_page_event_with_error_policy(
                page_index,
                Value::Object(event_object),
                error_policy,
            )?;
            // The core expands the complete route before entering JS so
            // capture/target/bubble remains one batched bridge call. JS
            // event methods can stop propagation, however; trim the
            // observable route at the dispatch that consumed the stop.
            trim_event_dispatches_for_control(&mut event_dispatches, &result);
            if !result.is_null() {
                hook_result = Some(result);
            }
        }
        Ok((event, event_dispatches, hook_result))
    }

    /// Resolve exactly one declared listener for this node and event phase.
    /// Explicit legacy protocol handlers remain a fallback in the engines;
    /// committed WXML bindings take precedence and never infer method names.
    pub(super) fn wxml_event_binding<'a>(
        &'a self,
        captured: Option<&'a TouchRoute>,
        id: &str,
        event_type: &str,
        capture: bool,
    ) -> Option<(&'a str, bool)> {
        let attributes = if let Some(route) = captured {
            &route.node(id)?.attributes
        } else {
            &find_render_node(&self.skia_backend.renderer.last_frame()?.root, id)?.attributes
        };
        let prefix = if capture { "capture-" } else { "" };
        for (kind, catches) in [("catch", true), ("bind", false)] {
            // The fixed SDK oracle gives the compact spelling precedence,
            // independently of attribute order. Hyphenated event names only
            // accept the colon spelling (bind:my-event), unlike underscores.
            for separator in ["", ":"] {
                if separator.is_empty()
                    && !event_type
                        .chars()
                        .all(|character| character.is_ascii_alphanumeric() || character == '_')
                {
                    continue;
                }
                let attribute = format!("{prefix}{kind}{separator}{event_type}");
                if let Some(handler) = attributes.get(&attribute).map(|value| value.trim()) {
                    if !handler.is_empty() {
                        return Some((handler, catches));
                    }
                }
            }
        }
        None
    }

    #[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
    pub(super) fn event_route_node(
        &self,
        captured: Option<&TouchRoute>,
        id: &str,
    ) -> Option<TouchRouteNode> {
        if let Some(route) = captured {
            route.node(id).cloned()
        } else {
            find_render_node(&self.skia_backend.renderer.last_frame()?.root, id)
                .map(TouchRouteNode::from_render)
        }
    }

    /// Fill event datasets from the committed render tree.  A WXML event has
    /// two distinct dataset views: `target.dataset` belongs to the original
    /// hit node, while `currentTarget.dataset` belongs to the handler node as
    /// capture/bubble traversal moves through ancestors.  Keeping this
    /// normalization in the runtime means QuickJS, V8 and direct bridge
    /// consumers observe the same values without per-node host calls.
    pub(super) fn enrich_event_dispatches(
        &self,
        captured: Option<&TouchRoute>,
        event: &mut EventInput,
        dispatches: &mut [EventDispatch],
    ) {
        if let Some(route) = captured {
            event.dataset = route
                .node(&event.target)
                .map(|node| {
                    node.dataset
                        .iter()
                        .map(|(key, value)| (key.clone(), value.clone()))
                        .collect()
                })
                .unwrap_or_default();
            event.mark = route.nodes.iter().fold(Map::new(), |mut mark, node| {
                mark.extend(
                    node.mark
                        .iter()
                        .map(|(key, value)| (key.clone(), value.clone())),
                );
                mark
            });
            for dispatch in dispatches {
                dispatch.dataset = route
                    .node(&dispatch.current_target)
                    .map(|node| {
                        node.dataset
                            .iter()
                            .map(|(key, value)| (key.clone(), value.clone()))
                            .collect()
                    })
                    .unwrap_or_default();
                dispatch.mark = event.mark.clone();
            }
            return;
        }
        let Some(frame) = self.skia_backend.renderer.last_frame() else {
            return;
        };
        let target_dataset: Map<String, Value> = find_render_node(&frame.root, &event.target)
            .map(|node| {
                node.dataset
                    .iter()
                    .map(|(key, value)| (key.clone(), value.clone()))
                    .collect()
            })
            .unwrap_or_default();
        if event.dataset.is_empty() && !target_dataset.is_empty() {
            event.dataset = target_dataset;
        }
        // WXML event marks inherit from the rendered root towards the hit
        // target.  A nearer mark with the same key wins.  This is distinct
        // from `dataset`: mark data is exposed as `event.mark` and is the
        // merged object for every phase of one event dispatch.
        if event.mark.is_empty() {
            let mut inherited = Map::new();
            for id in event.path.iter() {
                if let Some(node) = find_render_node(&frame.root, id) {
                    inherited.extend(
                        node.mark
                            .iter()
                            .map(|(key, value)| (key.clone(), value.clone())),
                    );
                }
            }
            if inherited.is_empty() {
                if let Some(node) = find_render_node(&frame.root, &event.target) {
                    inherited.extend(
                        node.mark
                            .iter()
                            .map(|(key, value)| (key.clone(), value.clone())),
                    );
                }
            }
            event.mark = inherited;
        }
        for dispatch in dispatches.iter_mut() {
            if dispatch.mark.is_empty() && !event.mark.is_empty() {
                dispatch.mark = event.mark.clone();
            }
        }
        for dispatch in dispatches {
            if let Some(node) = find_render_node(&frame.root, &dispatch.current_target) {
                dispatch.dataset = node
                    .dataset
                    .iter()
                    .map(|(key, value)| (key.clone(), value.clone()))
                    .collect();
            }
        }
    }

    // Input is in logical viewport units. Use the same committed transform as
    // hit testing, including ancestor scrolling and fixed-position resets.
    pub(super) fn pointer_inverse(&self, path: &[&RenderNode]) -> Option<Transform2D> {
        let node = *path.last()?;
        if !path.iter().any(|ancestor| {
            ancestor.style.is_some_and(|style| style.transform.is_some())
                || (ancestor.scroll_container
                    && ancestor.scroll_offset.is_some_and(|offset| offset != Default::default()))
        }) {
            return Some(Transform2D::IDENTITY);
        }
        self.skia_backend
            .renderer
            .last_frame()?
            .node_geometries()
            .into_iter()
            .find(|entry| std::ptr::eq(entry.node, node))?
            .world_transform
            .inverse()
    }

    fn localize_canvas_touches(&self, event: &mut Map<String, Value>, path: &[&RenderNode]) {
        let Some(canvas) = path.last().filter(|node| node.tag.as_deref() == Some("canvas")) else {
            return;
        };
        if !event.contains_key("touches") && !event.contains_key("changedTouches") {
            return;
        }
        let Some(inverse) = self.pointer_inverse(path) else {
            return;
        };
        // Keep viewport and page fields intact, including on captured drags
        // beyond the canvas. Backing-store dimensions and DPR do not apply.
        for key in ["touches", "changedTouches"] {
            let Some(points) = event.get_mut(key).and_then(Value::as_array_mut) else {
                continue;
            };
            for point in points.iter_mut().filter_map(Value::as_object_mut) {
                let Some(client) = scrolling::client_coordinates(point) else {
                    continue;
                };
                let (x, y) = inverse.apply(client);
                let (x, y) = (x - canvas.bounds.x, y - canvas.bounds.y);
                if x.is_finite() && y.is_finite() {
                    point.insert("x".into(), Value::from(x));
                    point.insert("y".into(), Value::from(y));
                }
            }
        }
    }

    /// Identified native contacts opt into capture by beginning with a
    /// touchstart. Standalone/legacy taps (including Web/desktop taps without
    /// changedTouches) keep the existing coordinate/explicit-route protocol.
    pub(super) fn resolve_touch_input(
        &mut self,
        value: Value,
    ) -> Result<Option<ResolvedTouchInput>, BridgeError> {
        let contact = value
            .get("changedTouches")
            .and_then(Value::as_array)
            .filter(|touches| touches.len() == 1)
            .and_then(|touches| touches[0].get("identifier"))
            .and_then(Value::as_i64);
        let kind = value
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let Some(id) = contact.filter(|_| {
            matches!(
                kind.as_str(),
                "touchstart" | "touchmove" | "touchend" | "touchcancel" | "tap" | "longpress"
            )
        }) else {
            return self.resolve_pointer_event(value, false);
        };
        if kind == "touchstart" {
            if self.touch_contacts.contains_key(&id) {
                self.cancel_touch_ids(&[id], "contact-restarted")?;
            }
            if self
                .touch_contacts
                .values()
                .filter(|contact| !contact.ended)
                .count()
                >= MAX_ACTIVE_TOUCHES
            {
                return Err(BridgeError::invalid(
                    "active touch contact limit exceeded (64)",
                ));
            }
            let Some(ResolvedTouchInput { mut value, slider, .. }) =
                self.resolve_pointer_event(value, true)?
            else {
                return Ok(None);
            };
            let event: EventInput = serde_json::from_value(value.clone())
                .map_err(|error| BridgeError::invalid(format!("invalid event: {error}")))?;
            dispatch_event(&event)
                .map_err(|error| BridgeError::invalid(format!("invalid event route: {error}")))?;
            let frame = self.skia_backend.renderer.last_frame().ok_or_else(|| {
                BridgeError::new(
                    BridgeErrorCode::Render,
                    "touchstart requires a committed render frame",
                )
            })?;
            let page = self.app_service.pages().current().map(|page| page.id);
            // A navigation can precede its first publication. Never associate
            // old pixels with the new Page instance in that interval.
            if page != self.observer_frame_page {
                return Ok(None);
            }
            let Some(path) = find_render_path(&frame.root, &event.target) else {
                // Identified native input requires an owned committed node.
                // Unqualified explicit legacy events keep their own path.
                return Ok(None);
            };
            if let Some(object) = value.as_object_mut() {
                self.localize_canvas_touches(object, &path);
            }
            let route = Arc::new(TouchRoute {
                page,
                nodes: path.into_iter().map(TouchRouteNode::from_render).collect(),
            });
            let value = pin_touch_route(value, &route)?;
            self.touch_contacts.insert(
                id,
                CapturedTouch {
                    route: Arc::clone(&route),
                    last_input: object_payload(&value)?.clone(),
                    slider_active: slider.is_some(),
                    ended: false,
                },
            );
            return Ok(Some(ResolvedTouchInput {
                value,
                captured: Some(route),
                slider,
            }));
        }
        let Some(contact) = self.touch_contacts.get(&id) else {
            // Unknown, already cancelled or expired contacts cannot redirect
            // a delayed terminal event onto whatever now occupies the pixels.
            return Ok(None);
        };
        let route = Arc::clone(&contact.route);
        let Some(path) = self.valid_touch_path(&route) else {
            self.cancel_touch_ids(&[id], "route-invalidated")?;
            return Ok(None);
        };
        if contact.ended && kind != "tap" {
            return Ok(None);
        }
        // Coordinates may be outside the viewport for move/end/cancel. They
        // still terminate the captured route; only a tap needs visible input.
        if kind == "tap" {
            if let Some(frame) = self.skia_backend.renderer.last_frame() {
                let x = value
                    .get("x")
                    .or_else(|| value.get("clientX"))
                    .and_then(Value::as_f64);
                let y = value
                    .get("y")
                    .or_else(|| value.get("clientY"))
                    .and_then(Value::as_f64);
                if let (Some(x), Some(y)) = (x, y) {
                    if !x.is_finite()
                        || !y.is_finite()
                        || !frame.viewport.contains(x as f32, y as f32)
                    {
                        self.cancel_touch_ids(&[id], "tap-outside-viewport")?;
                        return Ok(None);
                    }
                }
            }
        }
        let mut value = pin_touch_route(value, &route)?;
        if let Some(object) = value.as_object_mut() {
            self.localize_canvas_touches(object, &path);
        }
        // A platform tap following touchend is still a real tap, but the
        // slider has already committed once on that contact's release.
        let slider = if contact.slider_active && matches!(kind.as_str(), "touchmove" | "touchend") {
            let event = if kind == "touchmove" {
                "changing"
            } else {
                "change"
            };
            scrolling::coordinate(&value)
                .or_else(|| scrolling::coordinate(&value["changedTouches"][0]))
                .and_then(|point| self.slider_action(&path, event, point))
        } else {
            None
        };
        let contact = self
            .touch_contacts
            .get_mut(&id)
            .expect("contact remains owned");
        contact.last_input = object_payload(&value)?.clone();
        match kind.as_str() {
            "touchmove" => contact.slider_active = slider.is_some(),
            "touchend" => {
                contact.slider_active = false;
                contact.ended = true;
                self.ended_touch_contacts.push_back(id);
                // A drag may have no tap. Bound the retained terminal leases;
                // a later tap for an expired ID is an ignored event.
                while self.ended_touch_contacts.len() > MAX_ENDED_TOUCHES {
                    if let Some(expired) = self.ended_touch_contacts.pop_front() {
                        self.touch_contacts.remove(&expired);
                    }
                }
            }
            "touchcancel" | "tap" => {
                self.touch_contacts.remove(&id);
                self.ended_touch_contacts.retain(|ended| *ended != id);
            }
            _ => {}
        }
        Ok(Some(ResolvedTouchInput {
            value,
            captured: Some(route),
            slider,
        }))
    }

    /// Geometry can move while the contact remains captured. A changed Page,
    /// keyed occurrence, listener owner or ancestor chain invalidates it;
    /// dataset/mark/listener values remain the immutable down-time snapshot.
    pub(super) fn touch_route_valid(&self, route: &TouchRoute) -> bool {
        self.valid_touch_path(route).is_some()
    }

    fn valid_touch_path(&self, route: &TouchRoute) -> Option<Vec<&RenderNode>> {
        if route.page != self.app_service.pages().current().map(|page| page.id) {
            return None;
        }
        let frame = self.skia_backend.renderer.last_frame()?;
        let path = find_render_path(&frame.root, &route.nodes.last()?.identity)?;
        (path.len() == route.nodes.len()
            && route.nodes.iter().zip(&path).all(|(captured, node)| {
                captured.same_identity(node)
                    && node.style.unwrap_or_default().display != DisplayMode::None
            }))
        .then_some(path)
    }

    pub(super) fn cancel_invalid_touches(&mut self) -> Result<(), BridgeError> {
        let ids = self
            .touch_contacts
            .iter()
            .filter_map(|(id, contact)| (!self.touch_route_valid(&contact.route)).then_some(*id))
            .collect::<Vec<_>>();
        self.cancel_touch_ids(&ids, "route-invalidated")
    }

    pub(super) fn cancel_touches_for_page(
        &mut self,
        page: PageId,
        reason: &str,
    ) -> Result<(), BridgeError> {
        self.abandon_phone_buttons_for_page(page);
        let browser = self.cancel_browser_contacts_for_page(page, reason);
        self.ensure_engine_execution_healthy()?;
        let ids = self
            .touch_contacts
            .iter()
            .filter_map(|(id, contact)| (contact.route.page == Some(page)).then_some(*id))
            .collect::<Vec<_>>();
        let native = self.cancel_touch_ids(&ids, reason);
        browser.and(native)
    }

    /// Called by the typed component disposal boundary before detached hooks.
    /// This sends one whole event route, never re-enters component discovery,
    /// and consumes all matching contacts before executing arbitrary user JS.
    pub(super) fn cancel_touches_for_scopes(
        &mut self,
        page: PageId,
        scopes: &BTreeSet<String>,
    ) -> Result<(), BridgeError> {
        let browser = self.cancel_browser_contacts_for_scopes(page, scopes);
        self.ensure_engine_execution_healthy()?;
        let ids = self
            .touch_contacts
            .iter()
            .filter_map(|(id, contact)| {
                (contact.route.page == Some(page)
                    && contact.route.nodes.iter().any(|node| {
                        node.owner
                            .as_ref()
                            .is_some_and(|scope| scopes.contains(scope))
                            || node
                                .component
                                .as_ref()
                                .is_some_and(|scope| scopes.contains(scope))
                    }))
                .then_some(*id)
            })
            .collect::<Vec<_>>();
        let native = self.cancel_touch_ids(&ids, "component-disposed");
        browser.and(native)
    }

    pub(super) fn cancel_touch_ids(
        &mut self,
        ids: &[i64],
        reason: &str,
    ) -> Result<(), BridgeError> {
        self.cancel_touch_ids_with_error_policy(ids, reason, EventHandlerErrorPolicy::Report)
    }

    pub(super) fn cancel_touch_ids_with_error_policy(
        &mut self,
        ids: &[i64],
        reason: &str,
        error_policy: EventHandlerErrorPolicy,
    ) -> Result<(), BridgeError> {
        let pending = ids
            .iter()
            .filter_map(|id| {
                self.scrolling.release_touch(*id);
                let contact = self.touch_contacts.remove(id)?;
                self.ended_touch_contacts.retain(|ended| ended != id);
                (!contact.ended).then_some((contact.route, contact.last_input))
            })
            .collect::<Vec<_>>();
        for (route, mut input) in pending {
            // Never select a registration fallback after a page was already
            // removed. Normal hide/unload hooks cancel before this can happen.
            if route.page != self.app_service.pages().current().map(|page| page.id) {
                continue;
            }
            input.insert("type".into(), json!("touchcancel"));
            input.insert("touches".into(), json!([]));
            input.insert("detail".into(), json!({"reason": reason}));
            let value = pin_touch_route(Value::Object(input), &route)?;
            self.dispatch_view_event_with_error_policy(value, Some(&route), error_policy)?;
            self.view.record_event_batch(1);
        }
        Ok(())
    }

    /// Convert a host pointer event into the normalized event route expected
    /// by `container-core`. Hosts may send `x`/`y` (or clientX/clientY) and
    /// omit target/path; the committed render tree supplies the deepest hit
    /// node and its dataset in one local traversal. A valid coordinate event
    /// without a recipient is an accepted no-op on every host, not a malformed
    /// bridge request. Explicit routes retain their normal validation path.
    fn resolve_pointer_event(
        &self,
        value: Value,
        capturing_start: bool,
    ) -> Result<Option<ResolvedTouchInput>, BridgeError> {
        let unresolved = |value| ResolvedTouchInput {
            value,
            captured: None,
            slider: None,
        };
        let mut object = match value {
            Value::Object(object) => object,
            other => return Ok(Some(unresolved(other))),
        };
        let target_present = object
            .get("target")
            .and_then(Value::as_str)
            .is_some_and(|target| !target.trim().is_empty());
        if target_present
            || object
                .get("path")
                .is_some_and(|path| path.as_array().is_some_and(|items| !items.is_empty()))
        {
            return Ok(Some(unresolved(Value::Object(object))));
        }
        let x = object
            .get("x")
            .or_else(|| object.get("clientX"))
            .and_then(Value::as_f64);
        let y = object
            .get("y")
            .or_else(|| object.get("clientY"))
            .and_then(Value::as_f64);
        let (Some(x), Some(y)) = (x, y) else {
            return Ok(Some(unresolved(Value::Object(object))));
        };
        let (x, y) = (x as f32, y as f32);
        if !x.is_finite() || !y.is_finite() {
            return Err(BridgeError::invalid(
                "pointer coordinates must be finite f32 values",
            ));
        }
        // A coordinate request may omit only the unresolved target. Validate
        // all other EventInput fields before a hit-test miss can short-circuit
        // dispatch. The empty target exists only in this validation copy; it
        // never reaches container-core or the engine as a fabricated route.
        let mut validation = object.clone();
        validation
            .entry("target")
            .or_insert_with(|| Value::String(String::new()));
        let validated: EventInput = serde_json::from_value(Value::Object(validation))
            .map_err(|error| BridgeError::invalid(format!("invalid event: {error}")))?;
        if validated.event_type.trim().is_empty() {
            return Err(BridgeError::invalid(format!(
                "invalid event route: {}",
                container_core::EventError::EmptyType
            )));
        }
        let frame = self.skia_backend.renderer.last_frame().ok_or_else(|| {
            BridgeError::new(
                BridgeErrorCode::Render,
                "pointer event requires a committed render frame",
            )
        })?;
        // The surface only presents the logical viewport. Visible overflow
        // may cross ordinary ancestor bounds, but must not make offscreen
        // content interactive in a desktop window's padded area.
        if !frame.viewport.contains(x, y) {
            return Ok(None);
        }
        let path = frame.root.hit_test_path(x, y);
        let Some(target) = path.last() else {
            return Ok(None);
        };
        // Identified starts are mapped after resolving the capture path, which
        // also covers hosts supplying an explicit target. Legacy batches use
        // this hit path directly.
        if !capturing_start {
            self.localize_canvas_touches(&mut object, &path);
        }
        let mut slider = None;
        if target.tag.as_deref() == Some("slider") {
            // Standalone coordinate taps need the same receiver protection
            // as identified touches, even if the control is disabled.
            pin_event_receiver(&mut object, self.app_service.pages().current().map(|page| page.id));
            if capturing_start {
                slider = self.slider_action(&path, "changing", (x, y));
            } else if validated.event_type == "tap" {
                slider = self.slider_action(&path, "change", (x, y));
            }
        }
        object.insert(
            "target".into(),
            Value::String(target.event_identity.as_ref().unwrap_or(&target.id).clone()),
        );
        object.insert(
            "path".into(),
            Value::Array(
                path.iter()
                    .map(|node| {
                        Value::String(node.event_identity.as_ref().unwrap_or(&node.id).clone())
                    })
                    .collect(),
            ),
        );
        object.insert(
            "dataset".into(),
            Value::Object(
                target
                    .dataset
                    .iter()
                    .map(|(key, value)| (key.clone(), value.clone()))
                    .collect(),
            ),
        );
        Ok(Some(ResolvedTouchInput {
            value: Value::Object(object),
            captured: None,
            slider,
        }))
    }

    /// Build a render frame directly from the content-addressed WXML/WXSS
    /// blobs declared by the loaded manifest.  Hosts may use this path when
    /// they do not have a platform view tree yet: one `render.commit` batch
    /// carries the template data, viewport and verified blobs, and the
    /// session performs the same IR decode/evaluation/layout work for every
    /// host.  Callers still retain the explicit `frame` form for native view
    /// implementations that already have a resolved tree.
    pub(super) fn build_manifest_frame(
        &mut self,
        payload: &Map<String, Value>,
    ) -> Result<PreparedSkiaFrame, BridgeError> {
        self.build_manifest_frame_with_preview(payload, None)
    }

    /// Validate a development presentation in this candidate session's
    /// renderer, using the live session's committed component snapshots.
    /// No application modules, microtasks, observers or lifecycle hooks run.
    /// Executable inputs must match; structural edits still require a fresh
    /// session and its ordinary startup validation.
    pub fn preview_dev_render(
        &mut self,
        live: &Session,
        payload: &Value,
    ) -> Result<(), BridgeError> {
        if live.requires_dev_restart() {
            return Err(BridgeError::new(
                BridgeErrorCode::Engine,
                "live AppService requires a new session",
            ));
        }
        self.with_engine_host_turn_deadline(live.engine_turn_deadline, |session| {
            session.preview_dev_render_within_turn(live, payload)
        })
    }

    pub(super) fn preview_dev_render_within_turn(
        &mut self,
        live: &Session,
        payload: &Value,
    ) -> Result<(), BridgeError> {
        if !live.manifest.can_replace_presentation_with(&self.manifest) {
            return Err(BridgeError::invalid(
                "development render preview requires unchanged execution and configuration inputs",
            ));
        }
        let payload = payload
            .as_object()
            .ok_or_else(|| BridgeError::invalid("development render preview requires an object"))?;
        // This detached executor may already own an unrelated startup or
        // earlier preview graph. Only the live owner's accepted graph is a
        // valid source of retained component identities for this preview.
        self.component_pages.clear();
        let mut prepared = self.build_manifest_frame_with_preview(payload, Some(live))?;
        let mut scrolling = live.scrolling.clone();
        scrolling.reconcile(
            live.app_service.pages().current().map(|page| page.id),
            prepared.frame_mut(),
            true,
        )?;
        let accepted = self.skia_backend.accept(prepared)?;
        let manifest = accepted.manifest.expect("manifest preview candidate");
        // Detached previews never authorize the live page's input snapshot.
        self.record_last_frame_input(None);
        self.retire_skia_frame_authority();
        self.accepted_skia_scene = false;
        self.accepted_view_document = Some(manifest.document);
        self.render_blobs = manifest.resources;
        self.render_resources_verified = true;
        Ok(())
    }

    pub(super) fn render_resources(
        &self,
        payload: &Map<String, Value>,
    ) -> Result<RenderResources, BridgeError> {
        if use_session_render_resources(payload)? {
            if !self.can_reuse_render_resources() {
                return Err(BridgeError::new(
                    BridgeErrorCode::Render,
                    "manifest render has no verified resources for the current session manifest",
                ));
            }
            // This immutable map was hash-checked at app.init or an accepted
            // render commit. Manifest replacement invalidates authorization.
            return Ok(Arc::clone(&self.render_blobs));
        }
        let blobs = decode_render_blobs(payload.get("blobs"))?;
        self.validate_view_resources(&blobs)?;
        Ok(Arc::new(blobs))
    }

    pub(super) fn load_manifest_view_input(
        &mut self,
        payload: &Map<String, Value>,
        live_preview: Option<&Session>,
    ) -> Result<ManifestViewInput, BridgeError> {
        // Reject invalid frame parameters before any user lifecycle hook can
        // attach or dispose component scopes behind the committed frame.
        let viewport = parse_render_viewport(payload.get("viewport"))?;
        if self.browser_route_active() {
            // Empty raster targets are valid in the renderer, but a DOM
            // presentation requires a positive logical viewport. Admit that
            // protocol boundary before evaluation or contact retirement, not
            // during serialization of an already-mutated candidate.
            container_ir::ViewViewport {
                width: f64::from(viewport.width),
                height: f64::from(viewport.height),
            }
            .validate()
            .map_err(|error| BridgeError::invalid(error.to_string()))?;
        }
        let frame_id = payload
            .get("frameId")
            .or_else(|| payload.get("frame_id"))
            .and_then(Value::as_u64)
            .unwrap_or_else(|| self.view.last_frame_id.unwrap_or(0).saturating_add(1));
        let blobs = self.render_resources(payload)?;
        self.ensure_view_execution_supported()
            .map_err(|error| error.bridge_error())?;
        let template_id = payload
            .get("templateId")
            .or_else(|| payload.get("template_id"))
            .and_then(Value::as_str)
            .ok_or_else(|| BridgeError::invalid("manifest render requires templateId"))?;
        let route_path = template_id
            .strip_prefix("template:")
            .unwrap_or(template_id)
            .strip_suffix(".wxml")
            .unwrap_or(template_id);
        let template = self
            .manifest
            .templates
            .iter()
            .find(|template| template.id == template_id)
            .ok_or_else(|| {
                BridgeError::new(
                    BridgeErrorCode::Render,
                    format!("template {template_id} is not declared in the manifest"),
                )
            })?;
        let template_bytes = lookup_render_blob(&blobs, &template.wxml_ast)?;
        let ast = decode_wxml(template_bytes).map_err(|error| {
            BridgeError::new(
                BridgeErrorCode::Render,
                format!("template {template_id} WXML IR is invalid: {error}"),
            )
        })?;
        ensure_wxml_view_supported(
            &ast,
            template_id,
            self.template_view_execution_allowed(template_id),
        )?;
        let mut template_map = BTreeMap::new();
        for candidate in &self.manifest.templates {
            let Some(bytes) = blobs.get(&candidate.wxml_ast) else {
                continue;
            };
            let candidate_ast = decode_wxml(bytes).map_err(|error| {
                BridgeError::new(
                    BridgeErrorCode::Render,
                    format!("template {} WXML IR is invalid: {error}", candidate.id),
                )
            })?;
            ensure_wxml_view_supported(
                &candidate_ast,
                &candidate.id,
                self.template_view_execution_allowed(&candidate.id),
            )?;
            template_map.insert(candidate.id.clone(), candidate_ast.clone());
            if let Some(path) = candidate.id.strip_prefix("template:") {
                template_map.insert(path.to_owned(), candidate_ast);
            }
        }
        // Capture provenance at the same boundary as the root data clone.
        // Component hooks can write more data while this fixed snapshot is
        // evaluated, so neither prepare completion nor ACK may refresh it.
        let source = live_preview.unwrap_or(self);
        let page = source.app_service.pages().current();
        let page_input = page
            .filter(|page| {
                live_preview.is_none() && !payload.contains_key("data") && page.path == route_path
            })
            .map(|page| BrowserPageInput {
                page_id: page.id,
                route_path: page.path.clone(),
                template_revision: source.view.template_revision,
                viewport,
            });
        let animation_snapshot = page_input
            .as_ref()
            .map(|input| input.page_id)
            .map(|page| self.capture_animation_root_snapshot(page))
            .transpose()?;
        let source = live_preview.unwrap_or(self);
        let data = payload.get("data").cloned().unwrap_or_else(|| {
            source
                .app_service
                .pages()
                .current()
                .map(|page| page.data.clone())
                .unwrap_or_else(|| json!({}))
        });
        // Resolve statically declared `usingComponents` before handing the
        // tree to the renderer.  This is deliberately done in one IR pass so
        // every host sees the same component projection, including default
        // and named slots and their fallback subtrees.
        let mut style_ids = payload
            .get("styleIds")
            .or_else(|| payload.get("style_ids"))
            .map(|value| {
                value
                    .as_array()
                    .ok_or_else(|| BridgeError::invalid("styleIds must be an array"))?
                    .iter()
                    .map(|value| {
                        value
                            .as_str()
                            .map(str::to_owned)
                            .ok_or_else(|| BridgeError::invalid("styleIds must contain strings"))
                    })
                    .collect::<Result<Vec<_>, _>>()
            })
            .transpose()?;
        if style_ids.is_none() {
            let template_path = template_id.strip_prefix("template:").unwrap_or(template_id);
            let template_path = template_path.strip_suffix(".wxml").unwrap_or(template_path);
            if let Some(route) = self
                .manifest
                .routes
                .iter()
                .find(|route| route.path == template_path)
            {
                style_ids = Some(
                    self.manifest
                        .route_style_ids(&route.path)
                        .map_err(|error| {
                            BridgeError::new(BridgeErrorCode::InvalidManifest, error.to_string())
                        })?,
                );
            }
        }
        let style_roots = style_ids.unwrap_or_else(|| {
            self.manifest
                .styles
                .iter()
                .map(|style| style.id.clone())
                .collect()
        });
        Ok(ManifestViewInput {
            render: ViewRenderInputs {
                page_input,
                viewport,
                frame_id,
                resources: blobs,
                template_id: template_id.into(),
                route_path: route_path.into(),
                style_roots,
            },
            ast,
            templates: template_map,
            data,
            animation_snapshot,
        })
    }

    pub(super) fn evaluate_manifest_view_input(
        &mut self,
        input: ManifestViewInput,
        live_preview: Option<&Session>,
    ) -> Result<PreparedViewDocument, BridgeError> {
        self.ensure_engine_execution_healthy()?;
        let ManifestViewInput {
            render,
            ast,
            templates: template_map,
            data,
            animation_snapshot,
        } = &input;
        let ViewRenderInputs {
            frame_id,
            resources: blobs,
            template_id,
            route_path,
            style_roots,
            ..
        } = render;

        // Validate templates/styles before evaluating a document or executing
        // component hooks. Preparation and repeated component frontiers retain
        // the latest work for this PageId; previews own an isolated copy.
        let page = live_preview
            .unwrap_or(self)
            .app_service
            .pages()
            .current()
            .map(|page| page.id);
        if let (Some(page), Some(snapshot)) = (page, animation_snapshot) {
            self.set_animation_root_snapshot(page, Arc::clone(snapshot));
        }
        if self.view_execution.borrow().is_available() {
            let budget = self.view_execution_budget();
            let prepared =
                if self.render_resources_verified && Arc::ptr_eq(blobs, &self.render_blobs) {
                    self.view_execution.borrow_mut().prepare_verified_modules(
                        &self.manifest,
                        blobs,
                        &budget,
                    )
                } else {
                    self.view_execution
                        .borrow_mut()
                        .prepare_modules(&self.manifest, blobs, &budget)
                };
            self.retire_faulted_view_authority();
            prepared?;
        }
        let evaluated_ast = match (live_preview, page) {
            (Some(live), Some(page)) => {
                self.preview_page_template(live, page, template_id, ast, data, template_map)?
            }
            (None, Some(page)) => {
                self.evaluate_page_template(page, template_id, ast, data, template_map)?
            }
            (_, None) => self.evaluate_standalone_template(
                live_preview,
                template_id,
                ast,
                data,
                template_map,
            )?,
        };

        // Clone the owner Arc before mutable component-tree evaluation. The
        // tree builders may mutate this Session; retaining a borrowed
        // `component_source` until projection would violate that boundary.
        let component_buffer_urls = live_preview
            .map(|live| Arc::clone(&live.buffer_urls))
            .unwrap_or_else(|| Arc::clone(&self.buffer_urls));
        let has_managed_components = live_preview
            .map(|live| {
                live.engine_provider_available()
                    && !live.managed_module_ids().is_empty()
                    && live.app_service.pages().current().is_some()
            })
            .unwrap_or_else(|| {
                self.engine_provider_available()
                    && !self.managed_module_ids().is_empty()
                    && self.app_service.pages().current().is_some()
            });
        let (ast, ownership) = if let Some(live) = live_preview.filter(|_| has_managed_components) {
            let page = live.app_service.pages().current().expect("checked page").id;
            let (ast, ownership, graph) = live.preview_managed_component_tree(
                self,
                page,
                &evaluated_ast,
                template_id,
                template_map,
            )?;
            self.component_pages.insert(page, graph);
            (ast, ownership)
        } else if live_preview.is_none()
            && self.engine_provider_available()
            && !self.managed_module_ids().is_empty()
            && self.app_service.pages().current().is_some()
        {
            let page = self.app_service.pages().current().expect("checked page").id;
            self.managed_component_tree(page, &evaluated_ast, template_id, template_map)?
        } else {
            self.declarative_component_tree(
                page,
                &evaluated_ast,
                template_id,
                template_map,
                live_preview,
            )?
        };

        let (mut document, input_sites) =
            view_document::project_with_input_sites(view_document::ViewDocumentInput {
                ast: &ast,
                ownership: &ownership,
                manifest: &self.manifest,
                blobs,
                style_roots,
                session_id: &self.config.session_id,
                page_id: page.map(|page| page.0).unwrap_or(0),
                revision: *frame_id,
                route_path,
            })?;
        buffer_urls::project(&component_buffer_urls, &mut document)?;
        document.profile = self.renderer_profile_for_route(route_path);

        let animations = if let Some(input) = render.page_input.as_ref() {
            let bindings = self.animation_bindings.prepare(
                input.page_id.0,
                self.collect_animation_bindings(input.page_id, &ast, &ownership)?,
            )?;
            if bindings.descriptors.is_empty() && self.animation_sample_demand_revision().is_none()
            {
                None
            } else {
                let playback = self.animation_playback.prepare_bindings(
                    input.page_id.0,
                    &bindings.descriptors,
                    self.animation_clock.now(),
                    render.viewport,
                )?;
                Some(PreparedAnimations {
                    bindings: Some(bindings),
                    playback,
                })
            }
        } else {
            None
        };

        Ok(PreparedViewDocument {
            input_sites,
            buffer_urls: component_buffer_urls,
            input: input.render,
            document,
            animations,
        })
    }
}
