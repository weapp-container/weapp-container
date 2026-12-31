impl V8Engine {
    #[cfg(feature = "v8-native")]
    #[doc(hidden)]
    pub fn offscreen_text_slot(&self) -> Option<&container_core::offscreen_text::Slot> {
        Some(self.native.as_ref()?.offscreen_text.as_ref())
    }

    #[cfg(all(feature = "native-webgl", target_os = "macos"))]
    /// 把原生上下文的所有权从待绑定表转交给页面的接收器。
    pub fn take_webgl_lease(&self, id: u64) -> Option<container_core::native_webgl::CanvasLease> {
        self.native.as_ref()?.webgl.layers.take_lease(id)
    }

    /// 只由已经验证接收者、页面与结点代次的宿主调用。画布纹理不会跨运行域共享。
    #[cfg(all(feature = "native-webgl", target_os = "macos"))]
    pub fn compose_webgl(
        &self,
        context: u64,
        size: [u32; 2],
        background: &[u8],
        revision: u64,
        rect: [f32; 6],
        capture: bool,
    ) -> Result<Option<Vec<u8>>, String> {
        let layers = &self.native.as_ref().ok_or("retired WebGL layer")?.webgl.layers;
        layers.compose_webgl(context, size, background, revision, rect, capture)
    }

    /// 仅在 App 初始化阶段安装宿主已验证的包内 WASM，不映射用户文件系统。
    #[cfg(feature = "v8-native")]
    pub fn set_wasm_assets(&self, assets: std::collections::BTreeMap<String, Vec<u8>>) {
        if let Some(native) = self.native.as_ref() {
            let shared = std::sync::Arc::new(assets);
            *native.wasm_assets.borrow_mut() = shared.clone();
            native.workers.set_wasm_assets(shared);
        }
    }

    /// 仅在 App 初始化阶段安装经过目录与摘要校验的包内 Worker 脚本。
    #[cfg(feature = "v8-native")]
    pub fn set_worker_scripts(
        &self,
        workers_dir: Option<String>,
        scripts: std::collections::BTreeMap<String, String>,
    ) {
        if let Some(native) = self.native.as_ref() {
            native.workers.set_worker_scripts(workers_dir, scripts);
        }
    }

    pub fn buffer_url_store(&self) -> Option<std::sync::Arc<container_core::BufferUrlStore>> {
        #[cfg(feature = "v8-native")]
        {
            self.native
                .as_ref()
                .map(|native| native.buffer_urls.as_ref().clone())
        }
        #[cfg(not(feature = "v8-native"))]
        {
            None
        }
    }

    /// Poll the bootstrap-private next-turn queue. Only a native monotonic
    /// deadline can admit idle work; guest globals never select this driver.
    #[cfg(feature = "v8-native")]
    pub fn poll_turn_scheduler(
        &mut self,
        idle_deadline: Option<TurnSchedulerInstant>,
    ) -> Result<(), container_core::EngineError> {
        self.poll_turn_scheduler_within_turn(idle_deadline)
    }

    #[cfg(feature = "v8-native")]
    fn poll_turn_scheduler_within_turn(
        &mut self,
        idle_deadline: Option<TurnSchedulerInstant>,
    ) -> Result<(), container_core::EngineError> {
        use container_core::JsEngine;
        self.drain_microtasks()?;
        let idle_budget = idle_deadline
            .map(|deadline| {
                deadline
                    .saturating_duration_since(TurnSchedulerInstant::now())
                    .as_secs_f64()
                    * 1000.0
            })
            .filter(|budget| *budget > 0.0)
            .map(|budget| budget.min(50.0));
        let begun = self
            .capture_receiver_transport(serde_json::json!({
                "kind":"turn-scheduler", "action":"begin", "limit":64,
                "idleBudgetMs":idle_budget
            }))
            .map_err(EngineError::into_core_error)?;
        if begun.get("begun") != Some(&serde_json::Value::Bool(true)) {
            return Err(container_core::EngineError::new(
                container_core::EngineErrorCode::Call,
                "scheduler begin returned an invalid result",
            ));
        }
        let tasks = (|| {
            for _ in 0..64 {
                // Recheck the absolute host deadline after every checkpoint.
                let allow_idle =
                    idle_deadline.is_some_and(|deadline| deadline > TurnSchedulerInstant::now());
                let result = self
                    .capture_receiver_transport(serde_json::json!({
                        "kind":"turn-scheduler", "action":"task", "allowIdle":allow_idle
                    }))
                    .map_err(EngineError::into_core_error)?;
                match result.get("called").and_then(serde_json::Value::as_bool) {
                    Some(true) => self.drain_microtasks()?,
                    Some(false) => return Ok(()),
                    None => {
                        return Err(container_core::EngineError::new(
                            container_core::EngineErrorCode::Call,
                            "scheduler task returned an invalid result",
                        ))
                    }
                }
            }
            Ok(())
        })();
        // A control fault is sticky: the retained transport checks it before
        // cleanup, so this cannot continue guest execution after interruption.
        let completed = self
            .capture_receiver_transport(serde_json::json!({
                "kind":"turn-scheduler", "action":"end"
            }))
            .map_err(EngineError::into_core_error);
        tasks?;
        let completed = completed?;
        if completed.get("ended") != Some(&serde_json::Value::Bool(true)) {
            return Err(container_core::EngineError::new(
                container_core::EngineErrorCode::Call,
                "scheduler end returned an invalid result",
            ));
        }
        Ok(())
    }
    fn drain_native_timer_tasks(
        &mut self,
        args: container_core::ValueBatch,
    ) -> Result<container_core::ValueBatch, container_core::EngineError> {
        use container_core::{CallTarget, JsEngine};

        // Freeze eligible timers only after the preceding task's jobs, and
        // enter a native microtask checkpoint after every timer callback.
        self.drain_microtasks()?;
        self.call(
            CallTarget::Global {
                name: "__container_timer_begin".into(),
            },
            args,
        )?;
        let tasks = (|| loop {
            let result = self.call(
                CallTarget::Global {
                    name: "__container_timer_task".into(),
                },
                vec![],
            )?;
            match result.as_slice() {
                [serde_json::Value::Bool(true)] => self.drain_microtasks()?,
                [serde_json::Value::Bool(false)] => return Ok(()),
                _ => {
                    return Err(container_core::EngineError::new(
                        container_core::EngineErrorCode::Call,
                        "timer task driver returned an invalid result",
                    ))
                }
            }
        })();
        // Always release the turn; a failed callback/checkpoint must not
        // strand the remaining timer queue behind an active-turn marker.
        let completed = self.call(
            CallTarget::Global {
                name: "__container_timer_end".into(),
            },
            vec![],
        );
        tasks?;
        completed
    }

    pub fn new(config: V8Config) -> Self {
        #[cfg(feature = "v8-native")]
        let native = NativeV8::new(&config);

        Self {
            config,
            loaded_modules: 0,
            interrupted: false,
            #[cfg(feature = "v8-native")]
            deferred_storage_commit: false,
            #[cfg(feature = "v8-native")]
            native,
        }
    }

    pub fn config(&self) -> &V8Config {
        &self.config
    }

    /// Register a factory without running application code. All dependencies
    /// must be registered before the first root is evaluated.
    pub fn register_module_with_id(
        &mut self,
        manifest_id: &str,
        module: &[u8],
        dependencies: &[String],
        esm: bool,
    ) -> Result<container_core::ModuleId, container_core::EngineError> {
        let source = std::str::from_utf8(module).map_err(|error| {
            container_core::EngineError::new(
                container_core::EngineErrorCode::ModuleLoad,
                format!("module is not UTF-8: {error}"),
            )
        })?;
        let number = self.loaded_modules.saturating_add(1);
        #[cfg(feature = "v8-native")]
        {
            self.install_host_environment_payload(serde_json::json!({
                "kind":"module-command", "operation":"register", "id":manifest_id,
                "number":number, "source":source, "dependencies":dependencies,
                "format":if esm { "esm" } else { "commonjs" },
            }))
            .map_err(EngineError::into_core_error)?;
            if let Some(native) = &mut self.native {
                native.modules.insert(number as u64, source.to_owned());
            }
            self.loaded_modules = number;
            Ok(container_core::ModuleId(number as u64))
        }
        #[cfg(not(feature = "v8-native"))]
        {
            let _ = (manifest_id, dependencies, esm, source, number);
            <Self as container_core::JsEngine>::load_module(self, module)
        }
    }

    pub fn evaluate_module_with_id(
        &mut self,
        manifest_id: &str,
    ) -> Result<(), container_core::EngineError> {
        #[cfg(feature = "v8-native")]
        {
            self.install_host_environment_payload(serde_json::json!({
                "kind":"module-command", "operation":"evaluate", "id":manifest_id,
            }))
            .map_err(EngineError::into_core_error)
        }
        #[cfg(not(feature = "v8-native"))]
        {
            let _ = manifest_id;
            Err(container_core::EngineError::new(
                container_core::EngineErrorCode::Call,
                EngineError::NativeBackendUnavailable.to_string(),
            ))
        }
    }

    /// Eager, atomic standalone load retained for existing embedders. Runtime
    /// batches use register/evaluate instead, with CommonJS dependency caches.
    pub fn load_module_with_id(
        &mut self,
        manifest_id: &str,
        module: &[u8],
    ) -> Result<container_core::ModuleId, container_core::EngineError> {
        if module.is_empty() {
            return <Self as container_core::JsEngine>::load_module(self, module);
        }
        let source = std::str::from_utf8(module).map_err(|error| {
            container_core::EngineError::new(
                container_core::EngineErrorCode::ModuleLoad,
                format!("module is not UTF-8: {error}"),
            )
        })?;
        #[cfg(feature = "v8-native")]
        {
            let number = self.loaded_modules.saturating_add(1);
            self.install_host_environment_payload(serde_json::json!({
                "kind":"module-command", "operation":"eager", "id":manifest_id,
                "number":number, "source":source,
            }))
            .map_err(EngineError::into_core_error)?;
            if let Some(native) = &mut self.native {
                native.modules.insert(number as u64, source.to_owned());
            }
            self.loaded_modules = number;
            Ok(container_core::ModuleId(number as u64))
        }
        #[cfg(not(feature = "v8-native"))]
        {
            let _ = (manifest_id, source);
            <Self as container_core::JsEngine>::load_module(self, module)
        }
    }

    pub fn performance_lifetime(
        &self,
    ) -> Option<std::sync::Arc<container_core::PerformanceLifetime>> {
        #[cfg(feature = "v8-native")]
        if let Some(native) = &self.native {
            return Some(native.performance_lifetime.clone());
        }
        None
    }

    pub fn loaded_module_count(&self) -> usize {
        self.loaded_modules
    }

    pub fn is_interrupted(&self) -> bool {
        self.interrupted
    }

    /// Drain host-visible effects produced by the JavaScript facade in one
    /// batch.  The shape deliberately matches the QuickJS adapter so the
    /// runtime can route navigation, API calls and setData through one
    /// bridge path for either engine.
    #[cfg(feature = "v8-native")]
    pub fn drain_host_events(&mut self) -> Result<container_core::ValueBatch, EngineError> {
        container_core::JsEngine::call(
            self,
            container_core::CallTarget::Global {
                name: "__container_drain_events".into(),
            },
            Vec::new(),
        )
        .map_err(EngineError::Execution)
    }

    #[cfg(feature = "v8-native")]
    pub fn enable_deferred_storage_commit(&mut self) -> Result<(), EngineError> {
        self.check_native_execution_state()?;
        if !self.deferred_storage_commit && self.loaded_modules != 0 {
            return Err(EngineError::Execution(container_core::EngineError::new(
                container_core::EngineErrorCode::Call,
                "storage commit ownership must be selected before module loading",
            )));
        }
        self.deferred_storage_commit = true;
        Ok(())
    }

    #[cfg(feature = "v8-native")]
    pub fn acknowledge_storage_transactions(&mut self, sequence: u64) -> Result<(), EngineError> {
        self.check_native_execution_state()?;
        let encoded = serde_json::to_string(
            &serde_json::json!({"kind":"storage-ack","sequence":sequence.to_string()}),
        )
        .map_err(|error| {
            EngineError::Execution(container_core::EngineError::new(
                container_core::EngineErrorCode::Call,
                error.to_string(),
            ))
        })?;
        let result = self
            .native
            .as_mut()
            .ok_or(EngineError::NativeBackendUnavailable)?
            .install_host_environment(&encoded, false);
        latch_native_control_result(&mut self.interrupted, result).map_err(EngineError::Execution)
    }

    #[cfg(feature = "v8-native")]
    pub fn dispatch_lifecycle_notification(
        &mut self,
        name: &str,
        payload: &serde_json::Value,
    ) -> Result<bool, EngineError> {
        self.check_native_execution_state()?;
        let encoded = serde_json::to_string(payload).map_err(|error| {
            EngineError::Execution(container_core::EngineError::new(
                container_core::EngineErrorCode::Call,
                error.to_string(),
            ))
        })?;
        let result = self
            .native
            .as_mut()
            .ok_or(EngineError::NativeBackendUnavailable)?
            .dispatch_lifecycle_notification(name, &encoded);
        latch_native_control_result(&mut self.interrupted, result).map_err(EngineError::Execution)
    }

    #[cfg(feature = "v8-native")]
    pub fn dispatch_route_notification(
        &mut self,
        name: &str,
        payload: &serde_json::Value,
        validator: Option<container_core::RouteRewriteValidator>,
    ) -> Result<bool, EngineError> {
        self.check_native_execution_state()?;
        let slot = self
            .native
            .as_ref()
            .ok_or(EngineError::NativeBackendUnavailable)?
            .route_rewrite
            .clone();
        let _lease = validator
            .map(|validator| slot.begin(validator))
            .transpose()
            .map_err(|error| {
                EngineError::Execution(container_core::EngineError::new(
                    container_core::EngineErrorCode::Call,
                    error.message,
                ))
            })?;
        let encoded = serde_json::to_string(payload).map_err(|error| {
            EngineError::Execution(container_core::EngineError::new(
                container_core::EngineErrorCode::Call,
                error.to_string(),
            ))
        })?;
        let result = self
            .native
            .as_mut()
            .ok_or(EngineError::NativeBackendUnavailable)?
            .dispatch_route_notification(name, &encoded);
        latch_native_control_result(&mut self.interrupted, result).map_err(EngineError::Execution)
    }

    /// Capture accepted storage intent without public effects or a checkpoint.
    pub fn pending_storage_transactions(&mut self) -> Result<serde_json::Value, EngineError> {
        #[cfg(feature = "v8-native")]
        {
            self.capture_receiver_transport(serde_json::json!({"kind":"storage-pending"}))
        }
        #[cfg(not(feature = "v8-native"))]
        {
            Err(EngineError::NativeBackendUnavailable)
        }
    }

    #[cfg(feature = "v8-native")]
    fn check_native_execution_state(&mut self) -> Result<(), EngineError> {
        if self.interrupted
            || self.native.as_ref().is_some_and(|native| {
                native
                    .isolate
                    .thread_safe_handle()
                    .is_execution_terminating()
            })
        {
            self.interrupted = true;
            if let Some(native) = &self.native {
                native.terminal_resources.retire();
            }
            return Err(EngineError::Execution(container_core::EngineError::new(
                container_core::EngineErrorCode::Interrupted,
                "V8 was interrupted",
            )));
        }
        Ok(())
    }

    /// Run callbacks whose logical deadline has elapsed.  Hosts own the
    /// clock and pass safe-integer Unix milliseconds, keeping behavior deterministic in
    /// native V8 tests and production event loops alike.
    #[cfg(feature = "v8-native")]
    pub fn drain_timers(&mut self, now_ms: u64) -> Result<container_core::ValueBatch, EngineError> {
        if let Some(native) = self.native.as_mut() {
            if native.drain_worker_messages() {
                container_core::JsEngine::drain_microtasks(self).map_err(EngineError::Execution)?;
            }
        }
        container_core::JsEngine::call(
            self,
            container_core::CallTarget::Global {
                name: "__container_drain_timers".into(),
            },
            vec![serde_json::json!(now_ms)],
        )
        .map_err(EngineError::Execution)
    }

    /// Complete environment installation uses native JSON parsing and the
    /// bootstrap-retained function, without an application job checkpoint.
    /// Read only identities registered by actual receiver creation. This uses
    /// the existing isolate/interrupt state without draining application jobs.
    #[cfg(feature = "v8-native")]
    pub fn capture_receiver_incarnations(
        &mut self,
        page_id: u64,
        scopes: &[String],
    ) -> Result<serde_json::Value, EngineError> {
        if scopes.len() > 100_000 {
            return Err(EngineError::Runtime(
                "receiver scope budget exceeded".into(),
            ));
        }
        self.capture_receiver_transport(
            serde_json::json!({"pageId":page_id.to_string(),"scopes":scopes}),
        )
    }

    /// Feature-only conformance receiver/result observation. The caller owns
    /// current Session/PageId/route admission and its irreversible invocation
    /// ledger. This transport inherits the host-turn budget, never drains jobs,
    /// and never looks up an application-writable global.
    #[cfg(all(feature = "v8-native", feature = "conformance-observation"))]
    pub fn observe_conformance_guest(
        &mut self,
        request: &container_core::ConformanceGuestRequest,
    ) -> Result<container_core::ConformanceGuestObservation, EngineError> {
        let value = self.capture_receiver_transport(serde_json::json!({
            "kind":"conformance-guest-method", "request":request
        }))?;
        serde_json::from_value(value).map_err(|error| EngineError::Runtime(error.to_string()))
    }

    /// Feature-only private exception interval. No public global/job checkpoint.
    #[cfg(all(feature = "v8-native", feature = "conformance-observation"))]
    pub fn observe_conformance_exceptions(
        &mut self,
        request: &container_core::ConformanceExceptionRequest,
    ) -> Result<container_core::ConformanceExceptionObservation, EngineError> {
        let value = self.capture_receiver_transport(serde_json::json!({
            "kind":"conformance-exceptions", "request":request
        }))?;
        serde_json::from_value(value).map_err(|error| EngineError::Runtime(error.to_string()))
    }

    /// Native-owned desired media state; no public queue or job checkpoint.
    #[cfg(feature = "v8-native")]
    pub fn capture_media_query_state(
        &mut self,
        revision: Option<u64>,
    ) -> Result<serde_json::Value, EngineError> {
        self.capture_receiver_transport(serde_json::json!({
            "kind":"media-query-state", "revision":revision.map(|value| value.to_string())
        }))
    }

    /// Native-owned desired intersection state; no public queue or job checkpoint.
    #[cfg(feature = "v8-native")]
    pub fn capture_intersection_query_state(
        &mut self,
        revision: Option<u64>,
    ) -> Result<serde_json::Value, EngineError> {
        self.capture_receiver_transport(serde_json::json!({
            "kind":"intersection-query-state", "revision":revision.map(|value| value.to_string())
        }))
    }

    #[cfg(feature = "v8-native")]
    pub fn capture_component_snapshot_receipts(
        &mut self,
        page_id: u64,
        scopes: &[String],
    ) -> Result<serde_json::Value, EngineError> {
        if scopes.len() > 100_000 {
            return Err(EngineError::Runtime(
                "component scope budget exceeded".into(),
            ));
        }
        self.capture_receiver_transport(serde_json::json!({"pageId":page_id.to_string(),"scopes":scopes,"componentSnapshots":true}))
    }

    /// Completed mutation data captured during its ordinary guest turn.
    #[cfg(feature = "v8-native")]
    pub fn capture_component_data_receipts(
        &mut self,
        page_id: u64,
        scopes: &[String],
    ) -> Result<serde_json::Value, EngineError> {
        self.capture_receiver_transport(serde_json::json!({"pageId":page_id.to_string(),"scopes":scopes,"componentSnapshots":true,"componentData":true}))
    }

    /// Stage/commit only native-owned component event and selection metadata.
    #[cfg(feature = "v8-native")]
    pub fn component_presentation(
        &mut self,
        mut request: serde_json::Value,
    ) -> Result<serde_json::Value, EngineError> {
        request["kind"] = serde_json::json!("component-presentation");
        self.capture_receiver_transport(request)
    }

    #[cfg(feature = "v8-native")]
    pub fn capture_selector_query_requests(
        &mut self,
        after: u64,
    ) -> Result<serde_json::Value, EngineError> {
        self.capture_receiver_transport(
            serde_json::json!({"kind":"selector-query-requests","after":after.to_string()}),
        )
    }

    #[cfg(feature = "v8-native")]
    pub fn capture_owned_canvas_requests(
        &mut self,
        after: u64,
    ) -> Result<serde_json::Value, EngineError> {
        self.capture_receiver_transport(
            serde_json::json!({"kind":"canvas-draw-requests","after":after.to_string()}),
        )
    }

    #[cfg(feature = "v8-native")]
    pub fn capture_animation_write_snapshot(
        &mut self,
        page_id: u64,
        scopes: &[String],
    ) -> Result<serde_json::Value, EngineError> {
        self.capture_receiver_transport(serde_json::json!({"kind":"animation-write-snapshot","pageId":page_id.to_string(),"scopes":scopes}))
    }
    #[cfg(feature = "v8-native")]
    pub fn prepare_animation_host_writes(
        &mut self,
        page_id: u64,
        paths: &[String],
    ) -> Result<serde_json::Value, EngineError> {
        self.capture_receiver_transport(serde_json::json!({"kind":"animation-host-write-prepare","pageId":page_id.to_string(),"paths":paths}))
    }
    #[cfg(feature = "v8-native")]
    pub fn finish_animation_host_writes(
        &mut self,
        ticket: &str,
        completed: bool,
    ) -> Result<serde_json::Value, EngineError> {
        self.capture_receiver_transport(serde_json::json!({"kind":"animation-host-write-finish","ticket":ticket,"completed":completed}))
    }

    #[cfg(feature = "v8-native")]
    pub fn capture_selector_query_receivers(
        &mut self,
        page_id: u64,
        scopes: &[String],
    ) -> Result<serde_json::Value, EngineError> {
        self.capture_receiver_transport(serde_json::json!({"kind":"selector-query-receivers","pageId":page_id.to_string(),"scopes":scopes}))
    }

    #[cfg(feature = "v8-native")]
    fn capture_receiver_transport(
        &mut self,
        payload: serde_json::Value,
    ) -> Result<serde_json::Value, EngineError> {
        self.check_native_execution_state()?;
        let encoded = serde_json::to_string(&payload)
            .map_err(|error| EngineError::Runtime(error.to_string()))?;
        let result = self
            .native
            .as_mut()
            .ok_or(EngineError::NativeBackendUnavailable)?
            .capture_receiver_incarnations(&encoded);
        let encoded = latch_native_control_result(&mut self.interrupted, result)
            .map_err(EngineError::Execution)?;
        serde_json::from_str(&encoded).map_err(|error| EngineError::Runtime(error.to_string()))
    }

    /// One bootstrap-private dispatch task, without a microtask checkpoint.
    /// A retired expected incarnation returns `retired:true` instead of
    /// invoking the application's error handlers or a replacement receiver.
    #[cfg(feature = "v8-native")]
    pub fn invoke_receiver_event(
        &mut self,
        page_id: u64,
        expected: &serde_json::Value,
        event: &serde_json::Value,
        rethrow_handler_error: bool,
    ) -> Result<serde_json::Value, EngineError> {
        if self.interrupted {
            return Err(EngineError::Interrupted);
        }
        let encoded = serde_json::to_string(&serde_json::json!({
            "pageId":page_id.to_string(),"expected":expected,"event":event,
            "rethrowHandlerError":rethrow_handler_error
        }))
        .map_err(|error| EngineError::Runtime(error.to_string()))?;
        let encoded = self
            .native
            .as_mut()
            .ok_or(EngineError::NativeBackendUnavailable)?
            .invoke_receiver_event(&encoded)
            .map_err(EngineError::Runtime)?;
        serde_json::from_str(&encoded).map_err(|error| EngineError::Runtime(error.to_string()))
    }

    /// Bootstrap-private navigation bookkeeping, with no application checkpoint.
    #[cfg(feature = "v8-native")]
    pub fn bind_event_channel(
        &mut self,
        request_id: u64,
        page_id: u64,
    ) -> Result<bool, EngineError> {
        if self.interrupted {
            return Err(EngineError::Interrupted);
        }
        self.native
            .as_mut()
            .ok_or(EngineError::NativeBackendUnavailable)?
            .bind_event_channel(request_id, page_id)
            .map_err(EngineError::Runtime)
    }

    /// Native event identity is checked by Session before this retained ingress.
    #[cfg(feature = "v8-native")]
    pub fn dispatch_finite_notification(
        &mut self,
        api: &str,
        event: &serde_json::Value,
    ) -> Result<(), EngineError> {
        self.install_host_environment_payload(serde_json::json!({
            "kind":"finite-notification", "api":api, "event":event,
        }))
    }

    #[cfg(feature = "v8-native")]
    pub fn finite_notification_snapshot(&mut self) -> Result<serde_json::Value, EngineError> {
        self.capture_receiver_transport(serde_json::json!({"kind":"finite-notification-snapshot"}))
    }

    #[cfg(feature = "v8-native")]
    pub fn retire_finite_notification_object(
        &mut self,
        object_id: &str,
    ) -> Result<(), EngineError> {
        self.install_host_environment_payload(serde_json::json!({
            "kind":"finite-notification-object-retire", "objectId":object_id,
        }))
    }

    #[cfg(feature = "v8-native")]
    pub fn acknowledge_finite_notification_cancellations(
        &mut self,
        subscription_id: &str,
    ) -> Result<(), EngineError> {
        self.install_host_environment_payload(serde_json::json!({
            "kind":"finite-notification-cancel-ack", "subscriptionId":subscription_id,
        }))
    }

    #[cfg(feature = "v8-native")]
    pub fn install_host_environment(
        &mut self,
        snapshot: &container_core::HostEnvironmentSnapshot,
    ) -> Result<(), EngineError> {
        let payload = serde_json::to_value(snapshot)
            .map_err(|error| EngineError::Runtime(error.to_string()))?;
        self.install_host_environment_payload(payload)
    }

    #[cfg(feature = "v8-native")]
    pub fn performance_navigation(
        &mut self,
        phase: &str,
        entry: &serde_json::Value,
    ) -> Result<(), EngineError> {
        self.install_host_environment_payload(serde_json::json!({
            "kind": format!("performance-navigation-{phase}"),
            "entry": entry,
        }))
    }

    #[cfg(feature = "v8-native")]
    fn install_host_environment_payload(
        &mut self,
        payload: serde_json::Value,
    ) -> Result<(), EngineError> {
        self.check_native_execution_state()?;
        let module_command =
            payload.get("kind").and_then(serde_json::Value::as_str) == Some("module-command");
        let encoded = serde_json::to_string(&payload)
            .map_err(|error| EngineError::Runtime(error.to_string()))?;
        let result = self
            .native
            .as_mut()
            .ok_or(EngineError::NativeBackendUnavailable)?
            .install_host_environment(&encoded, module_command);
        latch_native_control_result(&mut self.interrupted, result).map_err(EngineError::Execution)
    }

    /// Compatibility surfaces share the retained transport, not global eval.
    #[cfg(feature = "v8-native")]
    pub fn prepare_page_mirror(
        &mut self,
        token: &str,
        records: &serde_json::Value,
    ) -> Result<serde_json::Value, EngineError> {
        let encoded = serde_json::to_string(
            &serde_json::json!({"kind":"pages-prepare", "token":token, "records":records}),
        )
        .map_err(|error| EngineError::Runtime(error.to_string()))?;
        let result = self
            .native
            .as_mut()
            .ok_or(EngineError::NativeBackendUnavailable)?
            .prepare_page_mirror(&encoded)
            .map_err(EngineError::Runtime)?;
        serde_json::from_str(&result).map_err(|error| EngineError::Runtime(error.to_string()))
    }

    #[cfg(feature = "v8-native")]
    pub fn commit_page_mirror(&mut self, token: &str) -> Result<(), EngineError> {
        self.install_host_environment_payload(
            serde_json::json!({"kind":"pages-commit", "token":token}),
        )
    }

    #[cfg(feature = "v8-native")]
    pub fn cancel_page_mirror(&mut self, token: &str) -> Result<(), EngineError> {
        self.install_host_environment_payload(
            serde_json::json!({"kind":"pages-cancel", "token":token}),
        )
    }

    /// Retained native journal; independent of guest effect JSON conversion.
    pub fn log_manager_journal(&self) -> Option<std::sync::Arc<container_core::LogManagerJournal>> {
        #[cfg(feature = "v8-native")]
        if let Some(native) = &self.native {
            return Some(native.log_manager.as_ref().clone());
        }
        None
    }

    pub fn take_log_manager_records(&self) -> container_core::LogManagerDrain {
        #[cfg(feature = "v8-native")]
        if let Some(native) = &self.native {
            return native.log_manager.take();
        }
        container_core::LogManagerDrain::default()
    }

    #[cfg(feature = "v8-native")]
    pub fn set_capabilities(
        &mut self,
        capabilities: &std::collections::BTreeMap<String, String>,
    ) -> Result<(), EngineError> {
        self.install_host_environment_payload(
            serde_json::json!({"kind":"capabilities", "capabilities":capabilities}),
        )
    }

    #[cfg(feature = "v8-native")]
    pub fn set_dom_query_contract(&mut self, enabled: bool) -> Result<(), EngineError> {
        self.install_host_environment_payload(
            serde_json::json!({"kind":"dom-query", "enabled":enabled}),
        )
    }
}

impl Default for V8Engine {
    fn default() -> Self {
        Self::new(V8Config::default())
    }
}

impl JsEngineAdapter for V8Engine {
    fn engine_name(&self) -> &'static str {
        "v8"
    }

    fn mode(&self) -> EngineMode {
        #[cfg(feature = "v8-native")]
        {
            if self.native.is_some() {
                EngineMode::V8
            } else {
                EngineMode::Unavailable
            }
        }
        #[cfg(not(feature = "v8-native"))]
        {
            EngineMode::Stub
        }
    }

    fn load_module_batch(&mut self, modules: &[&[u8]]) -> Result<usize, EngineError> {
        if modules.iter().any(|module| module.is_empty()) {
            return Err(EngineError::EmptyModule);
        }
        if self.mode() != EngineMode::V8 {
            return Err(EngineError::NativeBackendUnavailable);
        }
        for module in modules {
            container_core::JsEngine::load_module(self, module).map_err(map_core_error)?;
        }
        Ok(modules.len())
    }

    fn interrupt(&mut self) {
        self.interrupted = true;
        #[cfg(feature = "v8-native")]
        if let Some(native) = &self.native {
            native.terminal_resources.retire();
            // TerminateExecution is safe to request from another thread too;
            // this adapter is thread-affine, so issuing it here keeps the
            // state transition deterministic for the core contract.
            native.isolate.thread_safe_handle().terminate_execution();
        }
    }
}

