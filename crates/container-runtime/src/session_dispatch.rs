use super::*;

#[derive(Default)]
struct DisplayPoll {
    refreshed: Option<bool>,
    pending: bool,
    tasks: u64,
}

impl Session {
    #[cfg(feature = "skia-gpu-gles")]
    pub fn detach_gles_context(&mut self) {
        if let Some(renderer) = self.skia_backend.renderer.peek_mut() {
            renderer.detach_gles_context();
        }
    }

    /// Release ownership after context loss without requiring a current GL context.
    #[cfg(feature = "skia-gpu-gles")]
    pub fn abandon_gles_context(&mut self) {
        if let Some(renderer) = self.skia_backend.renderer.peek_mut() {
            renderer.abandon_gles_context();
        }
    }

    #[cfg(all(
        feature = "skia-gpu-metal",
        any(target_os = "macos", target_os = "ios")
    ))]
    pub fn detach_metal_context(&mut self) {
        if let Some(renderer) = self.skia_backend.renderer.peek_mut() {
            renderer.detach_metal_context();
        }
    }

    /// Return the latest independent Canvas 2D surface by id. Canvas draws do
    /// not replace the page `RenderFrame`; hosts request this snapshot when
    /// presenting a canvas layer or when recording a conformance artifact.
    pub fn canvas_snapshot(
        &self,
        canvas_id: &str,
    ) -> Option<container_render_skia::RenderSnapshot> {
        self.skia_backend.renderer.canvas_snapshot(canvas_id)
    }
    pub fn initialized(&self) -> bool {
        self.initialized
    }

    /// Replace the deterministic provider with a host implementation. This
    /// is intentionally a single object boundary so a native host can own
    /// network, filesystem, permission and device state without exposing
    /// platform handles to the portable runtime.
    pub fn set_provider(&mut self, provider: Box<dyn HostApiProvider>) {
        self.provider.set_fallback(provider);
        self.invalidate_engine_host_environment();
    }

    /// Register a trusted host plugin before host services or AppService
    /// initialization. Plugin APIs remain unavailable until host configuration
    /// explicitly requests them.
    pub fn register_plugin(&mut self, plugin: Box<dyn RuntimePlugin>) -> Result<(), BridgeError> {
        if self.initialized || self.host_services.config.is_some() || self.host_calls.is_closed() {
            return Err(BridgeError::invalid(
                "plugins must be registered before host services and app.init",
            ));
        }
        self.provider
            .register_plugin(plugin)
            .map_err(|error| BridgeError::invalid(error.to_string()))?;
        self.invalidate_engine_host_environment();
        Ok(())
    }

    pub fn provider_name(&self) -> &'static str {
        self.provider.name()
    }

    /// Accept an actual host surface's new logical size without replacing the
    /// AppService or JavaScript isolate. Providers and hooks observe the same
    /// geometry before the host submits its next manifest render. A repeated
    /// size is a no-op, so Android surface recreation cannot replay onResize.
    pub fn notify_viewport_resize(
        &mut self,
        width: u32,
        height: u32,
    ) -> Result<BridgeBatch, BridgeError> {
        self.with_engine_batch_turn(None, |session| {
            session.notify_viewport_resize_within_turn(width, height)
        })
    }

    pub(super) fn notify_viewport_resize_within_turn(
        &mut self,
        width: u32,
        height: u32,
    ) -> Result<BridgeBatch, BridgeError> {
        self.ensure_initialized()?;
        if let Some(mut display) = self.config.host.display_metrics.clone() {
            // A legacy size-only update cannot rebase surface-local layout.
            // Drop that optional observation until the host supplies a full snapshot.
            if self.config.host.window_width != width || self.config.host.window_height != height {
                display.host_layout = None;
            }
            return self.notify_window_metrics(HostWindowMetrics {
                window_width: width,
                window_height: height,
                display,
            });
        }
        window_metrics::validate_viewport(width, height)
            .map_err(|error| BridgeError::new(BridgeErrorCode::Render, error.to_string()))?;
        self.apply_window_metrics(width, height, None)
    }

    /// Atomically validate one complete host observation, then refresh all
    /// synchronous provider values before notifying page/component hooks.
    /// Display-only changes update API snapshots without replaying onResize.
    pub fn notify_window_metrics(
        &mut self,
        metrics: HostWindowMetrics,
    ) -> Result<BridgeBatch, BridgeError> {
        self.with_engine_batch_turn(None, |session| {
            session.notify_window_metrics_within_turn(metrics)
        })
    }

    pub(super) fn notify_window_metrics_within_turn(
        &mut self,
        metrics: HostWindowMetrics,
    ) -> Result<BridgeBatch, BridgeError> {
        self.ensure_initialized()?;
        metrics
            .validate()
            .map_err(|error| BridgeError::new(BridgeErrorCode::Render, error.to_string()))?;
        let raster = self.skia_backend.renderer.page_render_mode()
            == container_render_skia::PageRenderMode::Raster;
        let previous_scale = self.skia_backend.renderer.render_scale();
        let density_changed = raster && previous_scale != metrics.display.pixel_ratio;
        let viewport_changed = self.config.host.window_width != metrics.window_width
            || self.config.host.window_height != metrics.window_height;
        if density_changed {
            let viewport = Rect {
                x: 0.0,
                y: 0.0,
                width: metrics.window_width as f32,
                height: metrics.window_height as f32,
            };
            self.skia_backend
                .renderer
                .stage_render_target(viewport, metrics.display.pixel_ratio)
                .map_err(|error| BridgeError::new(BridgeErrorCode::Render, error.to_string()))?;
        }
        let next_scale = metrics.display.pixel_ratio;
        let next_display = metrics.display.clone();
        let result = self.apply_window_metrics(
            metrics.window_width,
            metrics.window_height,
            Some(metrics.display),
        );
        let batch = match result {
            Ok(batch) => batch,
            Err(error) => {
                // Geometry installation may roll host metadata back before
                // resize callbacks run. Restore its previous raster target in
                // that case; failures after the new metrics were accepted keep
                // the matching density staged for the next committed frame.
                if self.config.host.window_width != metrics.window_width
                    || self.config.host.window_height != metrics.window_height
                    || self.config.host.display_metrics.as_ref() != Some(&next_display)
                {
                    let viewport = Rect {
                        x: 0.0,
                        y: 0.0,
                        width: self.config.host.window_width as f32,
                        height: self.config.host.window_height as f32,
                    };
                    self.skia_backend
                        .renderer
                        .stage_render_target(viewport, previous_scale)
                        .map_err(|rollback| {
                            BridgeError::new(
                                BridgeErrorCode::Render,
                                format!("{error}; restoring raster target failed: {rollback}"),
                            )
                        })?;
                }
                return Err(error);
            }
        };
        if density_changed && !viewport_changed {
            self.repaint_current_skia_page(next_scale)
                .map_err(|error| BridgeError::new(BridgeErrorCode::Render, error.to_string()))?;
        }
        Ok(batch)
    }

    pub(super) fn apply_window_metrics(
        &mut self,
        width: u32,
        height: u32,
        display: Option<HostDisplayMetrics>,
    ) -> Result<BridgeBatch, BridgeError> {
        self.apply_host_geometry(
            width,
            height,
            display,
            self.config.host.menu_button_rect.clone(),
        )
    }

    pub(super) fn apply_host_geometry(
        &mut self,
        width: u32,
        height: u32,
        display: Option<HostDisplayMetrics>,
        menu: Option<MenuButtonRect>,
    ) -> Result<BridgeBatch, BridgeError> {
        let viewport_changed =
            self.config.host.window_width != width || self.config.host.window_height != height;
        let layout_changed = self
            .config
            .host
            .display_metrics
            .as_ref()
            .and_then(|value| value.host_layout.as_ref())
            != display
                .as_ref()
                .and_then(|value| value.host_layout.as_ref());
        let coordinate_system_changed = viewport_changed || layout_changed;
        if !viewport_changed
            && self.config.host.display_metrics == display
            && self.config.host.menu_button_rect == menu
        {
            return Ok(BridgeBatch::new(Vec::new()));
        }
        // Withdraw developer Raster authority before environment preparation
        // can checkpoint application jobs. Failure keeps diagnostic pixels,
        // but cannot revive a receipt for the former coordinate system.
        if coordinate_system_changed {
            self.suspend_dev_raster_presentation();
            self.retire_skia_frame_authority();
            self.suspend_browser_coordinate_authority();
        }
        let previous = self.config.host.clone();
        self.mark_engine_host_environment_dirty()?;
        self.config.host.window_width = width;
        self.config.host.window_height = height;
        self.config.host.display_metrics = display;
        self.config.host.menu_button_rect = menu;
        if let Err(error) = self.prepare_geometry_environment() {
            self.config.host = previous;
            self.mark_engine_host_environment_dirty()?;
            // A failed native installation is sticky. Never repair or call
            // application jobs in that realm; a healthy owner repair is atomic.
            self.ensure_engine_execution_healthy()?;
            if let Err(rollback) = self.ensure_engine_environment_current() {
                return Err(BridgeError::new(
                    BridgeErrorCode::Engine,
                    format!("{error}; restoring host metrics failed: {rollback}"),
                ));
            }
            return Err(error);
        }
        if !coordinate_system_changed {
            return Ok(BridgeBatch::new(vec![BridgeEnvelope::event(
                self.config.session_id.clone(),
                op::EVENT_BATCH,
                json!({"source":"host", "type":"host.windowMetrics", "displayMetrics":self.config.host.display_metrics}),
            )]));
        }
        let browser_contacts = self.settle_browser_contact_retirement("host-geometry-changed");
        self.invalidate_browser_candidate();
        browser_contacts?;
        if self.engine_provider_available() {
            // A Remote recipient belongs to the retired presentation key;
            // resize hooks must observe its capability withdrawal immediately.
            self.sync_engine_capabilities()?;
        }
        let mut messages = if viewport_changed {
            self.deliver_window_resize_hooks(width, height)?.messages
        } else {
            self.cancel_touch_ids(
                &self.touch_contacts.keys().copied().collect::<Vec<_>>(),
                "host-layout-changed",
            )?;
            self.observer_frame_valid = false;
            Vec::new()
        };
        if self.manifest.is_game() && viewport_changed && self.engine_provider_available() {
            let orientation = self
                .config
                .host
                .display_metrics
                .as_ref()
                .map(|display| display.device_orientation)
                .unwrap_or(if width > height {
                    HostDeviceOrientation::Landscape
                } else {
                    HostDeviceOrientation::Portrait
                });
            self.call_engine(
                CallTarget::Global {
                    name: "__container_dispatch_game_event".into(),
                },
                vec![json!({
                    "type": "resize",
                    "size": {"windowWidth": width, "windowHeight": height},
                    "deviceOrientation": orientation,
                })],
            )?;
            self.append_engine_effects(&mut messages)?;
        }
        if layout_changed {
            let layout = self
                .config
                .host
                .display_metrics
                .as_ref()
                .and_then(|value| value.host_layout.as_ref());
            let event = json!({"hostLayout": layout});
            messages.push(BridgeEnvelope::event(
                self.config.session_id.clone(),
                op::EVENT_BATCH,
                json!({"source":"host", "type":"host.layoutChanged", "hostLayout":layout}),
            ));
            if let Err(error) = self.dispatch_lifecycle_notification("hostLayoutChange", &event) {
                messages.push(self.error_envelope(&error, String::new(), op::ERROR));
            }
            if let Err(error) = self.append_engine_effects(&mut messages) {
                messages.push(self.error_envelope(&error, String::new(), op::ERROR));
            }
            if !messages.iter().any(effect_continuation_stopped) {
                if let Err(error) = self.notify_observers(&mut messages) {
                    messages.push(self.error_envelope(&error, String::new(), op::ERROR));
                }
                if let Err(error) = self.append_engine_effects(&mut messages) {
                    messages.push(self.error_envelope(&error, String::new(), op::ERROR));
                }
            }
            self.append_browser_retirement_messages(&mut messages);
        }
        Ok(BridgeBatch::new(messages))
    }

    /// One resize notification sequence after the caller installed geometry
    /// and retired its former coordinate-system authority. Developer picture
    /// transactions share these irreversible hooks without using a second
    /// old-size observation as rollback.
    pub(super) fn deliver_window_resize_hooks(
        &mut self,
        width: u32,
        height: u32,
    ) -> Result<BridgeBatch, BridgeError> {
        let mut messages = Vec::new();
        self.deliver_window_resize_hooks_with_fence(width, height, None, &mut messages)?;
        Ok(BridgeBatch::new(messages))
    }

    pub(super) fn deliver_window_resize_hooks_with_fence(
        &mut self,
        width: u32,
        height: u32,
        fence: Option<&dev_logical_resize::LogicalResizeFence>,
        messages: &mut Vec<BridgeEnvelope>,
    ) -> Result<(), BridgeError> {
        // A host resize changes the media-query environment immediately;
        // intersection geometry waits for a frame laid out at that size.
        let contacts = self.touch_contacts.keys().copied().collect::<Vec<_>>();
        self.cancel_touch_ids(&contacts, "viewport-resized")?;
        if let Some(fence) = fence {
            fence.validate(self)?;
        }
        self.observer_frame_valid = false;
        let size = json!({"windowWidth": width, "windowHeight": height});
        let orientation = self
            .config
            .host
            .display_metrics
            .as_ref()
            .map(|display| display.device_orientation)
            .unwrap_or(if width > height {
                HostDeviceOrientation::Landscape
            } else {
                HostDeviceOrientation::Portrait
            });
        let arguments = json!({"size": size, "deviceOrientation": orientation});
        messages.push(BridgeEnvelope::event(
            self.config.session_id.clone(),
            op::EVENT_BATCH,
            json!({"source":"host", "type":"host.resize", "size":size}),
        ));
        if let Some(page) = self.app_service.pages().current().map(|page| page.id) {
            let page_result =
                self.invoke_page_hook_for_id(page, "onResize", vec![arguments.clone()]);
            if let Err(error) = self.ensure_engine_execution_healthy() {
                messages.push(self.error_envelope(&error, String::new(), op::ERROR));
                self.append_browser_retirement_messages(messages);
                return Ok(());
            }
            if let Err(error) = page_result {
                messages.push(self.error_envelope(&error, String::new(), op::ERROR));
            }
            if let Some(fence) = fence {
                fence.validate(self)?;
            }
            if let Err(error) =
                self.dispatch_component_page_lifetime(page, "resize", vec![arguments])
            {
                messages.push(self.error_envelope(&error, String::new(), op::ERROR));
            }
            if let Some(fence) = fence {
                fence.validate(self)?;
            }
        }
        // App-wide listeners receive the same committed dimensions as Page
        // and Component hooks. Native retained dispatch never reads guest
        // aliases, and this notification exists without a current Page too.
        if let Err(error) =
            self.dispatch_lifecycle_notification("windowResize", &json!({"size": size}))
        {
            messages.push(self.error_envelope(&error, String::new(), op::ERROR));
        }
        if let Err(error) = self.ensure_engine_execution_healthy() {
            messages.push(self.error_envelope(&error, String::new(), op::ERROR));
            self.append_browser_retirement_messages(messages);
            return Ok(());
        }
        if let Some(fence) = fence {
            fence.validate(self)?;
        }
        // Register subscriptions created by resize hooks before observing the
        // new media-query environment; then drain effects of their callbacks.
        if let Err(error) = self.append_engine_effects(messages) {
            messages.push(self.error_envelope(&error, String::new(), op::ERROR));
        }
        if messages.iter().any(effect_continuation_stopped) {
            self.append_browser_retirement_messages(messages);
            return Ok(());
        }
        if let Some(fence) = fence {
            fence.validate(self)?;
        }
        if let Err(error) = self.notify_observers(messages) {
            messages.push(self.error_envelope(&error, String::new(), op::ERROR));
        }
        if let Some(fence) = fence {
            fence.validate(self)?;
        }
        if let Err(error) = self.append_engine_effects(messages) {
            messages.push(self.error_envelope(&error, String::new(), op::ERROR));
        }
        self.append_browser_retirement_messages(messages);
        if let Some(fence) = fence {
            fence.validate(self)?;
        }
        Ok(())
    }

    /// Poll host timers and emit one batched event for the callbacks that are
    /// due. Hosts call this from their event loop; the session never creates a
    /// thread per timer. Passing an explicit clock also makes timer behavior
    /// deterministic in headless conformance tests.
    pub fn poll_timers(&mut self, now_ns: u64) -> BridgeBatch {
        self.poll_clock(now_ns, &mut DisplayPoll::default())
    }

    /// Poll ordinary timers on every turn, admitting animation callbacks only
    /// on a host-observed refresh. Returns demand for another refresh and the
    /// number of frame tasks actually dispatched, outside the bridge protocol.
    pub fn poll_timers_with_display(
        &mut self,
        now_ns: u64,
        refreshed: bool,
    ) -> (BridgeBatch, bool, u64) {
        let mut display = DisplayPoll {
            refreshed: Some(refreshed),
            ..Default::default()
        };
        let batch = self.poll_clock(now_ns, &mut display);
        (batch, display.pending, display.tasks)
    }

    fn poll_clock(&mut self, now_ns: u64, display: &mut DisplayPoll) -> BridgeBatch {
        self.with_engine_batch_turn(None, |session| {
            Ok(session.poll_timers_within_turn(now_ns, display))
        })
        .unwrap_or_else(|error| self.host_turn_failure_batch(&error, String::new(), op::ERROR))
    }

    fn poll_timers_within_turn(&mut self, now_ns: u64, display: &mut DisplayPoll) -> BridgeBatch {
        #[cfg(feature = "testing")]
        let now_ns = if let Some(now) = self.testing_time_ms {
            // Automation owns both clocks, even inside an interactive session.
            display.refreshed = None;
            now.saturating_mul(1_000_000)
        } else {
            now_ns
        };
        if !self.initialized {
            return BridgeBatch::new(Vec::new());
        }
        let timers = self.app_service.poll_timers(now_ns);
        let mut messages = Vec::new();
        if !timers.is_empty() {
            messages.push(BridgeEnvelope::event(
                self.config.session_id.clone(),
                op::EVENT_BATCH,
                json!({"type": "timer", "timers": timers}),
            ));
        }
        if self.engine_provider_available() {
            let timer_result = self.prepare_engine_environment().and_then(|()| {
                self.drain_engine_turn_scheduler(None)?;
                let now = json!(now_ns / 1_000_000);
                let args = match display.refreshed {
                    Some(tick) => vec![now, json!(1000), Value::Bool(tick)],
                    None => vec![now],
                };
                let mut fired = self.call_engine(
                    CallTarget::Global {
                        name: "__container_drain_timers".into(),
                    },
                    args,
                )?;
                // Strip the private demand trailer before emitting timer IDs.
                if display.refreshed.is_some() && fired.last().is_some_and(Value::is_object) {
                    let status = fired.pop().expect("checked timer trailer");
                    display.pending = status["framePending"] == Value::Bool(true);
                    display.tasks = status["frameTasks"].as_u64().unwrap_or_default();
                }
                Ok(fired)
            });
            match timer_result {
                Ok(fired) if !fired.is_empty() => {
                    let engine = match self.config.engine {
                        EngineKind::Quickjs => "quickjs",
                        EngineKind::V8 => "v8",
                    };
                    messages.push(BridgeEnvelope::event(
                        self.config.session_id.clone(),
                        op::EVENT_BATCH,
                        json!({"type": format!("{engine}.timer"), "timers": fired}),
                    ));
                }
                Ok(_) => {}
                Err(error) => messages.push(self.error_envelope(&error, String::new(), op::ERROR)),
            }
            if let Err(error) = self.reconcile_intersection_queries() {
                messages.push(self.error_envelope(&error, String::new(), op::ERROR));
            }
            if let Err(error) = self.reconcile_media_queries() {
                messages.push(self.error_envelope(&error, String::new(), op::ERROR));
            }
            if self.observer_observation_pending {
                if let Err(error) = self.notify_observers(&mut messages) {
                    messages.push(self.error_envelope(&error, String::new(), op::ERROR));
                }
            }
            if let Err(error) = self.append_engine_effects(&mut messages) {
                messages.push(self.error_envelope(&error, String::new(), op::ERROR));
            }
        }
        self.append_browser_retirement_messages(&mut messages);
        if let Err(error) = self.poll_animation_samples() {
            messages.push(self.error_envelope(&error, String::new(), op::ERROR));
        }
        BridgeBatch::new(messages)
    }

    /// Deliver one host-observed network transition to registered
    /// `wx.onNetworkStatusChange` listeners. The provider snapshot is updated
    /// first, then the JavaScript callbacks and their event trace are run in a
    /// single engine batch. Hosts should call this only after their platform
    /// network service has observed a real change; the sandbox remains fully
    /// deterministic because it accepts the typed [`NetworkType`] value.
    pub fn notify_network_status_change(
        &mut self,
        network_type: NetworkType,
    ) -> Result<BridgeBatch, BridgeError> {
        self.with_engine_batch_turn(None, |session| {
            session.notify_network_status_change_within_turn(network_type)
        })
    }

    pub(super) fn notify_network_status_change_within_turn(
        &mut self,
        network_type: NetworkType,
    ) -> Result<BridgeBatch, BridgeError> {
        if self.effective_capability("wx.onNetworkStatusChange") == CapabilitySupport::Unsupported {
            return Err(BridgeError::new(
                BridgeErrorCode::UnsupportedCapability,
                "wx.onNetworkStatusChange is unsupported on this session",
            ));
        }
        self.provider
            .update_network_type(network_type)
            .map_err(provider_bridge_error)?;
        let status = json!({
            "networkType": network_type.as_str(),
            "isConnected": network_type != NetworkType::None,
        });
        self.sync_engine_storage()?;
        self.call_engine(
            CallTarget::Global {
                name: "__container_dispatch_network_status".into(),
            },
            vec![status.clone()],
        )?;
        let mut messages = vec![BridgeEnvelope::event(
            self.config.session_id.clone(),
            op::EVENT_BATCH,
            json!({"source": "host", "networkStatus": status}),
        )];
        self.append_engine_effects(&mut messages)?;
        Ok(BridgeBatch::new(messages))
    }

    /// Report whether the engine selected by this session is backed by a
    /// compiled provider.  A successfully constructed V8 session always has
    /// a live isolate; a QuickJS session remains available through the
    /// existing host/runtime path.
    pub fn engine_provider_available(&self) -> bool {
        match self.config.engine {
            EngineKind::Quickjs => {
                #[cfg(feature = "quickjs-native")]
                {
                    self.quickjs_engine.as_ref().is_some_and(|engine| {
                        container_engine_quickjs::JsEngineAdapter::mode(engine)
                            == container_engine_quickjs::EngineMode::QuickJs
                    })
                }
                #[cfg(not(feature = "quickjs-native"))]
                {
                    // Headless sessions remain available without a native
                    // JS provider for manifest/protocol conformance tests.
                    false
                }
            }
            EngineKind::V8 => {
                #[cfg(feature = "v8-native")]
                {
                    self.v8_engine.as_ref().is_some_and(|engine| {
                        container_engine_v8::JsEngineAdapter::mode(engine)
                            == container_engine_v8::EngineMode::V8
                    })
                }
                #[cfg(not(feature = "v8-native"))]
                {
                    false
                }
            }
        }
    }
    pub fn is_cancelled(&self, token: &str) -> bool {
        self.cancelled.get(token).copied().unwrap_or(false) || self.cancellation.is_cancelled(token)
    }

    /// Dispatch one bridge envelope and always return a batch. Protocol and
    /// operation errors are represented as structured response envelopes so a
    /// host never has to parse a Rust error string.
    pub fn dispatch(&mut self, envelope: BridgeEnvelope) -> BridgeBatch {
        match self.dispatch_result(envelope) {
            Ok(batch) => batch,
            Err(error) => {
                self.host_turn_failure_batch(&error.bridge_error(), String::new(), op::ERROR)
            }
        }
    }

    /// Fallible variant useful to bindings that need to distinguish malformed
    /// host calls before they enter the wire protocol.
    pub fn dispatch_result(
        &mut self,
        envelope: BridgeEnvelope,
    ) -> Result<BridgeBatch, SessionError> {
        use browser_transaction_finals::{
            BrowserTransactionAdmission, BrowserTransactionFinalLimits, BrowserTransactionFinals,
        };
        if envelope.op == op::VIEW_LIVE_CONSUME {
            return Ok(self.dispatch_live_consumption(&envelope));
        }
        if self.requires_consumable_enable_dispatch(&envelope) {
            return self.dispatch_consumable_live_enable(envelope);
        }
        if !matches!(
            envelope.op.as_str(),
            op::VIEW_LIVE_PREPARE
                | op::VIEW_LIVE_PERMIT
                | op::VIEW_LIVE_PRESENTED
                | op::VIEW_LIVE_ABORT
        ) {
            return self.dispatch_result_unretained(envelope);
        }
        // A nested batch turn cannot yet seal an individual full outer final.
        // Reject before reservation/storage sync/JavaScript rather than cache
        // an inner handler result and silently lose late effects.
        let admission = (|| {
            if self.engine_turn_deadline.is_some() {
                return Err(BridgeError::protocol(
                    "live-document transactions require a standalone owner turn",
                ));
            }
            let epoch = self.live_browser_request_epoch(&envelope)?;
            if self.browser_live_finals.is_none() {
                self.browser_live_finals = Some((
                    epoch,
                    BrowserTransactionFinals::new(
                        self.config.session_id.clone(),
                        epoch,
                        BrowserTransactionFinalLimits::default(),
                    )?,
                ));
            }
            let (previous, finals) = self.browser_live_finals.as_mut().expect("installed finals");
            if *previous != epoch {
                finals.retire_epoch(epoch)?;
                *previous = epoch;
            }
            finals.reserve(epoch, &envelope, 512 * 1024)
        })();
        let reservation = match admission {
            Ok(BrowserTransactionAdmission::Replay(batch)) => return Ok(batch),
            Ok(BrowserTransactionAdmission::Execute(reservation)) => reservation,
            Ok(BrowserTransactionAdmission::Pending) => {
                return Ok(self.host_turn_failure_batch(
                    &BridgeError::new(
                        BridgeErrorCode::Render,
                        "live document transaction is already pending; no code was executed",
                    ),
                    envelope.request_id,
                    envelope.op.as_str(),
                ));
            }
            Err(error) => {
                return Ok(self.host_turn_failure_batch(
                    &error,
                    envelope.request_id,
                    envelope.op.as_str(),
                ));
            }
        };
        let request_id = envelope.request_id.clone();
        let operation = envelope.op.clone();
        let mut batch = match self.dispatch_result_unretained(envelope) {
            Ok(batch) => batch,
            Err(error) => {
                self.browser_live_finals
                    .as_mut()
                    .expect("reserved finals")
                    .1
                    .mark_indeterminate(reservation)
                    .map_err(|error| SessionError::Protocol(error.to_string()))?;
                return Err(error);
            }
        };
        if let Err(error) = self
            .browser_live_finals
            .as_mut()
            .expect("reserved finals")
            .1
            .seal_complete_turn(reservation, &mut batch)
        {
            // Report retention failure as this operation's actual final, while
            // preserving its irreversible result and all already consumed
            // effects. A client must not mistake an uncached success for a
            // recoverable transaction; retry remains indeterminate.
            let original = batch
                .messages
                .iter()
                .position(|message| {
                    message.kind == EnvelopeKind::Response
                        && message.request_id == request_id
                        && message.op == operation
                })
                .map(|index| batch.messages.remove(index).payload);
            let mut failure = self.error_envelope(&error, request_id, &operation);
            if let Some(original) = original {
                if original.get("committed") == Some(&Value::Bool(true)) {
                    failure.payload["committed"] = Value::Bool(true);
                    if let Some(key) = original.get("key") {
                        failure.payload["key"] = key.clone();
                    }
                }
                failure.payload["originalResult"] = original;
            }
            batch.messages.push(failure);
        }
        Ok(batch)
    }

    pub(super) fn dispatch_result_unretained(
        &mut self,
        envelope: BridgeEnvelope,
    ) -> Result<BridgeBatch, SessionError> {
        if let Err(error) = envelope.validate() {
            return Ok(BridgeBatch::new(vec![self.error_envelope(
                &error,
                envelope.request_id.clone(),
                op::ERROR,
            )]));
        }
        if envelope.session_id != self.config.session_id {
            let error = BridgeError::invalid(format!(
                "sessionId mismatch: expected {}, got {}",
                self.config.session_id, envelope.session_id
            ));
            return Ok(BridgeBatch::new(vec![self.error_envelope(
                &error,
                envelope.request_id.clone(),
                op::ERROR,
            )]));
        }
        let peer = ProtocolVersion::parse(&envelope.protocol_version)
            .map_err(|e| SessionError::Protocol(e.to_string()))?;
        if negotiate_protocol(self.protocol.clone(), peer).is_err() {
            let error = BridgeError::protocol(format!(
                "incompatible protocol: session {}, peer {}",
                self.protocol, envelope.protocol_version
            ));
            return Ok(BridgeBatch::new(vec![self.error_envelope(
                &error,
                envelope.request_id.clone(),
                op::ERROR,
            )]));
        }
        if envelope.deadline_ns.is_some_and(deadline_expired) {
            let error = BridgeError::new(
                BridgeErrorCode::Timeout,
                "bridge request deadline has expired",
            );
            return Ok(BridgeBatch::new(vec![self.error_envelope(
                &error,
                envelope.request_id.clone(),
                &envelope.op,
            )]));
        }
        if let Some(token) = envelope.cancel_token.as_deref() {
            if self.is_cancelled(token) && envelope.op != op::CANCEL {
                let error = BridgeError::new(
                    BridgeErrorCode::Cancelled,
                    format!("request cancelled by token {token}"),
                );
                return Ok(BridgeBatch::new(vec![self.error_envelope(
                    &error,
                    envelope.request_id.clone(),
                    &envelope.op,
                )]));
            }
        }
        // Synchronize sticky Rust-only fault state without executing JS. A
        // diagnostic/control receipt remains available on an interrupted realm.
        if matches!(
            envelope.op.as_str(),
            op::CANCEL | op::DIAGNOSTIC | op::ERROR
        ) {
            let _ = self.ensure_engine_execution_healthy();
        }
        let control = match envelope.op.as_str() {
            op::CANCEL if self.engine_execution_is_faulted() => Some(self.handle_cancel(&envelope)),
            op::DIAGNOSTIC if is_restricted_showcase() => Some(Err(BridgeError::new(
                BridgeErrorCode::UnsupportedCapability,
                "debug diagnostics are disabled in this distribution",
            ))),
            op::DIAGNOSTIC => Some(self.handle_diagnostic(&envelope)),
            op::ERROR => Some(self.handle_error_passthrough(&envelope)),
            _ => None,
        };
        if let Some(result) = control {
            let mut batch = match result {
                Ok(messages) => BridgeBatch::new(messages),
                Err(error) => BridgeBatch::new(vec![self.error_envelope(
                    &error,
                    envelope.request_id.clone(),
                    &envelope.op,
                )]),
            };
            self.append_browser_retirement_messages(&mut batch.messages);
            return Ok(batch);
        }
        let result = self.with_engine_batch_turn(Some(&envelope), |session| {
            session.dispatch_within_turn(&envelope)
        });
        self.retire_faulted_view_authority();
        Ok(result.unwrap_or_else(|error| {
            self.host_turn_failure_batch(&error, envelope.request_id.clone(), &envelope.op)
        }))
    }

    pub(super) fn dispatch_within_turn(
        &mut self,
        envelope: &BridgeEnvelope,
    ) -> Result<BridgeBatch, BridgeError> {
        if is_restricted_showcase()
            && matches!(envelope.op.as_str(), op::MODULE_CALL | op::DIAGNOSTIC)
        {
            return Err(BridgeError::new(
                BridgeErrorCode::UnsupportedCapability,
                "debug module calls and diagnostics are disabled in this distribution",
            ));
        }
        // Install the request scope before any engine call: importing storage
        // may itself drain microtasks that enqueue asynchronous work.
        let previous_view_deadline = self.view_deadline_ns.replace(envelope.deadline_ns);
        let previous_cancel_token =
            std::mem::replace(&mut self.bridge_cancel_token, envelope.cancel_token.clone());
        // Every host turn can execute JavaScript (events, lifecycle and
        // component hooks included), so import the authoritative storage
        // state at this boundary rather than only before module.call.
        let storage_sync = if self.initialized && self.engine_provider_available() {
            self.sync_engine_storage()
        } else {
            Ok(())
        };
        let result = storage_sync.and_then(|()| match envelope.op.as_str() {
            op::APP_INIT => self.handle_init(envelope),
            op::APP_LIFECYCLE => self.handle_lifecycle(envelope),
            op::GAME_TOUCH | op::GAME_EVENT => self.handle_game_event(envelope),
            op::PAGE_PUSH => self.handle_page_push(envelope),
            op::PAGE_POP => self.handle_page_pop(envelope),
            op::PAGE_REPLACE => self.handle_page_replace(envelope),
            op::DATA_PATCH_BATCH => self.handle_data_patch(envelope),
            op::EVENT_BATCH => self.handle_event_batch(envelope),
            op::RENDER_COMMIT => self.handle_render_commit(envelope),
            op::VIEW_PREPARE
            | op::VIEW_PREPARE_COMMIT
            | op::VIEW_PRESENTED
            | op::VIEW_ABORT
            | op::VIEW_GEOMETRY
            | op::VIEW_EVENTS
            | op::VIEW_ANIMATION_BASELINE
            | op::VIEW_SAMPLE_PREPARE
            | op::VIEW_SAMPLE_PRESENTED
            | op::VIEW_SAMPLE_ABORT
            | op::VIEW_LIVE_ENABLE
            | op::VIEW_LIVE_PREPARE
            | op::VIEW_LIVE_PERMIT
            | op::VIEW_LIVE_PRESENTED
            | op::VIEW_LIVE_ABORT => self.handle_browser_operation(envelope),
            op::VIEW_QUERY_ENABLE | op::VIEW_QUERY_RESULT => {
                self.handle_browser_query_operation(envelope)
            }
            op::COMPONENT_MOUNT => self.handle_component_mount(envelope),
            op::COMPONENT_UPDATE => self.handle_component_update(envelope),
            op::COMPONENT_UNMOUNT => self.handle_component_unmount(envelope),
            op::API_CALL => self.handle_api_call(envelope),
            op::API_RESULT => self.handle_api_result(envelope),
            op::MODULE_LOAD => self.handle_module_load(envelope),
            op::MODULE_CALL => self.handle_module_call(envelope),
            op::CANCEL => self.handle_cancel(envelope),
            op::DIAGNOSTIC => self.handle_diagnostic(envelope),
            op::ERROR => self.handle_error_passthrough(envelope),
            op::HOST_MESSAGE => self
                .send_host_message(envelope.payload.clone())
                .map(|batch| {
                    let mut messages =
                        vec![self.response(envelope, json!({"ok":true,"accepted":true}))];
                    messages.extend(batch.messages);
                    messages
                }),
            _ => Err(BridgeError::invalid(format!(
                "unknown bridge operation: {}",
                envelope.op
            ))),
        });
        let mut batch = match result {
            Ok(messages) => BridgeBatch::new(messages),
            Err(error) => {
                let mut messages =
                    vec![self.error_envelope(&error, envelope.request_id.clone(), &envelope.op)];
                // JavaScript writes before a thrown exception remain committed.
                // Drain the batch even on failure so the host store cannot lag
                // behind the engine after a partially executed module or hook.
                if let Err(effect_error) = self
                    .ensure_engine_execution_healthy()
                    .and_then(|()| self.append_engine_effects(&mut messages))
                {
                    messages.push(self.error_envelope(
                        &effect_error,
                        envelope.request_id.clone(),
                        op::ERROR,
                    ));
                }
                BridgeBatch::new(messages)
            }
        };
        self.append_browser_retirement_messages(&mut batch.messages);
        self.view_deadline_ns.set(previous_view_deadline);
        self.bridge_cancel_token = previous_cancel_token;
        Ok(batch)
    }
}
