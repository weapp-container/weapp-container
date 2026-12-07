impl ContainerSession {
    pub fn dispatch_host_api_event(&mut self, event: HostApiEvent) -> Result<(), SdkError> {
        self.ensure_open()?;
        let batch = self.active_mut()?.session.dispatch_host_api_event(event)?;
        self.observe_batch(&batch)?;
        self.finish_operation()
    }

    /// Read only the source authorized by an exact in-flight API context. JSON
    /// transports copy at most one MiB per command; they never choose a path or
    /// register a resource handle that could outlive the original setter.
    pub fn host_api_resource_chunk(
        &self,
        context: &HostApiCallContext,
        offset: usize,
        length: usize,
    ) -> Result<Value, SdkError> {
        self.ensure_open()?;
        if length == 0 || length > 1024 * 1024 {
            return Err(SdkError::invalid(
                "API resource chunks require 1..=1048576 bytes",
            ));
        }
        let active = self
            .active
            .as_ref()
            .ok_or_else(|| SdkError::new("ERR_NOT_LOADED", "no pack loaded"))?;
        let bytes = active.session.host_api_resource(context)?;
        if offset > bytes.len() {
            return Err(SdkError::invalid(
                "API resource offset exceeds the asset length",
            ));
        }
        let end = offset.saturating_add(length).min(bytes.len());
        Ok(json!({"bytes":&bytes[offset..end],"totalBytes":bytes.len()}))
    }

    pub fn dispatch_host_component_event(
        &mut self,
        event: HostComponentEvent,
    ) -> Result<(), SdkError> {
        self.ensure_open()?;
        let batch = self
            .active_mut()?
            .session
            .dispatch_host_component_event(event)?;
        self.observe_batch(&batch)?;
        self.finish_operation()
    }

    pub fn set_foreground(&mut self, visible: bool) -> Result<(), SdkError> {
        self.ensure_open()?;
        let active = self.active_mut()?;
        if active.foreground == visible {
            return Ok(());
        }
        active.foreground = visible;
        active.dispatch(
            op::APP_LIFECYCLE,
            json!({"event":if visible {"show"} else {"hide"}}),
        )?;
        self.finish_operation()
    }

    pub fn navigate(&mut self, route: &str, query: Value, replace: bool) -> Result<(), SdkError> {
        self.ensure_open()?;
        if !query.is_object() {
            return Err(SdkError::invalid("query must be an object"));
        }
        let active = self.active_mut()?;
        active.pack.route(Some(route))?;
        active.dispatch(
            if replace {
                op::PAGE_REPLACE
            } else {
                op::PAGE_PUSH
            },
            json!({"path":route,"query":query}),
        )?;
        self.finish_operation()
    }
    pub fn back(&mut self) -> Result<(), SdkError> {
        self.ensure_open()?;
        let active = self.active_mut()?;
        if active.session.app_service().pages().len() <= 1 {
            return Err(SdkError::invalid("cannot pop the last page"));
        }
        active.dispatch(op::PAGE_POP, json!({}))?;
        self.finish_operation()
    }
    pub fn send_message(&mut self, payload: Value) -> Result<(), SdkError> {
        self.ensure_open()?;
        let batch = self.active_mut()?.session.send_host_message(payload)?;
        self.observe_batch(&batch)?;
        self.finish_operation()
    }
    pub fn complete_host_call(
        &mut self,
        call_id: &str,
        result: Result<Value, ProviderError>,
    ) -> Result<(), SdkError> {
        self.ensure_open()?;
        let batch = self
            .active_mut()?
            .session
            .complete_host_call(call_id, result)?;
        self.observe_batch(&batch)?;
        self.finish_operation()
    }
    pub fn input(&mut self, mut events: Vec<Value>) -> Result<(), SdkError> {
        self.ensure_open()?;
        if self
            .active
            .as_ref()
            .is_some_and(|active| active.session.requires_dev_restart())
        {
            return Err(SdkError::new(
                "ERR_CANCELLED",
                "execution fault revoked presentation input; restart the session",
            ));
        }
        if self.preview_occluded
            || self.staged_chrome_pending
            || !self.chrome_geometry_matches()
            || !self.host_layout_ready()
        {
            return Err(SdkError::new(
                "ERR_CANCELLED",
                "preview is occluded or geometry is pending",
            ));
        }
        let active = self.active_mut()?;
        if !active.foreground {
            return Err(SdkError::new(
                "ERR_BACKGROUND",
                "input is disabled while hidden",
            ));
        }
        if active.pack.manifest.is_game() {
            active.game_input(&events)?;
            return self.finish_operation();
        }
        for event in &mut events {
            if matches!(
                event.get("type").and_then(Value::as_str),
                Some("keydown" | "keyup")
            ) && !event
                .get("target")
                .and_then(Value::as_str)
                .is_some_and(|target| !target.is_empty())
            {
                let root = active
                    .session
                    .renderer()
                    .last_frame()
                    .ok_or_else(|| {
                        SdkError::new("ERR_NO_FRAME", "keyboard input requires an accepted frame")
                    })?
                    .root
                    .id
                    .clone();
                let event = event
                    .as_object_mut()
                    .ok_or_else(|| SdkError::invalid("input event must be an object"))?;
                event.insert("target".into(), json!(root));
                event.insert("path".into(), json!([root]));
                event.entry("detail").or_insert(json!({}));
            }
        }
        active.dispatch(op::EVENT_BATCH, json!({"events":events}))?;
        self.finish_operation()
    }
    pub fn resize(&mut self, width: u32, height: u32) -> Result<(), SdkError> {
        self.ensure_open()?;
        if self.atomic_host_layout() {
            return Err(SdkError::new(
                "ERR_UNSUPPORTED_CAPABILITY",
                "atomic layout requires a complete hostLayout; resize cannot bypass observation",
            ));
        }
        if width == 0 || height == 0 {
            return Err(SdkError::invalid("viewport dimensions must be positive"));
        }
        let previous = self.active_mut()?.session.config().host.clone();
        let result = self
            .active_mut()?
            .session
            .notify_viewport_resize(width, height);
        self.finish_window_update(previous, result)
    }
    pub fn pump(&mut self, now_ns: u64) -> Result<(), SdkError> {
        self.check_owner()?;
        self.poll_storage();
        if self.closed || self.closing.is_some() {
            return Ok(());
        }
        self.poll_account_switch()?;
        if self.identity_blocked() {
            return Ok(());
        }
        self.poll_host_layout_timeout(now_ns);
        let mut failure = None;
        if self.active.is_some() {
            let completions = self
                .http
                .as_ref()
                .map(|http| http.take_results())
                .unwrap_or_default();
            for completion in completions {
                if self.http_calls.remove(&completion.call_id) {
                    let result = self
                        .active_mut()?
                        .session
                        .complete_host_call(&completion.call_id, completion.result);
                    let result = result
                        .map_err(SdkError::from)
                        .and_then(|batch| self.observe_batch(&batch));
                    if let Err(error) = result {
                        if failure.is_none() {
                            failure = Some(error);
                        }
                    }
                }
            }
            let result = self
                .active_mut()?
                .session
                .poll_host_timeouts(now_ns)
                .map_err(SdkError::from)
                .and_then(|batch| self.observe_batch(&batch));
            if let Err(error) = result {
                if failure.is_none() {
                    failure = Some(error);
                }
            }
            let result = self
                .active_mut()?
                .session
                .poll_navigation_timeouts(now_ns)
                .map_err(SdkError::from)
                .and_then(|batch| self.observe_batch(&batch));
            if let Err(error) = result {
                if failure.is_none() {
                    failure = Some(error);
                }
            }
            if self.active.as_ref().is_some_and(|a| a.foreground) {
                let batch = self.active_mut()?.session.poll_timers(now_ns);
                if let Err(error) = self.observe_batch(&batch) {
                    if failure.is_none() {
                        failure = Some(error);
                    }
                }
            }
            if let Err(error) = self.finish_operation() {
                if failure.is_none() {
                    failure = Some(error);
                }
            }
        }
        failure.map_or(Ok(()), Err)
    }
    pub fn update_window_metrics(&mut self, metrics: HostWindowMetrics) -> Result<(), SdkError> {
        self.ensure_open()?;
        if self.atomic_host_layout() {
            return Err(SdkError::new(
                "ERR_UNSUPPORTED_CAPABILITY",
                "atomic layout requires observeHostLayout followed by hostLayout",
            ));
        }
        metrics.validate().map_err(SdkError::invalid)?;
        self.observed_viewport = (metrics.window_width, metrics.window_height);
        self.observed_window_metrics = Some(metrics.clone());
        if self.staged_chrome_pending {
            if !self.chrome_geometry_matches() {
                return Ok(());
            }
            self.staged_chrome_pending = false;
        }
        if self.active.is_none() {
            self.config.host.window_width = metrics.window_width;
            self.config.host.window_height = metrics.window_height;
            self.config.host.display_metrics = Some(metrics.display);
            return Ok(());
        }
        let previous = self.active_mut()?.session.config().host.clone();
        let result = self.active_mut()?.session.notify_window_metrics(metrics);
        self.finish_window_update(previous, result)
    }
    fn finish_window_update(
        &mut self,
        previous: HostMetadata,
        result: Result<BridgeBatch, container_bridge::BridgeError>,
    ) -> Result<(), SdkError> {
        // Hooks execute after metrics commit. Read the authoritative runtime
        // observation even when user code fails after that commit.
        self.config.host = self.active_mut()?.session.config().host.clone();
        self.observed_viewport = (
            self.config.host.window_width,
            self.config.host.window_height,
        );
        let mut failure = result
            .map_err(SdkError::from)
            .and_then(|batch| self.observe_batch(&batch))
            .err();
        if self.config.host != previous {
            self.snapshot_cache = None;
            if let Err(error) = self.active_mut()?.render(true) {
                if failure.is_none() {
                    failure = Some(error);
                }
            }
        }
        if let Err(error) = self.finish_operation() {
            if failure.is_none() {
                failure = Some(error);
            }
        }
        failure.map_or(Ok(()), Err)
    }
    pub fn begin_flush_storage(&mut self) -> Result<Value, SdkError> {
        self.ensure_open()?;
        self.queue_storage()?;
        if let Some(storage) = &self.storage {
            Ok(json!({"pending":true,"ticket":storage.begin_flush()?}))
        } else {
            Ok(json!({"pending":false}))
        }
    }
    pub fn begin_close(&mut self) -> Result<Value, SdkError> {
        self.check_owner()?;
        if self.closed {
            return Ok(json!({"pending":false,"status":"closed"}));
        }
        if let Some(ticket) = self.closing {
            return Ok(json!({"pending":true,"ticket":ticket}));
        }
        if self.surface.is_some() {
            return Err(SdkError::new(
                "ERR_SURFACE_ATTACHED",
                "detach the surface before close",
            ));
        }
        self.cancel_prepared_dev_attempts();
        let revoked = self.identity_blocked();
        if !revoked {
            self.cancel_active_navigation("SDK owner closing");
            let _ = self.unload_active_for_retirement();
        }
        self.queue_storage()?;
        if revoked {
            self.retire_revoked_active();
        }
        if !revoked {
            self.retire_active();
        }
        // The HTTP worker may still be dropping a live request/connection or
        // waiting for blocking DNS. Pump advances this barrier without joining
        // a running thread and keeps both storage and file leases meanwhile.
        self.closing = Some(0);
        if self
            .storage
            .as_ref()
            .is_none_or(|storage| storage.is_closing())
        {
            self.close_result = Some(
                self.storage
                    .as_ref()
                    .and_then(|s| s.last_error())
                    .map_or(Ok(()), Err),
            );
        }
        self.poll_storage();
        Ok(
            json!({"pending":!self.closed,"status":if self.closed {"closed"} else {"closing"},"ticket":self.closing}),
        )
    }

    pub fn flush_storage(&mut self) -> Result<(), SdkError> {
        self.check_owner()?;
        self.queue_storage()?;
        if let Some(storage) = &self.storage {
            storage.flush()?;
        }
        Ok(())
    }
    /// Explicit synchronous final barrier. UI bindings use command("close")
    /// to retire the runtime and observe persistence completion via pump.
    pub fn close(&mut self) -> Result<(), SdkError> {
        self.check_owner()?;
        if self.closed {
            return Ok(());
        }
        if self.surface.is_some() {
            return Err(SdkError::new(
                "ERR_SURFACE_ATTACHED",
                "detach the surface before close",
            ));
        }
        self.cancel_prepared_dev_attempts();
        let revoked = self.identity_blocked();
        let mut error = if revoked {
            None
        } else {
            self.cancel_active_navigation("SDK owner closed");
            self.unload_active_for_retirement().err()
        };
        if let Err(e) = self.queue_storage() {
            if error.is_none() {
                error = Some(e);
            }
        }
        if revoked {
            self.retire_revoked_active();
        } else {
            self.retire_active();
        }
        for http in &mut self.retired_http {
            http.wait_drained();
        }
        self.retired_http.clear();
        if let Some(storage) = &self.storage {
            if let Err(e) = storage.close() {
                if error.is_none() {
                    error = Some(e);
                }
            }
        }
        self.closed = true;
        self.closing = None;
        self.storage.take();
        self.managed_file_scope.take();
        self.push_event(json!({"type":"closed"}));
        error.map_or(Ok(()), Err)
    }

    pub fn state(&self) -> Result<Value, SdkError> {
        self.check_owner()?;
        let active = self.active.as_ref().filter(|_| !self.account_epoch_stale());
        let page = active
            .and_then(|a| a.session.app_service().pages().current())
            .map(|p| json!({"id":p.id.0,"route":p.path}));
        Ok(
            json!({"schemaVersion":1,"status":if self.closed {"closed"} else if self.closing.is_some(){"closing"}else if self.identity_blocked(){"identitySwitching"}else if active.is_some() {"ready"} else {"empty"},
            "sessionId":active.map(|a|a.session.config().session_id.as_str()),"generation":self.generation,"engine":self.config.engine,
            "compatibility":{"version":self.config.compatibility_version,"wechatBaselineVersion":compatibility_profile::find(&self.config.compatibility_version).map(|profile|profile.wechat_baseline_version)},
            "page":page,"frameRevision":self.revision,"frameId":active.and_then(|a|a.session.view().last_frame_id),
            "foreground":active.is_some_and(|a|a.foreground),"storagePersistent":self.config.storage_key.is_some(),
            "surface":self.surface,"inputEnabled":!self.identity_blocked() && !self.preview_occluded && !self.staged_chrome_pending && self.chrome_geometry_matches() && self.host_layout_ready() && active.is_some_and(|a|a.foreground && !a.session.requires_dev_restart() && a.session.pending_navigation().is_none() && a.session.is_current_frame_presented()),
            "acceptedPackIdentity":self.accepted_pack_identity()?,"ownerId":self.sdk_owner_id.to_string(),
            "executionHealth":active.map(|a|a.session.execution_health()),
            "accountSwitch":self.account_switch_status(None)?,"accountEpoch":self.account_manager.as_ref().map(|m|m.account().map(|a|a.epoch.to_string())).transpose()?,
            "hostServicesState":self.config.host_services.as_ref().map(|s|json!({"application":s.application,"account":self.account_manager.as_ref().and_then(|m|m.account().ok()).unwrap_or_else(||s.account.clone())})),
            "viewExecutionMetrics":active.map(|a|a.session.view_execution_metrics()),
            "presentationEnabled":!self.preview_occluded && !self.staged_chrome_pending && self.chrome_geometry_matches() && self.host_layout_ready() && active.is_some_and(|a|a.foreground && !a.session.requires_dev_restart() && a.session.pending_navigation().is_none()),
            "pendingNavigation":active.and_then(|a|a.session.pending_navigation()),
            "hostSurface":self.host_layout_state.surface,"acceptedLayout":self.host_layout_state.accepted,"pendingHostLayout":self.host_layout_state.pending,
            "previewOccluded":self.preview_occluded,"hostChrome":self.host_chrome,"chrome":self.chrome_state()?,
            "chromeGeometryReady":!self.staged_chrome_pending && self.chrome_geometry_matches() && self.host_layout_ready(),
            "observedViewport":{"width":self.observed_viewport.0,"height":self.observed_viewport.1},
            "presentationRequired":active.is_some_and(|a|a.session.page_render_mode()!=container_render_skia::PageRenderMode::Raster),"viewport":{"width":self.config.host.window_width,"height":self.config.host.window_height}}),
        )
    }
    pub fn capabilities(&self) -> Result<Value, SdkError> {
        self.check_owner()?;
        let mut methods = NativeProvider::new(self.config.compatibility_version.clone())
            .capabilities_for_host(&self.config.host);
        container_runtime::restrict_published_capabilities(&mut methods);
        let profile = compatibility_profile::find(&self.config.compatibility_version)
            .expect("session compatibility profile is validated at construction");
        Ok(
            json!({"schemaVersion":1,"sdkVersion":env!("CARGO_PKG_VERSION"),"containerVersion":env!("CARGO_PKG_VERSION"),"compatibility":{"version":profile.version,"wechatBaselineVersion":profile.wechat_baseline_version,"availableVersions":COMPATIBILITY_PROFILES.iter().map(|profile|json!({"version":profile.version,"wechatBaselineVersion":profile.wechat_baseline_version})).collect::<Vec<_>>()},"protocolVersion":container_bridge::PROTOCOL_VERSION,
            "distributionProfile":container_runtime::distribution_identity().distribution_profile,
            "policySha256":container_runtime::distribution_identity().policy_sha256,
            "build":{"quickjs":engine_provider_compiled(EngineKind::Quickjs),"v8":engine_provider_compiled(EngineKind::V8),
            "skiaCpu":cfg!(feature="skia-backend"),"gles":cfg!(feature="skia-gpu-gles"),"metal":cfg!(all(feature="skia-gpu-metal",any(target_os="macos",target_os="ios")))},
            "runtime":{"renderer":self.active.as_ref().map(|a|a.session.renderer().backend_name()),"gpuSurface":self.active.as_ref().is_some_and(|a|a.session.renderer().has_gpu_surface())},
            "hostMethods":self.methods,"nativeApis":methods,"http":{"request":!container_runtime::is_restricted_showcase(),"uploadFile":false,"downloadFile":false,"webSocket":false,"maxConcurrent":MAX_HTTP_REQUESTS,"maxBodyBytes":8*1024*1024},
            "hostServices":{"protocolVersion":"1.0","enabled":self.config.host_services.is_some(),"registeredApis":self.config.host_services.as_ref().map(|s|&s.apis),"trustedContext":true,"events":true,"accountSwitch":true,"binaryHandles":true,"snapshotOwnerContext":"1.0","apiResourceChunks":"1.0","apiResourceChunkBytes":1048576,"apiResourceMaxBytes":container_runtime::HOST_API_RESOURCE_MAX_BYTES},
            "chrome":{"protocolVersion":"1.0","geometry":true,"inspectPack":!container_runtime::is_restricted_showcase(),"occlusion":true,"transactionalRestart":!container_runtime::is_restricted_showcase(),"atomicLayout":{"protocolVersion":"1.0","enabled":self.atomic_host_layout(),"initialLayout":true,"sdkObservationIdentity":true}},
            "diagnostics":{"retirementErrorOrigin":{"schemaVersion":1}},
            "storage":{"persistent":self.config.storage_key.is_some(),"losslessUndefined":true},"input":{"batch":true},"pack":{"directory":true,"remoteUrl":false,"devReload":{"protocolVersion":"1.0","inPlace":!container_runtime::is_restricted_showcase(),"restart":!container_runtime::is_restricted_showcase(),"attemptJournal":{"protocolVersion":"1.0","terminalRetention":64,"acceptedIdentity":true}}}}),
        )
    }
    pub fn take_events(&mut self) -> Vec<Value> {
        if let Err(error) = self.check_owner() {
            return vec![json!({"type":"error","error":error})];
        }
        if !self.closed && self.closing.is_none() {
            if let Err(error) = self.poll_account_switch() {
                self.push_event(json!({"type":"error","error":error}));
            }
        }
        self.events.drain(..).collect()
    }
    pub fn frame(&self) -> Result<Option<&RenderFrame>, SdkError> {
        self.check_owner()?;
        self.ensure_current_account_epoch()?;
        Ok(self
            .active
            .as_ref()
            .and_then(|a| a.session.renderer().last_frame()))
    }
    pub fn renderer(&self) -> Result<Option<&SkiaRenderer>, SdkError> {
        self.check_owner()?;
        self.ensure_current_account_epoch()?;
        Ok(self.active.as_ref().map(|a| a.session.renderer()))
    }
    pub fn renderer_mut(&mut self) -> Result<Option<&mut SkiaRenderer>, SdkError> {
        self.check_owner()?;
        self.ensure_current_account_epoch()?;
        Ok(self.active.as_mut().map(|a| a.session.renderer_mut()))
    }

    /// Attach a host-owned GPU context without replacing the accepted scene.
    #[cfg(feature = "skia-gpu-gles")]
    pub fn attach_gles_context(&mut self) -> Result<(), SdkError> {
        self.ensure_lifecycle_open()?;
        self.ensure_current_account_epoch()?;
        self.active_mut()?
            .session
            .attach_gles_context()
            .map_err(|error| SdkError::new("ERR_RENDER", error))
    }

    #[cfg(feature = "skia-gpu-gles")]
    pub fn attach_gl_context_with(
        &mut self,
        resolver: impl FnMut(&str) -> *const std::ffi::c_void,
    ) -> Result<(), SdkError> {
        self.ensure_lifecycle_open()?;
        self.ensure_current_account_epoch()?;
        self.active_mut()?
            .session
            .attach_gl_context_with(resolver)
            .map_err(|error| SdkError::new("ERR_RENDER", error))
    }

    #[cfg(feature = "skia-gpu-gles")]
    pub fn render_last_frame_to_gles_framebuffer(
        &mut self,
        framebuffer: u32,
        width: u32,
        height: u32,
    ) -> Result<(), SdkError> {
        self.ensure_lifecycle_open()?;
        self.ensure_current_account_epoch()?;
        self.active_mut()?
            .session
            .render_last_frame_to_gles_framebuffer(framebuffer, width, height)
            .map_err(|error| SdkError::new("ERR_RENDER", error))
    }

    #[cfg(feature = "skia-gpu-gles")]
    pub fn detach_gles_context(&mut self, abandon: bool) -> Result<(), SdkError> {
        self.check_owner()?;
        let session = &mut self.active_mut()?.session;
        if abandon {
            session.abandon_gles_context();
        } else {
            session.detach_gles_context();
        }
        Ok(())
    }

    /// # Safety
    /// Device and queue are live retained Metal objects from the same device.
    #[cfg(all(
        feature = "skia-gpu-metal",
        any(target_os = "macos", target_os = "ios")
    ))]
    pub unsafe fn attach_metal_context(
        &mut self,
        device: *const std::ffi::c_void,
        queue: *const std::ffi::c_void,
    ) -> Result<(), SdkError> {
        self.ensure_lifecycle_open()?;
        self.ensure_current_account_epoch()?;
        unsafe {
            self.active_mut()?
                .session
                .attach_metal_context(device, queue)
        }
        .map_err(|error| SdkError::new("ERR_RENDER", error))
    }

    /// # Safety
    /// Texture belongs to the attached device and remains live through completion.
    #[cfg(all(
        feature = "skia-gpu-metal",
        any(target_os = "macos", target_os = "ios")
    ))]
    pub unsafe fn render_last_frame_to_metal_texture(
        &mut self,
        texture: *const std::ffi::c_void,
        width: u32,
        height: u32,
    ) -> Result<(), SdkError> {
        self.ensure_lifecycle_open()?;
        self.ensure_current_account_epoch()?;
        unsafe {
            self.active_mut()?
                .session
                .render_last_frame_to_metal_texture(texture, width, height)
        }
        .map_err(|error| SdkError::new("ERR_RENDER", error))
    }

    #[cfg(all(
        feature = "skia-gpu-metal",
        any(target_os = "macos", target_os = "ios")
    ))]
    pub fn detach_metal_context(&mut self) -> Result<(), SdkError> {
        self.check_owner()?;
        self.active_mut()?.session.detach_metal_context();
        Ok(())
    }
    pub fn frame_snapshot(&mut self) -> Result<Option<(u64, RenderSnapshot)>, SdkError> {
        Ok(self
            .frame_snapshot_shared()?
            .map(|(revision, snapshot)| (revision, (*snapshot).clone())))
    }

    /// Acquire immutable CPU pixels for this exact revision and physical size.
    /// Repeated acquisitions share storage; retained frames survive later draws
    /// and session shutdown without retaining the runtime or GPU context.
    pub fn frame_snapshot_shared(
        &mut self,
    ) -> Result<Option<(u64, Arc<RenderSnapshot>)>, SdkError> {
        self.check_owner()?;
        self.ensure_current_account_epoch()?;
        if self
            .active
            .as_ref()
            .is_none_or(|a| a.session.renderer().last_frame().is_none())
        {
            return Ok(None);
        }
        // Use the accepted target, not a second host-size × DPR conversion.
        // Fractional DPR and host chrome can otherwise request a different
        // snapshot size than the frame's actual renderer publication.
        let target = self
            .active
            .as_ref()
            .unwrap()
            .session
            .accepted_page_observation()
            .ok_or_else(|| SdkError::new("ERR_RENDER", "no accepted physical target"))?
            .target;
        let (width, height) = (target.width, target.height);
        if let Some((revision, w, h, snapshot)) = &self.snapshot_cache {
            if *revision == self.revision && *w == width && *h == height {
                self.render_diagnostics.snapshot(self.revision, None);
                return Ok(Some((*revision, snapshot.clone())));
            }
        }
        let started = std::time::Instant::now();
        let snapshot = Arc::new(
            self.active_mut()?
                .session
                .capture_render_snapshot_at_size(width, height)
                .map_err(|e| SdkError::new("ERR_RENDER", e))?,
        );
        self.snapshot_cache = Some((self.revision, width, height, snapshot.clone()));
        self.render_diagnostics.snapshot(
            self.revision,
            Some(started.elapsed().as_secs_f64() * 1000.0),
        );
        Ok(Some((self.revision, snapshot)))
    }
    pub fn attach_surface(&mut self, id: &str) -> Result<(), SdkError> {
        self.ensure_lifecycle_open()?;
        self.ensure_current_account_epoch()?;
        if id.is_empty() {
            return Err(SdkError::invalid("surface id cannot be empty"));
        }
        if self.surface.is_some() {
            return Err(SdkError::new(
                "ERR_SURFACE_ATTACHED",
                "session already has an attached surface",
            ));
        }
        if self.active.is_none() {
            return Err(SdkError::new(
                "ERR_NOT_LOADED",
                "load a pack before attaching its surface",
            ));
        }
        self.surface = Some(id.to_owned());
        if self.active.as_ref().is_some_and(|active| {
            active.session.page_render_mode() != container_render_skia::PageRenderMode::Raster
        }) {
            // A recreated surface gets a new accepted revision. Receipts from
            // the previous surface cannot grant the new presenter authority.
            let rendered = self.active_mut()?.render(true);
            let finished = self.finish_operation();
            if let Err(error) = rendered.and(finished) {
                self.surface = None;
                return Err(error);
            }
        }
        Ok(())
    }
    /// A trusted host confirms the exact frame after successful presentation.
    /// Drawing/reading pixels alone does not complete this boundary. A receipt
    /// for a replaced pack or an older frame can never acknowledge newer work.
    pub fn acknowledge_presented(
        &mut self,
        generation: u64,
        revision: u64,
    ) -> Result<(), SdkError> {
        if self.atomic_host_layout() {
            return Err(SdkError::new(
                "ERR_UNSUPPORTED_CAPABILITY",
                "atomic presentation requires the complete accepted layout identity",
            ));
        }
        self.acknowledge_presented_inner(generation, revision)
    }

    fn acknowledge_presented_inner(
        &mut self,
        generation: u64,
        revision: u64,
    ) -> Result<(), SdkError> {
        self.ensure_lifecycle_open()?;
        self.ensure_current_account_epoch()?;
        if self.preview_occluded
            || self.staged_chrome_pending
            || !self.chrome_geometry_matches()
            || !self.host_layout_ready()
            || self
                .active
                .as_ref()
                .is_some_and(|active| active.session.requires_dev_restart())
            || self.surface.is_none()
            || generation != self.generation
            || revision != self.revision
        {
            return Err(SdkError::new(
                "ERR_CANCELLED",
                "stale or unattached presentation receipt",
            ));
        }
        let active = self
            .active
            .as_ref()
            .ok_or_else(|| SdkError::new("ERR_CANCELLED", "no current page frame"))?;
        let runtime_revision = active.session.render_revision();
        let identity = (active.session.config().session_id.clone(), runtime_revision);
        if runtime_revision == 0 || self.observed_frame.as_ref() != Some(&identity) {
            return Err(SdkError::new(
                "ERR_CANCELLED",
                "presentation receipt has no matching accepted frame",
            ));
        }
        let result = self
            .active_mut()?
            .session
            .acknowledge_presentation(runtime_revision);
        let acknowledgement = match result {
            Ok(batch) => {
                self.render_diagnostics.acknowledged(generation, revision);
                self.observe_batch(&batch)
            }
            Err(error) => Err(error.into()),
        };
        // Ready callbacks can change data, enqueue I/O or fail after a committed
        // effect. Finish all native bookkeeping before returning the first error.
        let finish = self.finish_operation();
        let switched = self.poll_account_switch();
        acknowledgement.and(finish).and(switched)
    }

    pub fn detach_surface(&mut self, id: &str) -> Result<(), SdkError> {
        self.check_owner()?;
        match self.surface.as_deref() {
            None => Ok(()),
            Some(current) if current == id => {
                self.surface = None;
                if self.active.as_ref().is_some_and(|active| {
                    active.session.page_render_mode()
                        != container_render_skia::PageRenderMode::Raster
                }) {
                    let result = self
                        .active_mut()?
                        .session
                        .retire_page_presenter("sdk-surface-detached");
                    let retired = match result {
                        Ok(batch) => self.observe_batch(&batch),
                        Err(error) => Err(error.into()),
                    };
                    let finished = self.finish_operation_with_render(false);
                    let switched = self.poll_account_switch();
                    return retired.and(finished).and(switched);
                }
                self.poll_account_switch()
            }
            _ => Err(SdkError::invalid("surface identity mismatch")),
        }
    }

}
