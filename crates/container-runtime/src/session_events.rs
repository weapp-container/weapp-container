use super::*;

impl Session {
    pub fn dispatch_batch(&mut self, batch: BridgeBatch) -> BridgeBatch {
        if batch.messages.iter().any(|message| {
            matches!(
                message.op.as_str(),
                op::VIEW_LIVE_ENABLE
                    | op::VIEW_LIVE_PREPARE
                    | op::VIEW_LIVE_PERMIT
                    | op::VIEW_LIVE_PRESENTED
                    | op::VIEW_LIVE_ABORT
                    | op::VIEW_LIVE_CONSUME
            )
        }) {
            return BridgeBatch::new(batch.messages.iter().map(|message|self.error_envelope(&BridgeError::protocol("live-document transactions require standalone owner turns; batch was not executed"),message.request_id.clone(),&message.op)).collect());
        }
        // Pure control messages remain usable after interruption and do not
        // need a realm lease. All executable requests share one outer limit.
        if self.engine_execution_is_faulted()
            || batch.messages.iter().all(|message| {
                matches!(message.op.as_str(), op::CANCEL | op::DIAGNOSTIC | op::ERROR)
            })
        {
            return self.dispatch_batch_within_turn(batch);
        }
        self.with_engine_batch_turn(
            None,
            |session| Ok(session.dispatch_batch_within_turn(batch)),
        )
        .unwrap_or_else(|error| self.host_turn_failure_batch(&error, String::new(), op::ERROR))
    }

    pub(super) fn dispatch_batch_within_turn(&mut self, batch: BridgeBatch) -> BridgeBatch {
        let mut output = Vec::new();
        for envelope in batch.messages {
            output.extend(self.dispatch(envelope).messages);
        }
        BridgeBatch::new(output)
    }

    /// Convenience adapter for FFI layers that expose a plain vector rather
    /// than the bridge crate's wrapper type.
    pub fn dispatch_messages(&mut self, envelope: BridgeEnvelope) -> Vec<BridgeEnvelope> {
        self.dispatch(envelope).messages
    }

    pub(super) fn response(&self, request: &BridgeEnvelope, payload: Value) -> BridgeEnvelope {
        BridgeEnvelope {
            protocol_version: self.protocol.to_string(),
            session_id: self.config.session_id.clone(),
            request_id: request.request_id.clone(),
            kind: EnvelopeKind::Response,
            op: request.op.clone(),
            cancel_token: None,
            deadline_ns: None,
            trace_id: request.trace_id.clone(),
            payload,
        }
    }

    pub(super) fn diagnostic(
        &self,
        request: &BridgeEnvelope,
        level: &str,
        message: impl Into<String>,
        data: Value,
    ) -> BridgeEnvelope {
        BridgeEnvelope {
            protocol_version: self.protocol.to_string(),
            session_id: self.config.session_id.clone(),
            request_id: String::new(),
            kind: EnvelopeKind::Event,
            op: op::DIAGNOSTIC.into(),
            cancel_token: None,
            deadline_ns: None,
            trace_id: request.trace_id.clone(),
            payload: json!({"level": level, "message": message.into(), "data": data}),
        }
    }

    pub(super) fn error_envelope(
        &self,
        error: &BridgeError,
        request_id: String,
        operation: &str,
    ) -> BridgeEnvelope {
        let mut error = error.clone();
        if error.request_id.is_none() && !request_id.is_empty() {
            error.request_id = Some(request_id.clone());
        }
        let mut payload = json!({"ok": false, "error": error});
        if self.engine_execution_is_faulted() {
            payload["requiresRestart"] = Value::Bool(true);
        }
        if operation == op::RENDER_COMMIT {
            // A render error returned through dispatch rejected the frame
            // before publication. Post-publication failures are diagnostics
            // emitted by handle_render_commit alongside its success response.
            payload["committed"] = json!(false);
        }
        BridgeEnvelope {
            protocol_version: self.protocol.to_string(),
            session_id: self.config.session_id.clone(),
            request_id,
            kind: EnvelopeKind::Response,
            op: operation.into(),
            cancel_token: None,
            deadline_ns: None,
            trace_id: None,
            payload,
        }
    }

    pub(super) fn handle_init(
        &mut self,
        request: &BridgeEnvelope,
    ) -> Result<Vec<BridgeEnvelope>, BridgeError> {
        let incoming_launch_options = if let Some(value) = request.payload.get("launchOptions") {
            if !value.is_object() {
                return Err(BridgeError::invalid(
                    "app.init launchOptions must be an object",
                ));
            }
            Some(value.clone())
        } else {
            None
        };
        if let Some(value) = request.payload.get("manifest") {
            let incoming: ContainerManifestV1 = serde_json::from_value(value.clone())
                .map_err(|e| BridgeError::new(BridgeErrorCode::InvalidManifest, e.to_string()))?;
            incoming
                .validate()
                .map_err(|e| BridgeError::new(BridgeErrorCode::InvalidManifest, e.to_string()))?;
            if incoming.integrity.root != self.manifest.integrity.root {
                return Err(BridgeError::new(
                    BridgeErrorCode::InvalidManifest,
                    "app.init manifest does not match the loaded session",
                ));
            }
        }
        // View scripts belong to a separate execution realm. Verify their
        // content-addressed sources and legacy WXML before any AppService
        // module can run; never submit WXS to the AppService module loader.
        if let Some(blobs) = request.payload.get("blobs") {
            let blobs = decode_render_blobs(Some(blobs))?;
            self.validate_view_resources(&blobs)?;
            self.render_blobs = Arc::new(blobs);
            self.render_resources_verified = true;
        } else {
            self.validate_view_resources(&self.render_blobs)?;
        }
        self.ensure_view_execution_supported()
            .map_err(|error| error.bridge_error())?;
        if self.view_execution.borrow().is_available() {
            let budget = self.view_execution_budget();
            #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
            let started = std::time::Instant::now();
            #[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
            let started = web_time::Instant::now();
            let mut view = self.view_execution.borrow_mut();
            view.prepare_verified_modules(&self.manifest, &self.render_blobs, &budget)?;
            if self.manifest.view_compilation.is_some() || self.manifest.modern_view.is_some() {
                // Validate the complete executable/document registry before
                // AppService modules or launch hooks run. An empty frontier
                // compiles expressions but never instantiates WXS scopes.
                let templates = self
                    .manifest
                    .templates
                    .iter()
                    .map(|template| {
                        let bytes = lookup_render_blob(&self.render_blobs, &template.wxml_ast)?;
                        let hash = template.wxml_ast.strip_prefix("sha256:").unwrap();
                        if container_ir::hex_digest(bytes) != hash {
                            return Err(BridgeError::new(
                                BridgeErrorCode::Render,
                                format!("template {} SHA-256 mismatch", template.id),
                            ));
                        }
                        let ast = decode_wxml(bytes).map_err(|error| {
                            BridgeError::new(BridgeErrorCode::Render, error.to_string())
                        })?;
                        Ok((template.id.clone(), ast))
                    })
                    .collect::<Result<BTreeMap<_, _>, BridgeError>>()?;
                view.render_documents(
                    &self.manifest,
                    &templates,
                    &[],
                    &view_execution::remaining_budget(started, &budget)?,
                )?;
            }
        }
        if let Some(value) = incoming_launch_options {
            self.launch_options = value;
        }
        // Install the negotiated capability map and synchronous provider
        // snapshot before evaluating any app module. Generated bundles are
        // allowed to call getSystemInfoSync at module scope, so doing this
        // only after module loading would expose an observable race.
        self.prepare_engine_environment()?;
        #[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
        self.install_host_services_bridge()?;
        #[cfg(any(feature = "v8-native", all(feature = "quickjs-native", target_os = "macos")))]
        {
            self.install_package_wasm_assets()?;
            self.install_package_worker_assets()?;
        }
        if self.manifest.is_game() && self.engine_provider_available() {
            self.call_engine(
                CallTarget::Global {
                    name: "__container_enable_game_runtime".into(),
                },
                vec![
                    json!(self.config.host.window_width),
                    json!(self.config.host.window_height),
                ],
            )?;
        }
        // A host may include the content-addressed module bytes in the
        // handshake.  This keeps app startup a single batch boundary while
        // retaining the explicit `module.load` operation for lazy loading.
        if let Some(modules) = request.payload.get("modules") {
            self.load_modules_value(modules)?;
        }
        if !self.pending_initialization_roots.is_empty() {
            return Err(BridgeError::new(
                BridgeErrorCode::ModuleLoad,
                format!(
                    "app.init requires an explicit module retry to complete eager roots: {}",
                    self.pending_initialization_roots
                        .iter()
                        .cloned()
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            ));
        }
        // A failed module evaluation leaves its verified factory available
        // for retry. Omitting the module batch must not turn those unevaluated
        // route factories into an initialized application.
        self.resolve_loaded_page_modules()?;
        if self.manifest.is_game() && self.engine_provider_available() {
            self.call_engine(
                CallTarget::Global {
                    name: "__container_flush_game_canvas".into(),
                },
                Vec::new(),
            )?;
        }
        self.initialized = true;
        self.prepare_engine_environment()?;
        let mut app_launch_result = Value::Null;
        // Generated mini-program bundles register App(...) while app.js is
        // evaluated.  When a real engine and the entry module are available,
        // dispatch the standard onLaunch hook through the same batch engine
        // boundary used by module.call.  Headless/protocol sessions keep the
        // old handshake semantics and simply report no hook invocation.
        if !self.manifest.is_game()
            && !self.app_launch_invoked
            && self.engine_provider_available()
            && self.entry_module_evaluated()
        {
            let launch_options = self.launch_options.clone();
            match self.call_engine(
                CallTarget::Global {
                    name: "__container_invoke_app".into(),
                },
                vec![json!("onLaunch"), json!([launch_options])],
            ) {
                Ok(values) => {
                    app_launch_result = values.into_iter().next().unwrap_or(Value::Null);
                    self.app_launch_invoked = true;
                }
                Err(error) => {
                    return Err(BridgeError::new(
                        BridgeErrorCode::Engine,
                        format!("App.onLaunch failed: {error}"),
                    ));
                }
            }
        }
        let registration = if self.engine_provider_available() && self.entry_module_evaluated() {
            self.call_engine(
                CallTarget::Global {
                    name: "__container_registration_snapshot".into(),
                },
                Vec::new(),
            )
            .ok()
            .and_then(|values| values.into_iter().next())
            .unwrap_or(Value::Null)
        } else {
            Value::Null
        };
        let response = self.response(
            request,
            json!({
                "ok": true,
                "sessionId": self.config.session_id,
                "protocolVersion": self.protocol.to_string(),
                "engine": self.config.engine,
                "engineProviderAvailable": self.engine_provider_available(),
                "loadedModules": self.loaded_modules.len(),
                "appLaunchInvoked": self.app_launch_invoked,
                "appLaunchResult": app_launch_result,
                "registration": registration,
                "host": self.config.host,
                "manifest": {"schemaVersion": self.manifest.schema_version, "integrity": self.manifest.integrity.root},
                "capabilities": self.effective_capabilities(),
            }),
        );
        let diagnostic = self.diagnostic(
            request,
            "info",
            "session initialized",
            json!({"engine": self.config.engine, "engineProviderAvailable": self.engine_provider_available(), "host": self.config.host.kind}),
        );
        let mut messages = vec![response, diagnostic];
        self.append_engine_effects(&mut messages)?;
        Ok(messages)
    }

    pub(super) fn entry_module_evaluated(&self) -> bool {
        let entry = self.manifest.app.entry_module.trim();
        self.loaded_modules.iter().any(|(id, module)| {
            module.evaluated
                && (id == entry
                    || id == &format!("module:{entry}")
                    || id.strip_prefix("module:") == Some(entry))
        })
    }

    pub(super) fn game_event_api(event_type: &str) -> Option<&'static str> {
        Some(match event_type {
            "touchstart" => "wx.onTouchStart",
            "touchmove" => "wx.onTouchMove",
            "touchend" => "wx.onTouchEnd",
            "touchcancel" => "wx.onTouchCancel",
            "show" => "wx.onShow",
            "hide" => "wx.onHide",
            "audiointerruptionbegin" => "wx.onAudioInterruptionBegin",
            "audiointerruptionend" => "wx.onAudioInterruptionEnd",
            "memorywarning" => "wx.onMemoryWarning",
            "devicemotionchange" => "wx.onDeviceMotionChange",
            "accelerometerchange" => "wx.onAccelerometerChange",
            "keyboardheightchange" => "wx.onKeyboardHeightChange",
            "keydown" => "wx.onKeyDown",
            "keyup" => "wx.onKeyUp",
            "resize" => "wx.onWindowResize",
            _ => return None,
        })
    }

    pub(super) fn validate_game_event_payload(
        event_type: &str,
        event: &Map<String, Value>,
        legacy_touch: bool,
    ) -> Result<(), BridgeError> {
        let allowed = match event_type {
            "touchstart" | "touchmove" | "touchend" | "touchcancel" => {
                &["type", "touches", "changedTouches", "timestampMs"][..]
            }
            "show" => &["type", "options", "timestampMs"][..],
            "hide" => &["type", "timestampMs"][..],
            "audiointerruptionbegin" | "audiointerruptionend" => &["type", "timestampMs"][..],
            "memorywarning" => &["type", "level", "usedBytes", "timestampMs"][..],
            "devicemotionchange" => {
                &["type", "alpha", "beta", "gamma", "interval", "timestampMs"][..]
            }
            "accelerometerchange" => &["type", "x", "y", "z", "timestampMs"][..],
            "keyboardheightchange" => &["type", "height", "duration", "timestampMs"][..],
            "keydown" | "keyup" => &[
                "type",
                "key",
                "code",
                "altKey",
                "ctrlKey",
                "metaKey",
                "shiftKey",
                "repeat",
                "timestampMs",
            ][..],
            "resize" => &["type", "size", "deviceOrientation", "timestampMs"][..],
            _ => return Err(BridgeError::invalid("unsupported game event type")),
        };
        if !legacy_touch && event.keys().any(|key| !allowed.contains(&key.as_str())) {
            return Err(BridgeError::invalid(format!(
                "game.event {event_type} contains an unknown field"
            )));
        }
        if let Some(timestamp) = event.get("timestampMs") {
            let value = timestamp.as_f64().ok_or_else(|| {
                BridgeError::invalid("game.event timestampMs must be a finite non-negative number")
            })?;
            if !value.is_finite() || value < 0.0 {
                return Err(BridgeError::invalid(
                    "game.event timestampMs must be a finite non-negative number",
                ));
            }
        }
        let finite = |key: &str, minimum: f64, maximum: f64| -> Result<f64, BridgeError> {
            let value = event.get(key).and_then(Value::as_f64).ok_or_else(|| {
                BridgeError::invalid(format!("game.event {event_type} requires numeric {key}"))
            })?;
            if !value.is_finite() || value < minimum || value > maximum {
                return Err(BridgeError::invalid(format!(
                    "game.event {event_type} {key} is outside the supported range"
                )));
            }
            Ok(value)
        };
        let optional_finite = |key: &str, minimum: f64, maximum: f64| -> Result<(), BridgeError> {
            if event.contains_key(key) {
                finite(key, minimum, maximum)?;
            }
            Ok(())
        };
        match event_type {
            "touchstart" | "touchmove" | "touchend" | "touchcancel" => {
                for key in ["touches", "changedTouches"] {
                    let values = event.get(key).and_then(Value::as_array).ok_or_else(|| {
                        BridgeError::invalid(format!("game.event {key} must be an array"))
                    })?;
                    if values.len() > 32 || values.iter().any(|touch| !touch.is_object()) {
                        return Err(BridgeError::invalid(format!(
                            "game.event {key} must contain at most 32 touch objects"
                        )));
                    }
                    if !legacy_touch {
                        for touch in values {
                            let point = touch.as_object().expect("object checked above");
                            if point.keys().any(|name| {
                                !["identifier", "x", "y", "pageX", "pageY"].contains(&name.as_str())
                            }) {
                                return Err(BridgeError::invalid(
                                    "game.event touch point contains an unknown field",
                                ));
                            }
                            if point.get("identifier").and_then(Value::as_u64).is_none() {
                                return Err(BridgeError::invalid(
                                    "game.event touch point requires a non-negative identifier",
                                ));
                            }
                            for coordinate in ["x", "y", "pageX", "pageY"] {
                                let value = point
                                    .get(coordinate)
                                    .and_then(Value::as_f64)
                                    .ok_or_else(|| {
                                        BridgeError::invalid(format!(
                                            "game.event touch point requires numeric {coordinate}"
                                        ))
                                    })?;
                                if !value.is_finite() || value.abs() > 1_000_000.0 {
                                    return Err(BridgeError::invalid(
                                        "game.event touch coordinates must be finite and bounded",
                                    ));
                                }
                            }
                        }
                    }
                }
            }
            "keydown" | "keyup" => {
                let key = event.get("key").and_then(Value::as_str).ok_or_else(|| {
                    BridgeError::invalid(format!("game.event {event_type} requires key"))
                })?;
                if key.is_empty() || key.len() > 128 {
                    return Err(BridgeError::invalid(
                        "game.event keyboard key must contain 1 to 128 bytes",
                    ));
                }
                if let Some(code) = event.get("code") {
                    if !code
                        .as_str()
                        .is_some_and(|value| !value.is_empty() && value.len() <= 128)
                    {
                        return Err(BridgeError::invalid(
                            "game.event keyboard code must contain 1 to 128 bytes",
                        ));
                    }
                }
                for modifier in ["altKey", "ctrlKey", "metaKey", "shiftKey", "repeat"] {
                    if event.get(modifier).is_some_and(|value| !value.is_boolean()) {
                        return Err(BridgeError::invalid(format!(
                            "game.event keyboard {modifier} must be boolean"
                        )));
                    }
                }
            }
            "devicemotionchange" => {
                for axis in ["alpha", "beta", "gamma"] {
                    finite(axis, -1_000_000.0, 1_000_000.0)?;
                }
                optional_finite("interval", 0.0, 60_000.0)?;
            }
            "accelerometerchange" => {
                for axis in ["x", "y", "z"] {
                    finite(axis, -1_000.0, 1_000.0)?;
                }
            }
            "keyboardheightchange" => {
                finite("height", 0.0, 16_384.0)?;
                optional_finite("duration", 0.0, 60_000.0)?;
            }
            "memorywarning" => {
                if let Some(level) = event.get("level") {
                    if !matches!(level.as_str(), Some("moderate" | "critical")) {
                        return Err(BridgeError::invalid(
                            "game.event memorywarning level must be moderate or critical",
                        ));
                    }
                }
                if event
                    .get("usedBytes")
                    .is_some_and(|value| value.as_u64().is_none())
                {
                    return Err(BridgeError::invalid(
                        "game.event memorywarning usedBytes must be a non-negative integer",
                    ));
                }
            }
            "resize" => {
                let size = event
                    .get("size")
                    .and_then(Value::as_object)
                    .ok_or_else(|| {
                        BridgeError::invalid("game.event resize requires a size object")
                    })?;
                if size
                    .keys()
                    .any(|key| !["windowWidth", "windowHeight"].contains(&key.as_str()))
                {
                    return Err(BridgeError::invalid(
                        "game.event resize size contains an unknown field",
                    ));
                }
                for key in ["windowWidth", "windowHeight"] {
                    let value = size.get(key).and_then(Value::as_f64).ok_or_else(|| {
                        BridgeError::invalid(format!("game.event resize requires {key}"))
                    })?;
                    if !value.is_finite() || value <= 0.0 || value > 16_384.0 {
                        return Err(BridgeError::invalid(
                            "game.event resize dimensions must be finite values in (0, 16384]",
                        ));
                    }
                }
                if event
                    .get("deviceOrientation")
                    .is_some_and(|value| !matches!(value.as_str(), Some("portrait" | "landscape")))
                {
                    return Err(BridgeError::invalid(
                        "game.event deviceOrientation must be portrait or landscape",
                    ));
                }
            }
            "show" if event.get("options").is_some_and(|value| !value.is_object()) => {
                return Err(BridgeError::invalid(
                    "game.event show options must be an object",
                ));
            }
            _ => {}
        }
        Ok(())
    }

    pub(super) fn dispatch_game_event(
        &mut self,
        request: &BridgeEnvelope,
        event: &Map<String, Value>,
    ) -> Result<(String, usize), BridgeError> {
        let event_type = event
            .get("type")
            .and_then(Value::as_str)
            .ok_or_else(|| BridgeError::invalid("game.event requires type"))?;
        let api_name = Self::game_event_api(event_type).ok_or_else(|| {
            BridgeError::invalid(format!("game.event type {event_type} is unsupported"))
        })?;
        let legacy_touch = request.op == op::GAME_TOUCH;
        if legacy_touch && !event_type.starts_with("touch") {
            return Err(BridgeError::invalid(
                "game.touch only supports touch events; use game.event",
            ));
        }
        Self::validate_game_event_payload(event_type, event, legacy_touch)?;
        if self.effective_capability(api_name) == CapabilitySupport::Unsupported {
            return Err(BridgeError::new(
                BridgeErrorCode::UnsupportedCapability,
                format!("{api_name} is unsupported on this session"),
            ));
        }
        let listeners = if self.engine_provider_available() {
            self.call_engine(
                CallTarget::Global {
                    name: "__container_dispatch_game_event".into(),
                },
                vec![Value::Object(event.clone())],
            )?
            .first()
            .and_then(Value::as_u64)
            .unwrap_or_default() as usize
        } else {
            0
        };
        Ok((event_type.to_owned(), listeners))
    }

    pub(super) fn handle_game_event(
        &mut self,
        request: &BridgeEnvelope,
    ) -> Result<Vec<BridgeEnvelope>, BridgeError> {
        self.ensure_initialized()?;
        if !self.manifest.is_game() {
            return Err(BridgeError::new(
                BridgeErrorCode::UnsupportedCapability,
                "game events require a schema-v4 mini-game manifest",
            ));
        }
        let event = object_payload(&request.payload)?;
        let (event_type, listeners) = self.dispatch_game_event(request, event)?;
        let touch = matches!(
            event_type.as_str(),
            "touchstart" | "touchmove" | "touchend" | "touchcancel"
        );
        let mut messages = vec![
            self.response(
                request,
                json!({"ok": true, "type": event_type, "listeners": listeners}),
            ),
            self.diagnostic(
                request,
                "debug",
                if touch {
                    "mini-game touch event consumed"
                } else {
                    "mini-game event consumed"
                },
                json!({"type": event_type, "operation": request.op}),
            ),
        ];
        self.append_engine_effects(&mut messages)?;
        Ok(messages)
    }

    pub(super) fn page_registration_index(&self, path: &str) -> usize {
        if let Some(index) = self.page_module_indices.get(path) {
            return *index;
        }
        self.manifest
            .routes
            .iter()
            .position(|route| route.path == path)
            .unwrap_or_else(|| self.app_service.pages().len().saturating_sub(1))
    }

    pub(super) fn bind_page_registration(&mut self, path: &str, id: PageId) {
        let index = self.page_registration_index(path);
        self.page_registration_ids.insert(id, index);
        self.page_bindings.insert(index, id);
    }

    pub(super) fn page_registration_index_for_id(&self, path: &str, id: PageId) -> usize {
        self.page_registration_ids
            .get(&id)
            .copied()
            .unwrap_or_else(|| self.page_registration_index(path))
    }

    #[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
    pub(super) fn page_id_for_registration(&self, index: usize) -> Option<PageId> {
        self.page_bindings.get(&index).copied()
    }

    pub(super) fn unbind_page(&mut self, id: PageId) -> Result<(), BridgeError> {
        self.animation_writes.retire_page(id.0);
        self.animation_bindings.retire_page(id.0);
        self.animation_playback.retire_page(id.0);
        self.pending_native_animations = None;
        let contacts = self.cancel_browser_contacts_for_page(id, "page-unbound");
        self.invalidate_browser_page(id);
        contacts?;
        self.scrolling.release_page(id);
        self.preview_chrome.release_page(id);
        self.observers.borrow_mut().release_page(id);
        self.component_visible_pages.remove(&id);
        self.dispose_page_components(id)?;
        self.page_initial_data.remove(&id);
        let index = self.page_registration_ids.remove(&id);
        let Some(index) = index else {
            self.page_bindings.retain(|_, bound| *bound != id);
            return Ok(());
        };
        if self.page_bindings.get(&index) != Some(&id) {
            return Ok(());
        }
        // If another instance of the same route remains on the stack, keep
        // that instance as the registration fallback for legacy bridge calls
        // that only carry a registration index. Prefer the visible stack and
        // then a cached tab, preserving the most recently pushed duplicate.
        let replacement = self
            .app_service
            .pages()
            .iter()
            .rev()
            .find(|page| self.page_registration_ids.get(&page.id) == Some(&index))
            .map(|page| page.id)
            .or_else(|| {
                self.cached_tabs
                    .values()
                    .rev()
                    .find(|page| self.page_registration_ids.get(&page.id) == Some(&index))
                    .map(|page| page.id)
            });
        if let Some(replacement) = replacement {
            self.page_bindings.insert(index, replacement);
        } else {
            self.page_bindings.remove(&index);
        }
        Ok(())
    }

    pub(super) fn is_tab_route(&self, path: &str) -> bool {
        self.manifest
            .routes
            .iter()
            .any(|route| route.path == path && route.kind == container_ir::RouteKind::Tab)
    }

    /// Switch the visible root to a tab page while preserving tab instances.
    /// Non-tab pages are disposed from the top of the stack; the tab root is
    /// hidden and moved to `cached_tabs`, retaining its data and page id.
    /// Returning the hook values lets both the bridge API path and native
    /// engine effect path expose one identical lifecycle result.
    pub(super) fn switch_tab_page(
        &mut self,
        path: &str,
        query: Option<&Value>,
    ) -> Result<(PageId, Value), BridgeError> {
        let previous = self.app_service.pages().iter().cloned().collect::<Vec<_>>();
        let current_id = previous.last().map(|page| page.id);
        let mut on_unload = Vec::new();
        let mut on_hide = Vec::new();
        // A page stack normally contains one tab root followed by zero or
        // more non-tab pages. Walking from the top mirrors WeChat's teardown
        // order when switchTab closes a nested page stack.
        for page in previous.iter().rev() {
            if self.is_tab_route(&page.path) {
                // A tab root beneath a pushed page is already hidden by the
                // preceding navigateTo. Only the currently visible tab gets
                // another onHide notification during switchTab.
                if current_id == Some(page.id) {
                    on_hide.push(self.invoke_page_hook_for_id(page.id, "onHide", Vec::new())?);
                }
            } else {
                on_unload.push(self.invoke_page_hook_for_id(page.id, "onUnload", Vec::new())?);
            }
        }

        let active = self.app_service.pages_mut().take_all();
        let mut target = None;
        for page in active {
            if page.path == path && self.is_tab_route(&page.path) {
                target = Some(page);
            } else if self.is_tab_route(&page.path) {
                // Keep a hidden tab registration alive for future switchTab.
                self.cached_tabs.insert(page.path.clone(), page);
            } else {
                self.unbind_page(page.id)?;
            }
        }
        if target.is_none() {
            target = self.cached_tabs.remove(path);
        } else {
            // An active target shadows an older cache entry left by a host
            // restart; retaining only the current PageEntry avoids ambiguity.
            self.cached_tabs.remove(path);
        }

        let (id, on_load, on_show, on_ready) = if let Some(entry) = target {
            let id = entry.id;
            self.app_service.pages_mut().activate_entry(entry);
            self.bind_page_registration(path, id);
            self.commit_navigation_geometry()?;
            let on_show = self.invoke_page_hook_for_id(id, "onShow", Vec::new())?;
            (id, Value::Null, on_show, Value::Null)
        } else {
            let id = self
                .app_service
                .push_page(path)
                .map_err(|error| runtime_error(error, BridgeErrorCode::InvalidRequest))?;
            self.bind_page_registration(path, id);
            set_query(&mut self.app_service, id, query)?;
            self.commit_navigation_geometry()?;
            let query_value = self.page_query_value(id);
            let on_load = self.invoke_page_hook_for_id(id, "onLoad", vec![query_value])?;
            let on_show = self.invoke_page_hook_for_id(id, "onShow", Vec::new())?;
            let on_ready = self.invoke_page_hook_for_id(id, "onReady", Vec::new())?;
            (id, on_load, on_show, on_ready)
        };
        Ok((
            id,
            json!({
                "onUnload": Value::Array(on_unload),
                "onHide": Value::Array(on_hide),
                "onLoad": on_load,
                "onShow": on_show,
                "onReady": on_ready,
            }),
        ))
    }

    pub(super) fn page_query_value(&self, id: PageId) -> Value {
        self.app_service
            .pages()
            .get(id)
            .map(|page| {
                page.query
                    .iter()
                    .map(|(key, value)| (key.clone(), Value::String(value.clone())))
                    .collect::<Map<String, Value>>()
            })
            .map(Value::Object)
            .unwrap_or_else(|| json!({}))
    }

    /// Both navigation entrypoints release every page owned by reLaunch.
    /// Keep the established active-stack hook order, then release hidden
    /// cached tabs exactly once before their registration metadata is cleared.
    pub(super) fn unload_all_pages(&mut self) -> Result<(), BridgeError> {
        let active = self.app_service.pages().iter().cloned().collect::<Vec<_>>();
        let cached = self
            .cached_tabs
            .values()
            .filter(|page| !active.iter().any(|entry| entry.id == page.id))
            .cloned()
            .collect::<Vec<_>>();
        for page in active.iter().rev().chain(cached.iter()) {
            self.invoke_page_hook_for_id(page.id, "onUnload", Vec::new())?;
        }
        // Also release a graph retained by an earlier failed navigation. The
        // normal concrete onUnload path already disposed its own graph.
        for page in self.component_pages.keys().copied().collect::<Vec<_>>() {
            self.dispose_page_components(page)?;
        }
        self.app_service.pages_mut().clear();
        self.page_bindings.clear();
        self.page_registration_ids.clear();
        self.page_initial_data.clear();
        self.cached_tabs.clear();
        self.preview_chrome = Default::default();
        self.component_visible_pages.clear();
        Ok(())
    }

    pub(super) fn invoke_page_hook(
        &mut self,
        index: usize,
        name: &str,
        args: ValueBatch,
    ) -> Result<Value, BridgeError> {
        if !self.engine_provider_available() || self.loaded_modules.is_empty() {
            return Ok(Value::Null);
        }
        self.sync_current_pages()?;
        let values = self.call_engine(
            CallTarget::Global {
                name: "__container_invoke_page".into(),
            },
            vec![json!(index), json!(name), Value::Array(args)],
        )?;
        Ok(values.into_iter().next().unwrap_or(Value::Null))
    }

    /// Invoke a lifecycle hook on a concrete page instance.  Registration
    /// indices identify a `Page({...})` definition, but the same route can be
    /// pushed repeatedly and each stack entry must retain its own `data`,
    /// `options`, identity and pending `setData` effects.
    pub(super) fn invoke_page_hook_for_id(
        &mut self,
        id: PageId,
        name: &str,
        args: ValueBatch,
    ) -> Result<Value, BridgeError> {
        if matches!(name, "onHide" | "onUnload") {
            self.preview_chrome.hide_page(id);
            #[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
            self.retire_native_queries(Some(id), "native selector page was hidden or unloaded");
            let contacts = self.cancel_touches_for_page(id, name);
            self.invalidate_browser_page(id);
            contacts?;
        }
        if !self.engine_provider_available() || self.loaded_modules.is_empty() {
            return Ok(Value::Null);
        }
        let index = self
            .app_service
            .pages()
            .get(id)
            .map(|page| self.page_registration_index_for_id(&page.path, id))
            .or_else(|| {
                self.cached_tabs
                    .values()
                    .find(|page| page.id == id)
                    .map(|page| self.page_registration_index_for_id(&page.path, id))
            })
            .unwrap_or(0);
        self.invoke_page_hook_for_id_with_index(id, index, name, args)
    }

    pub(super) fn invoke_page_hook_for_id_with_index(
        &mut self,
        id: PageId,
        index: usize,
        name: &str,
        args: ValueBatch,
    ) -> Result<Value, BridgeError> {
        if matches!(name, "onHide" | "onUnload") {
            self.preview_chrome.hide_page(id);
            #[cfg(feature = "conformance-observation")]
            self.conformance_guests.retire_activation();
            #[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
            self.retire_native_queries(Some(id), "native selector page was hidden or unloaded");
            let contacts = self.cancel_touches_for_page(id, name);
            self.invalidate_browser_page(id);
            contacts?;
        }
        if !self.engine_provider_available() || self.loaded_modules.is_empty() {
            return Ok(Value::Null);
        }
        if matches!(name, "onLoad" | "onShow" | "onHide" | "onUnload") {
            // Renderer overrides may change as navigation activates a page.
            // Refresh the synchronous JS facade before its lifecycle hooks.
            self.sync_engine_capabilities()?;
        }
        self.sync_current_pages()?;
        if name == "onLoad" {
            self.prepare_page_components(id)?;
        }
        if name == "onReady" && self.defer_component_page_ready(id, index) {
            return Ok(Value::Null);
        }
        let unload_notification = if name == "onUnload" {
            self.before_page_unload(id)?
        } else {
            None
        };
        let hook_result = self.call_engine(
            CallTarget::Global {
                name: "__container_invoke_page_instance".into(),
            },
            vec![json!(id.0), json!(index), json!(name), Value::Array(args)],
        );
        let visibility_result = if name == "onShow" {
            // The stack already owns this page. Preserve that committed
            // visibility even if its onShow throws. A background navigation
            // still waits for App show before notifying its components.
            let visible = !matches!(
                self.app_service.lifecycle().state(),
                container_core::LifecycleState::Background
                    | container_core::LifecycleState::Destroyed
            );
            self.set_component_page_visibility(id, visible)
        } else {
            Ok(())
        };
        // Cleanup belongs to the committed transition, even when user code
        // throws. Keep the original hook error while finishing retirement.
        let cleanup_result = match name {
            "onHide" => self.set_component_page_visibility(id, false),
            "onUnload" => {
                self.component_visible_pages.remove(&id);
                // Some navigation paths unbind before this hook, others
                // unload then replace the stack. Disposal is idempotent and
                // closes the latter path without moving existing hooks.
                self.dispose_page_components(id)
            }
            _ => Ok(()),
        };
        let notification_result = if name == "onUnload" && cleanup_result.is_ok() {
            self.after_page_unload(unload_notification)
        } else {
            Ok(())
        };
        let values = hook_result?;
        visibility_result?;
        cleanup_result?;
        notification_result?;
        Ok(values.into_iter().next().unwrap_or(Value::Null))
    }

    /// 仅在 App 初始化阶段把经过大小与摘要校验的包内 `.wasm` 资产注入原生引擎。
    #[cfg(any(
        feature = "v8-native",
        all(feature = "quickjs-native", target_os = "macos")
    ))]
    fn install_package_wasm_assets(&self) -> Result<(), BridgeError> {
        #[cfg(all(feature = "quickjs-native", target_os = "macos"))]
        let quickjs = self.quickjs_engine.as_ref();
        let active = match self.config.engine {
            #[cfg(all(feature = "quickjs-native", target_os = "macos"))]
            EngineKind::Quickjs => quickjs.is_some() && (self.declared_workers_dir()?.is_some()
                || (cfg!(feature = "native-webgl") && std::env::var_os("WEAPP_CONTAINER_NATIVE_WASM").as_deref()
                    == Some(std::ffi::OsStr::new("1")))),
            #[cfg(not(all(feature = "quickjs-native", target_os = "macos")))]
            EngineKind::Quickjs => false,
            #[cfg(feature = "v8-native")]
            EngineKind::V8 => self.v8_engine.is_some(),
            #[cfg(not(feature = "v8-native"))]
            EngineKind::V8 => false,
        };
        if !active {
            return Ok(());
        }

        let mut modules = BTreeMap::new();
        let mut total = 0usize;
        for asset in self
            .manifest
            .assets
            .iter()
            .filter(|a| a.path.ends_with(".wasm"))
        {
            let bytes =
                lookup_render_blob(&self.render_blobs, &format!("sha256:{}", asset.sha256))?;
            total += bytes.len();
            if bytes.len() > 4 * 1024 * 1024
                || total > 16 * 1024 * 1024
                || bytes.len() as u64 != asset.size
                || container_ir::hex_digest(bytes) != asset.sha256
            {
                return Err(BridgeError::invalid("invalid package WASM size or digest"));
            }
            modules.insert(asset.path.clone(), bytes.to_vec());
        }

        #[cfg(all(feature = "quickjs-native", target_os = "macos"))]
        if let Some(engine) = quickjs {
            engine.set_wasm_assets(modules);
            return Ok(());
        }
        #[cfg(feature = "v8-native")]
        if let Some(engine) = &self.v8_engine {
            engine.set_wasm_assets(modules);
        }
        Ok(())
    }

    /// 解析 `app.json` 中声明的 `workers` 相对目录（未声明返回 `Ok(None)`）。
    pub(super) fn declared_workers_dir(&self) -> Result<Option<String>, BridgeError> {
        let app_json_id = format!("module:{}", self.manifest.app.app_json);
        let Some(app_json_mod) = self.manifest.modules.iter().find(|m| m.id == app_json_id) else {
            return Ok(None);
        };
        let Ok(app_json_bytes) =
            lookup_render_blob(&self.render_blobs, &format!("sha256:{}", app_json_mod.sha256))
        else {
            return Ok(None);
        };
        if container_ir::hex_digest(app_json_bytes) != app_json_mod.sha256 {
            return Err(BridgeError::invalid("invalid app.json digest"));
        }
        let Ok(app_json) = serde_json::from_slice::<Value>(app_json_bytes) else {
            return Ok(None);
        };
        let raw_dir = match app_json.get("workers") {
            Some(Value::String(s)) => Some(s.as_str()),
            Some(Value::Object(obj)) => obj.get("path").and_then(Value::as_str),
            _ => None,
        };
        let Some(raw_dir) = raw_dir else {
            return Ok(None);
        };
        let workers_dir = raw_dir.trim().trim_end_matches('/');
        if workers_dir.is_empty()
            || workers_dir.starts_with('/')
            || workers_dir.contains("..")
            || workers_dir.contains('\\')
            || workers_dir.contains('\0')
            || workers_dir.contains("://")
        {
            return Err(BridgeError::invalid("invalid app.json workers directory"));
        }
        Ok(Some(workers_dir.to_owned()))
    }

    /// App 初始化时，仅把已声明目录下通过大小、路径和摘要校验的脚本交给当前引擎。
    #[cfg(any(
        feature = "v8-native",
        all(feature = "quickjs-native", target_os = "macos")
    ))]
    fn install_package_worker_assets(&self) -> Result<(), BridgeError> {
        let install = |directory, scripts| {
            #[cfg(all(feature = "quickjs-native", target_os = "macos"))]
            if let Some(engine) = &self.quickjs_engine {
                engine.set_worker_scripts(directory, scripts);
                #[cfg(feature = "v8-native")]
                return;
            }
            #[cfg(feature = "v8-native")]
            if let Some(engine) = &self.v8_engine {
                engine.set_worker_scripts(directory, scripts);
            }
        };
        let Some(workers_dir) = self.declared_workers_dir()? else {
            install(None, BTreeMap::new());
            return Ok(());
        };
        let prefix = format!("{workers_dir}/");
        let mut scripts = BTreeMap::new();
        let mut total = 0usize;
        for module in &self.manifest.modules {
            let Some(path) = module.id.strip_prefix("module:") else {
                continue;
            };
            if !path.starts_with(&prefix) || !path.ends_with(".js") || path.contains("..") {
                continue;
            }
            let bytes =
                lookup_render_blob(&self.render_blobs, &format!("sha256:{}", module.sha256))?;
            total += bytes.len();
            if bytes.len() > 4 * 1024 * 1024
                || total > 16 * 1024 * 1024
                || container_ir::hex_digest(bytes) != module.sha256
            {
                return Err(BridgeError::invalid(
                    "invalid package worker script size or digest",
                ));
            }
            let source = std::str::from_utf8(bytes)
                .map_err(|_| BridgeError::invalid("worker script must be valid UTF-8"))?;
            scripts.insert(path.to_owned(), source.to_owned());
        }
        for asset in &self.manifest.assets {
            let path = asset.path.as_str();
            if !path.starts_with(&prefix)
                || !path.ends_with(".js")
                || path.contains("..")
                || scripts.contains_key(path)
            {
                continue;
            }
            let bytes =
                lookup_render_blob(&self.render_blobs, &format!("sha256:{}", asset.sha256))?;
            total += bytes.len();
            if bytes.len() > 4 * 1024 * 1024
                || total > 16 * 1024 * 1024
                || bytes.len() as u64 != asset.size
                || container_ir::hex_digest(bytes) != asset.sha256
            {
                return Err(BridgeError::invalid(
                    "invalid package worker asset size or digest",
                ));
            }
            let source = std::str::from_utf8(bytes)
                .map_err(|_| BridgeError::invalid("worker script must be valid UTF-8"))?;
            scripts.insert(path.to_owned(), source.to_owned());
        }
        install(Some(workers_dir), scripts);
        Ok(())
    }
}
