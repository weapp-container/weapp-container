impl ContainerSession {
    #[cfg(any(test, feature = "testing"))]
    fn test_view_execution_policy(&self) -> container_runtime::ViewExecutionPolicy {
        self.test_view_execution
            .clone()
            .or({
                #[cfg(feature = "testing")]
                {
                    self.test_options.as_ref().map(|options| {
                        container_runtime::ViewExecutionPolicy {
                            batch_timeout_ms: options.view_timeout_ms,
                        }
                    })
                }
                #[cfg(not(feature = "testing"))]
                {
                    None
                }
            })
            .unwrap_or_default()
    }

    fn pin_compatibility_version(&self, values: &mut BTreeMap<String, Value>) {
        pin_compatibility_snapshots(&self.config.compatibility_version, values);
    }

    pub fn new(mut config: ContainerConfig) -> Result<Self, SdkError> {
        if compatibility_profile::find(&config.compatibility_version).is_none() {
            return Err(SdkError::new(
                "ERR_UNSUPPORTED_COMPATIBILITY_VERSION",
                format!(
                    "unsupported compatibility version: {}",
                    config.compatibility_version
                ),
            ));
        }
        if let Some(services) = config.host_services.as_mut() {
            pin_compatibility_snapshots(&config.compatibility_version, &mut services.sync_values);
        }
        if config.dev_diagnostics {
            require_full_distribution()?;
        }
        if !engine_provider_compiled(config.engine) {
            return Err(SdkError::new(
                "ERR_ENGINE",
                format!("engine provider unavailable: {:?}", config.engine),
            ));
        }
        if config.host.window_width == 0 || config.host.window_height == 0 {
            return Err(SdkError::invalid(
                "host windowWidth/windowHeight must be positive",
            ));
        }
        let account_manager = config
            .host_services
            .as_ref()
            .map(|services| {
                HostAccountManager::for_domain(
                    &services.application.host_app_id,
                    &services.application.tenant_id,
                    services.account.clone(),
                )
            })
            .transpose()?;
        let storage = match (&config.storage_key, &config.storage_root) {
            (Some(key), Some(root)) => {
                let key = config
                    .host_services
                    .as_ref()
                    .map(|services| {
                        storage_namespace(&services.application, &services.account, key)
                    })
                    .transpose()?
                    .unwrap_or_else(|| key.clone());
                Some(storage::PersistentStorage::open(
                    &config
                        .host_services
                        .as_ref()
                        .map(|services| {
                            account::storage_directory(
                                root,
                                &services.application,
                                &services.account,
                            )
                        })
                        .transpose()?
                        .unwrap_or_else(|| root.clone()),
                    &key,
                )?)
            }
            (None, None) => None,
            _ => {
                return Err(SdkError::invalid(
                    "storageKey and storageRoot must be provided together",
                ))
            }
        };
        if let Some(layout) = &config.host_layout {
            layout.validate()?;
        }
        if let (Some(manager), Some(services), Some(root)) = (
            &account_manager,
            &config.host_services,
            &config.storage_root,
        ) {
            manager.record_storage_root(root, &services.application)?;
        }
        let sdk_owner_id = NEXT_SESSION.fetch_add(1, Ordering::Relaxed);
        let base_id = config
            .session_id
            .clone()
            .unwrap_or_else(|| format!("sdk-{}-{}", std::process::id(), sdk_owner_id));
        if base_id.trim().is_empty() {
            return Err(SdkError::invalid("sessionId cannot be empty"));
        }
        if let (Some(manager), Some(services), Some(root)) = (
            &account_manager,
            &config.host_services,
            &config.managed_files_root,
        ) {
            manager.record_storage_root(root, &services.application)?;
        }
        let application_revision = account_manager
            .as_ref()
            .map(|manager| manager.snapshot())
            .transpose()?
            .and_then(|state| {
                config
                    .host_services
                    .as_ref()
                    .map(|s| state.application_revision(&s.application))
            })
            .unwrap_or_default();
        let observed_viewport = (config.host.window_width, config.host.window_height);
        let observed_window_metrics =
            config
                .host
                .display_metrics
                .clone()
                .map(|display| HostWindowMetrics {
                    window_width: observed_viewport.0,
                    window_height: observed_viewport.1,
                    display,
                });
        let authorized_applications = config
            .host_services
            .as_ref()
            .map(|services| {
                BTreeMap::from([(
                    services.application.pack_root.clone(),
                    services.application.clone(),
                )])
            })
            .unwrap_or_default();
        Ok(Self {
            #[cfg(test)]
            test_view_execution: Some(container_runtime::ViewExecutionPolicy {
                batch_timeout_ms: 2_000,
            }),
            #[cfg(all(feature = "testing", not(test)))]
            test_view_execution: None,
            #[cfg(feature = "testing")]
            test_options: None,
            config,
            owner: thread::current().id(),
            base_id,
            sdk_owner_id,
            generation: 0,
            active: None,
            methods: BTreeSet::new(),
            plugin_factories: BTreeMap::new(),
            storage,
            managed_file_scope: None,
            http: None,
            retired_http: Vec::new(),
            http_calls: BTreeSet::new(),
            events: VecDeque::new(),
            revision: 0,
            observed_frame: None,
            observed_navigation: None,
            observed_chrome: None,
            observed_execution_health: None,
            observed_pending_navigation: None,
            chrome_revision: 0,
            host_chrome: None,
            preview_occluded: false,
            observed_viewport,
            observed_window_metrics,
            staged_chrome_pending: false,
            host_layout_state: host_layout::HostLayoutState::default(),
            accepted_pack_revision: 0,
            dev_attempts: dev_attempt::DevAttemptJournal::default(),
            snapshot_cache: None,
            render_diagnostics: Default::default(),
            surface: None,
            closed: false,
            closing: None,
            close_result: None,
            account_manager,
            account_switch: None,
            account_receipts: VecDeque::new(),
            identity_rebuilding: false,
            application_revision,
            pending_host_apis: BTreeMap::new(),
            authorized_applications,
            _thread_affinity: PhantomData,
        })
    }

    pub fn load(&mut self, source: PackSource, options: LoadOptions) -> Result<(), SdkError> {
        self.ensure_open()?;
        let pack = pack::VerifiedPack::load(source)?;
        self.load_verified(pack, options)
    }

    fn load_verified(
        &mut self,
        pack: pack::VerifiedPack,
        options: LoadOptions,
    ) -> Result<(), SdkError> {
        self.ensure_lifecycle_open()?;
        self.poll_http_retirement();
        if self.retired_http.len() >= MAX_RETIRED_HTTP_OWNERS {
            return Err(SdkError::new(
                "ERR_NETWORK",
                "previous HTTP owners are still draining",
            ));
        }
        let mut candidate_services = self.services_for_pack(&pack.manifest.integrity.root)?;
        if self.surface.is_some() {
            return Err(SdkError::new(
                "ERR_SURFACE_ATTACHED",
                "detach the surface before replacing its runtime",
            ));
        }
        if options.initial_host_chrome.is_some() && options.initial_host_layout.is_some() {
            return Err(SdkError::invalid(
                "initialHostChrome and initialHostLayout are mutually exclusive",
            ));
        }
        let initial_layout = if self.atomic_host_layout() {
            if options.initial_host_chrome.is_some() {
                return Err(SdkError::new(
                    "ERR_UNSUPPORTED_CAPABILITY",
                    "atomic layout requires initialHostLayout, not initialHostChrome",
                ));
            }
            let layout = options.initial_host_layout.clone().ok_or_else(|| {
                SdkError::invalid("atomic startup requires a complete measured initialHostLayout")
            })?;
            if self.host_layout_state.pending.is_none() {
                return Err(SdkError::new(
                    "ERR_CANCELLED",
                    "atomic startup requires a new native layout observation",
                ));
            }
            self.validate_host_layout(&layout)?;
            Some(layout)
        } else {
            if options.initial_host_layout.is_some() {
                return Err(SdkError::new(
                    "ERR_UNSUPPORTED_CAPABILITY",
                    "atomic layout was not enabled before startup",
                ));
            }
            None
        };
        if initial_layout.is_none()
            && options.initial_host_chrome.is_none()
            && !self.chrome_geometry_matches()
        {
            return Err(SdkError::invalid(
                "initial host chrome dimensions differ from window metrics",
            ));
        }
        let route = if pack.manifest.is_game() {
            if options.route.is_some() {
                return Err(SdkError::invalid("mini-games do not have page routes"));
            }
            None
        } else {
            Some(pack.route(options.route.as_deref())?)
        };
        let accepted_pack_revision = self
            .accepted_pack_revision
            .checked_add(1)
            .ok_or_else(|| SdkError::invalid("accepted pack revision exhausted"))?;
        // Validate host presentation configuration before any guest startup or
        // accepted-session replacement. A malformed candidate cannot retire it.
        if let Some(route) = &route {
            container_runtime::resolve_page_chrome(&pack.manifest, &pack.blobs, route, None, Vec::new(), None)?;
        }
        let mut candidate_host = self.config.host.clone();
        let mut initial_chrome = options.initial_host_chrome;
        if let Some(layout) = &initial_layout {
            candidate_host.window_width = layout.window_metrics.window_width;
            candidate_host.window_height = layout.window_metrics.window_height;
            candidate_host.display_metrics = Some(layout.window_metrics.display.clone());
            candidate_host.menu_button_rect = Some(layout.chrome.menu_button_rect.clone());
        }
        if let Some(geometry) = &initial_chrome {
            geometry.validate()?;
            self.validate_host_chrome_owner(geometry)?;
            candidate_host.window_width = geometry.content_rect.width.round() as u32;
            candidate_host.window_height = geometry.content_rect.height.round() as u32;
            candidate_host.menu_button_rect = Some(geometry.menu_button_rect.clone());
        }
        let generation = self
            .generation
            .checked_add(1)
            .ok_or_else(|| SdkError::invalid("session generation exhausted"))?;
        let mut session = Session::new(
            pack.manifest.clone(),
            SessionConfig {
                #[cfg(any(test, feature = "testing"))]
                view_execution: self.test_view_execution_policy(),
                session_id: format!("{}-{generation}", self.base_id),
                engine: self.config.engine,
                compatibility_version: self.config.compatibility_version.clone(),
                #[cfg(feature = "testing")]
                engine_execution: self
                    .test_options
                    .as_ref()
                    .map(|options| options.execution_policy())
                    .unwrap_or_default(),
                host: candidate_host,
                require_integrity: true,
                page_render_mode: self.configured_render_mode()?,
                capabilities: container_runtime::SYSTEM_TAB_BAR_APIS
                    .into_iter()
                    .map(|name| {
                        (
                            name.to_owned(),
                            if self.config.system_tab_bar {
                                CapabilitySupport::Partial
                            } else {
                                CapabilitySupport::Unsupported
                            },
                        )
                    })
                    .collect(),
                ..SessionConfig::default()
            },
        )?;
        // GPU adapters present accepted frames directly. Native CPU raster and
        // readback occur only when a consumer explicitly asks for a snapshot.
        session.ensure_view_execution_supported()?;
        session.set_dev_console_enabled(self.config.dev_diagnostics)?;
        // The Node/Vitest host is a development sandbox: unmocked APIs such as
        // wx.login and wx.getWindowInfo must run the same way they do in the
        // simulator. Production embeddings keep the native provider.
        #[cfg(feature = "testing")]
        if self.test_options.is_some() {
            let mut sandbox = container_runtime::SandboxProvider::new().grant("account");
            let mut system = sandbox.system_info_snapshot().clone();
            system.sdk_version = self.config.compatibility_version.clone();
            sandbox = sandbox
                .with_system_info(system)
                .map_err(|error| SdkError::new("ERR_ENGINE", error.message))?;
            session.set_provider(Box::new(sandbox));
            session.enable_testing_host_fallback()?;
        } else {
            session.set_provider(Box::new(NativeProvider::new(
                self.config.compatibility_version.clone(),
            )));
        }
        #[cfg(not(feature = "testing"))]
        session.set_provider(Box::new(NativeProvider::new(
            self.config.compatibility_version.clone(),
        )));
        #[cfg(feature = "testing")]
        if let Some(options) = &self.test_options {
            session.testing_control(json!({"action":"clock", "now":options.now_ms}))?;
        }
        session.set_host_methods(self.methods.iter().cloned().collect())?;
        if let Some(services) = &mut candidate_services {
            if self.config.managed_files_root.is_some()
                && services.apis.iter().any(|api| {
                    api == "wx.getFileSystemManager" || api.starts_with("object:FileSystemManager.")
                })
            {
                if self.managed_file_scope.is_none() {
                    let mut scoped_config = self.config.clone();
                    scoped_config.host_services = Some(services.clone());
                    self.managed_file_scope =
                        Some(managed_files::ManagedFileScope::open(&scoped_config)?);
                }
                let provider = container_runtime::ManagedSyncFileSystem::new(
                    self.managed_file_scope.as_ref().unwrap().user_root(),
                )
                .map_err(SdkError::storage)?;
                for api in container_core::SyncHostApi::supported_apis(&provider) {
                    if !services.apis.contains(&api) {
                        services.apis.push(api);
                    }
                }
                if !services
                    .apis
                    .iter()
                    .any(|api| api == "wx.getFileSystemManager")
                {
                    services.apis.push("wx.getFileSystemManager".into());
                }
                session.bind_sync_host_api(std::sync::Arc::new(provider))?;
            }
            self.install_plugins(&mut session, services)?;
            session.configure_host_services(services.clone())?;
        }
        let snapshot = self
            .active
            .as_ref()
            .map(|a| a.session.storage_snapshot())
            .or_else(|| self.storage.as_ref().map(|s| s.initial.clone()))
            .unwrap_or_default();
        session.restore_storage(snapshot)?;
        let mut candidate = Active {
            session,
            pack,
            request: 0,
            rendered: None,
            foreground: true,
            stored_stamp: None,
            pending_console: Vec::new(),
        };
        if self.atomic_host_layout() {
            // Launch hooks may request navigation. Queue that intent before
            // any application code; the prepared initial page is the only
            // direct startup exception, never the launch-requested target.
            candidate.session.set_deferred_navigation_enabled(true)?;
        }
        let mut launch = options.options;
        if let Some(route) = &route {
            launch.insert("path".into(), json!(route));
        }
        candidate.dispatch(op::APP_INIT,json!({"modules":candidate.pack.modules(),"blobs":candidate.pack.blobs(),"launchOptions":launch}))?;
        candidate.dispatch(op::APP_LIFECYCLE, json!({"event":"launch","options":launch}))?;
        if let Some(route) = &route {
            candidate.dispatch(op::PAGE_PUSH, json!({"path":route,"query":launch.get("query").cloned().unwrap_or(json!({}))}))?;
        }
        candidate.render(true)?;
        if self.atomic_host_layout() {
            candidate.session.set_deferred_navigation_enabled(true)?;
        }
        // Create the new owner's isolated connection pool before retiring the
        // live owner. A setup failure preserves the previous accepted runtime.
        let candidate_http = http::HttpService::new()?;
        // Queued host effects and key/value snapshots publish only after the
        // candidate frame is accepted. Authorized synchronous local file work
        // is already durable and is not rolled back on startup failure.
        self.cancel_active_navigation("accepted pack replaced");
        let _ = self.unload_active_for_retirement();
        self.retire_active();
        self.config.host = candidate.session.config().host.clone();
        if let Some(geometry) = &mut initial_chrome {
            geometry.session_id = Some(candidate.session.config().session_id.clone());
            geometry.page_id = candidate
                .session
                .app_service()
                .pages()
                .current()
                .map(|page| page.id.0);
            self.staged_chrome_pending =
                (geometry.content_rect.width - f64::from(self.observed_viewport.0)).abs() > 0.5
                    || (geometry.content_rect.height - f64::from(self.observed_viewport.1)).abs()
                        > 0.5;
        }
        if initial_chrome.is_some() {
            self.host_chrome = initial_chrome;
        }
        self.active = Some(candidate);
        self.http = Some(candidate_http);
        self.config.host_services = candidate_services;
        self.generation = generation;
        self.accepted_pack_revision = accepted_pack_revision;
        self.cancel_prepared_dev_attempts();
        if let Some(layout) = initial_layout {
            self.accept_host_layout(layout);
        }
        self.push_event(json!({"type":"ready","state":self.state()?}));
        // The first accepted frame is the publication point. Later observer
        // work or host transport errors are runtime events, not a failed load
        // that falsely promises the previous instance is still active.
        if let Err(error) = self.finish_operation_with_render(false) {
            self.push_event(json!({"type":"error","error":error}));
        }
        Ok(())
    }

    fn configured_render_mode(&self) -> Result<container_render_skia::PageRenderMode, SdkError> {
        let compiled = cfg!(feature = "skia-gpu-gles")
            || cfg!(all(
                feature = "skia-gpu-metal",
                any(target_os = "macos", target_os = "ios")
            ));
        if self.config.gpu_required == Some(true) && !compiled {
            return Err(SdkError::new(
                "ERR_UNSUPPORTED_CAPABILITY",
                "this runtime has no native GPU presenter",
            ));
        }
        Ok(if self.config.gpu_required.unwrap_or(compiled) {
            container_render_skia::PageRenderMode::NativeGpu
        } else {
            container_render_skia::PageRenderMode::Raster
        })
    }

    /// Inspect a verified candidate without mutating the live runtime. This
    /// result is advisory: apply_dev_pack verifies and classifies again.
    pub fn classify_dev_pack(&self, source: PackSource) -> Result<DevReloadKind, SdkError> {
        require_full_distribution()?;
        self.ensure_open()?;
        let next = pack::VerifiedPack::load(source)?;
        Ok(self.classify_verified_dev_pack(&next))
    }

    fn classify_verified_dev_pack(&self, next: &pack::VerifiedPack) -> DevReloadKind {
        self.active
            .as_ref()
            .filter(|active| !active.session.requires_dev_restart())
            .map(|active| {
                container_runtime::dev_reload::classify_pack_reload(
                    &active.pack.manifest,
                    &active.pack.blobs,
                    &next.manifest,
                    &next.blobs,
                )
            })
            .unwrap_or(DevReloadKind::Restart)
    }

    /// Apply an already downloaded immutable pack. Safe presentation edits
    /// retain the live JS heap, page stack, timers, storage and attached GPU.
    /// A restart uses load's isolated candidate and requires the host to detach
    /// its surface first. No accepted frame is described as GPU-presented.
    pub fn apply_dev_pack(
        &mut self,
        source: PackSource,
        options: LoadOptions,
    ) -> Result<DevReloadResult, SdkError> {
        require_full_distribution()?;
        self.ensure_open()?;
        let next = pack::VerifiedPack::load(source)?;
        self.apply_verified_dev_pack(next, options)
    }

    fn apply_verified_dev_pack(
        &mut self,
        next: pack::VerifiedPack,
        mut options: LoadOptions,
    ) -> Result<DevReloadResult, SdkError> {
        self.ensure_open()?;
        let reload_kind = self.classify_verified_dev_pack(&next);
        let candidate_services = self.services_for_pack(&next.manifest.integrity.root)?;
        if reload_kind == DevReloadKind::InPlace
            && (options.initial_host_chrome.is_some() || options.initial_host_layout.is_some())
        {
            return Err(SdkError::invalid(
                "initial host layout is only valid for a restart",
            ));
        }
        if reload_kind == DevReloadKind::Restart {
            // Preserve the visible route when it still exists. A deleted route
            // falls back to the first declaration, as at ordinary startup.
            if options.route.is_none() {
                options.route = self
                    .active
                    .as_ref()
                    .and_then(|a| a.session.app_service().pages().current())
                    .map(|p| p.path.clone())
                    .filter(|route| next.manifest.routes.iter().any(|r| &r.path == route));
            }
            let foreground = self.active.as_ref().is_none_or(|a| a.foreground);
            self.load_verified(next, options)?;
            if !foreground {
                if let Err(error) = self.set_foreground(false) {
                    self.push_event(json!({"type":"error","error":error}));
                }
            }
        } else {
            let accepted_pack_revision = self
                .accepted_pack_revision
                .checked_add(1)
                .ok_or_else(|| SdkError::invalid("accepted pack revision exhausted"))?;
            let active = self
                .active
                .as_mut()
                .expect("in-place reload requires active session");
            let route = active.token().map(|token| token.route).ok_or_else(|| {
                SdkError::new("ERR_RENDER", "no current page for development reload")
            })?;
            let frame = active
                .session
                .view()
                .last_frame_id
                .unwrap_or(0)
                .checked_add(1)
                .ok_or_else(|| SdkError::new("ERR_RENDER", "frame sequence exhausted"))?;
            let host = &active.session.config().host;
            let payload = json!({"templateId":next.template(&route)?,
                "styleIds":next.manifest.route_style_ids(&route).map_err(SdkError::pack)?,
                "blobs":next.blobs(), "frameId":frame,
                "viewport":Rect{x:0.,y:0.,width:host.window_width as f32,height:host.window_height as f32}});
            let mut preview = Session::new(next.manifest.clone(), active.session.config().clone())?;
            let mut rendered = active.token();
            let batch = active
                .session
                .replace_dev_presentation(&mut preview, &payload)?;
            if let Some(token) = &mut rendered {
                // Replacement accepts this captured page/data snapshot under a
                // new input lifetime. Keep its original page and view revision
                // so ready/callback mutations still require a later render.
                token.input_lifetime = active.session.input_lifetime_revision();
            }
            // The exact candidate is now published. Ready/callback diagnostics
            // belong to it; they cannot restore the previous pack metadata.
            active.pack = next;
            active.rendered = rendered;
            active.pending_console.extend(console_events(&batch));
            if active.pending_console.len() > MAX_EVENTS {
                active
                    .pending_console
                    .drain(..active.pending_console.len() - MAX_EVENTS);
            }
            let render_result = validate_batch(&batch);
            self.accepted_pack_revision = accepted_pack_revision;
            self.cancel_prepared_dev_attempts();
            let trusted_result = if let Some(services) = &candidate_services {
                self.active
                    .as_mut()
                    .expect("accepted in-place owner")
                    .session
                    .update_trusted_application(services.application.clone())
                    .map_err(SdkError::from)
            } else {
                Ok(())
            };
            self.config.host_services = candidate_services;
            if let Err(error) = trusted_result {
                self.push_event(json!({"type":"error","error":error}));
            }
            // An accepted frame can also carry ready/callback diagnostics.
            // Their effects belong to the new generation and cannot roll back.
            if let Err(error) = render_result {
                self.push_event(json!({"type":"error","error":error}));
            }
            if let Err(error) = self.finish_operation_with_render(false) {
                self.push_event(json!({"type":"error","error":error}));
            }
        }
        let state = self.state()?;
        self.push_event(json!({"type":"devReload","reloadKind":reload_kind,"state":state}));
        Ok(DevReloadResult { reload_kind, state })
    }

    /// Register compiled-in code, never a guest or JSON-supplied implementation.
    /// Each verified load constructs a fresh provider for each allowlisted plugin.
    /// A factory alone does not authorize any API: list its exact names in
    /// `HostServicesConfig::apis` before loading.
    pub fn register_plugin_factory(
        &mut self,
        id: &str,
        factory: impl Fn(&TrustedApplication, &HostAccount) -> Box<dyn RuntimePlugin> + 'static,
    ) -> Result<(), SdkError> {
        require_full_distribution()?;
        self.ensure_open()?;
        if self.generation != 0 {
            return Err(SdkError::invalid("register plugin factories before load"));
        }
        if !PluginDescriptor::valid_id(id) || self.plugin_factories.contains_key(id) {
            return Err(SdkError::invalid("invalid or duplicate plugin id"));
        }
        self.plugin_factories.insert(id.into(), Box::new(factory));
        Ok(())
    }

    fn validate_services(&self, services: &HostServicesConfig) -> Result<(), SdkError> {
        services.validate_for_plugin_factories(|id| self.plugin_factories.contains_key(id))?;
        Ok(())
    }

    fn install_plugins(
        &self,
        session: &mut Session,
        services: &HostServicesConfig,
    ) -> Result<(), SdkError> {
        if self.plugin_factories.is_empty() {
            return Ok(());
        }
        self.validate_services(services)?;
        let ids = services
            .apis
            .iter()
            .filter_map(|name| PluginDescriptor::api_id(name))
            .collect::<BTreeSet<_>>();
        for id in ids {
            let plugin = self.plugin_factories[id](&services.application, &services.account);
            if plugin.descriptor().id != id {
                return Err(SdkError::invalid("plugin factory returned a different id"));
            }
            session.register_plugin(plugin)?;
        }
        Ok(())
    }

    pub fn register_host_method(&mut self, name: &str) -> Result<(), SdkError> {
        require_full_distribution()?;
        self.ensure_open()?;
        if self.active.is_some() {
            return Err(SdkError::invalid("register host methods before load"));
        }
        if !Session::valid_host_method_name(name) || self.methods.len() >= 256 {
            return Err(SdkError::invalid(
                "invalid/reserved host method name or method limit exceeded",
            ));
        }
        self.methods.insert(name.into());
        Ok(())
    }

    /// Configure trusted host APIs before loading. Separate from arbitrary
    /// business methods: catalog/runtime-owned names can never be overridden.
    pub fn configure_host_services(&mut self, config: HostServicesConfig) -> Result<(), SdkError> {
        self.ensure_open()?;
        if self.active.is_some() {
            return Err(SdkError::invalid("configure host services before load"));
        }
        // Validate the entire configuration before touching account or storage.
        let mut config = config;
        let mut compatibility_snapshots = config.sync_values.clone();
        self.pin_compatibility_version(&mut compatibility_snapshots);
        config.sync_values = compatibility_snapshots;
        self.validate_services(&config)?;
        let manager = HostAccountManager::for_domain(
            &config.application.host_app_id,
            &config.application.tenant_id,
            config.account.clone(),
        )?;
        if let Some(storage) = self.storage.take() {
            storage.close()?;
        }
        self.storage = match (&self.config.storage_root, &self.config.storage_key) {
            (Some(root), Some(key)) => Some(storage::PersistentStorage::open(
                &account::storage_directory(root, &config.application, &config.account)?,
                &storage_namespace(&config.application, &config.account, key)?,
            )?),
            _ => None,
        };
        if let Some(root) = &self.config.storage_root {
            manager.record_storage_root(root, &config.application)?;
        }
        if let Some(root) = &self.config.managed_files_root {
            manager.record_storage_root(root, &config.application)?;
        }
        self.account_manager = Some(manager);
        self.authorized_applications = BTreeMap::from([(
            config.application.pack_root.clone(),
            config.application.clone(),
        )]);
        self.config.host_services = Some(config);
        Ok(())
    }

    pub fn register_api_handler(&mut self, name: &str) -> Result<(), SdkError> {
        self.ensure_open()?;
        if self.active.is_some() {
            return Err(SdkError::invalid("register API handlers before load"));
        }
        let mut config = self.config.host_services.clone().ok_or_else(|| {
            SdkError::invalid("configure trusted host services before registering APIs")
        })?;
        if !config.apis.iter().any(|api| api == name) {
            config.apis.push(name.into());
        }
        self.validate_services(&config)?;
        self.config.host_services = Some(config);
        Ok(())
    }

    pub fn account_manager(&self) -> Option<HostAccountManager> {
        self.account_manager.clone()
    }

    fn services_for_pack(&self, root: &str) -> Result<Option<HostServicesConfig>, SdkError> {
        let Some(mut services) = self.config.host_services.clone() else {
            return Ok(None);
        };
        services.application =
            self.authorized_applications
                .get(root)
                .cloned()
                .ok_or_else(|| {
                    SdkError::new(
                        "ERR_UNTRUSTED_APPLICATION",
                        "pack does not match a host-authenticated installation record",
                    )
                })?;
        Ok(Some(services))
    }

    /// The host authenticates the new installation before authorizing its bytes.
    pub fn authorize_installed_pack(
        &mut self,
        application: TrustedApplication,
    ) -> Result<(), SdkError> {
        require_full_distribution()?;
        self.ensure_open()?;
        let mut config = self
            .config
            .host_services
            .clone()
            .ok_or_else(|| SdkError::invalid("host services not configured"))?;
        let previous = &config.application;
        if previous.host_app_id != application.host_app_id
            || previous.tenant_id != application.tenant_id
            || previous.publisher_id != application.publisher_id
            || previous.app_id != application.app_id
            || previous.environment != application.environment
        {
            return Err(SdkError::new(
                "ERR_UNTRUSTED_APPLICATION",
                "a pack upgrade cannot change its installed identity or data namespace",
            ));
        }
        config.application = application;
        self.validate_services(&config)?;
        if self.authorized_applications.len() >= 64
            && !self
                .authorized_applications
                .contains_key(&config.application.pack_root)
        {
            return Err(SdkError::invalid(
                "trusted installation authorization limit exceeded",
            ));
        }
        self.authorized_applications
            .insert(config.application.pack_root.clone(), config.application);
        Ok(())
    }

    /// Explicit host-authorized migration, only into an empty scoped namespace.
    pub fn migrate_legacy_storage(&mut self, source_key: &str) -> Result<(), SdkError> {
        self.ensure_open()?;
        if self.active.is_some() {
            return Err(SdkError::invalid("migrate storage before load"));
        }
        let services = self
            .config
            .host_services
            .as_ref()
            .ok_or_else(|| SdkError::invalid("scoped host services required for migration"))?;
        let root = self
            .config
            .storage_root
            .as_ref()
            .ok_or_else(|| SdkError::invalid("persistent storage required"))?;
        let key = self.config.storage_key.as_ref().unwrap();
        let destination = storage_namespace(&services.application, &services.account, key)?;
        if source_key == destination {
            return Err(SdkError::invalid("migration source and destination differ"));
        }
        let store = self
            .storage
            .as_mut()
            .ok_or_else(|| SdkError::invalid("storage is not open"))?;
        if !store.initial.values.is_empty() || !store.initial.undefined_keys.is_empty() {
            return Err(SdkError::new(
                "ERR_STORAGE_CONFLICT",
                "migration destination must be empty",
            ));
        }
        let source = storage::PersistentStorage::open(root, source_key)?;
        let snapshot = source.initial.clone();
        source.close()?;
        store.queue(snapshot.clone())?;
        store.flush()?;
        store.initial = snapshot;
        self.push_event(json!({"type":"legacyStorageMigrated","scope":destination}));
        Ok(())
    }

    pub fn complete_host_api_call(
        &mut self,
        call_id: &str,
        result: Result<Value, HostApiFailure>,
    ) -> Result<(), SdkError> {
        self.ensure_open()?;
        let method = self.pending_host_apis.get(call_id);
        // Logout revocation precedes any guest continuation. The SDK's special
        // retirement path must still honor the runtime's original deadline;
        // a late backend success is settled by the normal timeout path below.
        if result.is_ok()
            && method.is_some_and(|(name, deadline)| {
                name == "weappContainer.identity.logout"
                    && deadline.is_none_or(|deadline| deadline > clock_now_ns())
            })
        {
            let application = &self
                .config
                .host_services
                .as_ref()
                .ok_or_else(|| SdkError::invalid("host services not configured"))?
                .application;
            self.account_manager
                .as_ref()
                .unwrap()
                .revoke_application_scope(application)?;
            self.pending_host_apis.remove(call_id);
            return self.poll_account_switch();
        }
        let batch = self
            .active_mut()?
            .session
            .complete_host_api_call(call_id, result)?;
        self.pending_host_apis.remove(call_id);
        self.observe_batch(&batch)?;
        self.finish_operation()
    }

}
