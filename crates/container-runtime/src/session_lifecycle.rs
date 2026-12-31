use super::*;

#[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
fn install_offscreen_text(
    backend: &mut SkiaPageBackend,
    slot: Option<&container_core::offscreen_text::Slot>,
) -> Result<(), SessionError> {
    // Restricted builds may use only the explicitly installed showcase face.
    if cfg!(feature = "restricted-showcase")
        && !cfg!(all(feature = "skia-backend", not(target_arch = "wasm32")))
    {
        return Ok(());
    }
    if let Some(provider) = backend.renderer.offscreen_text_provider() {
        slot.ok_or_else(|| SessionError::Config("offscreen text slot unavailable".into()))?
            .install(provider)
            .map_err(|message| SessionError::Config(message.into()))?;
    }
    Ok(())
}

impl Session {
    pub fn renderer_profile_for_route(&self, route_path: &str) -> container_ir::RendererProfile {
        self.config
            .renderer_override
            .unwrap_or_else(|| self.manifest.renderer_profile_for_route(route_path))
    }

    /// The accepted evaluated document retains declaration identity and raw
    /// styles; no geometry from a Skia layout is encoded into this boundary.
    pub fn view_document(&self) -> Option<&container_ir::ViewDocument> {
        self.accepted_view_document.as_ref()
    }

    /// Whether Session accepted a manifest scene for the visible Skia page.
    /// This passive check grants no input, ready or presentation authority.
    /// Retained old-route pictures and legacy renderer replacements do not
    /// become a current scene merely by exposing an accepted frame.
    pub fn has_current_skia_scene(&self) -> bool {
        if !self.accepted_skia_scene {
            return false;
        }
        let Some(page) = self.app_service.pages().current() else {
            return false;
        };
        let profile = self.renderer_profile_for_route(&page.path);
        profile.layout_authority() == container_ir::LayoutAuthority::Rust
            && self.skia_backend.renderer.last_frame().is_some()
            && self
                .accepted_view_document
                .as_ref()
                .is_some_and(|document| {
                    document.profile == profile
                        && document.session_id == self.config.session_id
                        && document.page_id == page.id.0
                        && document.route_path == page.path
                })
    }

    /// Validate a future Skia target without constructing the lazy page object.
    /// DOM callers retain their own browser target policy; this API neither
    /// selects a page renderer nor grants a presentation capability.
    pub fn validate_skia_render_target(
        &self,
        viewport: Rect,
        scale: f64,
    ) -> Result<RenderTargetSize, container_render_skia::RenderError> {
        self.skia_backend
            .renderer
            .validate_render_target(viewport, scale)
    }

    /// Stage configuration for the next explicit Skia draw. No page object,
    /// pixels, View execution, ready hook or browser revocation is caused here.
    /// Accepted frame/target and independent Canvas ownership remain intact.
    pub fn stage_skia_render_target(
        &mut self,
        viewport: Rect,
        scale: f64,
    ) -> Result<RenderTargetSize, container_render_skia::RenderError> {
        self.skia_backend
            .renderer
            .stage_render_target(viewport, scale)
    }

    pub fn is_current_frame_presented(&self) -> bool {
        if self.engine_execution_is_faulted()
            || self.view_execution_is_faulted()
            || self.navigation_blocks_presentation()
        {
            return false;
        }
        if self.browser_route_active() {
            return self.is_browser_view_presented();
        }
        // A live page needs a Session-accepted layout for this exact input
        // lifetime. Numeric frame revisions and retained pixels alone cannot
        // authorize a coordinate system after resize or page retirement.
        if self.skia_frame_authority_required() && self.current_skia_frame_authority().is_none() {
            return false;
        }
        if self.dev_raster_presentation_required() {
            return self.dev_raster_is_currently_presented();
        }
        self.skia_backend.renderer.page_render_mode()
            == container_render_skia::PageRenderMode::Raster
            || (self.presented_revision.is_some()
                && self.presented_revision == Some(self.skia_backend.renderer.snapshot_revision())
                && self.observer_frame_page
                    == self.app_service.pages().current().map(|page| page.id))
    }

    /// Construct a session after validating the portable manifest.
    pub fn new(manifest: ContainerManifestV1, config: SessionConfig) -> Result<Self, SessionError> {
        config.engine_execution.validate()?;
        config.view_execution.validate()?;
        if config.engine_execution.is_bounded()
            && (config.engine != EngineKind::Quickjs || !cfg!(feature = "quickjs-native"))
        {
            return Err(SessionError::EngineExecution(BridgeError::new(
                BridgeErrorCode::Engine,
                "the selected engine does not implement bounded AppService execution",
            )));
        }
        manifest.validate()?;
        let mut supported_profiles = vec![
            container_ir::RendererProfile::Skia,
            container_ir::RendererProfile::SkylineCompat,
        ];
        if config.browser_view_enabled {
            supported_profiles.push(container_ir::RendererProfile::WebView);
        }
        if let Some(profile) = config.renderer_override {
            if !supported_profiles.contains(&profile) {
                return Err(SessionError::UnsupportedCapability(
                    "requested renderer has no attached presentation backend".into(),
                ));
            }
        } else if let Some(rendering) = &manifest.rendering {
            rendering
                .negotiate(container_ir::RENDERING_PROFILE_VERSION, &supported_profiles)
                .map_err(|error| SessionError::UnsupportedCapability(error.to_string()))?;
        }
        if config.session_id.trim().is_empty() {
            return Err(SessionError::Config("session_id cannot be empty".into()));
        }
        if let Some(display) = &config.host.display_metrics {
            HostWindowMetrics {
                window_width: config.host.window_width,
                window_height: config.host.window_height,
                display: display.clone(),
            }
            .validate()?;
        }
        let manifest_protocol = ProtocolVersion::parse(&manifest.protocol_version)
            .map_err(|e| SessionError::Protocol(e.to_string()))?;
        let protocol = negotiate_protocol(ProtocolVersion::current(), manifest_protocol)
            .map_err(|e| SessionError::Protocol(e.to_string()))?;
        if config.require_integrity {
            manifest.verify_integrity()?;
        } else if !manifest.integrity.root.is_empty() {
            // A supplied root must still be correct. The opt-out only allows a
            // development manifest with an intentionally blank root.
            manifest.verify_integrity()?;
        }
        // The distribution policy is compiled into this runtime, independent
        // of the manifest, host JSON and provider registrations. Always verify
        // the root even when a caller tries the development opt-out.
        if is_restricted_showcase() {
            manifest.verify_integrity()?;
            if !showcase_pack_allowed(&manifest.integrity.root) {
                return Err(SessionError::UntrustedApplication(
                    "pack is not part of this showcase distribution".into(),
                ));
            }
        }
        let mut skia_backend = SkiaPageBackend::new(config.page_render_mode)?;
        if config.page_render_mode == container_render_skia::PageRenderMode::Raster {
            if let Some(display) = &config.host.display_metrics {
                let viewport = Rect {
                    x: 0.0,
                    y: 0.0,
                    width: config.host.window_width as f32,
                    height: config.host.window_height as f32,
                };
                skia_backend
                    .renderer
                    .stage_render_target(viewport, display.pixel_ratio)
                    .map_err(|error| SessionError::Config(error.to_string()))?;
            }
        }
        #[cfg(feature = "v8-native")]
        let v8_engine = if config.engine == EngineKind::V8 {
            let mut engine = container_engine_v8::V8Engine::default();
            if container_engine_v8::JsEngineAdapter::mode(&engine)
                != container_engine_v8::EngineMode::V8
            {
                return Err(SessionError::EngineUnavailable {
                    engine: EngineKind::V8,
                });
            }
            install_offscreen_text(&mut skia_backend, engine.offscreen_text_slot())?;
            engine.enable_deferred_storage_commit().map_err(|error| {
                SessionError::EngineExecution(engine_bridge_error(
                    error.into_core_error(),
                    BridgeErrorCode::Engine,
                ))
            })?;
            engine
                .dispatch_lifecycle_notification("session", &Value::Null)
                .map_err(|error| {
                    SessionError::EngineExecution(engine_bridge_error(
                        error.into_core_error(),
                        BridgeErrorCode::Engine,
                    ))
                })?;
            Some(engine)
        } else {
            None
        };
        #[cfg(not(feature = "v8-native"))]
        if config.engine == EngineKind::V8 {
            return Err(SessionError::EngineUnavailable {
                engine: EngineKind::V8,
            });
        }
        #[cfg(feature = "quickjs-native")]
        let quickjs_engine = if config.engine == EngineKind::Quickjs {
            let mut engine = container_engine_quickjs::QuickJsEngine::try_new_with_budget(
                container_engine_quickjs::QuickJsConfig::default(),
                container_core::EngineExecutionBudget {
                    timeout: config
                        .engine_execution
                        .bootstrap_timeout_ms
                        .map(std::time::Duration::from_millis),
                    ..Default::default()
                },
            )
            .map_err(|error| {
                SessionError::EngineExecution(engine_bridge_error(error, BridgeErrorCode::Engine))
            })?;
            if container_engine_quickjs::JsEngineAdapter::mode(&engine)
                != container_engine_quickjs::EngineMode::QuickJs
            {
                return Err(SessionError::EngineUnavailable {
                    engine: EngineKind::Quickjs,
                });
            }
            install_offscreen_text(&mut skia_backend, engine.offscreen_text_slot())?;
            engine.enable_deferred_storage_commit().map_err(|error| {
                SessionError::EngineExecution(engine_bridge_error(
                    error.into_core_error(),
                    BridgeErrorCode::Engine,
                ))
            })?;
            engine
                .dispatch_lifecycle_notification("session", &Value::Null)
                .map_err(|error| {
                    SessionError::EngineExecution(engine_bridge_error(
                        error.into_core_error(),
                        BridgeErrorCode::Engine,
                    ))
                })?;
            Some(engine)
        } else {
            None
        };
        let buffer_urls = match config.engine {
            #[cfg(feature = "quickjs-native")]
            EngineKind::Quickjs => quickjs_engine
                .as_ref()
                .and_then(|engine| engine.buffer_url_store()),
            #[cfg(feature = "v8-native")]
            EngineKind::V8 => v8_engine
                .as_ref()
                .and_then(|engine| engine.buffer_url_store()),
            #[cfg(not(all(feature = "quickjs-native", feature = "v8-native")))]
            _ => None,
        }
        .unwrap_or_default();
        let log_manager = match config.engine {
            #[cfg(feature = "quickjs-native")]
            EngineKind::Quickjs => quickjs_engine
                .as_ref()
                .and_then(|engine| engine.log_manager_journal()),
            #[cfg(feature = "v8-native")]
            EngineKind::V8 => v8_engine
                .as_ref()
                .and_then(|engine| engine.log_manager_journal()),
            #[cfg(not(all(feature = "quickjs-native", feature = "v8-native")))]
            _ => None,
        }
        .unwrap_or_default();
        let performance_lifetime = match config.engine {
            #[cfg(feature = "quickjs-native")]
            EngineKind::Quickjs => quickjs_engine
                .as_ref()
                .and_then(|engine| engine.performance_lifetime()),
            #[cfg(feature = "v8-native")]
            EngineKind::V8 => v8_engine
                .as_ref()
                .and_then(|engine| engine.performance_lifetime()),
            #[cfg(not(all(feature = "quickjs-native", feature = "v8-native")))]
            _ => None,
        }
        .unwrap_or_default();
        let view_execution = RefCell::new(view_execution::ViewExecution::new(config.engine)?);
        Ok(Self {
            manifest,
            config,
            protocol,
            app_service: ContainerRuntime::default(),
            engine_storage_stamp: None,
            storage_transactions: Default::default(),
            engine_host_environment: host_environment::HostEnvironmentMirror::default(),
            engine_execution_fault: None,
            engine_turn_deadline: None,
            #[cfg(feature = "testing")]
            testing_time_ms: None,
            #[cfg(feature = "conformance-observation")]
            conformance_guests: Default::default(),
            animation_clock: animation_clock::AnimationClock::default(),
            animation_writes: animation_bindings::WriteLedger::default(),
            animation_bindings: animation_bindings::AnimationBindings::default(),
            animation_playback: animation_playback::PlaybackState::default(),
            pending_native_animations: None,
            retained_animation_scene: None,
            committed_animation_sample: None,
            native_animation_attempt: None,
            navigation_layout: Default::default(),
            lifecycle_notifications: Default::default(),
            route_transactions: Default::default(),
            #[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
            private_selectors: Default::default(),
            owned_canvases: Default::default(),
            host_calls: async_host::HostCalls::default(),
            host_services: host_services::HostServices::default(),
            view: ViewState::default(),
            skia_backend,
            accepted_view_document: None,
            checkbox_checked: BTreeMap::new(),
            accepted_skia_scene: false,
            consumed_component_inputs: None,
            skia_frame_authority: None,
            committed_frame_input: None,
            browser_view: browser_view::BrowserViewState::default(),
            browser_live_finals: None,
            browser_queries: browser_query::BrowserQueryState::default(),
            #[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
            native_queries: native_query::NativeQueryState::default(),
            input_lifetime_revision: Some(0),
            scrolling: scrolling::ScrollRegistry::default(),
            touch_contacts: BTreeMap::new(),
            ended_touch_contacts: VecDeque::new(),
            observers: RefCell::new(observers::ObserverRegistry::default()),
            observer_frame_page: None,
            observer_frame_valid: false,
            presented_revision: None,
            pending_presentation: None,
            dev_raster_presentation: dev_raster_presentation::DevRasterPresentationState::default(),
            observer_observation_pending: false,
            canvas_frame_sequence: 0,
            cancellation: CancellationRegistry::default(),
            initialized: false,
            launch_options: json!({"path": "", "query": {}, "referrerInfo": {}, "scene": 1001}),
            app_launch_invoked: false,
            cancelled: BTreeMap::new(),
            loaded_modules: BTreeMap::new(),
            pending_initialization_roots: BTreeSet::new(),
            page_bindings: BTreeMap::new(),
            page_registration_ids: BTreeMap::new(),
            page_initial_data: BTreeMap::new(),
            cached_tabs: BTreeMap::new(),
            page_module_indices: BTreeMap::new(),
            render_blobs: Arc::default(),
            buffer_urls,
            log_manager,
            performance_lifetime,
            chrome_catalog: RefCell::new(None),
            tab_bar_state: tab_bar::TabBarState::default(),
            preview_chrome: Default::default(),
            preview_wx: None,
            render_resources_verified: false,
            presentation_generation: 0,
            component_pages: BTreeMap::new(),
            standalone_render_work: RenderWork::default(),
            view_execution,
            view_deadline_ns: Cell::new(None),
            bridge_cancel_token: None,
            component_visible_pages: BTreeMap::new(),
            provider: PluginHostProvider::new(Box::new(SandboxProvider::new())),
            #[cfg(feature = "v8-native")]
            v8_engine,
            #[cfg(feature = "quickjs-native")]
            quickjs_engine,
        })
    }

    /// Parse and validate a manifest JSON document before creating a session.
    pub fn from_manifest_json(
        bytes: impl AsRef<[u8]>,
        config: SessionConfig,
    ) -> Result<Self, SessionError> {
        let manifest: ContainerManifestV1 = serde_json::from_slice(bytes.as_ref())?;
        Self::new(manifest, config)
    }

    /// Load a manifest from JSON. This is an explicit alias useful to host
    /// adapters that load sessions lazily.
    pub fn load_manifest(
        bytes: impl AsRef<[u8]>,
        config: SessionConfig,
    ) -> Result<Self, SessionError> {
        Self::from_manifest_json(bytes, config)
    }

    pub fn manifest(&self) -> &ContainerManifestV1 {
        &self.manifest
    }

    /// Reject view programs for which this runtime has no isolated execution
    /// provider. Host loaders call this before replacing a runnable session;
    /// direct protocol users are checked again before AppService startup.
    pub fn ensure_view_execution_supported(&self) -> Result<(), SessionError> {
        self.ensure_manifest_view_execution_supported(&self.manifest)
    }

    pub(super) fn ensure_manifest_view_execution_supported(
        &self,
        manifest: &ContainerManifestV1,
    ) -> Result<(), SessionError> {
        let native_view = self.view_execution.borrow().is_available();
        if !native_view
            && (manifest.modern_view.is_some()
                || manifest.view_compilation.is_some()
                || !manifest.view_scripts.is_empty()
                || manifest
                    .templates
                    .iter()
                    .any(|template| !template.wxs_modules.is_empty()))
        {
            return Err(SessionError::EngineUnavailable {
                engine: self.config.engine,
            });
        }
        ensure_view_manifest_supported(manifest, native_view)
    }

    pub(super) fn template_view_execution_allowed(&self, template: &str) -> bool {
        self.view_execution.borrow().is_available()
            && self.manifest.templates.iter().any(|entry| {
                entry.id == template
                    && (self.manifest.modern_view.is_some()
                        || self.manifest.view_compilation.is_some()
                        || !entry.wxs_modules.is_empty())
            })
    }

    pub(super) fn validate_view_resources(
        &self,
        blobs: &BTreeMap<String, Vec<u8>>,
    ) -> Result<(), BridgeError> {
        view_execution::modern_modules(&self.manifest, blobs)?;
        if let Some(compiled) = &self.manifest.view_compilation {
            for module in &compiled.modules {
                view_execution::compiled_source(
                    blobs,
                    &module.executable_sha256,
                    &module.helper,
                    &compiled.abi,
                )?;
            }
            for document in &compiled.documents {
                for expression in &document.expressions {
                    view_execution::compiled_source(
                        blobs,
                        &expression.executable_sha256,
                        &expression.helper,
                        &compiled.abi,
                    )?;
                }
            }
        }
        for script in &self.manifest.view_scripts {
            let pointer = format!("sha256:{}", script.sha256);
            let source = lookup_render_blob(blobs, &pointer)?;
            let actual = container_ir::hex_digest(source);
            if actual != script.sha256 {
                return Err(BridgeError::new(
                    BridgeErrorCode::Render,
                    format!("view script {} SHA-256 mismatch", script.id),
                ));
            }
            std::str::from_utf8(source).map_err(|error| {
                BridgeError::new(
                    BridgeErrorCode::Render,
                    format!("view script {} is not UTF-8: {error}", script.id),
                )
            })?;
        }
        for asset in self
            .manifest
            .assets
            .iter()
            .filter(|asset| asset.path.ends_with(".wxs"))
        {
            let source = lookup_render_blob(blobs, &format!("sha256:{}", asset.sha256))?;
            if container_ir::hex_digest(source) != asset.sha256 {
                return Err(BridgeError::new(
                    BridgeErrorCode::Render,
                    format!("legacy WXS asset {} SHA-256 mismatch", asset.path),
                ));
            }
            std::str::from_utf8(source).map_err(|error| {
                BridgeError::new(
                    BridgeErrorCode::Render,
                    format!("legacy WXS asset {} is not UTF-8: {error}", asset.path),
                )
            })?;
        }
        // Older v1 packs can retain <wxs> in WXML without declaring
        // viewScripts. Inspect source ASTs before conditionals/template
        // expansion can erase these declarations or any user hook can run.
        for template in &self.manifest.templates {
            let Some(bytes) = blobs.get(&template.wxml_ast) else {
                continue;
            };
            let ast = decode_wxml(bytes).map_err(|error| {
                BridgeError::new(
                    BridgeErrorCode::Render,
                    format!("template {} WXML IR is invalid: {error}", template.id),
                )
            })?;
            ensure_wxml_view_supported(
                &ast,
                &template.id,
                self.template_view_execution_allowed(&template.id),
            )?;
        }
        Ok(())
    }

    /// Replace the manifest metadata while retaining the live AppService,
    /// page stack, provider, timers and renderer ownership. Presentation
    /// resources and frame authority are invalidated; development callers
    /// should use `replace_dev_presentation` for atomic candidate acceptance.
    /// Module and configuration changes are rejected here: retaining loaded JavaScript
    /// registrations with a different executable manifest requires a restart.
    pub fn replace_manifest(&mut self, manifest: ContainerManifestV1) -> Result<(), SessionError> {
        if is_restricted_showcase() {
            return Err(SessionError::UnsupportedCapability(
                "development manifest replacement is disabled in this distribution".into(),
            ));
        }
        if self.requires_dev_restart() {
            return Err(SessionError::Config(
                "execution health requires a new session; live manifest replacement is forbidden"
                    .into(),
            ));
        }
        self.ensure_engine_execution_healthy()
            .map_err(SessionError::EngineExecution)?;
        manifest.validate()?;
        let manifest_protocol = ProtocolVersion::parse(&manifest.protocol_version)
            .map_err(|e| SessionError::Protocol(e.to_string()))?;
        let protocol = negotiate_protocol(ProtocolVersion::current(), manifest_protocol)
            .map_err(|e| SessionError::Protocol(e.to_string()))?;
        if protocol.major != self.protocol.major {
            return Err(SessionError::Protocol(
                "manifest protocol major changed during live reload".into(),
            ));
        }
        if self.config.require_integrity || !manifest.integrity.root.is_empty() {
            manifest.verify_integrity()?;
        }
        self.ensure_manifest_view_execution_supported(&manifest)?;
        if !self.manifest.can_replace_presentation_with(&manifest) {
            return Err(SessionError::Config(
                "live manifest replacement changes execution or configuration; restart the session"
                    .into(),
            ));
        }
        if self.manifest != manifest {
            self.with_engine_host_turn(None, |session| {
                session.retire_browser_contacts_before_host_mutation("manifest-replaced");
                session.ensure_engine_execution_healthy()
            })
            .map_err(SessionError::EngineExecution)?;
            if self.navigation_layout.enabled {
                self.cancel_all_navigation("manifest replaced")
                    .map_err(SessionError::EngineExecution)?;
                self.navigation_layout.closed = false;
            }
            self.render_resources_verified = false;
            // Accepted frames retain their own Arc handles. A replacement
            // manifest starts a new, independently authorized cache lifetime.
            self.skia_backend.reset_manifest_resources();
            self.animation_writes.retire_all();
            self.animation_bindings.retire_all();
            self.animation_playback.retire_all();
            self.pending_native_animations = None;
            self.retained_animation_scene = None;
            self.committed_animation_sample = None;
        }
        self.protocol = protocol;
        self.manifest = manifest;
        self.invalidate_engine_host_environment();
        Ok(())
    }
    /// Enable bounded AppService console diagnostics before loading modules.
    /// Disabled by default so normal sessions retain their historical trace.
    pub fn set_dev_console_enabled(&mut self, enabled: bool) -> Result<(), BridgeError> {
        if enabled && is_restricted_showcase() {
            return Err(BridgeError::new(
                BridgeErrorCode::UnsupportedCapability,
                "development console is disabled in this distribution",
            ));
        }
        self.call_engine(
            CallTarget::Global {
                name: "__container_set_dev_console_enabled".into(),
            },
            vec![json!(enabled)],
        )?;
        Ok(())
    }

    pub fn config(&self) -> &SessionConfig {
        &self.config
    }
    pub fn protocol(&self) -> ProtocolVersion {
        self.protocol.clone()
    }
    pub fn app_service(&self) -> &ContainerRuntime {
        &self.app_service
    }
    pub fn app_service_mut(&mut self) -> &mut ContainerRuntime {
        // Hosts may replace the entire store with a persisted snapshot whose
        // local revision happens to match the previous store's revision.
        // Unrestricted host mutation may replace the stack or lifecycle as
        // well as storage. Previously issued DOM authorizations cannot survive.
        let retirement = self.with_engine_host_turn(None, |session| {
            session.retire_browser_contacts_before_host_mutation("host-state-mutated");
            session.reconcile_engine_storage()
        });
        if let Err(error) = retirement {
            // This compatibility accessor cannot return a reconciliation
            // error. Keep raw host edits possible, but forbid a realm whose
            // earlier successful writes could not be ordered before them.
            self.record_execution_fault(&error);
            self.invalidate_browser_presentation();
            let diagnostic = self.error_envelope(&error, String::new(), op::ERROR);
            self.queue_browser_retirement_message(diagnostic);
        }
        self.engine_storage_stamp = None;
        &mut self.app_service
    }
    pub fn view(&self) -> &ViewState {
        &self.view
    }

    /// Whether this session owns hash-verified immutable resources for its
    /// current manifest. Hosts may then request `useSessionResources` instead
    /// of copying every blob into each render request. Changing the manifest
    /// revokes this authority; retained frames do not grant it back.
    pub fn can_reuse_render_resources(&self) -> bool {
        self.render_resources_verified && !self.render_blobs.is_empty()
    }

    pub(super) fn view_execution_budget(&self) -> container_core::ViewExecutionBudget {
        let mut budget = container_core::ViewExecutionBudget::new(
            std::time::Duration::from_millis(self.config.view_execution.batch_timeout_ms),
        );
        if let Some(remaining) = self.remaining_engine_timeout() {
            budget.timeout = budget.timeout.min(remaining);
        }
        if let Some(deadline_ns) = self.view_deadline_ns.get() {
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos();
            let remaining = u128::from(deadline_ns).saturating_sub(now);
            let remaining =
                std::time::Duration::from_nanos(remaining.min(u128::from(u64::MAX)) as u64);
            budget.timeout = budget.timeout.min(remaining);
        }
        budget
    }
    /// Observe an existing concrete renderer without constructing one. DOM
    /// state, metadata and empty-frame checks must use this passive accessor.
    pub fn renderer_if_initialized(&self) -> Option<&SkiaRenderer> {
        self.skia_backend.renderer.peek()
    }

    /// Configured presentation ownership, available before any Skia use.
    pub fn page_render_mode(&self) -> container_render_skia::PageRenderMode {
        self.skia_backend.renderer.page_render_mode()
    }

    /// Accepted Skia revision; zero does not construct a renderer or grant
    /// authority to a browser document's independent presentation namespace.
    pub fn render_revision(&self) -> u64 {
        self.skia_backend.renderer.snapshot_revision()
    }

    pub fn renderer_backend(&self) -> &'static str {
        self.skia_backend.renderer.backend_name()
    }

    /// Borrow one accepted frame, its exact target and any already materialized
    /// pixels from the same passive backend peek. Does not initialize Skia or
    /// infer that a retained frame is the current route's presented document.
    pub fn accepted_page_observation(&self) -> Option<AcceptedPageObservation<'_>> {
        let observation =
            AcceptedPageObservation::from_renderer(self.skia_backend.renderer.peek()?)?;
        #[cfg(all(feature = "native-webgl", target_os = "macos"))]
        if self.has_gpu_layer() {
            return Some(AcceptedPageObservation {
                snapshot: None,
                ..observation
            });
        }
        Some(observation)
    }

    /// Observe configuration/allocation without creating a page object, raster
    /// surface, GPU context or snapshot. An empty backend reports zero/false.
    pub fn page_render_status(&self) -> PageRenderStatus {
        let renderer = self.skia_backend.renderer.peek();
        let mode = renderer.map_or(self.config.page_render_mode, SkiaRenderer::page_render_mode);
        PageRenderStatus {
            mode,
            backend: renderer.map_or_else(
                || SkiaRenderer::configured_backend_name(mode),
                Renderer::backend_name,
            ),
            page_object_initialized: renderer.is_some(),
            last_render_ms: renderer.map_or(0.0, SkiaRenderer::last_render_ms),
            native_surface: renderer.is_some_and(SkiaRenderer::has_native_surface),
            gpu_surface: renderer.is_some_and(SkiaRenderer::has_gpu_surface),
        }
    }

    /// Read the target of an exact accepted Skia revision. Application frame
    /// ids and browser document revisions are not substitute receipt tokens.
    pub fn render_target_for_revision(
        &self,
        revision: u64,
    ) -> Result<RenderTargetSize, BridgeError> {
        if revision == 0 || revision != self.render_revision() {
            return Err(BridgeError::new(
                BridgeErrorCode::Cancelled,
                "physical target requested for a stale render revision",
            ));
        }
        self.accepted_page_observation()
            .map(|observation| observation.target)
            .ok_or_else(|| {
                BridgeError::new(
                    BridgeErrorCode::Render,
                    "accepted render target unavailable",
                )
            })
    }

    /// Explicit snapshot request through an existing page backend. External
    /// frame mode preserves its on-demand software diagnostic behavior; passive
    /// accepted-page observations only borrow already materialized pixels.
    pub fn render_snapshot(&self) -> Option<RenderSnapshot> {
        #[cfg(all(feature = "native-webgl", target_os = "macos"))]
        if self.has_gpu_layer() {
            return self.capture_gpu_layer();
        }
        self.skia_backend
            .renderer
            .peek()
            .and_then(SkiaRenderer::snapshot)
    }

    /// A context is an attachment, not evidence that a surface was presented.
    /// This passive inspection never initializes a page object or Metal state.
    #[cfg(all(
        feature = "skia-gpu-metal",
        any(target_os = "macos", target_os = "ios")
    ))]
    pub fn has_metal_context(&self) -> bool {
        self.skia_backend
            .renderer
            .peek()
            .is_some_and(SkiaRenderer::has_metal_context)
    }

    /// Inspect the current GL attachment without initializing a renderer.
    #[cfg(feature = "skia-gpu-gles")]
    pub fn has_gles_context(&self) -> bool {
        self.skia_backend
            .renderer
            .peek()
            .is_some_and(SkiaRenderer::has_gles_context)
    }

    /// Legacy explicit Skia initialization. This is not a backend-neutral DOM
    /// layout/presentation API and does not grant presentation authority.
    /// Explicit diagnostic readback of the accepted scene at a physical size.
    /// This does not replace its frame namespace or retire presentation/input
    /// authority, unlike exposing an unrestricted mutable renderer borrow.
    pub fn capture_render_snapshot_at_size(
        &mut self,
        width: u32,
        height: u32,
    ) -> Result<RenderSnapshot, container_render_skia::RenderError> {
        let base = self
            .skia_backend
            .renderer
            .ensure_mut()
            .snapshot_at_size(width, height)?;
        #[cfg(all(feature = "native-webgl", target_os = "macos"))]
        if self.has_gpu_layer() {
            return self.composite_snapshot(&base);
        }
        Ok(base)
    }

    pub fn renderer(&self) -> &SkiaRenderer {
        self.skia_backend.renderer.ensure()
    }

    /// A host font is execution-owner configuration, installed before app.init.
    /// The independent Canvas owner retains it without initializing a page.
    pub fn install_portable_text_font(
        &mut self,
        font: container_render_skia::PortableFontData,
    ) -> Result<container_render_skia::PortableFontIdentity, SessionError> {
        if self.initialized
            || self.config.page_render_mode != container_render_skia::PageRenderMode::ExternalFrame
        {
            return Err(SessionError::Config(
                "external text font must be installed before app.init".into(),
            ));
        }
        self.skia_backend
            .renderer
            .install_portable_text_font(font)
            .map_err(|error| SessionError::Config(error.to_string()))
    }
    /// Legacy concrete mutation initializes Skia and keeps its invalidation.
    /// A renderer borrow never constitutes a browser presentation receipt.
    pub fn renderer_mut(&mut self) -> &mut SkiaRenderer {
        // An unrestricted borrow may replace the renderer with a different
        // frame/revision namespace. Known retained repaints use Session APIs.
        self.invalidate_browser_presentation();
        self.retire_all_owned_canvases();
        self.accepted_skia_scene = false;
        // Replacement can reuse the previous renderer's revision and frameId.
        // Retire page-owned presentation/geometry authority before exposing the
        // borrow; retained repaint and target staging use the typed APIs above.
        self.retire_skia_frame_authority();
        self.skia_backend.renderer.ensure_mut()
    }

    /// Attach a host-owned Metal device and command queue to the optional
    /// Ganesh renderer. The raw handles are Objective-C objects owned by the
    /// caller; Skia retains them while the context lives.
    ///
    /// # Safety
    ///
    /// `device` and `queue` must point to live retained MTLDevice and
    /// MTLCommandQueue objects from the same Metal device.
    #[cfg(all(
        feature = "skia-gpu-metal",
        any(target_os = "macos", target_os = "ios")
    ))]
    pub unsafe fn attach_metal_context(
        &mut self,
        device: *const c_void,
        queue: *const c_void,
    ) -> Result<(), SessionError> {
        self.skia_backend
            .renderer
            .ensure_mut()
            .attach_metal_context(device, queue)
            .map_err(|error| SessionError::Config(error.to_string()))
    }

    /// Render the latest committed frame into one drawable texture owned by
    /// the host. The host acquires and presents a fresh drawable per frame.
    ///
    /// # Safety
    ///
    /// `texture` must point to a live MTLTexture belonging to the current
    /// drawable and remain alive until the host commits its command buffer.
    #[cfg(all(
        feature = "skia-gpu-metal",
        any(target_os = "macos", target_os = "ios")
    ))]
    pub unsafe fn render_last_frame_to_metal_texture(
        &mut self,
        texture: *const c_void,
        width: u32,
        height: u32,
    ) -> Result<(), SessionError> {
        self.skia_backend
            .renderer
            .ensure_mut()
            .render_last_frame_to_metal_texture(texture, width, height)
            .map_err(|error| SessionError::Config(error.to_string()))
    }

    /// Present the last frame into a Metal texture with desktop chrome bands.
    ///
    /// # Safety
    ///
    /// Same requirements as [`Self::render_last_frame_to_metal_texture`].
    #[cfg(all(
        feature = "skia-gpu-metal",
        any(target_os = "macos", target_os = "ios")
    ))]
    pub unsafe fn render_last_frame_to_metal_texture_with_chrome(
        &mut self,
        texture: *const c_void,
        width: u32,
        height: u32,
        chrome: &container_render_skia::DesktopChromePaint,
    ) -> Result<(), SessionError> {
        self.skia_backend
            .renderer
            .ensure_mut()
            .render_last_frame_to_metal_texture_with_chrome(texture, width, height, chrome)
            .map_err(|error| SessionError::Config(error.to_string()))
    }

    /// Attach the current host OpenGL ES context to the runtime renderer.
    /// The host must call this on the same thread that owns the EGL context.
    #[cfg(feature = "skia-gpu-gles")]
    pub fn attach_gles_context(&mut self) -> Result<(), SessionError> {
        self.skia_backend
            .renderer
            .ensure_mut()
            .attach_gles_context()
            .map_err(|error| SessionError::Config(error.to_string()))
    }

    /// Attach a current host GL context using its explicit platform resolver.
    /// The context and subsequent calls stay on the Session owner thread.
    #[cfg(feature = "skia-gpu-gles")]
    pub fn attach_gl_context_with(
        &mut self,
        resolver: impl FnMut(&str) -> *const c_void,
    ) -> Result<(), SessionError> {
        self.skia_backend
            .renderer
            .ensure_mut()
            .attach_gl_context_with(resolver)
            .map_err(|error| SessionError::Config(error.to_string()))
    }

    /// Render the last committed frame into a host-owned GLES framebuffer.
    /// The host performs the EGL swap after this call returns.
    #[cfg(feature = "skia-gpu-gles")]
    pub fn render_last_frame_to_gles_framebuffer(
        &mut self,
        framebuffer: u32,
        width: u32,
        height: u32,
    ) -> Result<(), SessionError> {
        self.skia_backend
            .renderer
            .ensure_mut()
            .render_last_frame_to_gles_framebuffer(framebuffer, width, height)
            .map_err(|error| SessionError::Config(error.to_string()))
    }

    /// Present the last frame into a GLES framebuffer with desktop chrome bands.
    #[cfg(feature = "skia-gpu-gles")]
    pub fn render_last_frame_to_gles_framebuffer_with_chrome(
        &mut self,
        framebuffer: u32,
        width: u32,
        height: u32,
        chrome: &container_render_skia::DesktopChromePaint,
    ) -> Result<(), SessionError> {
        self.skia_backend
            .renderer
            .ensure_mut()
            .render_last_frame_to_gles_framebuffer_with_chrome(framebuffer, width, height, chrome)
            .map_err(|error| SessionError::Config(error.to_string()))
    }
}
