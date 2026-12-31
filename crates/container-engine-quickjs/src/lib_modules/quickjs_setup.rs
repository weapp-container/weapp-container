impl QuickJsEngine {
    #[cfg(feature = "quickjs-native")]
    #[doc(hidden)]
    pub fn offscreen_text_slot(&self) -> Option<&container_core::offscreen_text::Slot> {
        Some(self.native.as_ref()?.offscreen_text.as_ref())
    }

    #[cfg(feature = "quickjs-native")]
    fn install_offscreen_text<'js>(
        ctx: &rquickjs::Ctx<'js>,
        slot: std::rc::Rc<container_core::offscreen_text::Slot>,
    ) -> rquickjs::Result<()> {
        use container_core::offscreen_text::Reply;
        use rquickjs::{ArrayBuffer, Ctx, Function, Value};
        let text = Function::new(
            ctx.clone(),
            move |ctx: Ctx<'js>, request: String| -> rquickjs::Result<Value<'js>> {
                match slot.invoke(&request) {
                    Some(Reply::Width(width)) => Ok(Value::new_float(ctx, f64::from(width))),
                    Some(Reply::Coverage(mask)) => Ok(ArrayBuffer::new(ctx, mask)?.into_value()),
                    None => Ok(Value::new_null(ctx)),
                }
            },
        )?;
        ctx.globals().set("__container_host_offscreen_text", text)
    }

    pub fn buffer_url_store(&self) -> Option<std::sync::Arc<container_core::BufferUrlStore>> {
        #[cfg(feature = "quickjs-native")]
        {
            self.native
                .as_ref()
                .map(|native| native.buffer_urls.clone())
        }
        #[cfg(not(feature = "quickjs-native"))]
        {
            None
        }
    }

    /// Poll the bootstrap-private next-turn queue. Only a native monotonic
    /// deadline can admit idle work; guest globals never select this driver.
    #[cfg(feature = "quickjs-native")]
    pub fn poll_turn_scheduler(
        &mut self,
        idle_deadline: Option<TurnSchedulerInstant>,
    ) -> Result<(), container_core::EngineError> {
        self.with_execution(|engine| engine.poll_turn_scheduler_within_turn(idle_deadline))
    }

    #[cfg(feature = "quickjs-native")]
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

        // A host poll is a task boundary. Flush already-queued jobs before
        // freezing the eligible timer identities, then checkpoint after each
        // callback so its promises can cancel the next eligible timer.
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
        // Release the active turn even when a task/checkpoint failed. Pending
        // timers stay scheduled; preserve the original failure if cleanup
        // itself also fails.
        let completed = self.call(
            CallTarget::Global {
                name: "__container_timer_end".into(),
            },
            vec![],
        );
        tasks?;
        completed
    }

    pub fn new(config: QuickJsConfig) -> Self {
        Self::try_new_with_budget(
            config.clone(),
            container_core::EngineExecutionBudget::unbounded(),
        )
        .unwrap_or_else(|_| Self {
            config,
            loaded_modules: 0,
            interrupted: false,
            #[cfg(feature = "quickjs-native")]
            deferred_storage_commit: false,
            execution: ExecutionControl::default(),
            #[cfg(feature = "quickjs-native")]
            native: None,
        })
    }

    /// Construct the actual provider with a single budget covering context
    /// initialization, all trusted bootstraps and the retained batch wrapper.
    pub fn try_new_with_budget(
        config: QuickJsConfig,
        bootstrap_budget: container_core::EngineExecutionBudget,
    ) -> Result<Self, container_core::EngineError> {
        #[cfg(not(feature = "quickjs-native"))]
        {
            let _ = (config, bootstrap_budget);
            Err(container_core::EngineError::new(
                container_core::EngineErrorCode::Call,
                "QuickJS native backend is unavailable in this build",
            ))
        }
        #[cfg(feature = "quickjs-native")]
        {
            let execution = ExecutionControl::default();
            let guard = execution.begin(bootstrap_budget)?;
            let initialized = Self::create_native(&config, &execution);
            guard.finish()?;
            Ok(Self {
                config,
                loaded_modules: 0,
                interrupted: false,
                #[cfg(feature = "quickjs-native")]
                deferred_storage_commit: false,
                execution,
                native: Some(initialized?),
            })
        }
    }

    #[cfg(feature = "quickjs-native")]
    fn create_native(
        config: &QuickJsConfig,
        execution: &ExecutionControl,
    ) -> Result<NativeQuickJs, container_core::EngineError> {
        use container_core::{EngineError as CoreError, EngineErrorCode};
        execution.check()?;
        let runtime = rquickjs::Runtime::new()
            .map_err(|error| CoreError::new(EngineErrorCode::Call, error.to_string()))?;
        if let Some(limit) = config.memory_limit_bytes {
            runtime.set_memory_limit(limit);
        }
        if let Some(limit) = config.max_stack_bytes {
            runtime.set_max_stack_size(limit);
        }
        let interrupt_execution = execution.clone();
        runtime.set_interrupt_handler(Some(Box::new(move || interrupt_execution.check().is_err())));
        execution.check()?;
        let context = rquickjs::Context::full(&runtime)
            .map_err(|error| CoreError::new(EngineErrorCode::Call, error.to_string()))?;
        let api_delivery_provider =
            std::sync::Arc::new(container_core::ApiDeliveryProviderSlot::default());
        let delivery_callback = api_delivery_provider.clone();
        let log_manager = std::sync::Arc::new(container_core::LogManagerJournal::default());
        let log_writer = log_manager.clone();
        let log_retirement = log_manager.clone();
        execution.retire_on_fault(move || log_retirement.retire());
        let performance_lifetime =
            std::sync::Arc::new(container_core::PerformanceLifetime::default());
        let performance_callback = performance_lifetime.clone();
        let performance_retirement = performance_lifetime.clone();
        execution.retire_on_fault(move || performance_retirement.retire());
        #[cfg(all(feature = "native-webgl", target_os = "macos"))]
        let webgl = native_webgl::Layers::default();
        #[cfg(target_os = "macos")]
        let workers = worker::Host::new(execution);
        let buffer_urls = std::sync::Arc::new(container_core::BufferUrlStore::default());
        let buffer_callback = buffer_urls.clone();
        let buffer_retirement = buffer_urls.clone();
        execution.retire_on_fault(move || buffer_retirement.retire());
        let route_rewrite = std::rc::Rc::new(container_core::RouteRewriteSlot::default());
        let route_callback = route_rewrite.clone();
        let offscreen_text = std::rc::Rc::new(container_core::offscreen_text::Slot::default());
        #[cfg(all(feature = "native-webgl", target_os = "macos"))]
        let metal = metal_preview::Registry::current();
        #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
        let performance_origin = std::time::Instant::now();
        #[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
        let performance_origin = web_time::Instant::now();
        context
            .with(|ctx| -> rquickjs::Result<()> {
                sprites::install(&ctx)?;
                #[cfg(all(feature = "native-webgl", target_os = "macos"))]
                {
                    native_webgl::install(&ctx, &webgl, metal.clone())?;
                    native_wasm::install(&ctx, &workers.borrow().wasm)?;
                }
                #[cfg(target_os = "macos")]
                worker::Host::install(&ctx, &workers)?;
                let log_callback = rquickjs::Function::new(ctx.clone(), move |text: rquickjs::function::Opt<String>| {
                    text.0.map_or_else(|| log_writer.is_active(), |text| log_writer.append_json(&text))
                })?;
                ctx.globals().set("__container_host_log_manager_write", log_callback)?;
                let active = rquickjs::Function::new(ctx.clone(), move || performance_callback.is_active())?;
                ctx.globals().set("__container_host_performance_active", active)?;
                let buffer = rquickjs::Function::new(ctx.clone(), move |operation: String, input: String| { buffer_callback.invoke_json(&operation, &input) })?;
                ctx.globals().set("__container_host_buffer_url", buffer)?;
                let route = rquickjs::Function::new(ctx.clone(), move |url: String, preserve: bool| {
                    route_callback.invoke_json(&url, preserve)
                })?;
                ctx.globals().set("__container_host_route_rewrite", route)?;
                Self::install_offscreen_text(&ctx, offscreen_text.clone())?;
                let callback = rquickjs::Function::new(
                    ctx.clone(),
                    move |request_id: f64, ticket: String| {
                        let id = if request_id.is_finite()
                            && request_id.fract() == 0.0
                            && (1.0..=9_007_199_254_740_991.0).contains(&request_id)
                        {
                            request_id as u64
                        } else {
                            0
                        };
                        delivery_callback.claim_json(id, &ticket)
                    },
                )?;
                ctx.globals()
                    .set("__container_host_api_delivery_claim", callback)?;
                // Captured by the lexical performance timeline before any
                // application executes; its temporary global is then deleted.
                let performance_clock = rquickjs::Function::new(ctx.clone(), move || {
                    performance_origin.elapsed().as_secs_f64() * 1000.0
                })?;
                ctx.globals()
                    .set("__container_host_performance_now", performance_clock)?;
                ctx.eval::<(), _>("Object.defineProperty(globalThis,'__container_host_api_delivery_claim',{writable:false,configurable:false,enumerable:false});")
            })
            .map_err(|error| CoreError::new(EngineErrorCode::Call, error.to_string()))?;
        execution.check()?;
        #[cfg(feature = "testing")]
        let testing = context.with(|ctx| {
            let function = ctx
                .eval::<rquickjs::Function, _>(include_engine_source!("testing.js"))
                .map_err(|error| {
                    native_execution_error(execution, &ctx, error, EngineErrorCode::Call)
                })?;
            Ok::<_, CoreError>(rquickjs::Persistent::save(&ctx, function))
        })?;
        let facade = container_core::app_service_environment_bootstrap(MINI_PROGRAM_BOOTSTRAP);
        let (
            batch_call,
            host_environment,
            receiver_incarnations,
            receiver_event,
            event_channel_binding,
            lifecycle_notification,
            route_notification,
            rejection_collector,
            flush_rejections,
        ) = context.with(|ctx| -> Result<_, container_core::EngineError> {
            let mut host_environment = None;
            let mut batch_call = None;
            let mut receiver_incarnations = None;
            let mut receiver_event_factory = None;
            let mut event_channel_binding = None;
            let mut lifecycle_notification = None;
            let mut route_notification = None;
            let mut rejection_collector = None;
            let mut flush_rejections = None;
            for (index, source) in [
                container_core::TIMER_TASKS_BOOTSTRAP,
                container_core::API_OWNER_BOOTSTRAP,
                facade.as_str(),
                container_core::HOST_DATA_MIRROR_BOOTSTRAP,
                container_core::HOST_BRIDGE_BOOTSTRAP,
            ]
            .into_iter()
            .enumerate()
            {
                execution.check()?;
                #[cfg(feature = "testing")]
                if index == 1 {
                    testing
                        .clone()
                        .restore(&ctx)
                        .and_then(|function| function.call::<_, String>(("{\"action\":\"bind\"}",)))
                        .map_err(|error| {
                            native_execution_error(execution, &ctx, error, EngineErrorCode::Call)
                        })?;
                }
                if index == 2 {
                    let transports = ctx.eval::<rquickjs::Object, _>(source).map_err(|error| {
                        native_execution_error(execution, &ctx, error, EngineErrorCode::Call)
                    })?;
                    let call = transports
                        .get::<_, rquickjs::Function>("batchCall")
                        .map_err(|error| {
                            native_execution_error(execution, &ctx, error, EngineErrorCode::Call)
                        })?;
                    batch_call = Some(rquickjs::Persistent::save(&ctx, call));
                    let installer = transports
                        .get::<_, rquickjs::Function>("installHostEnvironment")
                        .map_err(|error| {
                            native_execution_error(execution, &ctx, error, EngineErrorCode::Call)
                        })?;
                    let capture = transports
                        .get::<_, rquickjs::Function>("captureReceiverIncarnations")
                        .map_err(|error| {
                            native_execution_error(execution, &ctx, error, EngineErrorCode::Call)
                        })?;
                    let channel_binding = transports
                        .get::<_, rquickjs::Function>("bindEventChannel")
                        .map_err(|error| {
                            native_execution_error(execution, &ctx, error, EngineErrorCode::Call)
                        })?;
                    event_channel_binding = Some(rquickjs::Persistent::save(&ctx, channel_binding));
                    let lifecycle = transports
                        .get::<_, rquickjs::Function>("dispatchLifecycleNotification")
                        .map_err(|error| {
                            native_execution_error(execution, &ctx, error, EngineErrorCode::Call)
                        })?;
                    lifecycle_notification = Some(rquickjs::Persistent::save(&ctx, lifecycle));
                    let route = transports
                        .get::<_, rquickjs::Function>("dispatchRouteNotification")
                        .map_err(|error| {
                            native_execution_error(execution, &ctx, error, EngineErrorCode::Call)
                        })?;
                    route_notification = Some(rquickjs::Persistent::save(&ctx, route));
                    let collector = transports
                        .get::<_, rquickjs::Function>("trackPromiseRejection")
                        .map_err(|error| {
                            native_execution_error(execution, &ctx, error, EngineErrorCode::Call)
                        })?;
                    rejection_collector = Some(rquickjs::Persistent::save(&ctx, collector));
                    let flush = transports
                        .get::<_, rquickjs::Function>("flushUnhandledRejections")
                        .map_err(|error| {
                            native_execution_error(execution, &ctx, error, EngineErrorCode::Call)
                        })?;
                    flush_rejections = Some(rquickjs::Persistent::save(&ctx, flush));
                    host_environment = Some(rquickjs::Persistent::save(&ctx, installer));
                    receiver_incarnations = Some(rquickjs::Persistent::save(&ctx, capture));
                    receiver_event_factory = Some(
                        transports
                            .get::<_, rquickjs::Function>("createReceiverEventDispatcher")
                            .map_err(|error| {
                                native_execution_error(
                                    execution,
                                    &ctx,
                                    error,
                                    EngineErrorCode::Call,
                                )
                            })?,
                    );
                } else {
                    ctx.eval::<rquickjs::Value, _>(source).map_err(|error| {
                        native_execution_error(execution, &ctx, error, EngineErrorCode::Call)
                    })?;
                }
                execution.check()?;
            }
            #[cfg(feature = "testing")]
            testing
                .clone()
                .restore(&ctx)
                .and_then(|function| function.call::<_, String>(("{\"action\":\"bindMethods\"}",)))
                .map_err(|error| {
                    native_execution_error(execution, &ctx, error, EngineErrorCode::Call)
                })?;
            let receiver_event = (|| -> rquickjs::Result<rquickjs::Function> {
                let dispatcher = ctx
                    .globals()
                    .get::<_, rquickjs::Function>("__container_dispatch_owned_event")?;
                receiver_event_factory
                    .expect("receiver event bootstrap ran")
                    .call((dispatcher,))
            })()
            .map_err(|error| {
                native_execution_error(execution, &ctx, error, EngineErrorCode::Call)
            })?;
            Ok((
                batch_call.expect("batch call bootstrap ran"),
                host_environment.expect("facade bootstrap ran"),
                receiver_incarnations.expect("receiver bootstrap ran"),
                rquickjs::Persistent::save(&ctx, receiver_event),
                event_channel_binding.expect("event channel bootstrap ran"),
                lifecycle_notification.expect("lifecycle notification bootstrap ran"),
                route_notification.expect("route notification bootstrap ran"),
                rejection_collector.expect("rejection collector bootstrap ran"),
                flush_rejections.expect("rejection flush bootstrap ran"),
            ))
        })?;
        let promise_rejections = std::rc::Rc::new(NativePromiseRejections {
            collector: rejection_collector,
            failed: std::cell::Cell::new(false),
        });
        // A weak capture avoids Runtime -> closure -> persistent Context ->
        // Runtime ownership cycles. NativeQuickJs owns the only strong slot.
        let tracker = std::rc::Rc::downgrade(&promise_rejections);
        runtime.set_host_promise_rejection_tracker(Some(Box::new(
            move |ctx, promise, reason, handled| {
                let Some(slot) = tracker.upgrade() else {
                    return;
                };
                if slot.failed.get() {
                    return;
                }
                // The retained lexical collector performs only captured-intrinsic
                // bookkeeping. It cannot call App or wx application listeners here.
                let result = slot
                    .collector
                    .clone()
                    .restore(&ctx)
                    .and_then(|collector| collector.call::<_, ()>((promise, reason, handled)));
                if result.is_err() {
                    slot.failed.set(true);
                    let _ = ctx.catch();
                }
            },
        )));
        Ok(NativeQuickJs {
            #[cfg(all(feature = "native-webgl", target_os = "macos"))]
            metal,
            #[cfg(all(feature = "native-webgl", target_os = "macos"))]
            webgl,
            #[cfg(target_os = "macos")]
            workers,
            #[cfg(feature = "testing")]
            testing,
            batch_call,
            host_environment,
            receiver_incarnations,
            receiver_event,
            event_channel_binding,
            lifecycle_notification,
            route_notification,
            flush_rejections,
            promise_rejections,
            route_rewrite,
            offscreen_text,
            api_delivery_provider,
            log_manager,
            performance_lifetime,
            buffer_urls,
            context,
            modules: std::collections::BTreeMap::new(),
            runtime,
        })
    }

    fn with_execution<T>(
        &mut self,
        operation: impl FnOnce(&mut Self) -> Result<T, container_core::EngineError>,
    ) -> Result<T, container_core::EngineError> {
        if self.interrupted {
            return Err(container_core::EngineError::new(
                container_core::EngineErrorCode::Interrupted,
                "QuickJS was interrupted",
            ));
        }
        self.execution.check()?;
        // This nested unbounded scope inherits every enclosing absolute
        // deadline and cancellation flag; it never refreshes their budgets.
        let guard = self
            .execution
            .begin(container_core::EngineExecutionBudget::unbounded())?;
        let result = operation(self);
        guard.finish()?;
        result
    }

    /// Retained native journal; guest JSON/drain aliases cannot redirect it.
    pub fn log_manager_journal(&self) -> Option<std::sync::Arc<container_core::LogManagerJournal>> {
        #[cfg(feature = "quickjs-native")]
        if let Some(native) = &self.native {
            return Some(native.log_manager.clone());
        }
        None
    }

    pub fn take_log_manager_records(&self) -> container_core::LogManagerDrain {
        #[cfg(feature = "quickjs-native")]
        if let Some(native) = &self.native {
            return native.log_manager.take();
        }
        container_core::LogManagerDrain::default()
    }

    pub fn config(&self) -> &QuickJsConfig {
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
        #[cfg(feature = "quickjs-native")]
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
        #[cfg(not(feature = "quickjs-native"))]
        {
            let _ = (manifest_id, dependencies, esm, source, number);
            <Self as container_core::JsEngine>::load_module(self, module)
        }
    }

    pub fn evaluate_module_with_id(
        &mut self,
        manifest_id: &str,
    ) -> Result<(), container_core::EngineError> {
        #[cfg(feature = "quickjs-native")]
        {
            self.install_host_environment_payload(serde_json::json!({
                "kind":"module-command", "operation":"evaluate", "id":manifest_id,
            }))
            .map_err(EngineError::into_core_error)
        }
        #[cfg(not(feature = "quickjs-native"))]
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
        #[cfg(feature = "quickjs-native")]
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
        #[cfg(not(feature = "quickjs-native"))]
        {
            let _ = (manifest_id, source);
            <Self as container_core::JsEngine>::load_module(self, module)
        }
    }

    pub fn performance_lifetime(
        &self,
    ) -> Option<std::sync::Arc<container_core::PerformanceLifetime>> {
        #[cfg(feature = "quickjs-native")]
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

    /// Sticky execution failure, observable before the outer turn finishes.
    /// The allocated provider remains present; a fault must never select a
    /// metadata-only fallback path.
    pub fn is_execution_faulted(&self) -> bool {
        self.execution.faulted()
    }

    /// Original typed interruption, including while an outer guard is active.
    /// It remains available after scope cleanup for structured diagnostics.
    pub fn execution_fault(&self) -> Option<container_core::EngineError> {
        self.execution.fault()
    }

    /// Drain host-visible effects produced by the JS facade in one batch.
    ///
    /// The returned value is `{ events: [...], errors: [...] }`. Hosts should
    /// consume it after a module call or timer poll, then route navigation and
    /// `setData` effects through their normal bridge handlers.
    #[cfg(feature = "quickjs-native")]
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

    /// Session commit ownership is native policy and cannot be selected by JS.
    #[cfg(feature = "quickjs-native")]
    pub fn enable_deferred_storage_commit(&mut self) -> Result<(), EngineError> {
        if !self.deferred_storage_commit && self.loaded_modules != 0 {
            return Err(EngineError::ScriptError(
                "storage commit ownership must be selected before module loading".into(),
            ));
        }
        self.deferred_storage_commit = true;
        Ok(())
    }

    /// A Session advances its committed cursor before this idempotent ACK.
    #[cfg(feature = "quickjs-native")]
    pub fn acknowledge_storage_transactions(&mut self, sequence: u64) -> Result<(), EngineError> {
        self.install_host_environment_payload(
            serde_json::json!({"kind":"storage-ack","sequence":sequence.to_string()}),
        )
    }

    /// Capture accepted storage intent without public effects or a checkpoint.
    pub fn pending_storage_transactions(&mut self) -> Result<serde_json::Value, EngineError> {
        #[cfg(feature = "quickjs-native")]
        {
            self.capture_receiver_transport(serde_json::json!({"kind":"storage-pending"}))
        }
        #[cfg(not(feature = "quickjs-native"))]
        {
            Err(EngineError::NativeBackendUnavailable)
        }
    }

    #[cfg(feature = "quickjs-native")]
    pub fn dispatch_lifecycle_notification(
        &mut self,
        name: &str,
        payload: &serde_json::Value,
    ) -> Result<bool, EngineError> {
        self.with_execution(|engine| {
            let code = container_core::EngineErrorCode::Call;
            let encoded = serde_json::to_vec(payload)
                .map_err(|error| container_core::EngineError::new(code, error.to_string()))?;
            let native = engine.native.as_ref().ok_or_else(|| {
                container_core::EngineError::new(code, "QuickJS native provider unavailable")
            })?;
            let result = native.context.with(|ctx| {
                let invoke = || -> rquickjs::Result<bool> {
                    let payload = ctx.json_parse(encoded.as_slice())?;
                    let dispatch = native.lifecycle_notification.clone().restore(&ctx)?;
                    dispatch.call((name, payload))
                };
                invoke()
                    .map_err(|error| native_execution_error(&engine.execution, &ctx, error, code))
            })?;
            engine.execution.check()?;
            Ok(result)
        })
        .map_err(EngineError::Execution)
    }

    #[cfg(feature = "quickjs-native")]
    pub fn dispatch_route_notification(
        &mut self,
        name: &str,
        payload: &serde_json::Value,
        validator: Option<container_core::RouteRewriteValidator>,
    ) -> Result<bool, EngineError> {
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
        self.with_execution(|engine| {
            let code = container_core::EngineErrorCode::Call;
            let encoded = serde_json::to_string(payload)
                .map_err(|error| container_core::EngineError::new(code, error.to_string()))?;
            let native = engine.native.as_ref().ok_or_else(|| {
                container_core::EngineError::new(code, "QuickJS native provider unavailable")
            })?;
            let result = native.context.with(|ctx| {
                let invoke = || -> rquickjs::Result<bool> {
                    let dispatch = native.route_notification.clone().restore(&ctx)?;
                    dispatch.call((name, encoded))
                };
                invoke()
                    .map_err(|error| native_execution_error(&engine.execution, &ctx, error, code))
            })?;
            engine.execution.check()?;
            Ok(result)
        })
        .map_err(EngineError::Execution)
    }

    /// Private test-driver transport; normal distributions do not compile it.
    #[cfg(feature = "testing")]
    pub fn testing_call(
        &mut self,
        input: serde_json::Value,
    ) -> Result<serde_json::Value, container_core::EngineError> {
        use container_core::{EngineError as CoreError, EngineErrorCode};
        self.execution.check()?;
        let native = self
            .native
            .as_mut()
            .ok_or_else(|| CoreError::new(EngineErrorCode::Call, "QuickJS is unavailable"))?;
        let encoded = native.context.with(|ctx| {
            let function = native.testing.clone().restore(&ctx).map_err(|error| {
                native_execution_error(&self.execution, &ctx, error, EngineErrorCode::Call)
            })?;
            function
                .call::<_, String>((input.to_string(),))
                .map_err(|error| {
                    native_execution_error(&self.execution, &ctx, error, EngineErrorCode::Call)
                })
        })?;
        let mut value: serde_json::Value = serde_json::from_str(&encoded)
            .map_err(|error| CoreError::new(EngineErrorCode::Call, error.to_string()))?;
        if input["action"] == "pending" {
            let status = self
                .capture_receiver_transport(
                    serde_json::json!({"kind":"turn-scheduler","action":"status"}),
                )
                .map_err(|error| CoreError::new(EngineErrorCode::Call, error.to_string()))?;
            value["value"] = serde_json::json!(value["value"] == true || status["ready"] == true);
        }
        Ok(value)
    }

    /// Run callbacks whose logical deadline has elapsed. The host supplies
    /// non-negative safe-integer Unix milliseconds.
    #[cfg(feature = "quickjs-native")]
    pub fn drain_timers(&mut self, now_ms: u64) -> Result<container_core::ValueBatch, EngineError> {
        container_core::JsEngine::call(
            self,
            container_core::CallTarget::Global {
                name: "__container_drain_timers".into(),
            },
            vec![serde_json::json!(now_ms)],
        )
        .map_err(EngineError::Execution)
    }

    /// One retained bootstrap function, native JSON parsing and no application
    /// job checkpoint. Preserve policies retain private live business maps.
    /// Read only identities registered by the trusted Page/component creation
    /// paths. Scope strings select existing receivers; they never mint tokens.
    /// This inherits the current host-turn deadline and performs no checkpoint.
    #[cfg(feature = "quickjs-native")]
    pub fn capture_receiver_incarnations(
        &mut self,
        page_id: u64,
        scopes: &[String],
    ) -> Result<serde_json::Value, EngineError> {
        if scopes.len() > 100_000 {
            return Err(EngineError::ScriptError(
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
    #[cfg(all(feature = "quickjs-native", feature = "conformance-observation"))]
    pub fn observe_conformance_guest(
        &mut self,
        request: &container_core::ConformanceGuestRequest,
    ) -> Result<container_core::ConformanceGuestObservation, EngineError> {
        let value = self.capture_receiver_transport(serde_json::json!({
            "kind":"conformance-guest-method", "request":request
        }))?;
        serde_json::from_value(value).map_err(|error| EngineError::ScriptError(error.to_string()))
    }

}
