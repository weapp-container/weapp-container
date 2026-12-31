impl Simulator {
    pub fn from_pack_dir(
        path: impl AsRef<Path>,
        config: SimulatorConfig,
    ) -> Result<Self, SimulatorError> {
        Self::load_pack(path, config, RasterPresentationPolicy::Synchronous, false)
    }

    pub(crate) fn from_preview_pack_dir(
        path: impl AsRef<Path>,
        config: SimulatorConfig,
    ) -> Result<Self, SimulatorError> {
        Self::load_pack(path, config, RasterPresentationPolicy::Synchronous, true)
    }

    /// Load a developer Raster session whose ready/input authority requires
    /// exact owner-issued presentation receipts. The policy is enabled before
    /// app.init and follows the current Session across development reloads.
    /// This does not attach HTTP/RAF/input consumers or change the CLI default.
    pub fn from_dev_raster_pack_dir(
        path: impl AsRef<Path>,
        config: SimulatorConfig,
    ) -> Result<Self, SimulatorError> {
        Self::load_pack(path, config, RasterPresentationPolicy::ExplicitDev, false)
    }

    fn load_pack(
        path: impl AsRef<Path>,
        mut config: SimulatorConfig,
        policy: RasterPresentationPolicy,
        preview: bool,
    ) -> Result<Self, SimulatorError> {
        crate::apply_launch_route_query(&mut config)?;
        let root = path.as_ref().to_path_buf();
        if !root.is_dir() {
            return Err(SimulatorError::InvalidPack(root));
        }
        if config.session_id.trim().is_empty() {
            return Err(SimulatorError::Config("session_id cannot be empty".into()));
        }
        if !engine_provider_compiled(config.engine) {
            return Err(SimulatorError::EngineUnavailable {
                engine: config.engine,
            });
        }
        let ValidatedPack {
            manifest_bytes,
            manifest,
            blobs,
        } = read_validated_pack(&root)?;
        let host_config = SessionConfig {
            session_id: config.session_id.clone(),
            engine: config.engine,
            page_render_mode: config.page_render_mode,
            renderer_override: config.renderer_override,
            browser_view_enabled: config.browser_view_enabled,
            view_execution: config.view_execution.clone(),
            host: HostMetadata {
                kind: HostKind::Desktop,
                platform: "simulator".to_owned(),
                version: "weapp-simulator/0.1".to_owned(),
                window_width: config.viewport.width.max(0.0) as u32,
                window_height: config.viewport.height.max(0.0) as u32,
                ..HostMetadata::default()
            },
            ..SessionConfig::default()
        };
        let mut host = HostSession::from_manifest_json(&manifest_bytes, host_config)?;
        if !config.host_fixtures.is_empty() {
            host.session_mut()
                .ok_or(HostSessionError::NotLoaded)?
                .set_host_methods(config.host_fixtures.methods())
                .map_err(HostSessionError::from)?;
        }
        let mut dev_location = None;
        let mut dev_opened_location = None;
        let mut dev_last_share = None;
        if config.dev_network {
            let provider = DevNetworkProvider::new();
            dev_location = Some(provider.location_handle());
            dev_opened_location = Some(provider.opened_location_handle());
            dev_last_share = Some(provider.share_handle());
            host.session_mut()
                .ok_or(HostSessionError::NotLoaded)?
                .set_provider(Box::new(provider));
        }
        // Preview admission requires a pristine session. Install it before
        // macOS registers the real memory-pressure producer as a host service.
        let preview_wx = preview && config.browser_view_enabled && !manifest.is_game();
        if preview_wx {
            host.session_mut()
                .ok_or(HostSessionError::NotLoaded)?
                .enable_preview_wx(&config.host_fixtures.wx)?;
        }
        let mut memory_warning = None;
        if !manifest.is_game()
            && config.memory_warning_provider == MemoryWarningProviderMode::Auto
        {
            if let Some(source) = PlatformMemoryPressureSource::try_start() {
                if preview_wx && ["wx.onMemoryWarning", "wx.offMemoryWarning"]
                    .iter()
                    .any(|name| config.host_fixtures.wx.contains_key(*name))
                {
                    return Err(SimulatorError::Config(
                        "preview fixture conflicts with the native memory warning provider".into(),
                    ));
                }
                let session = host.session_mut().ok_or(HostSessionError::NotLoaded)?;
                if !config.dev_network {
                    session.set_provider(Box::new(SimulatorSandboxProvider::new()));
                }
                session
                    .configure_host_services(container_runtime::HostServicesConfig {
                        application: container_runtime::TrustedApplication {
                            host_app_id: "weapp-simulator".to_owned(),
                            tenant_id: "simulator".to_owned(),
                            publisher_id: "simulator".to_owned(),
                            app_id: "simulator-app".to_owned(),
                            environment: "develop".to_owned(),
                            version: "0.1.0".to_owned(),
                            pack_root: manifest.integrity.root.clone(),
                        },
                        account: container_runtime::HostAccount {
                            principal_id: None,
                            epoch: SIMULATOR_MEMORY_WARNING_ACCOUNT_EPOCH,
                        },
                        apis: vec!["wx.onMemoryWarning".to_owned()],
                        sync_values: BTreeMap::new(),
                    })
                    .map_err(HostSessionError::from)?;
                memory_warning = Some(SimulatorMemoryWarningHost::new(
                    source,
                    config.session_id.clone(),
                    SIMULATOR_MEMORY_WARNING_ACCOUNT_EPOCH,
                ));
            }
        }
        match policy {
            RasterPresentationPolicy::Synchronous => {}
            RasterPresentationPolicy::ExplicitDev => host
                .session_mut()
                .ok_or(HostSessionError::NotLoaded)?
                .enable_dev_raster_presentation()?,
        }
        let route = route_for_manifest(config.route.as_deref(), None, &manifest);
        let profile = config.renderer_override.unwrap_or_else(|| {
            manifest.renderer_profile_for_route(route.as_deref().unwrap_or_default())
        });
        if profile == RendererProfile::WebView {
            RenderTargetSize::for_viewport(config.viewport, config.render_scale)
                .map_err(HostSessionError::from)?;
        } else {
            host.validate_skia_render_target(config.viewport, config.render_scale)?;
            host.stage_skia_render_target(config.viewport, config.render_scale)?;
        }
        let session_base_id = config.session_id.clone();
        Ok(Self {
            root,
            manifest,
            blobs,
            host,
            config,
            session_base_id,
            session_generation: 0,
            next_request: 1,
            trace: TraceHistory::default(),
            dev_errors: Vec::new(),
            dev_console: Vec::new(),
            dev_network: None,
            dev_wx: Default::default(),
            #[cfg(feature = "quickjs-native")]
            dev_workers: Default::default(),
            pending_media: None,
            pending_scan: None,
            dev_location,
            pending_choose_location: None,
            dev_opened_location,
            dev_last_share,
            last_location_update: None,
            memory_warning,
            pending_host_requests: Vec::new(),
            started: false,
            elapsed_ms: 0,
            host_clock_ns: 0,
            #[cfg(target_os = "macos")]
            display_clock: None,
            rendered_state: None,
            last_render_attempt: None,
            browser_render_request: None,
            browser_requested_state: None,
            next_browser_render_revision: 1,
            prepared_browser_state: None,
            pending_browser_dev_pack: None,
        })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn manifest(&self) -> &ContainerManifestV1 {
        &self.manifest
    }

    /// Return the active bridge session identifier for host input adapters.
    ///
    /// Web and desktop surfaces use this to construct pointer envelopes that
    /// enter the same session as lifecycle, data and render messages. Keeping
    /// the value here avoids hard-coding the default `simulator-1` id in a
    /// surface implementation.
    pub fn session_id(&self) -> &str {
        &self.config.session_id
    }

    pub fn host(&self) -> &HostSession {
        &self.host
    }

    pub fn host_mut(&mut self) -> &mut HostSession {
        &mut self.host
    }

    pub fn viewport(&self) -> Rect {
        self.config.viewport
    }

    pub fn render_scale(&self) -> f64 {
        self.config.render_scale
    }

    pub fn current_renderer_profile(&self) -> RendererProfile {
        if let Some(profile) = self.config.renderer_override {
            return profile;
        }
        if let Some(page) = self
            .host
            .session()
            .and_then(|session| session.app_service().pages().current())
        {
            return self.manifest.renderer_profile_for_route(&page.path);
        }
        // Before startup, use the same canonical route selection as run().
        // Public route options may contain a leading slash or name a route
        // removed by a reload; profile selection must follow the actual page.
        let route = route_for_manifest(self.config.route.as_deref(), None, &self.manifest);
        self.manifest
            .renderer_profile_for_route(route.as_deref().unwrap_or_default())
    }

    /// Whether the retained manifest scene belongs to the visible Skia page.
    /// Navigation changes page authority before its next scheduled render;
    /// an older native frame can still exist while a DOM page owns the View.
    /// Presentation settings may be staged in that interval, but must not
    /// repaint or publish the previous page as the new page's accepted scene.
    pub fn has_current_skia_scene(&self) -> bool {
        self.host
            .session()
            .is_some_and(|session| session.has_current_skia_scene())
    }

    /// Reading a request does not consume it. Owners compare its revision and
    /// dispatch `view.prepare` through this simulator when ready to transact.
    pub fn browser_render_request(&self) -> Option<&BrowserRenderRequest> {
        (self.current_renderer_profile() == RendererProfile::WebView)
            .then_some(self.browser_render_request.as_ref())
            .flatten()
    }

    /// End old browser input authority before a primary preview transfer or
    /// disconnect. Cancellation hooks settle before the next document request.
    pub fn retire_browser_preview(&mut self, reason: &str) -> Result<BridgeBatch, SimulatorError> {
        let mut batch = self.host.retire_browser_preview(reason)?;
        self.retire_preview_wx(&mut batch)?;
        self.record_preview_retirement(batch, reason)
    }

    /// Trusted owner-lane retirement for either presenter. It consumes
    /// software touch/scroll captures as well as browser contacts, without
    /// cloning a Session or starting a second runtime.
    pub fn retire_dev_preview(&mut self, reason: &str) -> Result<BridgeBatch, SimulatorError> {
        let batch = self.host.retire_dev_preview(reason)?;
        self.record_preview_retirement(batch, reason)
    }

    fn record_preview_retirement(
        &mut self,
        batch: BridgeBatch,
        reason: &str,
    ) -> Result<BridgeBatch, SimulatorError> {
        self.reconcile_browser_dev_pack();
        let request_id = format!("sim-{}", self.next_request);
        self.next_request = self.next_request.saturating_add(1);
        self.trace.push(
            &BridgeEnvelope::request(
                self.config.session_id.clone(),
                request_id,
                "view.retire",
                json!({"reason":reason}),
            ),
            &batch,
        );
        if self.current_renderer_profile() == RendererProfile::WebView {
            self.prepared_browser_state = None;
            self.rendered_state = None;
            self.last_render_attempt = None;
            self.browser_requested_state = None;
            if self.started {
                self.queue_browser_render()?;
            }
        }
        Ok(batch)
    }

    /// Apply development presentation settings on the runtime's owning thread.
    /// Density alone repaints the accepted tree, preserving stateful View
    /// expressions and device pixelRatio. Logical resize invokes host hooks.
    /// Target/backend validation happens before callbacks or state mutation.
    pub fn apply_presentation(
        &mut self,
        viewport: Rect,
        render_scale: f64,
    ) -> Result<BridgeBatch, SimulatorError> {
        if viewport.width <= 0.0
            || viewport.height <= 0.0
            || viewport.width.fract() != 0.0
            || viewport.height.fract() != 0.0
            || viewport.x != 0.0
            || viewport.y != 0.0
        {
            return Err(SimulatorError::Config(
                "presentation requires positive integer logical dimensions at origin".into(),
            ));
        }
        if self.current_renderer_profile() == RendererProfile::WebView {
            RenderTargetSize::for_viewport(viewport, render_scale)
                .map_err(HostSessionError::from)?;
            if viewport == self.config.viewport {
                // Browser density/zoom does not evaluate the View program or
                // mutate simulated device DPR. DOM owns its physical pixels.
                self.config.render_scale = render_scale;
                return Ok(BridgeBatch::new(Vec::new()));
            }
            let bytes = match self
                .host
                .notify_viewport_resize_json(viewport.width as u32, viewport.height as u32)
            {
                Ok(bytes) => bytes,
                Err(error) => {
                    // An engine/boundary failure can occur after provider
                    // geometry and old input authority changed. JavaScript
                    // hook diagnostics normally return an accepted batch.
                    // For this transport failure restore host dimensions,
                    // retaining all application side effects, and request a
                    // fresh browser transaction for the accepted dimensions.
                    self.reconcile_browser_dev_pack();
                    let restore = self.host.notify_viewport_resize_json(
                        self.config.viewport.width as u32,
                        self.config.viewport.height as u32,
                    );
                    self.prepared_browser_state = None;
                    if self.started && self.current_renderer_profile() == RendererProfile::WebView {
                        self.queue_browser_render()?;
                    }
                    return Err(match restore {
                        Ok(_) => SimulatorError::Host(error),
                        Err(restore) => SimulatorError::Config(format!(
                            "{error}; restoring browser viewport reported: {restore}"
                        )),
                    });
                }
            };
            let batch = serde_json::from_slice(&bytes)?;
            self.reconcile_browser_dev_pack();
            self.config.viewport = viewport;
            self.config.render_scale = render_scale;
            self.prepared_browser_state = None;
            if self.started && self.current_renderer_profile() == RendererProfile::WebView {
                self.queue_browser_render()?;
            }
            return Ok(batch);
        }
        self.host
            .validate_skia_render_target(viewport, render_scale)?;
        if viewport == self.config.viewport {
            if self.host.repaint_current_skia_page(render_scale)?.is_none() {
                // The first scene is scheduled by the normal owner pump.
                // Stage its validated target without evaluating View early
                // or committing a retained frame from a different page.
                self.host.stage_skia_render_target(viewport, render_scale)?;
            }
            self.config.render_scale = render_scale;
            return Ok(BridgeBatch::new(Vec::new()));
        }
        self.apply_skia_logical_resize(viewport, render_scale)
    }

    /// Replace the loaded pack during development and execute its deterministic
    /// startup sequence.  A fully constructed candidate is prepared before it
    /// replaces the current instance, so invalid manifests or missing blobs
    /// leave the previous running app untouched.
    pub fn apply_dev_pack(
        &mut self,
        path: impl AsRef<Path>,
    ) -> Result<(DevReloadKind, SimulatorReport), SimulatorError> {
        self.reconcile_browser_dev_pack();
        if self.pending_browser_dev_pack.is_some() {
            return Err(SimulatorError::Config(
                "browser development pack awaits its presentation outcome".into(),
            ));
        }
        let reload_started = Instant::now();
        // Session is the only policy source. In particular, a caller may have
        // used the runtime's pre-init opt-in through host_mut; no simulator
        // mirror flag/config may silently reset it during candidate startup.
        let previous_session = self.host.session().ok_or(HostSessionError::NotLoaded)?;
        let raster_policy = previous_session.raster_presentation_policy();
        // Public dispatch/host access can activate a Session before run()
        // reaches its final simulator bookkeeping, including partial startup.
        // Replacing that runtime under the same identity would let stale
        // same-valued tickets/envelopes target the replacement.
        let previously_active = self.started
            || previous_session.initialized()
            || !previous_session.app_service().pages().is_empty();
        let mut next = Self::load_pack(&path, self.config.clone(), raster_policy, true)?;
        next.set_trace_retention(self.trace.retention);
        let game_transition = self.manifest.is_game() || next.manifest.is_game();
        let reload = if !game_transition
            && (!previously_active || self.started)
            && classify_manifest_reload(&self.manifest, &next.manifest) == DevReloadKind::InPlace
            && !dev_reload::requires_view_script_restart(
                &self.manifest,
                &self.blobs,
                &next.manifest,
                &next.blobs,
            )
            && !dev_reload::requires_component_restart(
                &self.manifest,
                &self.blobs,
                &next.manifest,
                &next.blobs,
            ) {
            DevReloadKind::InPlace
        } else {
            DevReloadKind::Restart
        };
        // Keep the configured route when it still exists, otherwise preserve
        // the visible page if the new pack contains it, and finally fall back
        // to the first declared route. This makes a route deletion during HMR
        // deterministic instead of accidentally rendering an unrelated first
        // template under an invalid path.
        let current_route = self
            .host
            .session()
            .and_then(|session| session.app_service().pages().current())
            .map(|page| page.path.as_str());
        let selected_route = if next.manifest.is_game() {
            None
        } else {
            Some(
                route_for_manifest(next.config.route.as_deref(), current_route, &next.manifest)
                    .ok_or_else(|| {
                        SimulatorError::Config("manifest has no routes; pass --route".into())
                    })?,
            )
        };
        next.config.route = selected_route.clone();
        // Full restarts receive a new session id before their isolated startup
        // run. This lets the candidate validate the exact bridge identity that
        // will be published to Web/desktop hosts, while stale envelopes from
        // the previous session fail the runtime session check.
        let next_generation = if previously_active && reload == DevReloadKind::Restart {
            self.session_generation.checked_add(1).ok_or_else(|| {
                SimulatorError::Config(
                    "ERR_RENDER: development session generation exhausted".into(),
                )
            })?
        } else {
            self.session_generation
        };
        if previously_active && reload == DevReloadKind::Restart {
            next.config.session_id = format!("{}-reload-{}", self.session_base_id, next_generation);
            next = Self::load_pack(path, next.config.clone(), raster_policy, true)?;
            next.set_trace_retention(self.trace.retention);
            next.config.route = selected_route;
        }
        // A pristine pre-run runtime has no state to keep. An activated runtime
        // without completed simulator bookkeeping was classified Restart above
        // and must retire with a fresh identity before its host is replaced.
        if !self.started || reload == DevReloadKind::Restart {
            // Full startup belongs only to a replacement session. Replaying
            // app modules or lifecycle hooks while validating a style/template
            // update would duplicate initialization effects in a throwaway
            // instance, even though the live AppService remains unchanged.
            next.run_dev()?;
            if previously_active {
                if raster_policy == RasterPresentationPolicy::ExplicitDev {
                    self.retire_dev_preview("session-restarted")?;
                } else if self.current_renderer_profile() == RendererProfile::WebView {
                    self.retire_browser_preview("session-restarted")?;
                }
            }
            // Keep the supervisor's normalized trace across a full session
            // restart.  `next` is intentionally isolated while it is
            // validated and started, but replacing the running instance must
            // not erase the history that the Web/desktop diagnostics expose.
            // Request sequencing also remains monotonic so a new session
            // cannot reuse an id that already appears in the trace.
            let previous_next_request = self.next_request;
            let candidate_requests = next.next_request.saturating_sub(1);
            self.trace
                .append(next.trace, previous_next_request.saturating_sub(1));
            self.dev_errors = next.dev_errors;
            self.dev_console.extend(next.dev_console);
            self.trim_dev_console();
            if let Some(network) = self.dev_network.as_mut() {
                network.cancel_all();
            }
            self.pending_media = None;
            self.pending_scan = None;
            self.pending_choose_location = None;
            self.dev_wx = next.dev_wx;
            #[cfg(feature = "quickjs-native")]
            {
                self.dev_workers = next.dev_workers;
            }
            self.dev_location = next.dev_location;
            self.dev_opened_location = next.dev_opened_location;
            self.dev_last_share = next.dev_last_share;
            self.last_location_update = None;
            self.memory_warning = next.memory_warning;
            self.pending_host_requests = next.pending_host_requests;
            self.root = next.root;
            self.manifest = next.manifest;
            self.blobs = next.blobs;
            self.host = next.host;
            self.config = next.config;
            self.session_generation = next_generation;
            self.next_request = previous_next_request.saturating_add(candidate_requests);
            self.started = next.started;
            self.elapsed_ms = next.elapsed_ms;
            self.host_clock_ns = next.host_clock_ns;
            self.rendered_state = next.rendered_state;
            self.last_render_attempt = next.last_render_attempt;
            self.browser_render_request = next.browser_render_request;
            self.browser_requested_state = next.browser_requested_state;
            self.next_browser_render_revision = next.next_browser_render_revision;
            self.prepared_browser_state = next.prepared_browser_state;
            self.pending_browser_dev_pack = None;
            return Ok((reload, self.report("passed")));
        }

        if self.current_renderer_profile() == RendererProfile::WebView {
            let route = self
                .host
                .session()
                .and_then(|session| session.app_service().pages().current())
                .map(|page| page.path.clone())
                .ok_or_else(|| {
                    SimulatorError::Config("no visible browser page to reload".into())
                })?;
            let payload = json!({
                "templateId":next.template_for_route(&route)?,
                "blobs":next.render_blobs_value(),
                "styleIds":next.manifest.route_style_ids(&route)?,
                "viewport":self.config.viewport,
            });
            // Candidate preflight projects accepted component snapshots and
            // validated style IR. Browser layout/pixels are never synthesized
            // here. Rejected input leaves the old metadata and lease intact.
            let accepted_generation = self
                .host
                .session()
                .expect("live session")
                .browser_dev_presentation_generation()
                .checked_add(1)
                .ok_or_else(|| SimulatorError::Config("development generation exhausted".into()))?;
            let revision = self.next_browser_render_revision;
            let next_revision = revision.checked_add(1).ok_or_else(|| {
                SimulatorError::Config("browser render request revision exhausted".into())
            })?;
            let batch = self
                .host
                .replace_browser_dev_presentation(&mut next.host, &payload)?;
            self.record_dev_console(&batch);
            self.dev_errors = batch
                .messages
                .into_iter()
                .filter(|message| message.op == op::ERROR)
                .collect();
            let mut render = payload;
            let object = render.as_object_mut().expect("development render object");
            object.remove("blobs");
            object.insert("useSessionResources".into(), json!(true));
            self.next_browser_render_revision = next_revision;
            self.pending_browser_dev_pack = Some(PendingBrowserDevPack {
                root: next.root,
                manifest: next.manifest,
                blobs: next.blobs,
                elapsed_ms: reload_started.elapsed().as_millis(),
                accepted_generation,
                previous_request: self.browser_render_request.take(),
                previous_requested_state: self.browser_requested_state.take(),
                previous_rendered_state: self.rendered_state.take(),
                previous_attempt: self.last_render_attempt.take(),
                previous_prepared: self.prepared_browser_state.take(),
            });
            self.browser_render_request = Some(BrowserRenderRequest {
                version: container_ir::VIEW_PRESENTATION_VERSION.into(),
                revision: revision.to_string(),
                render,
            });
            self.browser_requested_state = self.current_render_state();
            return Ok((reload, self.report("staged")));
        }

        // Prepare and accept one isolated presentation candidate. Failed
        // evaluation never invalidates the active manifest, input or resources.
        let route = self
            .host
            .session()
            .and_then(|session| {
                session
                    .app_service()
                    .pages()
                    .current()
                    .map(|page| page.path.clone())
            })
            .or_else(|| self.config.route.clone())
            .or_else(|| next.manifest.routes.first().map(|entry| entry.path.clone()))
            .ok_or_else(|| SimulatorError::Config("manifest has no routes; pass --route".into()))?;
        let template_id = next.template_for_route(&route)?;
        let frame_id = self
            .host
            .session()
            .and_then(|session| {
                session
                    .accepted_page_observation()
                    .map(|observation| observation.frame)
            })
            .map(|frame| frame.frame_id.saturating_add(1))
            .unwrap_or(1);
        let render_payload = json!({
            "templateId": template_id,
            "blobs": next.render_blobs_value(),
            "styleIds": next.manifest.route_style_ids(&route)?,
            "viewport": self.config.viewport,
            "frameId": frame_id,
        });

        let rendered_state = self.current_render_state();
        let request_id = format!("sim-{}", self.next_request);
        self.next_request = self.next_request.saturating_add(1);
        let reload_request = BridgeEnvelope::request(
            self.config.session_id.clone(),
            request_id,
            "view.reload",
            json!({"integrity":next.manifest.integrity.root}),
        );
        let request_id = format!("sim-{}", self.next_request);
        self.next_request = self.next_request.saturating_add(1);
        let render_request = BridgeEnvelope::request(
            self.config.session_id.clone(),
            request_id,
            op::RENDER_COMMIT,
            render_payload,
        );
        let render_batch = self
            .host
            .replace_dev_presentation_request(&mut next.host, &render_request)?;
        self.trace
            .push(&reload_request, &BridgeBatch::new(Vec::new()));
        // Retain reload metadata separately from the actual presentation
        // transaction. Its response batch acknowledges this exact render
        // payload, so recording it against view.reload loses operation identity.
        self.trace.push(&render_request, &render_batch);
        self.record_dev_console(&render_batch);
        self.dev_errors = render_batch
            .messages
            .into_iter()
            .filter(|message| message.op == op::ERROR)
            .collect();

        self.root = next.root;
        self.manifest = next.manifest;
        self.blobs = next.blobs;
        self.elapsed_ms = reload_started.elapsed().as_millis();
        // Ready hooks can invalidate state after this frame was built. Keep
        // the consumed input revision so the next pump renders their writes.
        self.last_render_attempt = rendered_state.clone();
        self.rendered_state = rendered_state;
        Ok((reload, self.report("passed")))
    }

    /// Materialize the retained normalized records. Headless runs retain all
    /// records by default. Consult [`Self::trace_summary`] before treating
    /// this list as complete evidence when using bounded retention.
    pub fn trace(&self) -> Vec<Value> {
        self.trace
            .records
            .iter()
            .map(|record| {
                serde_json::from_slice(&record.bytes)
                    .expect("retained trace records contain valid JSON")
            })
            .collect()
    }

    /// Drain error events from successful internal startup/reload dispatches.
    /// Externally returned dispatch/pump batches are never copied here, so a
    /// development surface can publish each error once without parsing trace
    /// history or duplicating timer/input failures.
    pub fn take_dev_errors(&mut self) -> BridgeBatch {
        BridgeBatch::new(std::mem::take(&mut self.dev_errors))
    }

    /// Console entries retained for the current development session.
    pub fn console_entries(&self) -> &[Value] {
        &self.dev_console
    }

    /// Current page path, query, and AppData for development surfaces.
    pub fn current_page_state(&self) -> Option<Value> {
        let page = self.host.session()?.app_service().pages().current()?;
        Some(json!({
            "id": page.id.0.to_string(),
            "path": page.path,
            "query": page.query,
            "data": page.data,
        }))
    }

    /// Current storage snapshot for development surfaces.
    pub fn storage_state(&self) -> Option<Value> {
        serde_json::to_value(self.host.session()?.storage_snapshot()).ok()
    }

    /// Recent `wx.request` records for development surfaces.
    pub fn network_entries(&self) -> &[Value] {
        self.dev_network
            .as_ref()
            .map(DevNetworkRuntime::entries)
            .unwrap_or(&[])
    }

    /// Page stack identities for development surfaces.
    pub fn page_stack_state(&self) -> Option<Value> {
        let pages = self.host.session()?.app_service().pages();
        Some(json!(pages
            .iter()
            .map(|page| json!({
                "id": page.id.0.to_string(),
                "path": page.path,
                "query": page.query,
            }))
            .collect::<Vec<_>>()))
    }

    fn record_dev_console(&mut self, batch: &BridgeBatch) {
        if !self.config.dev_console {
            return;
        }
        self.dev_console.extend(console_entries_from_batch(batch));
        self.trim_dev_console();
    }

    fn trim_dev_console(&mut self) {
        const MAX_CONSOLE_ENTRIES: usize = 200;
        if self.dev_console.len() > MAX_CONSOLE_ENTRIES {
            let drain = self.dev_console.len() - MAX_CONSOLE_ENTRIES;
            self.dev_console.drain(..drain);
        }
    }

    /// Configure retained history without changing app, timer or bridge
    /// state. Lowering the budget immediately evicts older records. Any loss
    /// remains visible after switching back to full retention.
    pub fn set_trace_retention(&mut self, retention: TraceRetention) {
        self.trace.set_retention(retention);
    }

    pub fn trace_summary(&self) -> TraceSummary {
        self.trace.summary()
    }

    pub fn blob(&self, pointer: &str) -> Option<&[u8]> {
        self.blobs.get(pointer).map(Vec::as_slice)
    }

    fn uses_browser_queries(&self) -> bool {
        self.config.browser_view_enabled
            && self.config.renderer_override != Some(RendererProfile::Skia)
            && !self.manifest.is_game()
    }

    pub(crate) fn run_dev(&mut self) -> Result<SimulatorReport, SimulatorError> {
        #[cfg(feature = "quickjs-native")]
        if self.uses_browser_queries() && self.config.engine == EngineKind::Quickjs && self.config.dev_network {
            self.dev_workers = dev_worker::DevWorkers::from_pack(&self.manifest, &self.blobs)
                .map_err(SimulatorError::Config)?;
            if self.dev_workers.available() {
                self.host.session_mut()
                    .ok_or(HostSessionError::NotLoaded)?
                    .enable_preview_worker(self.dev_workers.total_source_bytes())?;
            }
        }
        self.run()
    }

    /// Execute the deterministic startup path used by the app embedding
    /// examples: app.init (with all declared modules), launch, page.push, then
    /// either a manifest-backed Skia commit or a browser presentation request.
    pub fn run(&mut self) -> Result<SimulatorReport, SimulatorError> {
        if self.started {
            return Ok(self.report("passed"));
        }
        let started = Instant::now();
        if self.config.dev_console {
            self.host
                .session_mut()
                .ok_or(HostSessionError::NotLoaded)?
                .set_dev_console_enabled(true)
                .map_err(HostSessionError::from)?;
        }
        let route = (!self.manifest.is_game())
            .then(|| self.selected_route())
            .transpose()?;
        let launch_options = if self.config.launch_options.is_object() {
            self.config.launch_options.clone()
        } else {
            return Err(SimulatorError::Config(
                "launch_options must be a JSON object".into(),
            ));
        };
        let mut init = Map::new();
        init.insert("launchOptions".into(), launch_options);
        // Preload verified view resources in the same startup batch so the
        // runtime can attach concrete components before Page.onLoad.
        init.insert("blobs".into(), self.render_blobs_value());
        let modules = self.module_payload()?;
        if !modules.is_empty() {
            init.insert("modules".into(), Value::Array(modules));
        }
        // Both startup paths queue queries until the first browser ACK.
        if self.uses_browser_queries() {
            self.dispatch_startup(
                op::VIEW_QUERY_ENABLE,
                json!({"version": "1.0", "scope": "session"}),
            )?;
        }
        self.dispatch_startup(op::APP_INIT, Value::Object(init))?;
        self.dispatch_startup(
            op::APP_LIFECYCLE,
            json!({"event": "launch", "options": self.config.launch_options}),
        )?;
        if let Some(route) = route {
            self.dispatch_startup(
                op::PAGE_PUSH,
                json!({"path": route, "query": self.config.launch_options.get("query").cloned().unwrap_or_else(|| json!({})), "data": self.config.initial_data}),
            )?;
            let rendered_state = self.current_render_state();
            let rendered = self.render_current_page()?;
            if self.current_renderer_profile() != RendererProfile::WebView {
                if let Some(error) = dev_render_error(&rendered) {
                    return Err(error);
                }
            }
            self.dev_errors.extend(
                rendered
                    .messages
                    .into_iter()
                    .filter(|message| message.op == op::ERROR),
            );
            if self.current_renderer_profile() != RendererProfile::WebView {
                self.last_render_attempt = rendered_state.clone();
                self.rendered_state = rendered_state;
            }
        }
        self.started = true;
        let now_ns = unix_time_ns();
        self.host_clock_ns = now_ns;
        #[cfg(target_os = "macos")]
        let synthetic_start = self.display_clock.is_none();
        #[cfg(not(target_os = "macos"))]
        let synthetic_start = true;
        if self.manifest.is_game() && synthetic_start {
            // Headless games expect one deterministic startup frame. A live
            // display owner must instead wait for its first real refresh.
            self.host_clock_ns = now_ns.saturating_add(20_000_000);
            self.pump_with_render(self.host_clock_ns, true)?;
        }
        self.elapsed_ms = started.elapsed().as_millis();
        Ok(self.report("passed"))
    }

    /// Move the host clock forward and pump timers plus any invalidated page
    /// frame. `advance_ms` is capped so a script cannot stall the process.
    /// The base is the later of the previous pump and the wall clock, because
    /// guest `setTimeout` deadlines use `Date.now()`.
    pub fn advance_host_clock(&mut self, advance_ms: u64) -> Result<BridgeBatch, SimulatorError> {
        if !self.started {
            return Err(SimulatorError::Config(
                "host clock advance requires a started session".into(),
            ));
        }
        if advance_ms > 60_000 {
            return Err(SimulatorError::Config(
                "host clock advance must be at most 60000 ms".into(),
            ));
        }
        let base = self.host_clock_ns.max(unix_time_ns());
        self.host_clock_ns = base.saturating_add(advance_ms.saturating_mul(1_000_000));
        self.pump_with_render(self.host_clock_ns, true)
    }

    /// Execute one JSONL script. Blank lines and `#` comments are ignored.
    /// A line `{"simulatorControl":"advance","advanceMs":N}` pumps the host
    /// clock and is not delivered to the guest. Every other line is one
    /// bridge envelope or batch.
    pub fn execute_headless_script(&mut self, source: &str) -> Result<Vec<Value>, SimulatorError> {
        let mut output = Vec::new();
        for (index, line) in source.lines().enumerate() {
            let line_number = index + 1;
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let value: Value =
                serde_json::from_str(line).map_err(|error| SimulatorError::Jsonl {
                    line: line_number,
                    message: error.to_string(),
                })?;
            if value.get("simulatorControl").is_some() {
                if value.get("protocolVersion").is_some() || value.get("op").is_some() {
                    return Err(SimulatorError::Jsonl {
                        line: line_number,
                        message: "simulatorControl cannot be combined with a bridge envelope"
                            .into(),
                    });
                }
                let control = value
                    .get("simulatorControl")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                match control {
                    "advance" => {
                        let advance_ms = value
                            .get("advanceMs")
                            .and_then(Value::as_u64)
                            .ok_or_else(|| SimulatorError::Jsonl {
                                line: line_number,
                                message: "advance requires integer advanceMs".into(),
                            })?;
                        let batch = self.advance_host_clock(advance_ms).map_err(|error| {
                            SimulatorError::Jsonl {
                                line: line_number,
                                message: error.to_string(),
                            }
                        })?;
                        output.push(json!({
                            "simulatorControl": "advance",
                            "advanceMs": advance_ms,
                            "ok": true,
                            "hostClockMs": self.host_clock_ns / 1_000_000,
                            "messages": batch.messages.len(),
                        }));
                    }
                    "memoryWarning" => {
                        let level = value
                            .get("level")
                            .and_then(Value::as_u64)
                            .and_then(|raw| u8::try_from(raw).ok())
                            .ok_or_else(|| SimulatorError::Jsonl {
                                line: line_number,
                                message: "memoryWarning requires integer level (5, 10, or 15)"
                                    .into(),
                            })?;
                        let batch = self.inject_memory_warning(level).map_err(|error| {
                            SimulatorError::Jsonl {
                                line: line_number,
                                message: error.to_string(),
                            }
                        })?;
                        output.push(json!({
                            "simulatorControl": "memoryWarning",
                            "level": level,
                            "ok": true,
                            "messages": batch.messages.len(),
                        }));
                    }
                    other => {
                        return Err(SimulatorError::Jsonl {
                            line: line_number,
                            message: format!("unsupported simulatorControl {other}"),
                        });
                    }
                }
            } else {
                let batch = self
                    .dispatch_json(line)
                    .map_err(|error| SimulatorError::Jsonl {
                        line: line_number,
                        message: error.to_string(),
                    })?;
                output.push(serde_json::to_value(batch).map_err(|error| SimulatorError::Jsonl {
                    line: line_number,
                    message: error.to_string(),
                })?);
            }
        }
        Ok(output)
    }

    /// Advance the host clock once and refresh the manifest frame only when
    /// the visible page or its template inputs changed. Web and desktop call
    /// this same batch boundary; idle ticks produce no trace or frame traffic.
    /// `now_ns` is Unix time because native JS timers use `Date.now()`.
    pub fn pump(&mut self, now_ns: u64) -> Result<BridgeBatch, SimulatorError> {
        self.pump_with_render(now_ns, true)
    }

}
