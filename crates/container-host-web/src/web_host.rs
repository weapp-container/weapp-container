impl WebHost {
    pub const fn new() -> Self {
        Self {
            initialized: false,
            session: HostSession::empty(),
            renderer_mode: WebRendererMode::Software,
            renderer_policy: None,
            external_ack_blocked: None,
            presenter_generation: None,
            development_sandbox: false,
            text_font: None,
        }
    }
    pub fn info(&self) -> HostInfo {
        let mut info = HostInfo::current();
        match self.renderer_mode {
            WebRendererMode::ExternalFrame => {
                info.backend = WebBackend::ExternalFrameExport;
                info.capabilities.renderer = "external-frame-export";
            }
            WebRendererMode::BrowserView => {
                info.backend = WebBackend::BrowserViewExport;
                info.capabilities.renderer = "browser-view-export";
                info.capabilities.browser_view = true;
            }
            WebRendererMode::Software => {}
        }
        info
    }
    pub fn initialize(&mut self) {
        self.initialized = true;
    }
    pub fn is_initialized(&self) -> bool {
        self.initialized
    }

    /// Bind the exact default-instance face before loading application JS.
    /// A new execution owner is required to select another font.
    pub fn configure_text_font(
        &mut self,
        bytes: std::sync::Arc<[u8]>,
        sha256: &str,
    ) -> Result<container_render_skia::PortableFontIdentity, HostSessionError> {
        if self.has_session() || self.text_font.is_some() {
            return Err(container_runtime::SessionError::Config(
                "text font must be configured once before loading".into(),
            )
            .into());
        }
        let font = container_render_skia::PortableFontData::new(bytes, sha256)?;
        let identity = font.identity();
        self.text_font = Some(font);
        Ok(identity)
    }

    /// Explicit test/development opt-in. It must be selected before any app is
    /// loaded; production callers use the strict default.
    pub fn enable_development_sandbox(&mut self) -> Result<(), HostSessionError> {
        if container_runtime::is_restricted_showcase() {
            return Err(container_runtime::SessionError::UnsupportedCapability(
                "development sandbox is disabled in this distribution".into(),
            )
            .into());
        }
        if self.has_session() {
            return Err(container_runtime::SessionError::UnsupportedCapability(
                "sandbox mode must be selected before loading an app".into(),
            )
            .into());
        }
        self.development_sandbox = true;
        Ok(())
    }

    /// Runtime lifecycle state after host transitions (launch/show/hide/unload).
    /// This distinguishes a loaded session from an active app and lets
    /// platform event loops produce an accurate parity trace.
    pub fn lifecycle_state(&self) -> Result<LifecycleState, HostSessionError> {
        self.session.lifecycle_state()
    }

    pub fn lifecycle_sequence(&self) -> Result<u64, HostSessionError> {
        self.session.lifecycle_sequence()
    }

    /// Load a validated portable manifest before the browser runtime starts.
    /// The existing session is replaced only after construction succeeds.
    pub fn load_manifest_json(
        &mut self,
        manifest_json: impl AsRef<[u8]>,
        config: SessionConfig,
    ) -> Result<(), HostSessionError> {
        self.load_manifest_json_with_options(manifest_json, config, WebSessionOptions::default())
    }

    /// Construct the session and its renderer before atomically replacing the
    /// current app. Existing callers retain the default presentation behavior.
    pub fn load_manifest_json_with_options(
        &mut self,
        manifest_json: impl AsRef<[u8]>,
        config: SessionConfig,
        options: WebSessionOptions,
    ) -> Result<(), HostSessionError> {
        self.load_manifest_with_policy(manifest_json, config, options, None)
    }

    /// Select semantic renderer policy explicitly, without changing legacy
    /// Rust options literals or interpreting transport as an implicit policy.
    pub fn load_manifest_json_with_renderer_policy(
        &mut self,
        manifest_json: impl AsRef<[u8]>,
        config: SessionConfig,
        options: WebSessionOptions,
        policy: WebRendererPolicy,
    ) -> Result<(), HostSessionError> {
        self.load_manifest_with_policy(manifest_json, config, options, Some(policy))
    }

    fn load_manifest_with_policy(
        &mut self,
        manifest_json: impl AsRef<[u8]>,
        mut config: SessionConfig,
        options: WebSessionOptions,
        renderer_policy: Option<WebRendererPolicy>,
    ) -> Result<(), HostSessionError> {
        config.host.kind = HostKind::Web;
        match renderer_policy {
            None if options.renderer_mode == WebRendererMode::BrowserView => {
                // Preserve the original low-level opt-in and smoke contract.
                config.browser_view_enabled = true;
                config.renderer_override = Some(container_ir::RendererProfile::WebView);
            }
            None => {}
            Some(WebRendererPolicy::Manifest) => {
                if config.renderer_override.is_some()
                    || options.renderer_mode == WebRendererMode::Software
                {
                    return Err(container_runtime::SessionError::UnsupportedCapability(
                        "manifest renderer policy requires an explicit document/frame transport and no renderer_override".into(),
                    ).into());
                }
                // Negotiate the complete manifest, including future WebView
                // routes. This enables the runtime protocol, not an attached DOM
                // presenter; the Worker freezes on a fixed-family mismatch.
                config.browser_view_enabled = true;
            }
            Some(WebRendererPolicy::Force { profile }) => {
                let browser = profile == container_ir::RendererProfile::WebView;
                if browser != (options.renderer_mode == WebRendererMode::BrowserView)
                    || config
                        .renderer_override
                        .is_some_and(|existing| existing != profile)
                {
                    return Err(container_runtime::SessionError::UnsupportedCapability(
                        "forced renderer policy conflicts with the selected transport or renderer_override".into(),
                    ).into());
                }
                config.renderer_override = Some(profile);
                config.browser_view_enabled |= browser;
            }
        }
        config.page_render_mode = match options.renderer_mode {
            WebRendererMode::ExternalFrame | WebRendererMode::BrowserView => {
                container_render_skia::PageRenderMode::ExternalFrame
            }
            WebRendererMode::Software => container_render_skia::PageRenderMode::Raster,
        };
        let compatibility_version = config.compatibility_version.clone();
        let mut next = HostSession::from_manifest_json(manifest_json, config)?;
        if let Some(font) = &self.text_font {
            next.session_mut()
                .expect("constructed host session")
                .install_portable_text_font(font.clone())?;
        }
        if !self.development_sandbox {
            next.session_mut()
                .expect("constructed host session")
                .set_provider(Box::new(BrowserNativeProvider {
                    compatibility_version,
                }));
        }
        self.session = next;
        self.renderer_mode = options.renderer_mode;
        self.renderer_policy = renderer_policy;
        self.external_ack_blocked = None;
        self.presenter_generation = None;
        self.initialized = true;
        Ok(())
    }

    pub fn has_session(&self) -> bool {
        self.session.has_session()
    }

    /// Export the AppService storage using the same bounded snapshot shape as
    /// the native SDK. The browser host persists this opaque JSON between
    /// Worker lifetimes; application code never receives a second storage
    /// implementation.
    pub fn storage_snapshot_json(&self) -> Result<Vec<u8>, HostSessionError> {
        let session = self.session.session().ok_or(HostSessionError::NotLoaded)?;
        Ok(serde_json::to_vec(&session.storage_snapshot())?)
    }

    /// Restore browser-owned storage before app.init. Session enforces that
    /// restoration cannot happen after guest code has started.
    pub fn restore_storage_snapshot_json(
        &mut self,
        snapshot: &[u8],
    ) -> Result<(), HostSessionError> {
        let snapshot: StorageSnapshot = serde_json::from_slice(snapshot)?;
        self.session
            .session_mut()
            .ok_or(HostSessionError::NotLoaded)?
            .restore_storage(snapshot)?;
        Ok(())
    }

    /// Install the explicit host capability protocol before app.init. The host
    /// supplies trusted installation/account scope; application JS cannot amend it.
    pub fn configure_host_services_json(&mut self, config: &[u8]) -> Result<(), HostSessionError> {
        let config: container_runtime::HostServicesConfig = serde_json::from_slice(config)?;
        self.session
            .session_mut()
            .ok_or(HostSessionError::NotLoaded)?
            .configure_host_services(config)?;
        Ok(())
    }

    pub fn take_host_requests_json(&mut self) -> Result<Vec<u8>, HostSessionError> {
        let requests = self
            .session
            .session_mut()
            .ok_or(HostSessionError::NotLoaded)?
            .take_host_requests();
        Ok(serde_json::to_vec(&requests)?)
    }

    /// Completion is entered only by the runtime owner during its next drain,
    /// never directly from a browser device callback.
    pub fn complete_host_api_call_json(
        &mut self,
        call_id: &str,
        result: &[u8],
    ) -> Result<Vec<u8>, HostSessionError> {
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase", deny_unknown_fields)]
        struct Completion {
            #[serde(default)]
            result: serde_json::Value,
            #[serde(default)]
            error: Option<container_runtime::HostApiFailure>,
        }
        let completion: Completion = serde_json::from_slice(result)?;
        let result = completion.error.map_or(Ok(completion.result), Err);
        let batch = self
            .session
            .session_mut()
            .ok_or(HostSessionError::NotLoaded)?
            .complete_host_api_call(call_id, result)?;
        Ok(serde_json::to_vec(&batch)?)
    }

    pub fn dispatch_host_api_event_json(
        &mut self,
        event: &[u8],
    ) -> Result<Vec<u8>, HostSessionError> {
        let event: container_runtime::HostApiEvent = serde_json::from_slice(event)?;
        let batch = self
            .session
            .session_mut()
            .ok_or(HostSessionError::NotLoaded)?
            .dispatch_host_api_event(event)?;
        Ok(serde_json::to_vec(&batch)?)
    }

    /// Revocation tears down native resources without executing old-account JS.
    pub fn revoke_host_services_json(&mut self) -> Result<Vec<u8>, HostSessionError> {
        let requests = self
            .session
            .session_mut()
            .ok_or(HostSessionError::NotLoaded)?
            .revoke_host_services();
        Ok(serde_json::to_vec(&requests)?)
    }

    pub fn authorize_phone_button_json(
        &mut self,
        node_id: &str,
    ) -> Result<Vec<u8>, HostSessionError> {
        let batch = self
            .session
            .session_mut()
            .ok_or(HostSessionError::NotLoaded)?
            .authorize_phone_button(node_id)?;
        Ok(serde_json::to_vec(&batch)?)
    }

    pub fn dispatch_host_component_event_json(
        &mut self,
        event: &[u8],
    ) -> Result<Vec<u8>, HostSessionError> {
        let event: container_runtime::HostComponentEvent = serde_json::from_slice(event)?;
        let batch = self
            .session
            .session_mut()
            .ok_or(HostSessionError::NotLoaded)?
            .dispatch_host_component_event(event)?;
        Ok(serde_json::to_vec(&batch)?)
    }

    pub fn update_host_service_snapshots_json(
        &mut self,
        values: &[u8],
    ) -> Result<(), HostSessionError> {
        let values: std::collections::BTreeMap<String, serde_json::Value> =
            serde_json::from_slice(values)?;
        self.session
            .session_mut()
            .ok_or(HostSessionError::NotLoaded)?
            .update_host_service_snapshots(values)?;
        Ok(())
    }

    /// Geometry is read only from the last accepted presentation. Pixels use a
    /// separate byte channel so RGBA never expands into a JSON number array.
    pub fn host_component_snapshots_json(&self) -> Result<Vec<u8>, HostSessionError> {
        let session = self.session.session().ok_or(HostSessionError::NotLoaded)?;
        Ok(serde_json::to_vec(&session.host_component_snapshots())?)
    }

    pub fn submit_host_component_frame(
        &mut self,
        metadata: &[u8],
        pixels: Vec<u8>,
    ) -> Result<bool, HostSessionError> {
        if metadata.len() > 16 * 1024 || pixels.len() > 1024 * 1024 {
            return Err(container_runtime::SessionError::UnsupportedCapability(
                "native component transport limit exceeded".into(),
            )
            .into());
        }
        let mut value: serde_json::Value = serde_json::from_slice(metadata)?;
        // Deny caller-supplied pixels and bound metadata before deserialization.
        if !value.is_object() || value.get("pixels").is_some() {
            return Err(container_runtime::SessionError::UnsupportedCapability(
                "invalid bounded native component frame transport".into(),
            )
            .into());
        }
        value["pixels"] = serde_json::json!([]);
        let mut frame: container_runtime::HostComponentFrame = serde_json::from_value(value)?;
        frame.pixels = pixels;
        Ok(self
            .session
            .session_mut()
            .ok_or(HostSessionError::NotLoaded)?
            .submit_host_component_frame(frame)?)
    }

    /// Package media bytes remain bound to the exact accepted component. A
    /// pending layout returns None so hosts retry after real presentation.
    pub fn host_component_resource(
        &self,
        metadata: &[u8],
    ) -> Result<Option<Vec<u8>>, HostSessionError> {
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase", deny_unknown_fields)]
        struct Target {
            session_id: String,
            #[serde(with = "container_runtime::host_wire_u64")]
            account_epoch: u64,
            #[serde(with = "container_runtime::host_wire_u64")]
            page_id: u64,
            node_id: String,
        }
        if metadata.len() > 16 * 1024 {
            return Err(container_runtime::SessionError::UnsupportedCapability(
                "native media target limit exceeded".into(),
            )
            .into());
        }
        let target: Target = serde_json::from_slice(metadata)?;
        let session = self.session.session().ok_or(HostSessionError::NotLoaded)?;
        match session.host_component_resource(
            &target.session_id,
            target.account_epoch,
            target.page_id,
            &target.node_id,
        ) {
            Ok(bytes) if bytes.len() <= 16 * 1024 * 1024 => Ok(Some(bytes.to_vec())),
            Ok(_) => Err(container_runtime::SessionError::UnsupportedCapability(
                "native media resource exceeds transfer limit".into(),
            )
            .into()),
            Err(error) if error.code == container_bridge::BridgeErrorCode::Cancelled => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    /// The pending API context is the authority; callers cannot supply a path.
    pub fn host_api_resource(&self, context: &[u8]) -> Result<Vec<u8>, HostSessionError> {
        if context.len() > 16 * 1024 {
            return Err(container_runtime::SessionError::UnsupportedCapability(
                "package API context limit exceeded".into(),
            )
            .into());
        }
        let context: container_runtime::HostApiCallContext = serde_json::from_slice(context)?;
        Ok(self
            .session
            .session()
            .ok_or(HostSessionError::NotLoaded)?
            .host_api_resource(&context)?
            .to_vec())
    }

    fn require_page_frame_renderer(&self) -> Result<(), HostSessionError> {
        if self.renderer_mode == WebRendererMode::BrowserView {
            return Err(container_runtime::SessionError::UnsupportedCapability(
                "browser-view uses View document transactions; Skia frame, raster and density APIs are unavailable"
                    .into(),
            )
            .into());
        }
        Ok(())
    }

    /// Export one complete, already laid out frame for a host-owned renderer.
    /// CanvasKit consumes this batch locally; it never queries runtime nodes.
    pub fn render_frame_json(&self) -> Result<Vec<u8>, HostSessionError> {
        self.require_page_frame_renderer()?;
        self.require_transition_frame_input(self.session.render_revision())?;
        let observation = self
            .session
            .accepted_page_observation()?
            .ok_or(HostSessionError::NoRenderFrame)?;
        Ok(serde_json::to_vec(observation.frame)?)
    }

    /// WCF1: four-byte magic, little-endian metadata length, JSON layout and
    /// contiguous RGBA bytes. Uses the same accepted authority as JSON export.
    pub fn render_frame_binary(&self) -> Result<Vec<u8>, HostSessionError> {
        self.require_page_frame_renderer()?;
        self.require_transition_frame_input(self.session.render_revision())?;
        let observation = self
            .session
            .accepted_page_observation()?
            .ok_or(HostSessionError::NoRenderFrame)?;
        let metadata = observation.frame.binary_metadata_json()?;
        let mut bytes = Vec::with_capacity(
            8 + metadata.len()
                + observation
                    .frame
                    .images
                    .values()
                    .map(|image| image.pixels.len())
                    .sum::<usize>(),
        );
        bytes.extend_from_slice(b"WCF1");
        bytes.extend_from_slice(&(metadata.len() as u32).to_le_bytes());
        bytes.extend_from_slice(&metadata);
        for image in observation.frame.images.values() {
            bytes.extend_from_slice(&image.pixels);
        }
        Ok(bytes)
    }

    /// Renderer-owned revision, independent of the application's frameId.
    /// wasm-bindgen exposes u64 as BigInt, preserving the exact receipt token.
    pub fn render_revision(&self) -> Result<u64, HostSessionError> {
        self.session.session().ok_or(HostSessionError::NotLoaded)?;
        Ok(self.session.render_revision())
    }

    /// Read clone-boundary input consumed by this exact retained frame.
    /// Null proof is explicit; it is never filled from current runtime state.
    /// This read-only fact does not acknowledge presentation or enable input.
    pub fn last_frame_input_json(&self, revision: u64) -> Result<Vec<u8>, HostSessionError> {
        self.require_page_frame_renderer()?;
        Ok(self
            .session
            .session()
            .ok_or(HostSessionError::NotLoaded)?
            .last_frame_input_json(revision)?)
    }

    /// Physical target of this exact retained publication, not latest device
    /// metrics. Reads no pixels and never evaluates View or acknowledges it.
    pub fn render_target_json(&self, revision: u64) -> Result<Vec<u8>, HostSessionError> {
        self.require_page_frame_renderer()?;
        let session = self.session.session().ok_or(HostSessionError::NotLoaded)?;
        let target = self.session.render_target_for_revision(revision)?;
        Ok(serde_json::to_vec(&serde_json::json!({
            "version": "1.0",
            "sessionId": session.config().session_id,
            "renderRevision": revision.to_string(),
            "width": target.width,
            "height": target.height,
        }))?)
    }

    /// Compact dirty-state observation after ready/observer callback effects.
    pub fn view_revision(&self) -> Result<u64, HostSessionError> {
        Ok(self
            .session
            .session()
            .ok_or(HostSessionError::NotLoaded)?
            .view()
            .revision)
    }

    /// Observe authoritative navigation and execution state without entering
    /// JavaScript or implying that the current view has been presented. Large
    /// application data and resource bytes never cross this diagnostic API.
    pub fn runtime_state_json(&self) -> Result<Vec<u8>, HostSessionError> {
        let session = self.session.session().ok_or(HostSessionError::NotLoaded)?;
        let current_page = session.app_service().pages().current();
        let route_path = current_page.map_or("", |page| page.path.as_str());
        let renderer_profile = session.renderer_profile_for_route(route_path);
        // Transport force mode can deliberately differ from the manifest.
        // Consumers need both facts to avoid treating an override as route policy.
        let declared_renderer_profile = session.manifest().renderer_profile_for_route(route_path);
        let mut state = serde_json::json!({
            "schemaVersion": 1,
            "sessionId": session.config().session_id,
            "currentPage": current_page.map(|page| serde_json::json!({
                "pageId": page.id.0.to_string(),
                "path": page.path,
            })),
            "rendererProfile": renderer_profile,
            "declaredRendererProfile": declared_renderer_profile,
            "transportBackend": self.renderer_mode.as_str(),
            "rendererPolicy": self.renderer_policy.map(WebRendererPolicy::to_json),
            "viewport": {
                "width": session.config().host.window_width,
                "height": session.config().host.window_height,
            },
            "viewRevision": session.view().revision.to_string(),
            // Activity includes accepted input; only template_revision identifies
            // changes that require View reevaluation. Neither is consumed proof.
            "templateRevision": session.view().template_revision.to_string(),
            "renderRevision": self.session.render_revision().to_string(),
            "lifecycle": self.session.lifecycle_state()?,
            "executionFault": session.execution_fault(),
            "requiresRestart": session.execution_fault().is_some(),
        });
        // Keep the legacy observation byte-for-byte when this optional native
        // lane has never been discovered. A browser clock cannot create it.
        if let Some(revision) = session.animation_sample_demand_revision() {
            state["sampleDemandRevision"] = serde_json::Value::String(revision.to_string());
        }
        Ok(serde_json::to_vec(&state)?)
    }

    /// Pure optional handshake. The ordered lane is Worker-owned; this host
    /// supplies an exact hard-lifetime token, never response-arrival ordering.
    pub const fn observation_contract_json(&self) -> &'static str {
        r#"{"version":"1.0","inputLifetime":"1.0"}"#
    }

    /// Pure snapshot. Preserve legacy runtime_state_json bytes/shape and expose
    /// the lifetime token only through this explicitly negotiated new export.
    pub fn observation_state_json(&self) -> Result<Vec<u8>, HostSessionError> {
        let session = self.session.session().ok_or(HostSessionError::NotLoaded)?;
        let state: serde_json::Value = serde_json::from_slice(&self.runtime_state_json()?)?;
        Ok(serde_json::to_vec(&serde_json::json!({
            "version": "1.0",
            "inputLifetimeRevision": session.input_lifetime_revision().map(|revision| revision.to_string()),
            "state": state,
        }))?)
    }

    /// Confirm one external presenter's successful submit/flush on the runtime
    /// owner thread and return every resulting effect/error in one batch.
    pub fn acknowledge_presentation(
        &mut self,
        revision: u64,
    ) -> Result<BridgeBatch, HostSessionError> {
        self.require_page_frame_renderer()?;
        self.require_transition_frame_input(revision)?;
        let before_page = self
            .session
            .session()
            .and_then(|session| session.app_service().pages().current())
            .map(|page| (page.id, page.path.clone()));
        let batch = self
            .session
            .session_mut()
            .ok_or(HostSessionError::NotLoaded)?
            .acknowledge_presentation(revision)?;
        if self.renderer_mode == WebRendererMode::ExternalFrame {
            let session = self.session.session().ok_or(HostSessionError::NotLoaded)?;
            let after_page = session
                .app_service()
                .pages()
                .current()
                .map(|page| (page.id, page.path.clone()));
            let eligible = before_page.is_some()
                && before_page == after_page
                && session.app_service().lifecycle().state() == LifecycleState::Active
                && session.execution_fault().is_none()
                && session.render_revision() == revision
                && session.is_current_frame_presented()
                // This bool is a lifetime gate only. Never attach or refresh
                // consumedInput here: prepare owns that immutable snapshot.
                && session.last_frame_input(revision).is_some();
            let errors = batch.messages.iter().any(|message| {
                message.op == container_bridge::op::ERROR
                    || message.payload.get("ok") == Some(&serde_json::Value::Bool(false))
                    || message.payload.get("requiresRestart")
                        == Some(&serde_json::Value::Bool(true))
            });
            let already_blocked = self
                .external_ack_blocked
                .is_some_and(|(token, blocked)| token == revision && blocked);
            self.external_ack_blocked = Some((revision, already_blocked || !eligible || errors));
        }
        Ok(batch)
    }

    /// Pure handshake: no session, engine entry, App initialization or surface
    /// allocation. Old load/capabilities/ACK formats remain independent.
    pub const fn external_presentation_contract_json(&self) -> &'static str {
        r#"{"version":"1.0","consumedInput":"1.0","ackOutcome":"1.0","physicalTarget":"1.0"}"#
    }

    /// Independent opt-in: older WASM must reject recovery before App starts.
    pub const fn surface_recovery_contract_json(&self) -> &'static str {
        r#"{"version":"1.0","retainedExternalFrame":"1.0"}"#
    }

    /// On the runtime owner thread, mint a new publication and input lifetime
    /// for an exact retained frame. The returned receipt grants no input.
    pub fn recover_external_frame_json(
        &mut self,
        expected_json: &[u8],
    ) -> Result<Vec<u8>, HostSessionError> {
        if self.renderer_mode != WebRendererMode::ExternalFrame {
            return Err(container_bridge::BridgeError::new(
                container_bridge::BridgeErrorCode::UnsupportedCapability,
                "surface recovery requires the external-frame transport",
            )
            .into());
        }
        if expected_json.len() > 16 * 1024 {
            return Err(container_bridge::BridgeError::protocol(
                "surface recovery expected input exceeds its finite budget",
            )
            .into());
        }
        let expected = serde_json::from_slice::<container_runtime::ExternalFrameRecoveryExpected>(
            expected_json,
        )
        .map_err(|error| {
            container_bridge::BridgeError::protocol(format!(
                "invalid surface recovery expected input: {error}"
            ))
        })?;
        self.require_transition_frame_input(self.session.render_revision())?;
        let recovery = self.session.recover_external_frame(&expected)?;
        self.external_ack_blocked = None;
        Ok(serde_json::to_vec(&recovery)?)
    }

    /// Genuine external ACK final. The entire effects batch survives committed
    /// ready errors, navigation and bounded-turn faults. Scheduling proof is
    /// deliberately absent; only prepare/frame accessors may supply it.
    pub fn acknowledge_presentation_outcome_json(
        &mut self,
        revision: u64,
    ) -> Result<Vec<u8>, HostSessionError> {
        if self.renderer_mode != WebRendererMode::ExternalFrame {
            return Err(container_runtime::SessionError::UnsupportedCapability(
                "structured external ACK requires the external-frame transport".into(),
            )
            .into());
        }
        let batch = self.acknowledge_presentation(revision)?;
        let session = self.session.session().ok_or(HostSessionError::NotLoaded)?;
        let observed_state: serde_json::Value =
            serde_json::from_slice(&self.runtime_state_json()?)?;
        let requires_restart = session.execution_fault().is_some()
            || (self.presenter_generation.is_none()
                && observed_state.get("rendererProfile")
                    == Some(&serde_json::Value::String("webview".into())))
            || batch.messages.iter().any(|message| {
                message.payload.get("requiresRestart") == Some(&serde_json::Value::Bool(true))
            });
        let input_enabled = !requires_restart
            && self.external_ack_blocked == Some((revision, false))
            && session.render_revision() == revision
            && session.is_current_frame_presented()
            && session.app_service().lifecycle().state() == LifecycleState::Active
            && session.app_service().pages().current().is_some()
            && session.execution_fault().is_none()
            && session.last_frame_input(revision).is_some();
        Ok(serde_json::to_vec(&serde_json::json!({
            "version": "1.0",
            "sessionId": session.config().session_id,
            "renderRevision": revision.to_string(),
            "acknowledged": true,
            "inputEnabled": input_enabled,
            "requiresRestart": requires_restart,
            "batch": batch,
            "observedState": observed_state,
        }))?)
    }

    /// Borrow declared asset bytes only after the runtime owner validates the
    /// complete pending/presented View identity and the content digest.
    pub fn browser_view_resource(
        &self,
        key: &PresentationKey,
        sha256: &str,
    ) -> Result<&[u8], HostSessionError> {
        self.session.browser_view_resource(key, sha256)
    }

    pub fn browser_view_resource_at_path(
        &self,
        key: &PresentationKey,
        sha256: &str,
        path: &str,
    ) -> Result<Vec<u8>, HostSessionError> {
        self.session
            .browser_view_resource_at_path(key, sha256, path)
    }

    /// Revoke a browser preview on its runtime owner thread. Contact
    /// cancellation and all resulting diagnostics return as one bridge batch.
    pub fn retire_browser_preview(
        &mut self,
        reason: &str,
    ) -> Result<BridgeBatch, HostSessionError> {
        self.session.retire_browser_preview(reason)
    }

    /// Submit one complete display/window observation through the shared
    /// validation and resize lifecycle boundary.
    pub fn notify_window_metrics_json(
        &mut self,
        input: impl AsRef<[u8]>,
    ) -> Result<Vec<u8>, HostSessionError> {
        self.session.notify_window_metrics_json(input)
    }

    /// Repaint accepted layout at a new physical density without entering
    /// AppService or evaluating any View expression.
    pub fn set_render_scale(&mut self, scale: f64) -> Result<(), HostSessionError> {
        self.require_page_frame_renderer()?;
        self.require_transition_frame_input(self.session.render_revision())?;
        self.session.set_render_scale(scale)
    }

    pub fn session_initialized(&self) -> bool {
        self.session.initialized()
    }

    /// Dispatch one in-process envelope. Browser bindings can use
    /// [`Self::dispatch_json`] to cross WASM/JS in one batch.
    pub fn dispatch(&mut self, envelope: BridgeEnvelope) -> Result<BridgeBatch, HostSessionError> {
        self.session.dispatch(envelope)
    }

    pub fn start_session(
        &mut self,
        request_id: impl Into<String>,
    ) -> Result<BridgeBatch, HostSessionError> {
        self.session.start(request_id)
    }

    /// Poll all due timers using the browser-owned clock and return one
    /// complete bridge event batch. Browser integrations should call this
    /// from their animation/timer loop rather than creating one callback per
    /// timer across the WASM boundary.
    pub fn poll_timers(&mut self, now_ns: u64) -> Result<BridgeBatch, HostSessionError> {
        self.session.poll_timers(now_ns)
    }

    pub fn poll_timers_json(&mut self, now_ns: u64) -> Result<Vec<u8>, HostSessionError> {
        self.session.poll_timers_json(now_ns)
    }

    pub fn dispatch_lifecycle(
        &mut self,
        request_id: impl Into<String>,
        event: impl Into<String>,
    ) -> Result<BridgeBatch, HostSessionError> {
        self.session.lifecycle(request_id, event)
    }

    pub fn dispatch_json(
        &mut self,
        envelope_json: impl AsRef<[u8]>,
    ) -> Result<Vec<u8>, HostSessionError> {
        self.session.dispatch_json(envelope_json)
    }

    /// Dispatch the canonical `{messages:[...]}` bridge payload in one WASM
    /// boundary crossing. The shared host validates session/protocol
    /// invariants before entering the runtime.
    pub fn dispatch_batch_json(
        &mut self,
        batch_json: impl AsRef<[u8]>,
    ) -> Result<Vec<u8>, HostSessionError> {
        self.session.dispatch_batch_json(batch_json)
    }

    /// Return the latest committed frame as one serialized RGBA snapshot.
    /// In external-frame mode this is explicit software diagnostic rasterization,
    /// separate from the external presenter's GPU surface/readback receipt.
    /// Browser code can upload this batch to CanvasKit or an `ImageData`
    /// surface without asking Rust for individual nodes or pixels.
    pub fn render_snapshot_json(&self) -> Result<Vec<u8>, HostSessionError> {
        self.require_page_frame_renderer()?;
        self.session.render_snapshot_json()
    }

    /// Return the last committed frame as a typed batch for a host that can
    /// upload bytes directly. The WASM wrapper exposes the pixel-only method
    /// below because `RenderSnapshot` itself is not an FFI type.
    pub fn render_snapshot(&self) -> Result<RenderSnapshot, HostSessionError> {
        self.require_page_frame_renderer()?;
        self.session.render_snapshot()
    }

    /// Whether CanvasKit has been connected to a browser GPU context. The
    /// Rust-side fallback remains false until the browser adapter reports a
    /// real context, even when a frame snapshot is available.
    pub fn has_gpu_surface(&self) -> Result<bool, HostSessionError> {
        self.session.has_gpu_surface()
    }

    /// Return only the tightly packed premultiplied RGBA8 pixels.  WASM
    /// bindings can expose this as a `Uint8Array`, avoiding JSON number
    /// expansion when uploading one complete frame to CanvasKit or
    /// `ImageData`. Use `render_snapshot_json` when dimensions/stride metadata
    /// are also needed.
    pub fn render_snapshot_rgba(&self) -> Result<Vec<u8>, HostSessionError> {
        self.require_page_frame_renderer()?;
        Ok(self.session.render_snapshot()?.pixels)
    }

    /// Read an independent Canvas 2D surface by id. Canvas surfaces are
    /// addressable layers and do not replace the page render snapshot.
    pub fn canvas_snapshot_json(&self, canvas_id: &str) -> Result<Vec<u8>, HostSessionError> {
        self.require_page_frame_renderer()?;
        self.session.canvas_snapshot_json(canvas_id)
    }

    pub fn canvas_snapshot_rgba(&self, canvas_id: &str) -> Result<Vec<u8>, HostSessionError> {
        self.require_page_frame_renderer()?;
        Ok(self.session.canvas_snapshot(canvas_id)?.pixels)
    }

    pub fn unload(&mut self) {
        self.session.unload();
        self.initialized = false;
        self.renderer_mode = WebRendererMode::Software;
        self.renderer_policy = None;
        self.presenter_generation = None;
    }
}

