use super::*;

impl Session {
    pub(super) fn build_manifest_frame_with_preview(
        &mut self,
        payload: &Map<String, Value>,
        live_preview: Option<&Session>,
    ) -> Result<PreparedSkiaFrame, BridgeError> {
        let (prepared, preflight, scroll_enabled) =
            self.prepare_manifest_skia_document(payload, live_preview)?;
        self.skia_backend
            .materialize(&self.manifest, prepared, preflight, scroll_enabled)
    }

    /// Keep isolated View execution separate from host-owned font/layout work.
    /// A development transaction can evaluate in its candidate realm and then
    /// materialize once with the retained renderer's exact font provider.
    pub(super) fn prepare_manifest_skia_document(
        &mut self,
        payload: &Map<String, Value>,
        live_preview: Option<&Session>,
    ) -> Result<(PreparedViewDocument, SkiaStylePreflight, bool), BridgeError> {
        let input = self.load_manifest_view_input(payload, live_preview)?;
        if self.renderer_profile_for_route(&input.render.route_path)
            == container_ir::RendererProfile::WebView
        {
            return Err(BridgeError::new(
                BridgeErrorCode::UnsupportedCapability,
                "webview requires an attached browser layout/presentation backend",
            ));
        }
        // The backend preflight runs before any View/component code. DOM uses
        // its independent raw stylesheet graph and never enters this resolver.
        let preflight = SkiaPageBackend::preflight(&self.manifest, &input.render)?;
        let prepared = self.evaluate_manifest_view_input(input, live_preview)?;
        let scroll_enabled =
            self.page_scroll_enabled(&prepared.input.template_id, &prepared.input.resources)?;
        Ok((prepared, preflight, scroll_enabled))
    }

    pub(super) fn handle_render_commit(
        &mut self,
        request: &BridgeEnvelope,
    ) -> Result<Vec<BridgeEnvelope>, BridgeError> {
        self.ensure_initialized()?;
        if self.browser_route_active() {
            return Err(BridgeError::new(
                BridgeErrorCode::UnsupportedCapability,
                "WebView pages require the browser presentation transaction",
            ));
        }
        if let Some(payload) = request.payload.as_object() {
            let top_level_resources = use_session_render_resources(payload)?;
            if let Some(frame) = payload.get("frame").and_then(Value::as_object) {
                // Reject malformed flags even for the explicit frame form, where
                // unknown render-node properties would otherwise be ignored.
                let frame_resources = use_session_render_resources(frame)?;
                if frame_resources
                    && frame.get("templateId").is_none()
                    && frame.get("template_id").is_none()
                {
                    return Err(BridgeError::invalid(
                        "useSessionResources requires a manifest templateId",
                    ));
                }
            }
            if top_level_resources
                && payload.get("templateId").is_none()
                && payload.get("template_id").is_none()
            {
                return Err(BridgeError::invalid(
                    "useSessionResources must be in the same object as templateId",
                ));
            }
        }
        let generated_payload = request
            .payload
            .as_object()
            .filter(|object| {
                object.get("templateId").is_some() || object.get("template_id").is_some()
            })
            .or_else(|| {
                request
                    .payload
                    .get("frame")
                    .and_then(Value::as_object)
                    .filter(|object| {
                        object.get("templateId").is_some() || object.get("template_id").is_some()
                    })
            });
        let generated = generated_payload.is_some();
        let (mut prepared, generated_template) = if let Some(object) = generated_payload {
            let prepared = self.build_manifest_frame(object)?;
            let template_id = object
                .get("templateId")
                .or_else(|| object.get("template_id"))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            // Keep generated resources in their typed Arc-backed frame. JSON
            // roundtrips would expand every pixel into a Value and destroy
            // cache/frame sharing at the render publication boundary.
            (prepared, Some(template_id))
        } else {
            let mut value = request
                .payload
                .get("frame")
                .cloned()
                .unwrap_or_else(|| request.payload.clone());
            // Explicit bridge frames continue accepting camelCase frameId.
            if let Some(object) = value.as_object_mut() {
                if object.get("frame_id").is_none() {
                    if let Some(frame_id) = object.remove("frameId") {
                        object.insert("frame_id".into(), frame_id);
                    }
                }
            }
            let frame: RenderFrame = serde_json::from_value(value).map_err(|e| {
                BridgeError::new(
                    BridgeErrorCode::Render,
                    format!("invalid render frame: {e}"),
                )
            })?;
            (PreparedSkiaFrame::explicit(frame), None)
        };
        let mut scrolling = self.scrolling.clone();
        scrolling.reconcile(
            self.app_service.pages().current().map(|page| page.id),
            prepared.frame_mut(),
            generated,
        )?;
        let mut canvas_bindings =
            self.prepare_owned_canvas_bindings(prepared.frame(), generated)?;
        if let Some(animations) = prepared.animations() {
            self.validate_prepared_animations(animations)?;
        }
        let AcceptedSkiaFrame {
            frame_id,
            manifest,
            retired_page,
        } = self.skia_backend.accept_with_canvas_bindings(
            prepared,
            std::mem::take(&mut canvas_bindings.presentation),
        )?;
        let retired_canvases = self.accept_owned_canvas_bindings(canvas_bindings);
        let (page_input, generated_document, generated_resources, animations, retained_scene) =
            match manifest {
                Some(AcceptedManifestFrame {
                    page_input,
                    document,
                    resources,
                    animations,
                    retained_animation_scene,
                }) => (
                    page_input,
                    Some(document),
                    Some(resources),
                    animations,
                    retained_animation_scene,
                ),
                None => (None, None, None, None, None),
            };
        self.retained_animation_scene = retained_scene;
        self.stage_native_animations(self.skia_backend.renderer.snapshot_revision(), animations);
        // The backend has accepted the exact frame and cache candidate. Only
        // the session can now publish input provenance and resource authority.
        // Explicit frames/data renders still carry no cloned page-input proof.
        self.reconcile_text_controls(page_input.as_ref().map(|input| input.page_id.0));
        self.record_last_frame_input(page_input);
        self.scrolling = scrolling;
        self.accepted_skia_scene = generated_document.is_some();
        self.capture_consumed_component_inputs();
        self.accepted_view_document = generated_document;
        if let Some(blobs) = generated_resources {
            self.render_blobs = blobs;
            self.render_resources_verified = true;
        }
        self.view.last_frame_id = Some(frame_id);
        self.observer_frame_page = self.app_service.pages().current().map(|page| page.id);
        self.install_skia_frame_authority();
        // Release previous page images and surfaces after the renderer,
        // Canvas bindings and Session authority publish their joint state.
        drop(retired_page);
        drop(retired_canvases);
        let messages = vec![self.response(request, json!({"ok": true, "committed": true, "frameId": frame_id, "backend": self.skia_backend.renderer.backend_name(), "revision": self.view.revision, "source": if generated_template.is_some() { "manifest" } else { "frame" }, "templateId": generated_template})), self.diagnostic(request, "debug", "render committed", json!({"frameId": frame_id, "source": if generated_template.is_some() { "manifest" } else { "frame" }}))];
        self.suspend_dev_raster_presentation();
        if self.skia_backend.renderer.page_render_mode()
            != container_render_skia::PageRenderMode::Raster
            || self.dev_raster_presentation_required()
        {
            self.observer_frame_valid = false;
            self.pending_presentation = Some((self.observer_frame_page, frame_id, generated));
            return Ok(messages);
        }
        self.finish_presented_frame(request, frame_id, generated, messages)
    }

    /// Confirm a frame on the runtime owner thread after the host submitted it
    /// to its real presentation surface. HTTP acceptance/CPU preparation alone
    /// must never invoke ready hooks or expose unpresented selector geometry.
    pub fn acknowledge_presentation(&mut self, revision: u64) -> Result<BridgeBatch, BridgeError> {
        if self.dev_raster_presentation_required() {
            return Err(BridgeError::new(
                BridgeErrorCode::UnsupportedCapability,
                "developer Raster presentation requires its exact owner-issued ticket",
            ));
        }
        self.with_engine_batch_turn(None, |session| {
            session.acknowledge_presentation_within_turn(revision)
        })
    }

    pub(super) fn acknowledge_presentation_within_turn(
        &mut self,
        revision: u64,
    ) -> Result<BridgeBatch, BridgeError> {
        self.validate_presentation_revision(revision)?;
        // Legacy ACKs are identified by the accepted renderer revision. A new
        // developer preview lease has a separate identity and must complete
        // its effects/observations even when it presents the same pixels.
        if self.presented_revision == Some(revision) {
            return Ok(BridgeBatch::new(Vec::new()));
        }
        self.complete_accepted_presentation_within_turn(revision)
    }

    pub(super) fn validate_presentation_revision(&self, revision: u64) -> Result<(), BridgeError> {
        self.ensure_view_execution_healthy()?;
        if self.navigation_blocks_presentation() {
            return Err(BridgeError::new(
                BridgeErrorCode::Cancelled,
                "navigation layout is not presented",
            ));
        }
        if self.browser_route_active() {
            return Err(BridgeError::new(
                BridgeErrorCode::UnsupportedCapability,
                "browser presentation requires its prepared commit permit",
            ));
        }
        if revision == 0 || revision != self.skia_backend.renderer.snapshot_revision() {
            return Err(BridgeError::new(
                BridgeErrorCode::Cancelled,
                "stale presentation revision",
            ));
        }
        if self.skia_frame_authority_required() && self.current_skia_frame_authority().is_none() {
            return Err(BridgeError::new(
                BridgeErrorCode::Cancelled,
                "presentation has no current accepted layout authority",
            ));
        }
        Ok(())
    }

    /// Complete one already-validated presentation identity. Legacy callers
    /// deduplicate by renderer revision; developer callers deduplicate by their
    /// exact lease ticket before entering. This drain is not revision-keyed:
    /// observers may have been registered while identical pixels had no owner.
    pub(super) fn complete_accepted_presentation_within_turn(
        &mut self,
        revision: u64,
    ) -> Result<BridgeBatch, BridgeError> {
        self.validate_presentation_revision(revision)?;
        let page = self.app_service.pages().current().map(|page| page.id);
        let (frame_id, generated) =
            if let Some((owner, frame_id, generated)) = self.pending_presentation {
                if owner != page {
                    return Err(BridgeError::new(
                        BridgeErrorCode::Cancelled,
                        "presentation belongs to an inactive page",
                    ));
                }
                (frame_id, generated)
            } else {
                let frame = self.skia_backend.renderer.last_frame().ok_or_else(|| {
                    BridgeError::new(BridgeErrorCode::Render, "no accepted frame to present")
                })?;
                // An unrestricted renderer borrow retires this owner even
                // when a replacement reuses the old numeric revision. Keep the
                // legacy no-page manual-frame path (None == None) compatible;
                // a live page requires ownership from a normal render commit.
                if self.observer_frame_page != page {
                    return Err(BridgeError::new(
                        BridgeErrorCode::Cancelled,
                        "presentation belongs to an inactive page",
                    ));
                }
                // Presenter retirement discards the old receipt, not the
                // accepted scene's manifest origin or its pending ready work.
                // This fresh validated ACK may complete that work exactly once.
                // Manual frames and pictures from another page remain excluded.
                (frame.frame_id, self.has_current_skia_scene())
            };
        self.pending_presentation = None;
        let request = BridgeEnvelope::event(
            self.config.session_id.clone(),
            "view.presented",
            json!({"revision":revision}),
        );
        self.finish_presented_frame(&request, frame_id, generated, Vec::new())
            .map(BridgeBatch::new)
    }

    pub(super) fn finish_presented_frame(
        &mut self,
        request: &BridgeEnvelope,
        frame_id: u64,
        generated: bool,
        mut messages: Vec<BridgeEnvelope>,
    ) -> Result<Vec<BridgeEnvelope>, BridgeError> {
        self.finish_native_animation_presentation(self.skia_backend.renderer.snapshot_revision())?;
        self.observer_frame_valid = true;
        self.presented_revision = Some(self.skia_backend.renderer.snapshot_revision());
        let touch_error = self.cancel_invalid_touches().err();
        if let Err(error) = self.ensure_engine_execution_healthy() {
            messages.push(self.render_commit_diagnostic(request, frame_id, "touchcancel", &error));
            return Ok(messages);
        }
        // Publication is irreversible: ready hooks and their callbacks can
        // mutate JavaScript state or throw after the new pixels and event
        // topology became visible. Keep the acknowledgement even on those
        // failures, so hosts never roll metadata back behind a published frame.
        let ready_error = if generated {
            self.ready_page_components().err()
        } else {
            None
        };

        if let Some(error) = touch_error {
            messages.push(self.render_commit_diagnostic(request, frame_id, "touchcancel", &error));
        }
        if let Some(error) = ready_error {
            messages.push(self.render_commit_diagnostic(request, frame_id, "ready", &error));
        }
        if let Err(error) = self.ensure_engine_execution_healthy() {
            messages.push(self.render_commit_diagnostic(request, frame_id, "ready", &error));
            return Ok(messages);
        }
        self.append_scroll_notifications(&mut messages);
        // onReady can register an observer without mutating data. Its first
        // measurement belongs to this published frame, so consume registration
        // effects before notification and consume callback writes afterward.
        if let Err(error) = self.append_engine_effects(&mut messages) {
            messages.push(self.render_commit_diagnostic(request, frame_id, "effects", &error));
        }
        if messages.iter().any(effect_continuation_stopped) {
            return Ok(messages);
        }
        if let Err(error) = self.notify_observers(&mut messages) {
            messages.push(self.render_commit_diagnostic(request, frame_id, "observers", &error));
        }
        // Drain effects even when ready threw: writes made before an exception
        // remain authoritative, and errors must reach the development overlay.
        if let Err(error) = self.append_engine_effects(&mut messages) {
            messages.push(self.render_commit_diagnostic(request, frame_id, "effects", &error));
        }
        Ok(messages)
    }

    pub(super) fn render_commit_diagnostic(
        &self,
        request: &BridgeEnvelope,
        frame_id: u64,
        phase: &str,
        error: &BridgeError,
    ) -> BridgeEnvelope {
        let mut message = self.error_envelope(error, request.request_id.clone(), op::ERROR);
        message.payload["committed"] = json!(true);
        message.payload["frameId"] = json!(frame_id);
        message.payload["phase"] = json!(phase);
        message
    }

    #[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
    pub(super) fn component_registration_index(
        payload: &Map<String, Value>,
    ) -> Result<usize, BridgeError> {
        payload
            .get("componentIndex")
            .or_else(|| payload.get("component_index"))
            .or_else(|| payload.get("index"))
            .and_then(Value::as_u64)
            .map(|index| index as usize)
            .ok_or_else(|| BridgeError::invalid("component operation requires componentIndex"))
    }

    #[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
    pub(super) fn handle_component_mount(
        &mut self,
        request: &BridgeEnvelope,
    ) -> Result<Vec<BridgeEnvelope>, BridgeError> {
        self.ensure_initialized()?;
        let payload = object_payload(&request.payload)?;
        let index = Self::component_registration_index(payload)?;
        let properties = payload
            .get("properties")
            .cloned()
            .unwrap_or_else(|| json!({}));
        if !properties.is_object() {
            return Err(BridgeError::invalid(
                "component.mount properties must be an object",
            ));
        }
        let result = self
            .call_engine(
                CallTarget::Global {
                    name: "__container_mount_component".into(),
                },
                vec![json!(index), properties],
            )?
            .into_iter()
            .next()
            .unwrap_or(Value::Null);
        let mut messages = vec![
            self.response(
                request,
                json!({"ok": true, "componentIndex": index, "instance": result}),
            ),
            self.diagnostic(
                request,
                "info",
                "component mounted",
                json!({"componentIndex": index}),
            ),
        ];
        self.append_engine_effects(&mut messages)?;
        Ok(messages)
    }

    #[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
    pub(super) fn handle_component_update(
        &mut self,
        request: &BridgeEnvelope,
    ) -> Result<Vec<BridgeEnvelope>, BridgeError> {
        self.ensure_initialized()?;
        let payload = object_payload(&request.payload)?;
        let index = Self::component_registration_index(payload)?;
        let properties = payload
            .get("properties")
            .or_else(|| payload.get("patch"))
            .cloned()
            .unwrap_or_else(|| json!({}));
        if !properties.is_object() {
            return Err(BridgeError::invalid(
                "component.update properties must be an object",
            ));
        }
        let result = self
            .call_engine(
                CallTarget::Global {
                    name: "__container_update_component".into(),
                },
                vec![json!(index), properties],
            )?
            .into_iter()
            .next()
            .unwrap_or(Value::Null);
        let mut messages = vec![
            self.response(
                request,
                json!({"ok": true, "componentIndex": index, "instance": result}),
            ),
            self.diagnostic(
                request,
                "debug",
                "component properties updated",
                json!({"componentIndex": index}),
            ),
        ];
        self.append_engine_effects(&mut messages)?;
        Ok(messages)
    }

    #[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
    pub(super) fn handle_component_unmount(
        &mut self,
        request: &BridgeEnvelope,
    ) -> Result<Vec<BridgeEnvelope>, BridgeError> {
        self.ensure_initialized()?;
        let payload = object_payload(&request.payload)?;
        let index = Self::component_registration_index(payload)?;
        let result = self
            .call_engine(
                CallTarget::Global {
                    name: "__container_unmount_component".into(),
                },
                vec![json!(index)],
            )?
            .into_iter()
            .next()
            .unwrap_or(Value::Null);
        let mut messages = vec![
            self.response(
                request,
                json!({"ok": true, "componentIndex": index, "instance": result}),
            ),
            self.diagnostic(
                request,
                "info",
                "component unmounted",
                json!({"componentIndex": index}),
            ),
        ];
        self.append_engine_effects(&mut messages)?;
        Ok(messages)
    }

    #[cfg(not(any(feature = "quickjs-native", feature = "v8-native")))]
    pub(super) fn handle_component_mount(
        &mut self,
        _request: &BridgeEnvelope,
    ) -> Result<Vec<BridgeEnvelope>, BridgeError> {
        Err(BridgeError::new(
            BridgeErrorCode::Engine,
            "component lifecycle requires a native JavaScript provider",
        ))
    }

    #[cfg(not(any(feature = "quickjs-native", feature = "v8-native")))]
    pub(super) fn handle_component_update(
        &mut self,
        _request: &BridgeEnvelope,
    ) -> Result<Vec<BridgeEnvelope>, BridgeError> {
        Err(BridgeError::new(
            BridgeErrorCode::Engine,
            "component lifecycle requires a native JavaScript provider",
        ))
    }

    #[cfg(not(any(feature = "quickjs-native", feature = "v8-native")))]
    pub(super) fn handle_component_unmount(
        &mut self,
        _request: &BridgeEnvelope,
    ) -> Result<Vec<BridgeEnvelope>, BridgeError> {
        Err(BridgeError::new(
            BridgeErrorCode::Engine,
            "component lifecycle requires a native JavaScript provider",
        ))
    }

    pub(super) fn handle_api_call(
        &mut self,
        request: &BridgeEnvelope,
    ) -> Result<Vec<BridgeEnvelope>, BridgeError> {
        self.ensure_initialized()?;
        let payload = object_payload(&request.payload)?;
        let name = payload
            .get("name")
            .or_else(|| payload.get("api"))
            .or_else(|| payload.get("method"))
            .and_then(Value::as_str)
            .ok_or_else(|| BridgeError::invalid("api.call requires name"))?;
        if PluginDescriptor::is_reserved_name(name) {
            return self.handle_provider_api(request, name, payload);
        }
        if name == "wx.canIUse" {
            if !distribution::showcase_capability_allowed(name) {
                return Err(BridgeError::new(
                    BridgeErrorCode::UnsupportedCapability,
                    "wx.canIUse is unsupported on this session",
                ));
            }
            let requested = payload
                .get("capability")
                .or_else(|| payload.get("apiName"))
                .or_else(|| payload.get("api"))
                .or_else(|| payload.get("target"))
                .or_else(|| {
                    payload
                        .get("args")
                        .and_then(Value::as_array)
                        .and_then(|args| args.first())
                });
            let support = requested
                .and_then(Value::as_str)
                .map(|candidate| {
                    let direct = self.effective_capability(candidate);
                    // WeChat accepts the public short spelling (for example
                    // `wx.canIUse("request")`) as well as `wx.request`.
                    // Component capability paths contain dots and must remain
                    // opaque, so only retry a bare API name with the wx prefix.
                    if direct == CapabilitySupport::Unsupported
                        && !candidate.contains('.')
                        && candidate != "getCurrentPages"
                    {
                        self.effective_capability(&format!("wx.{candidate}"))
                    } else {
                        direct
                    }
                })
                .unwrap_or(CapabilitySupport::Unsupported);
            return Ok(vec![self.response(
                request,
                json!({
                    "ok": true,
                    "name": name,
                    "result": support != CapabilitySupport::Unsupported,
                    "support": support,
                }),
            )]);
        }
        let support = self.effective_capability(name);
        if support == CapabilitySupport::Unsupported {
            return Err(BridgeError::new(
                BridgeErrorCode::UnsupportedCapability,
                format!("{name} is unsupported on this session"),
            ));
        }
        if name == random_values::API {
            let result = self.random_values_api_result(
                payload,
                request.deadline_ns,
                request.cancel_token.as_deref(),
            )?;
            return Ok(vec![self.response(
                request,
                json!({"ok":true,"name":name,"result":result,"support":support}),
            )]);
        }
        if preview_chrome::APIS.contains(&name) || self.preview_handles(name) {
            return self.preview_bridge_call(request, name, payload, support);
        }
        if tab_bar::is_api(name) {
            let result = self.tab_bar_api_result(
                name,
                payload,
                request.deadline_ns,
                request.cancel_token.as_deref(),
            )?;
            return Ok(vec![self.response(
                request,
                json!({"ok":true,"name":name,"result":result,"support":support}),
            )]);
        }
        if is_storage_api(name) {
            return self.handle_storage_api(request, name, payload);
        }
        if is_timer_api(name) {
            return self.handle_timer_api(request, name, payload);
        }
        if is_selector_query_api(name) {
            return self.handle_selector_query(request, name, payload);
        }
        if is_navigation_api(name) {
            let mut messages = self.handle_navigation_api(request, name, payload)?;
            self.append_engine_effects(&mut messages)?;
            return Ok(messages);
        }
        if is_observer_api(name) {
            let result = self.observer_api_result(
                name,
                payload,
                request.deadline_ns,
                request.cancel_token.as_deref(),
            )?;
            return Ok(vec![self.response(
                request,
                json!({"ok":true,"name":name,"result":result}),
            )]);
        }
        if is_provider_api(name) || self.host_service_registered(name) {
            if name == "wx.pageScrollTo" {
                let result = self.page_scroll_to(
                    payload,
                    request.deadline_ns,
                    request.cancel_token.as_deref(),
                )?;
                let mut messages = vec![self.response(
                    request,
                    json!({"ok":true,"name":name,"result":result,"support":support}),
                )];
                self.append_scroll_notifications(&mut messages);
                self.append_engine_effects(&mut messages)?;
                return Ok(messages);
            }
            return self.handle_provider_api(request, name, payload);
        }
        Err(BridgeError::new(
            BridgeErrorCode::UnsupportedCapability,
            format!("{name} has no registered provider implementation"),
        ))
    }

    pub(super) fn handle_provider_api(
        &mut self,
        request: &BridgeEnvelope,
        name: &str,
        payload: &Map<String, Value>,
    ) -> Result<Vec<BridgeEnvelope>, BridgeError> {
        let plugin = PluginDescriptor::is_reserved_name(name);
        if !plugin {
            self.validate_host_service_call(name, payload)?;
        }
        let mut context = self.provider_context(payload, 60_000)?;
        context.deadline_ns = match (context.deadline_ns, request.deadline_ns) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        if request.cancel_token.is_some() {
            context.cancel_token = request.cancel_token.clone();
        }
        context.cancelled = context
            .cancel_token
            .as_deref()
            .is_some_and(|token| self.is_cancelled(token));
        let result = if matches!(name, "wx.getLaunchOptionsSync" | "wx.getEnterOptionsSync") {
            Ok(self.launch_options.clone())
        } else {
            let started = if plugin {
                self.start_plugin_call(name, payload, &context)?
            } else if name.ends_with("Sync") || name == "wx.canvas.draw" {
                let result = if name == "wx.canvas.draw" {
                    provider::validate_canvas_draw_payload(payload, &context)
                } else {
                    self.provider.call(name, payload, &context)
                };
                ProviderStart::Ready(result)
            } else {
                self.provider.start_call(name, payload, &context)
            };
            match started {
                ProviderStart::Ready(result) => result,
                ProviderStart::Pending => {
                    let call_id = self.queue_host_call(
                        name,
                        Value::Object(payload.clone()),
                        context,
                        async_host::CallTargetKind::Bridge {
                            request_id: request.request_id.clone(),
                            name: name.to_owned(),
                        },
                    )?;
                    return Ok(vec![self.response(
                        request,
                        json!({"ok":true,"pending":true,"callId":call_id,"name":name}),
                    )]);
                }
            }
        }
        .map_err(provider_bridge_error)?;
        let result = if name == "wx.canvas.draw" {
            let surface = self.commit_canvas_draw(payload)?;
            let mut result = result;
            if let Some(object) = result.as_object_mut() {
                object.insert("surface".into(), surface);
            }
            result
        } else {
            result
        };
        let provider_name = if name == "wx.canvas.draw" {
            "container-runtime"
        } else {
            self.provider.name()
        };
        Ok(vec![
            self.response(
                request,
                json!({
                    "ok": true,
                    "name": name,
                    "support": self.effective_capability(name),
                    "provider": provider_name,
                    "result": result,
                }),
            ),
            self.diagnostic(
                request,
                "debug",
                "provider API call completed",
                json!({"name": name, "provider": provider_name}),
            ),
        ])
    }

    /// Validate and replay one provider-facing `wx.canvas.draw` batch. The
    /// provider owns permissions and host-specific resource lookup; the
    /// renderer owns command semantics and surface lifetime. Keeping these
    /// boundaries separate ensures an accepted provider call cannot claim a
    /// successful draw when the Canvas service rejects a command. Offscreen
    /// drawing and snapshot reads never initialize a page renderer.
    pub(super) fn commit_canvas_draw(
        &mut self,
        payload: &Map<String, Value>,
    ) -> Result<Value, BridgeError> {
        let canvas_id = payload
            .get("canvasId")
            .or_else(|| payload.get("canvas_id"))
            .and_then(Value::as_str)
            .ok_or_else(|| BridgeError::invalid("wx.canvas.draw requires canvasId"))?;
        let fallback_size = self
            .skia_backend
            .renderer
            .canvas_snapshot(canvas_id)
            .map(|snapshot| (snapshot.width, snapshot.height));
        let frame_id = self
            .canvas_frame_sequence
            .max(self.view.last_frame_id.unwrap_or_default())
            .saturating_add(1);
        let frame = CanvasFrame::from_payload(payload, frame_id, fallback_size)
            .map_err(render_bridge_error)?;
        let command_count = frame.commands.len();
        let snapshot = self
            .skia_backend
            .renderer
            .commit_canvas(frame)
            .map_err(render_bridge_error)?;
        self.canvas_frame_sequence = snapshot.frame_id;
        Ok(json!({
            "frameId": snapshot.frame_id,
            "canvasId": canvas_id,
            "width": snapshot.width,
            "height": snapshot.height,
            "stride": snapshot.stride,
            "format": snapshot.format,
            "commands": command_count,
        }))
    }

    pub(super) fn handle_navigation_api(
        &mut self,
        request: &BridgeEnvelope,
        name: &str,
        payload: &Map<String, Value>,
    ) -> Result<Vec<BridgeEnvelope>, BridgeError> {
        if self.navigation_layout.enabled && navigation_layout::is_structural_navigation(name) {
            self.enqueue_navigation(
                request.clone(),
                name,
                payload.clone(),
                navigation_layout::NavigationCompletion::Bridge(request.clone()),
            )?;
            return Ok(vec![
                self.response(request, json!({"ok":true,"pending":true}))
            ]);
        }
        let result = self.navigation_result(request, name, payload, None)?;
        Ok(vec![self.response(request, result)])
    }

    pub(super) fn bind_navigation_event_channel(
        &mut self,
        engine_request_id: Option<u64>,
        page_id: PageId,
    ) -> Result<(), BridgeError> {
        let Some(request_id) = engine_request_id else {
            return Ok(());
        };
        #[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
        if self.engine_provider_available() && !self.loaded_modules.is_empty() {
            self.sync_current_pages()?;
            // The function handle was captured before guest evaluation. A
            // compatibility global replacement cannot redirect the binding.
            let bound = match self.config.engine {
                EngineKind::Quickjs => {
                    #[cfg(feature = "quickjs-native")]
                    {
                        self.quickjs_engine
                            .as_mut()
                            .ok_or_else(|| {
                                BridgeError::new(
                                    BridgeErrorCode::Engine,
                                    "QuickJS provider unavailable",
                                )
                            })?
                            .bind_event_channel(request_id, page_id.0)
                            .map_err(|error| {
                                engine_bridge_error(
                                    error.into_core_error(),
                                    BridgeErrorCode::Engine,
                                )
                            })?
                    }
                    #[cfg(not(feature = "quickjs-native"))]
                    {
                        return Err(BridgeError::new(
                            BridgeErrorCode::Engine,
                            "QuickJS provider unavailable",
                        ));
                    }
                }
                EngineKind::V8 => {
                    #[cfg(feature = "v8-native")]
                    {
                        self.v8_engine
                            .as_mut()
                            .ok_or_else(|| {
                                BridgeError::new(BridgeErrorCode::Engine, "V8 provider unavailable")
                            })?
                            .bind_event_channel(request_id, page_id.0)
                            .map_err(|error| {
                                BridgeError::new(BridgeErrorCode::Engine, error.to_string())
                            })?
                    }
                    #[cfg(not(feature = "v8-native"))]
                    {
                        return Err(BridgeError::new(
                            BridgeErrorCode::Engine,
                            "V8 provider unavailable",
                        ));
                    }
                }
            };
            if !bound {
                return Err(BridgeError::new(
                    BridgeErrorCode::Engine,
                    "navigation event channel is missing",
                ));
            }
        }
        #[cfg(not(any(feature = "quickjs-native", feature = "v8-native")))]
        let _ = (request_id, page_id);
        Ok(())
    }

    /// Bridge requests and engine pending calls must commit the same operation
    /// before reporting completion. Keep validation ahead of user lifecycle
    /// hooks, and publish the stack mirror before resolving JS callbacks.
    pub(super) fn navigation_result(
        &mut self,
        request: &BridgeEnvelope,
        name: &str,
        payload: &Map<String, Value>,
        engine_request_id: Option<u64>,
    ) -> Result<Value, BridgeError> {
        self.validate_navigation_admission(request, name)?;
        if navigation_layout::is_structural_navigation(name) {
            let prepared = self.prepare_route_transaction(
                name,
                payload,
                route_transaction::RouteOrigin::PublicApi,
            )?;
            self.navigation_result_prepared(request, name, engine_request_id, prepared)
        } else {
            self.with_route_notifications(|session| {
                session.navigation_result_in_route(request, name, payload, engine_request_id)
            })
        }
    }
}
