impl Session {
    fn host_components_in_background(&self) -> bool {
        matches!(
            self.app_service.lifecycle().state(),
            container_core::LifecycleState::Background | container_core::LifecycleState::Destroyed
        )
    }

    pub(super) fn suspend_host_components(&mut self) {
        self.host_services
            .component_presentation
            .borrow_mut()
            .clear();
        self.host_services.component_repaint_revision = None;
        if let Some(renderer) = self.skia_backend.renderer.peek_mut() {
            renderer.clear_component_frames();
        }
    }

    /// One read-only native-layer batch for the accepted, presented frame.
    /// A pending frame retains the last presented mounts. Clip masks and paint
    /// order come from the renderer's actual paint plan; unload/revoke clears.
    pub fn host_component_snapshots(&self) -> Vec<HostComponentSnapshot> {
        if self.host_calls.is_closed()
            || self.browser_route_active()
            || self.host_components_in_background()
        {
            self.host_services
                .component_presentation
                .borrow_mut()
                .clear();
            return Vec::new();
        }
        let Some(config) = self.host_services.config.as_ref() else {
            return Vec::new();
        };
        let Some(page) = self.app_service.pages().current() else {
            self.host_services
                .component_presentation
                .borrow_mut()
                .clear();
            return Vec::new();
        };
        if !self.is_current_frame_presented() {
            let mut presented = self.host_services.component_presentation.borrow_mut();
            presented.retain(|node| {
                node.page_id == page.id.0 && node.account_epoch == config.account.epoch
            });
            return presented.clone();
        }
        let Some(frame) = self.skia_backend.renderer.last_frame() else {
            return Vec::new();
        };
        let snapshots = frame
            .native_component_presentations()
            .into_iter()
            .filter_map(|entry| {
                let tag = entry.node.tag.as_deref()?;
                let capability = if tag == "button" {
                    "component:button.open-type.getPhoneNumber".to_owned()
                } else {
                    format!("component:{tag}")
                };
                if !self.host_services.registered.contains(&capability)
                    || self.effective_capability(&capability) == CapabilitySupport::Unsupported
                {
                    return None;
                }
                Some(HostComponentSnapshot {
                    session_id: self.config.session_id.clone(),
                    account_epoch: config.account.epoch,
                    page_id: page.id.0,
                    revision: self.render_revision(),
                    node_id: entry
                        .node
                        .event_identity
                        .as_ref()
                        .unwrap_or(&entry.node.id)
                        .clone(),
                    tag: tag.into(),
                    attributes: entry.node.attributes.clone(),
                    owner_scope_id: entry.node.event_owner_scope_id.clone(),
                    local_bounds: entry.node.bounds,
                    bounds: entry.world_bounds,
                    transform: entry.transform,
                    clips: entry.clips,
                    paint_order: entry.paint_order,
                    z_index: entry
                        .node
                        .style
                        .and_then(|style| style.z_index)
                        .unwrap_or(entry.node.z_index),
                    opacity: entry.opacity,
                    visible: entry.visible,
                })
            })
            .collect::<Vec<_>>();
        *self.host_services.component_presentation.borrow_mut() = snapshots.clone();
        snapshots
    }

    /// The exact packaged source of a currently accepted native component.
    /// A component cannot fetch arbitrary package blobs by knowing their hash.
    /// Relative sources retain their declaration origin, including slot content.
    pub fn host_component_resource(
        &self,
        session_id: &str,
        account_epoch: u64,
        page_id: u64,
        node_id: &str,
    ) -> Result<&[u8], BridgeError> {
        let stale = || {
            BridgeError::new(
                BridgeErrorCode::Cancelled,
                "native component resource has no accepted presentation",
            )
        };
        if self.host_calls.is_closed()
            || self.browser_route_active()
            || self.host_components_in_background()
            || session_id != self.config.session_id
            || !self
                .host_services
                .config
                .as_ref()
                .is_some_and(|config| config.account.epoch == account_epoch)
            || (!self.is_current_frame_presented()
                && self.host_services.component_repaint_revision != Some(self.render_revision()))
        {
            return Err(stale());
        }
        let snapshot = self
            .host_component_snapshots()
            .into_iter()
            .find(|node| node.page_id == page_id && node.node_id == node_id && node.visible)
            .ok_or_else(stale)?;
        if !matches!(
            snapshot.tag.as_str(),
            "video" | "audio" | "live-player" | "live-pusher"
        ) {
            return Err(BridgeError::invalid(
                "component has no packaged media source",
            ));
        }
        let document = self
            .accepted_view_document
            .as_ref()
            .filter(|document| document.session_id == session_id && document.page_id == page_id)
            .ok_or_else(stale)?;
        let mut pending: Vec<_> = document.nodes.iter().collect();
        let mut declaration = None;
        while let Some(node) = pending.pop() {
            if let container_ir::ViewNode::Element {
                tag,
                attrs,
                ownership,
                children,
                ..
            } = node
            {
                if node.occurrence_id() == node_id
                    && tag == &snapshot.tag
                    && attrs.get("src") == snapshot.attributes.get("src")
                    && ownership.event_owner == snapshot.owner_scope_id
                {
                    declaration = Some((ownership.document_id.as_str(), attrs.get("src")));
                    break;
                }
                pending.extend(children);
            }
        }
        let (origin, Some(source)) = declaration.ok_or_else(stale)? else {
            return Err(BridgeError::invalid(
                "component has no packaged media source",
            ));
        };
        let path = super::images::resolve_path(origin, source)?;
        let asset = self
            .manifest
            .assets
            .iter()
            .find(|asset| asset.path == path)
            .ok_or_else(|| {
                BridgeError::invalid("component source is not a declared package asset")
            })?;
        let bytes = lookup_render_blob(&self.render_blobs, &format!("sha256:{}", asset.sha256))?;
        if bytes.len() > 16 * 1024 * 1024 {
            return Err(BridgeError::invalid(
                "packaged component media exceeds the 16 MiB decoder budget",
            ));
        }
        if u64::try_from(bytes.len()).ok() != Some(asset.size)
            || container_ir::hex_digest(bytes) != asset.sha256
        {
            return Err(BridgeError::invalid(
                "component source size or SHA-256 mismatch",
            ));
        }
        Ok(bytes)
    }

    /// Pure pixel repaint: carries accepted layout/input provenance to a new
    /// paint revision. GPU hosts still owe an actual presentation receipt.
    pub fn submit_host_component_frame(
        &mut self,
        input: HostComponentFrame,
    ) -> Result<bool, BridgeError> {
        if self.host_calls.is_closed()
            || self.browser_route_active()
            || self.host_components_in_background()
        {
            return Ok(false);
        }
        let Some(config) = self.host_services.config.as_ref() else {
            return Ok(false);
        };
        let Some(page) = self.app_service.pages().current() else {
            return Ok(false);
        };
        if input.session_id != self.config.session_id
            || input.account_epoch != config.account.epoch
            || input.page_id != page.id.0
        {
            return Ok(false);
        }
        if input.format != "rgba8"
            || input.width == 0
            || input.height == 0
            || input.width > 1024
            || input.height > 1024
            || input.pixels.len() > 1024 * 1024
            || (input.width as usize)
                .checked_mul(input.height as usize)
                .and_then(|size| size.checked_mul(4))
                != Some(input.pixels.len())
        {
            return Err(BridgeError::invalid("native component frame must be tightly packed RGBA8 within one MiB and 1024 dimensions"));
        }
        let key = (input.page_id, input.node_id.clone());
        if input.sequence == 0
            || self
                .host_services
                .component_frame_sequences
                .get(&key)
                .is_some_and(|sequence| input.sequence <= *sequence)
        {
            return Ok(false);
        }
        if !self.is_current_frame_presented()
            && self.host_services.component_repaint_revision != Some(self.render_revision())
        {
            return Ok(false);
        }
        let Some(frame) = self.skia_backend.renderer.last_frame() else {
            return Ok(false);
        };
        let Some(target) = frame
            .native_component_presentations()
            .into_iter()
            .find(|entry| {
                entry
                    .node
                    .event_identity
                    .as_deref()
                    .unwrap_or(&entry.node.id)
                    == input.node_id
            })
        else {
            return Ok(false);
        };
        if !target.visible {
            return Ok(false);
        }
        let Some(tag) = target
            .node
            .tag
            .as_deref()
            .filter(|tag| matches!(*tag, "camera" | "video" | "live-player" | "live-pusher"))
        else {
            return Ok(false);
        };
        let capability = format!("component:{tag}");
        if !self.host_services.registered.contains(&capability)
            || self.effective_capability(&capability) == CapabilitySupport::Unsupported
        {
            return Ok(false);
        }
        let authority = self.current_skia_frame_authority().cloned();
        if self.skia_frame_authority_required() && authority.is_none() {
            return Ok(false);
        }
        let provenance = self.last_frame_input(self.render_revision()).cloned();
        let frame_id = frame.frame_id;
        let page_id = page.id;
        let image = container_render_skia::ImageResource {
            width: input.width,
            height: input.height,
            pixels: input.pixels,
        };
        self.skia_backend
            .renderer
            .ensure_mut()
            .update_component_frame(&input.node_id, image)
            .map_err(render_bridge_error)?;
        self.record_last_frame_input(provenance);
        self.carry_retained_skia_frame_authority(authority);
        self.host_services
            .component_frame_sequences
            .insert(key, input.sequence);
        self.host_services.component_repaint_revision = Some(self.render_revision());
        self.observer_frame_page = Some(page_id);
        self.suspend_dev_raster_presentation();
        if self.skia_backend.renderer.page_render_mode()
            != container_render_skia::PageRenderMode::Raster
            || self.dev_raster_presentation_required()
        {
            self.observer_frame_valid = false;
            self.pending_presentation = Some((Some(page_id), frame_id, false));
        } else {
            self.presented_revision = Some(self.render_revision());
        }
        Ok(true)
    }

    pub(super) fn release_component_frames(&mut self) {
        self.host_services.component_frame_sequences.clear();
        self.host_services.component_repaint_revision = None;
        if let Some(renderer) = self.skia_backend.renderer.peek_mut() {
            renderer.clear_component_frames();
        }
    }

    fn resolve_host_component_target(
        &self,
        node_id: &str,
        event: &str,
    ) -> Result<NativeComponentTarget, BridgeError> {
        if self.browser_route_active() {
            return self.resolve_browser_host_component(node_id, event);
        }
        if !self.is_current_frame_presented() {
            return Err(BridgeError::new(
                BridgeErrorCode::Cancelled,
                "native component has no current presentation",
            ));
        }
        let frame =
            self.skia_backend.renderer.last_frame().ok_or_else(|| {
                BridgeError::invalid("native component requires a committed frame")
            })?;
        let path = find_render_path(&frame.root, node_id)
            .ok_or_else(|| BridgeError::invalid("unknown native component identity"))?;
        let node = path.last().expect("component path target");
        Ok(NativeComponentTarget {
            page_id: self
                .app_service
                .pages()
                .current()
                .ok_or_else(|| BridgeError::invalid("native component requires an active page"))?
                .id
                .0,
            node_id: node_id.to_owned(),
            tag: node.tag.clone().unwrap_or_default(),
            attributes: node.attributes.clone(),
            route: NativeComponentRoute::Raster {
                route: TouchRoute {
                    page: self.app_service.pages().current().map(|page| page.id),
                    nodes: path.into_iter().map(TouchRouteNode::from_render).collect(),
                },
            },
        })
    }

    fn deliver_host_component_target(
        &mut self,
        target: NativeComponentTarget,
        event: &str,
        detail: Value,
    ) -> Result<(), BridgeError> {
        match target.route {
            NativeComponentRoute::Raster { route } => {
                if !self.is_current_frame_presented() || !self.touch_route_valid(&route) {
                    return Ok(());
                }
                if self.wxml_event_binding(Some(&route), &target.node_id, event, false)
                    != self.wxml_event_binding(None, &target.node_id, event, false)
                {
                    return Ok(());
                }
                let value = json!({"type":event,"target":target.node_id,"path":route.nodes.iter().map(|node|&node.identity).collect::<Vec<_>>(),
                    "pageId":target.page_id,"detail":detail,"bubbles":false,"capture":false});
                self.dispatch_view_event(value, Some(&route))?;
                self.view.record_event_batch(1);
            }
            NativeComponentRoute::Browser {
                key,
                receiver,
                event: mut value,
            } => {
                value["detail"] = detail.clone();
                if let Some(dispatches) = value["dispatches"].as_array_mut() {
                    for dispatch in dispatches {
                        dispatch["detail"] = detail.clone();
                    }
                }
                self.deliver_browser_host_component(&key, receiver.as_ref(), value)?;
            }
        }
        Ok(())
    }

    /// The embedding UI calls this from a real button gesture. The runtime
    /// resolves the current declaration; guest-supplied handlers cannot route
    /// phone authorization or provide the trusted application/account context.
    pub fn authorize_phone_button(&mut self, node_id: &str) -> Result<BridgeBatch, BridgeError> {
        self.with_engine_batch_turn(None, |session| {
            session.ensure_initialized()?;
            let target = session.resolve_host_component_target(node_id, "getphonenumber")?;
            if target.tag != "button" || target.attributes.get("open-type").map(String::as_str) != Some("getPhoneNumber")
                || native_boolean_attribute(&target.attributes, "disabled") {
                return Err(BridgeError::invalid("phone authorization requires an enabled getPhoneNumber button"));
            }
            if !session.host_services.registered.contains("component:button.open-type.getPhoneNumber")
                || session.effective_capability("component:button.open-type.getPhoneNumber") == CapabilitySupport::Unsupported {
                return Err(BridgeError::new(BridgeErrorCode::UnsupportedCapability, "native phone button is unavailable"));
            }
            let api = "weappContainer.identity.authorizePhone";
            if !session.host_service_registered(api) || session.effective_capability(api) == CapabilitySupport::Unsupported {
                return Err(BridgeError::new(BridgeErrorCode::UnsupportedCapability, "native phone authorization is unavailable"));
            }
            let identity = (target.page_id, target.node_id.clone());
            if session.host_services.phone_buttons.contains(&identity) { return Err(BridgeError::invalid("phone authorization is already pending for this button")); }
            let payload = json!({"componentId":target.node_id,"pageId":target.page_id,"openType":"getPhoneNumber"});
            let context = session.provider_context(payload.as_object().expect("component payload"), 60_000)?;
            session.queue_host_call(api, payload, context, async_host::CallTargetKind::PhoneButton { target })?;
            session.host_services.phone_buttons.insert(identity);
            Ok(BridgeBatch::new(vec![]))
        })
    }

    pub(super) fn maybe_authorize_phone_tap(&mut self, node_id: &str) -> Result<(), BridgeError> {
        if !self.host_service_registered("weappContainer.identity.authorizePhone") {
            return Ok(());
        }
        let mut target = match self.resolve_host_component_target(node_id, "getphonenumber") {
            Ok(target) => target,
            Err(_) => return Ok(()),
        };
        if let NativeComponentRoute::Raster { route } = &target.route {
            if let Some(button) = route.nodes.iter().rev().find(|node| {
                node.tag.as_deref() == Some("button")
                    && node.attributes.get("open-type").map(String::as_str)
                        == Some("getPhoneNumber")
            }) {
                target = self.resolve_host_component_target(&button.identity, "getphonenumber")?;
            }
        }
        if target.tag != "button"
            || target.attributes.get("open-type").map(String::as_str) != Some("getPhoneNumber")
            || native_boolean_attribute(&target.attributes, "disabled")
            || self
                .host_services
                .phone_buttons
                .contains(&(target.page_id, target.node_id.clone()))
        {
            return Ok(());
        }
        self.authorize_phone_button(&target.node_id).map(|_| ())
    }

    pub(super) fn host_services_forget_phone_button(&mut self, page_id: u64, node_id: &str) {
        self.host_services
            .phone_buttons
            .remove(&(page_id, node_id.to_owned()));
    }

    pub(super) fn finish_phone_button(
        &mut self,
        target: NativeComponentTarget,
        result: Result<Value, BridgeError>,
        raw_error: Option<Value>,
    ) -> Result<(), BridgeError> {
        self.host_services
            .phone_buttons
            .remove(&(target.page_id, target.node_id.clone()));
        if self.host_calls.is_closed() {
            return Ok(());
        }
        let mut detail = match result {
            Ok(value) => value,
            Err(error) => {
                async_host::host_error_payload("getPhoneNumber", &error, raw_error.as_ref())
            }
        };
        if let Some(object) = detail.as_object_mut() {
            object
                .entry("errMsg")
                .or_insert_with(|| json!("getPhoneNumber:ok"));
        } else {
            return Err(BridgeError::invalid(
                "phone authorization result must be an object",
            ));
        }
        self.deliver_host_component_target(target, "getphonenumber", detail)
    }

    pub fn dispatch_host_component_event(
        &mut self,
        mut event: HostComponentEvent,
    ) -> Result<BridgeBatch, BridgeError> {
        self.ensure_initialized()?;
        let Some(config) = &self.host_services.config else {
            return Ok(BridgeBatch::new(vec![]));
        };
        if self.host_calls.is_closed()
            || self.host_components_in_background()
            || event.session_id != self.config.session_id
            || event.account_epoch != config.account.epoch
        {
            return Ok(BridgeBatch::new(vec![]));
        }
        let target = self.resolve_host_component_target(&event.node_id, &event.event)?;
        if !native_component_event_allowed(&target.tag, &event.event) {
            return Err(BridgeError::invalid(
                "event is not a native event for this component",
            ));
        }
        let capability = format!("component:{}", target.tag);
        if !self.host_services.registered.contains(&capability)
            || self.effective_capability(&capability) == CapabilitySupport::Unsupported
        {
            return Err(BridgeError::new(
                BridgeErrorCode::UnsupportedCapability,
                "native component is unavailable",
            ));
        }
        let key = (target.page_id, event.node_id.clone(), event.event.clone());
        if event.sequence
            <= self
                .host_services
                .component_sequences
                .get(&key)
                .copied()
                .unwrap_or(0)
        {
            return Ok(BridgeBatch::new(vec![]));
        }
        if !self.host_services.component_sequences.contains_key(&key)
            && self.host_services.component_sequences.len() >= 1024
        {
            return Err(BridgeError::invalid(
                "native component event source limit exceeded",
            ));
        }
        if serde_json::to_vec(&event.value)
            .map_err(|error| BridgeError::invalid(error.to_string()))?
            .len()
            > 1024 * 1024
        {
            return Err(BridgeError::invalid(
                "native component event exceeds byte budget",
            ));
        }
        self.materialize_host_binaries(&mut event.value)?;
        self.host_services
            .component_sequences
            .insert(key, event.sequence);
        self.with_engine_batch_turn(None, |session| {
            session.deliver_host_component_target(target, &event.event, event.value)?;
            let mut messages = Vec::new();
            session.append_engine_effects(&mut messages)?;
            session.append_host_completions(&mut messages);
            Ok(BridgeBatch::new(messages))
        })
    }

    pub fn register_host_binary(
        &mut self,
        bytes: Vec<u8>,
    ) -> Result<HostBinaryHandle, BridgeError> {
        if self.host_calls.is_closed() {
            return Err(BridgeError::new(
                BridgeErrorCode::Cancelled,
                "binary owner is retired",
            ));
        }
        let config = self.host_services.config.as_ref().ok_or_else(|| {
            BridgeError::invalid("binary buffers require configured host services")
        })?;
        if self.host_services.binaries.len() >= 256
            || bytes.len() > 32 * 1024 * 1024 - self.host_services.binary_bytes
        {
            return Err(BridgeError::invalid("native binary budget exceeded"));
        }
        let id = format!("binary-{}", NEXT_BINARY_ID.fetch_add(1, Ordering::Relaxed));
        let handle = HostBinaryHandle {
            id: id.clone(),
            byte_length: bytes.len(),
            session_id: self.config.session_id.clone(),
            account_epoch: config.account.epoch,
        };
        self.host_services.binary_bytes += bytes.len();
        self.host_services.binaries.insert(
            id,
            HostBinary {
                bytes,
                references: 1,
            },
        );
        Ok(handle)
    }

    pub fn retain_host_binary(&mut self, id: &str) -> Result<(), BridgeError> {
        let binary = self
            .host_services
            .binaries
            .get_mut(id)
            .ok_or_else(binary_unavailable)?;
        if binary.references >= 1024 {
            return Err(BridgeError::invalid("native binary retain limit exceeded"));
        }
        binary.references += 1;
        Ok(())
    }

    pub fn read_host_binary(
        &self,
        id: &str,
        offset: usize,
        length: usize,
    ) -> Result<Vec<u8>, BridgeError> {
        let binary = self
            .host_services
            .binaries
            .get(id)
            .ok_or_else(binary_unavailable)?;
        if length > 1024 * 1024
            || offset > binary.bytes.len()
            || length > binary.bytes.len() - offset
        {
            return Err(BridgeError::invalid(
                "native binary read is out of range or exceeds chunk budget",
            ));
        }
        Ok(binary.bytes[offset..offset + length].to_vec())
    }

    pub fn release_host_binary(&mut self, id: &str) -> Result<(), BridgeError> {
        let binary = self
            .host_services
            .binaries
            .get_mut(id)
            .ok_or_else(binary_unavailable)?;
        binary.references -= 1;
        if binary.references == 0 {
            let binary = self
                .host_services
                .binaries
                .remove(id)
                .expect("owned binary");
            self.host_services.binary_bytes -= binary.bytes.len();
        }
        Ok(())
    }

    pub(super) fn clear_host_binaries(&mut self) {
        self.host_services.binaries.clear();
        self.host_services.binary_bytes = 0;
    }

    /// A marker transfers one retained reference per distinct handle in this
    /// payload. Validate the complete tree before consuming any references.
    /// Streaming producers send bounded chunks instead of one giant JSON array.
    pub(super) fn materialize_host_binaries(
        &mut self,
        value: &mut Value,
    ) -> Result<(), BridgeError> {
        fn materialize(
            value: &mut Value,
            binaries: &BTreeMap<String, HostBinary>,
            consumed: &mut BTreeSet<String>,
            depth: usize,
            bytes: &mut usize,
        ) -> Result<(), BridgeError> {
            if depth > 64 {
                return Err(BridgeError::invalid(
                    "native binary value exceeds nesting limit",
                ));
            }
            match value {
                Value::Object(object) => {
                    if let Some(marker) = object.get("__weappBinary") {
                        let marker = marker
                            .as_object()
                            .ok_or_else(|| BridgeError::invalid("invalid native binary marker"))?;
                        if let Some(id) = marker.get("handle") {
                            if object.len() != 1 || marker.len() != 1 {
                                return Err(BridgeError::invalid(
                                    "invalid native binary handle marker",
                                ));
                            }
                            let id = id.as_str().ok_or_else(|| {
                                BridgeError::invalid("native binary handle must be a string")
                            })?;
                            let binary = binaries.get(id).ok_or_else(binary_unavailable)?;
                            if binary.bytes.len() > 1024 * 1024
                                || binary.bytes.len() > 1024 * 1024 - *bytes
                            {
                                return Err(BridgeError::invalid(
                                    "native binary payload exceeds one MiB chunk budget",
                                ));
                            }
                            *bytes += binary.bytes.len();
                            consumed.insert(id.to_owned());
                            *value = json!({"__weappBinary":{"bytes":binary.bytes,"type":"ArrayBuffer"}});
                            return Ok(());
                        }
                        if object.len() != 1
                            || marker.get("type").and_then(Value::as_str) != Some("ArrayBuffer")
                            || marker.len() != 2
                        {
                            return Err(BridgeError::invalid(
                                "invalid inline native binary marker",
                            ));
                        }
                        let data =
                            marker
                                .get("bytes")
                                .and_then(Value::as_array)
                                .ok_or_else(|| {
                                    BridgeError::invalid("native binary bytes must be an array")
                                })?;
                        if data.len() > 1024 * 1024 - *bytes {
                            return Err(BridgeError::invalid(
                                "invalid or oversized native binary bytes",
                            ));
                        }
                        let normalized = data
                            .iter()
                            .map(|byte| host_wire_bounded_integer(byte, 255).map(|byte| byte as u8))
                            .collect::<Option<Vec<_>>>()
                            .ok_or_else(|| BridgeError::invalid("invalid native binary byte"))?;
                        *bytes += normalized.len();
                        *value = json!({"__weappBinary":{"bytes":normalized,"type":"ArrayBuffer"}});
                        return Ok(());
                    }
                    for value in object.values_mut() {
                        materialize(value, binaries, consumed, depth + 1, bytes)?;
                    }
                }
                Value::Array(array) => {
                    for value in array {
                        materialize(value, binaries, consumed, depth + 1, bytes)?;
                    }
                }
                _ => {}
            }
            Ok(())
        }
        let mut candidate = value.clone();
        let mut consumed = BTreeSet::new();
        materialize(
            &mut candidate,
            &self.host_services.binaries,
            &mut consumed,
            0,
            &mut 0,
        )?;
        if serde_json::to_vec(&candidate)
            .map_err(|error| BridgeError::invalid(error.to_string()))?
            .len()
            > 64 * 1024 * 1024
        {
            return Err(BridgeError::invalid(
                "materialized native payload exceeds byte budget",
            ));
        }
        for id in consumed {
            self.release_host_binary(&id)?;
        }
        *value = candidate;
        Ok(())
    }

    /// Install a separate synchronous owner before configuration/module
    /// evaluation. The callback never captures or reborrows this Session.
    pub fn bind_sync_host_api(
        &mut self,
        provider: Arc<dyn container_core::SyncHostApi>,
    ) -> Result<(), BridgeError> {
        if self.initialized
            || self.host_services.config.is_some()
            || self.host_services.sync_binding.is_some()
        {
            return Err(BridgeError::invalid(
                "bind synchronous native services once before host configuration and app.init",
            ));
        }
        let supported = provider.supported_apis();
        if supported.is_empty()
            || supported.len() > 128
            || supported
                .iter()
                .any(|name| !sync_files::is_sync_filesystem(name))
        {
            return Err(BridgeError::invalid(
                "synchronous provider must declare supported managed filesystem methods",
            ));
        }
        let binding = Arc::new(sync_files::SyncBinding::new(provider));
        match self.config.engine {
            #[cfg(feature = "quickjs-native")]
            EngineKind::Quickjs => container_core::JsEngine::install_sync_host_api(
                self.quickjs_engine
                    .as_mut()
                    .ok_or_else(|| BridgeError::invalid("QuickJS provider unavailable"))?,
                binding.clone(),
            )
            .map_err(|error| BridgeError::invalid(error.to_string()))?,
            #[cfg(feature = "v8-native")]
            EngineKind::V8 => container_core::JsEngine::install_sync_host_api(
                self.v8_engine
                    .as_mut()
                    .ok_or_else(|| BridgeError::invalid("V8 provider unavailable"))?,
                binding.clone(),
            )
            .map_err(|error| BridgeError::invalid(error.to_string()))?,
            #[cfg(not(all(feature = "quickjs-native", feature = "v8-native")))]
            _ => {
                return Err(BridgeError::invalid(
                    "engine does not implement native synchronous services",
                ))
            }
        }
        self.host_services.sync_binding = Some(binding);
        Ok(())
    }

    pub(super) fn revoke_sync_host_api(&self) -> Result<(), BridgeError> {
        if let Some(binding) = &self.host_services.sync_binding {
            binding.revoke().map_err(BridgeError::invalid)?;
        }
        Ok(())
    }

}
