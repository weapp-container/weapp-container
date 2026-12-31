fn map_core_error(error: container_core::EngineError) -> EngineError {
    if error.message == EngineError::NativeBackendUnavailable.to_string() {
        EngineError::NativeBackendUnavailable
    } else if error.message == EngineError::Interrupted.to_string() {
        EngineError::Interrupted
    } else if error.message == EngineError::EmptyModule.to_string() {
        EngineError::EmptyModule
    } else if error.message == EngineError::InvalidUtf8.to_string() {
        EngineError::InvalidUtf8
    } else {
        EngineError::Runtime(error.to_string())
    }
}

#[cfg(feature = "v8-native")]
fn initialize_v8_platform() -> &'static v8::SharedRef<v8::Platform> {
    use std::sync::OnceLock;

    static PLATFORM: OnceLock<v8::SharedRef<v8::Platform>> = OnceLock::new();
    PLATFORM.get_or_init(|| {
        // 仅在显式开启模拟器 opt-in 开关时启用 Wasm eager TurboFan 编译，默认不改动全局 V8 编译策略。
        if std::env::var_os("WEAPP_CONTAINER_V8_WASM_TIER").as_deref()
            == Some(std::ffi::OsStr::new("eager"))
        {
            v8::V8::set_flags_from_string("--no-liftoff --no-wasm-lazy-compilation");
        }
        let platform = v8::new_default_platform(0, false).make_shared();
        v8::V8::initialize_platform(platform.clone());
        v8::V8::initialize();
        platform
    })
}

#[cfg(feature = "v8-native")]
impl NativeV8 {
    fn new(config: &V8Config) -> Option<Self> {
        initialize_v8_platform();

        let mut params = v8::CreateParams::default();
        if let Some(limit) = config.heap_limit_bytes {
            params = params.set_max_old_generation_size_in_bytes(limit);
        }
        let terminal_resources =
            std::sync::Arc::new(container_core::EngineTerminalResources::default());
        let mut isolate = v8::Isolate::new(params);
        isolate.set_slot(terminal_resources.clone());
        isolate.set_microtasks_policy(v8::MicrotasksPolicy::Explicit);
        let context = {
            v8::scope!(let scope, &mut isolate);
            let context = v8::Context::new(scope, Default::default());
            v8::Global::new(scope, context)
        };
        // Conversion exits the construction-time entry. No isolate remains
        // entered between calls, including while another session is created
        // or an older session is dropped after a successful reload.
        // SAFETY: the isolate is still on its creating thread, the temporary
        // handle scope has ended, and it has no embedder slots/callbacks or
        // external allocations. NativeV8 remains !Send/!Sync via `_owner`;
        // subsequent context access creates Locals only under a Locker.
        let isolate = match unsafe { isolate.try_into_shared() } {
            Ok(isolate) => isolate,
            Err(error) => {
                drop(error.into_isolate());
                return None;
            }
        };
        let log_manager = std::sync::Arc::new(container_core::LogManagerJournal::default());
        let log_retirement = log_manager.clone();
        terminal_resources.register(move || log_retirement.retire());
        let performance_lifetime =
            std::sync::Arc::new(container_core::PerformanceLifetime::default());
        let performance_retirement = performance_lifetime.clone();
        terminal_resources.register(move || performance_retirement.retire());
        let buffer_urls = std::sync::Arc::new(container_core::BufferUrlStore::default());
        let buffer_retirement = buffer_urls.clone();
        terminal_resources.register(move || buffer_retirement.retire());
        let mut native = Self {
            batch_call: None,
            host_environment: None,
            receiver_incarnations: None,
            receiver_event: None,
            event_channel_binding: None,
            lifecycle_notification: None,
            route_notification: None,
            flush_rejections: None,
            promise_rejections: Box::new(NativePromiseRejections {
                collector: None,
                failed: std::cell::Cell::new(false),
            }),
            context,
            isolate,
            modules: std::collections::BTreeMap::new(),
            sync_host_api: None,
            api_delivery_provider: Box::default(),
            performance_origin: Box::new(std::time::Instant::now()),
            performance_lifetime,
            log_manager: Box::new(log_manager),
            buffer_urls: Box::new(buffer_urls),
            terminal_resources,
            route_rewrite: std::rc::Rc::new(container_core::RouteRewriteSlot::default()),
            offscreen_text: Box::default(),
            wasm_assets: Box::new(std::cell::RefCell::new(std::sync::Arc::new(
                std::collections::BTreeMap::new(),
            ))),
            workers: Box::new(worker::Host::new(config.heap_limit_bytes)),
            #[cfg(all(feature = "native-webgl", target_os = "macos"))]
            webgl: Box::default(),
            _owner: std::marker::PhantomData,
        };
        native.install_api_delivery_callback()?;
        native.install_performance_clock()?;
        native.install_log_manager()?;
        native.install_buffer_url_callback()?;
        native.install_route_rewrite_callback()?;
        native.install_offscreen_text_callback()?;
        native.install_wasm_asset_callback()?;
        native.install_native_workers()?;
        #[cfg(all(feature = "native-webgl", target_os = "macos"))]
        native.install_native_webgl()?;
        // The registration globals must exist before the first generated
        // app/page module is evaluated. This is a deterministic script with
        // no host callbacks, so a failure indicates a broken provider setup.
        let facade = container_core::app_service_environment_bootstrap(MINI_PROGRAM_BOOTSTRAP);
        for (name, source) in [
            ("timer-tasks", container_core::TIMER_TASKS_BOOTSTRAP),
            ("api-owner", container_core::API_OWNER_BOOTSTRAP),
            ("mini-program", facade.as_str()),
            ("host-data-mirror", container_core::HOST_DATA_MIRROR_BOOTSTRAP),
            ("host-bridge", container_core::HOST_BRIDGE_BOOTSTRAP),
        ] {
            if name == "mini-program" {
                let transports = native.compile_host_environment(source)?;
                native.host_environment = Some(transports.installer);
                native.batch_call = Some(transports.batch_call);
                native.receiver_incarnations = Some(transports.incarnations);
                native.receiver_event = Some(transports.event_factory);
                native.event_channel_binding = Some(transports.channel_binding);
                native.lifecycle_notification = Some(transports.lifecycle_notification);
                native.route_notification = Some(transports.route_notification);
                native.promise_rejections.collector = Some(transports.rejection_collector);
                native.flush_rejections = Some(transports.flush_rejections);
                continue;
            }
            if let Err(error) = native.run_bootstrap(name, source) {
                eprintln!("container-engine-v8: {error}");
                return None;
            }
        }
        native.receiver_event = Some(native.bind_receiver_event_dispatcher()?);
        native.install_promise_rejection_callback();
        Some(native)
    }

    fn install_promise_rejection_callback(&mut self) {
        let pointer = self.promise_rejections.as_ref() as *const NativePromiseRejections;
        let mut isolate = self.isolate.lock();
        isolate.set_slot(PromiseRejectionSlot(pointer as usize));
        isolate.set_promise_reject_callback(Self::promise_reject_callback);
    }

    unsafe extern "C" fn promise_reject_callback(message: v8::PromiseRejectMessage) {
        let handled = match message.get_event() {
            v8::PromiseRejectEvent::PromiseRejectWithNoHandler => false,
            v8::PromiseRejectEvent::PromiseHandlerAddedAfterReject => true,
            _ => return,
        };
        v8::callback_scope!(unsafe scope, &message);
        let Some(pointer) = scope.get_slot::<PromiseRejectionSlot>().map(|slot| slot.0) else {
            return;
        };
        // The current isolate's slot points into its own NativeV8 allocation.
        // The owner removes the callback/slot under its Locker before disposal.
        let slot = unsafe { &*(pointer as *const NativePromiseRejections) };
        if slot.failed.get() {
            return;
        }
        let Some(collector) = slot.collector.as_ref() else {
            slot.failed.set(true);
            return;
        };
        v8::tc_scope!(let scope, scope);
        let collector = v8::Local::new(scope, collector);
        let promise: v8::Local<v8::Value> = message.get_promise().into();
        // Handler-added messages carry no value. The collector ignores their
        // reason argument, so reuse the message-local Promise handle there.
        let reason = message.get_value().unwrap_or(promise);
        let handled = v8::Boolean::new(scope, handled).into();
        let receiver = v8::undefined(scope).into();
        // Only the retained data collector runs here; application callbacks are
        // deferred until after the explicit native microtask checkpoint.
        if collector
            .call(scope, receiver, &[promise, reason, handled])
            .is_none()
        {
            slot.failed.set(true);
        }
    }

    unsafe extern "C" fn ignore_promise_rejection(_: v8::PromiseRejectMessage) {}

    fn flush_unhandled_rejections(&mut self) -> Result<(), container_core::EngineError> {
        use container_core::{EngineError, EngineErrorCode};
        if self.isolate.thread_safe_handle().is_execution_terminating() {
            self.terminal_resources.retire();
            return Err(EngineError::new(
                EngineErrorCode::Interrupted,
                "V8 execution interrupted",
            ));
        }
        if self.promise_rejections.failed.get() {
            return Err(EngineError::new(
                EngineErrorCode::Microtasks,
                "native promise rejection capture failed",
            ));
        }
        let mut isolate = self.isolate.lock();
        v8::scope!(let scope, &mut *isolate);
        let context = v8::Local::new(scope, &self.context);
        v8::scope_with_context!(let scope, scope, context);
        v8::tc_scope!(let scope, scope);
        let Some(flush) = self.flush_rejections.as_ref() else {
            return Err(EngineError::new(
                EngineErrorCode::Microtasks,
                "native rejection flush unavailable",
            ));
        };
        let flush = v8::Local::new(scope, flush);
        let receiver = v8::undefined(scope).into();
        let accepted = flush.call(scope, receiver, &[]).is_some();
        if scope.has_terminated() || scope.is_execution_terminating() {
            self.terminal_resources.retire();
            Err(EngineError::new(
                EngineErrorCode::Interrupted,
                "V8 execution interrupted",
            ))
        } else if !accepted {
            Err(EngineError::new(
                EngineErrorCode::Microtasks,
                "native rejection flush failed",
            ))
        } else {
            Ok(())
        }
    }

    fn install_native_workers(&mut self) -> Option<()> {
        let mut isolate = self.isolate.lock();
        v8::scope!(let scope, &mut *isolate);
        let context = v8::Local::new(scope, &self.context);
        v8::scope_with_context!(let scope, scope, context);
        self.workers.install(scope, context)
    }

    fn drain_worker_messages(&mut self) -> bool {
        let mut isolate = self.isolate.lock();
        v8::scope!(let scope, &mut *isolate);
        let context = v8::Local::new(scope, &self.context);
        v8::scope_with_context!(let scope, scope, context);
        self.workers.drain_outbound(scope, context)
    }

    fn install_wasm_asset_callback(&mut self) -> Option<()> {
        let pointer = self.wasm_assets.as_ref() as *const SharedWasmAssets;
        let mut isolate = self.isolate.lock();
        v8::scope!(let scope, &mut *isolate);
        let context = v8::Local::new(scope, &self.context);
        v8::scope_with_context!(let scope, scope, context);
        let external = v8::External::new(scope, pointer.cast_mut().cast());
        let function = v8::Function::builder(Self::wasm_asset_callback)
            .data(external.into())
            .build(scope)?;
        let key = v8::String::new(scope, "__container_native_wasm_asset")?;
        context
            .global(scope)
            .define_own_property(
                scope,
                key.into(),
                function.into(),
                v8::PropertyAttribute::DONT_ENUM,
            )?
            .then_some(())
    }

    fn wasm_asset_callback(
        scope: &mut v8::PinScope,
        arguments: v8::FunctionCallbackArguments,
        mut result: v8::ReturnValue,
    ) {
        let Ok(external) = v8::Local::<v8::External>::try_from(arguments.data()) else {
            result.set(v8::null(scope).into());
            return;
        };
        let arg = arguments.get(0);
        if !arg.is_string() {
            result.set(v8::null(scope).into());
            return;
        }
        let Some(path) = arg.to_string(scope) else {
            result.set(v8::null(scope).into());
            return;
        };
        let path = path.to_rust_string_lossy(scope);
        let key = path.strip_prefix('/').unwrap_or(&path);
        let assets = unsafe { &*(external.value() as *const SharedWasmAssets) };
        let bytes = assets.borrow().get(key).cloned();
        match bytes {
            Some(bytes) => {
                let store = v8::ArrayBuffer::new_backing_store_from_vec(bytes).make_shared();
                let ab = v8::ArrayBuffer::with_backing_store(scope, &store);
                result.set(ab.into());
            }
            None => result.set(v8::null(scope).into()),
        }
    }

    fn install_offscreen_text_callback(&mut self) -> Option<()> {
        let pointer = self.offscreen_text.as_ref() as *const container_core::offscreen_text::Slot;
        let mut isolate = self.isolate.lock();
        v8::scope!(let scope, &mut *isolate);
        let context = v8::Local::new(scope, &self.context);
        v8::scope_with_context!(let scope, scope, context);
        let external = v8::External::new(scope, pointer.cast_mut().cast());
        let function = v8::Function::builder(Self::offscreen_text_callback)
            .data(external.into())
            .build(scope)?;
        let key = v8::String::new(scope, "__container_host_offscreen_text")?;
        context
            .global(scope)
            .define_own_property(scope, key.into(), function.into(), v8::PropertyAttribute::DONT_ENUM)?
            .then_some(())
    }

    fn offscreen_text_callback(
        scope: &mut v8::PinScope,
        arguments: v8::FunctionCallbackArguments,
        mut result: v8::ReturnValue,
    ) {
        use container_core::offscreen_text::{Reply, Slot};
        let Ok(external) = v8::Local::<v8::External>::try_from(arguments.data()) else { return };
        let Ok(request) = v8::Local::<v8::String>::try_from(arguments.get(0)) else { return };
        // SAFETY: NativeV8 owns the boxed slot at a stable address until after
        // isolate disposal. The provider has no reference back into the VM.
        let slot = unsafe { &*external.value().cast::<Slot>() };
        match slot.invoke(&request.to_rust_string_lossy(scope)) {
            Some(Reply::Width(width)) => result.set_double(f64::from(width)),
            Some(Reply::Coverage(mask)) => {
                let store = v8::ArrayBuffer::new_backing_store_from_vec(mask).make_shared();
                result.set(v8::ArrayBuffer::with_backing_store(scope, &store).into());
            }
            None => result.set(v8::null(scope).into()),
        }
    }

    fn install_route_rewrite_callback(&mut self) -> Option<()> {
        let pointer = std::rc::Rc::as_ptr(&self.route_rewrite);
        let mut isolate = self.isolate.lock();
        v8::scope!(let scope, &mut *isolate);
        let context = v8::Local::new(scope, &self.context);
        v8::scope_with_context!(let scope, scope, context);
        let external = v8::External::new(scope, pointer.cast_mut().cast());
        let function = v8::Function::builder(Self::route_rewrite_callback)
            .data(external.into())
            .build(scope)?;
        let key = v8::String::new(scope, "__container_host_route_rewrite")?;
        context
            .global(scope)
            .define_own_property(
                scope,
                key.into(),
                function.into(),
                v8::PropertyAttribute::DONT_ENUM,
            )?
            .then_some(())
    }

    fn route_rewrite_callback(
        scope: &mut v8::PinScope,
        arguments: v8::FunctionCallbackArguments,
        mut result: v8::ReturnValue,
    ) {
        let Ok(external) = v8::Local::<v8::External>::try_from(arguments.data()) else {
            return;
        };
        if !arguments.get(0).is_string() || !arguments.get(1).is_boolean() {
            return;
        }
        let Some(url) = arguments.get(0).to_string(scope) else {
            return;
        };
        let url = url.to_rust_string_lossy(scope);
        let preserve = arguments.get(1).is_true();
        // Rc::as_ptr addresses the stable slot allocation, not the movable Rc handle.
        // NativeV8 retains its Rc until after the isolate is dropped. The slot is
        // owner-thread only and its validator never owns a Session borrow.
        let slot = unsafe { &*external.value().cast::<container_core::RouteRewriteSlot>() };
        let json = slot.invoke_json(&url, preserve);
        if let Some(value) = v8::String::new(scope, &json) {
            result.set(value.into());
        }
    }

    fn install_log_manager(&mut self) -> Option<()> {
        let pointer =
            self.log_manager.as_ref() as *const std::sync::Arc<container_core::LogManagerJournal>;
        let mut isolate = self.isolate.lock();
        v8::scope!(let scope, &mut *isolate);
        let context = v8::Local::new(scope, &self.context);
        v8::scope_with_context!(let scope, scope, context);
        let external = v8::External::new(scope, pointer.cast_mut().cast());
        let function = v8::Function::builder(Self::log_manager_callback)
            .data(external.into())
            .build(scope)?;
        let key = v8::String::new(scope, "__container_host_log_manager_write")?;
        context
            .global(scope)
            .define_own_property(
                scope,
                key.into(),
                function.into(),
                v8::PropertyAttribute::DONT_ENUM,
            )?
            .then_some(())
    }

    fn log_manager_callback(
        scope: &mut v8::PinScope,
        arguments: v8::FunctionCallbackArguments,
        mut result: v8::ReturnValue,
    ) {
        let Ok(external) = v8::Local::<v8::External>::try_from(arguments.data()) else {
            return;
        };
        // Boxed Arc remains stable until the isolate drops; native ingress catches panics.
        let journal = unsafe {
            &*external
                .value()
                .cast::<std::sync::Arc<container_core::LogManagerJournal>>()
        };
        if arguments.length() == 0 {
            result.set_bool(journal.is_active());
            return;
        }
        let Ok(text) = v8::Local::<v8::String>::try_from(arguments.get(0)) else {
            return;
        };
        result.set_bool(journal.append_json(&text.to_rust_string_lossy(scope)));
    }

    #[cfg(all(feature = "native-webgl", target_os = "macos"))]
    fn install_native_webgl(&mut self) -> Option<()> {
        let mut isolate = self.isolate.lock();
        v8::scope!(let scope, &mut *isolate);
        let context = v8::Local::new(scope, &self.context);
        v8::scope_with_context!(let scope, scope, context);
        self.webgl.install(scope, context)
    }

    fn install_buffer_url_callback(&mut self) -> Option<()> {
        let pointer =
            self.buffer_urls.as_ref() as *const std::sync::Arc<container_core::BufferUrlStore>;
        let mut isolate = self.isolate.lock();
        v8::scope!(let scope, &mut *isolate);
        let context = v8::Local::new(scope, &self.context);
        v8::scope_with_context!(let scope, scope, context);
        let external = v8::External::new(scope, pointer.cast_mut().cast());
        let function = v8::Function::builder(Self::buffer_url_callback)
            .data(external.into())
            .build(scope)?;
        let key = v8::String::new(scope, "__container_host_buffer_url")?;
        context
            .global(scope)
            .define_own_property(
                scope,
                key.into(),
                function.into(),
                v8::PropertyAttribute::DONT_ENUM,
            )?
            .then_some(())
    }
    fn buffer_url_callback(
        scope: &mut v8::PinScope,
        arguments: v8::FunctionCallbackArguments,
        mut result: v8::ReturnValue,
    ) {
        let Ok(external) = v8::Local::<v8::External>::try_from(arguments.data()) else {
            return;
        };
        if !arguments.get(0).is_string() || !arguments.get(1).is_string() {
            return;
        }
        let Some(operation) = arguments.get(0).to_string(scope) else {
            return;
        };
        let Some(input) = arguments.get(1).to_string(scope) else {
            return;
        };
        // Boxed Arc remains stable until after this isolate has been dropped.
        let owner = unsafe {
            &*external
                .value()
                .cast::<std::sync::Arc<container_core::BufferUrlStore>>()
        };
        let text = owner.invoke_json(
            &operation.to_rust_string_lossy(scope),
            &input.to_rust_string_lossy(scope),
        );
        if let Some(value) = v8::String::new(scope, &text) {
            result.set(value.into());
        }
    }

    fn install_performance_clock(&mut self) -> Option<()> {
        let pointer = self.performance_origin.as_ref() as *const std::time::Instant;
        let mut isolate = self.isolate.lock();
        v8::scope!(let scope, &mut *isolate);
        let context = v8::Local::new(scope, &self.context);
        v8::scope_with_context!(let scope, scope, context);
        let external = v8::External::new(scope, pointer.cast_mut().cast());
        let function = v8::Function::builder(Self::performance_clock_callback)
            .data(external.into())
            .build(scope)?;
        let live_pointer = std::sync::Arc::as_ptr(&self.performance_lifetime);
        let live_data = v8::External::new(scope, live_pointer.cast_mut().cast());
        let active = v8::Function::builder(Self::performance_active_callback)
            .data(live_data.into())
            .build(scope)?;
        let active_key = v8::String::new(scope, "__container_host_performance_active")?;
        context
            .global(scope)
            .define_own_property(
                scope,
                active_key.into(),
                active.into(),
                v8::PropertyAttribute::DONT_ENUM,
            )?
            .then_some(())?;
        let key = v8::String::new(scope, "__container_host_performance_now")?;
        context
            .global(scope)
            .define_own_property(
                scope,
                key.into(),
                function.into(),
                v8::PropertyAttribute::DONT_ENUM,
            )?
            .then_some(())
    }

    fn performance_active_callback(
        _scope: &mut v8::PinScope,
        arguments: v8::FunctionCallbackArguments,
        mut result: v8::ReturnValue,
    ) {
        let Ok(external) = v8::Local::<v8::External>::try_from(arguments.data()) else {
            return;
        };
        // The Arc allocation is retained until after the isolate is disposed.
        let lifetime = unsafe {
            &*external
                .value()
                .cast::<container_core::PerformanceLifetime>()
        };
        result.set_bool(lifetime.is_active());
    }

    fn performance_clock_callback(
        _scope: &mut v8::PinScope,
        arguments: v8::FunctionCallbackArguments,
        mut result: v8::ReturnValue,
    ) {
        let Ok(external) = v8::Local::<v8::External>::try_from(arguments.data()) else {
            return;
        };
        // Stable boxed clock lives past the isolate and is never mutated.
        let origin = unsafe { &*external.value().cast::<std::time::Instant>() };
        result.set_double(origin.elapsed().as_secs_f64() * 1000.0);
    }

    fn install_api_delivery_callback(&mut self) -> Option<()> {
        let pointer =
            self.api_delivery_provider.as_ref() as *const container_core::ApiDeliveryProviderSlot;
        let mut isolate = self.isolate.lock();
        v8::scope!(let scope, &mut *isolate);
        let context = v8::Local::new(scope, &self.context);
        v8::scope_with_context!(let scope, scope, context);
        let external = v8::External::new(scope, pointer.cast_mut().cast());
        let function = v8::Function::builder(Self::api_delivery_callback)
            .data(external.into())
            .build(scope)?;
        let key = v8::String::new(scope, "__container_host_api_delivery_claim")?;
        context
            .global(scope)
            .define_own_property(
                scope,
                key.into(),
                function.into(),
                v8::PropertyAttribute::READ_ONLY
                    | v8::PropertyAttribute::DONT_DELETE
                    | v8::PropertyAttribute::DONT_ENUM,
            )?
            .then_some(())
    }

    fn api_delivery_callback(
        scope: &mut v8::PinScope,
        arguments: v8::FunctionCallbackArguments,
        mut result: v8::ReturnValue,
    ) {
        let Ok(external) = v8::Local::<v8::External>::try_from(arguments.data()) else {
            return;
        };
        if !arguments.get(0).is_number() || !arguments.get(1).is_string() {
            return;
        }
        let number = arguments.get(0).number_value(scope).unwrap_or(f64::NAN);
        let request_id = if number.is_finite()
            && number.fract() == 0.0
            && (1.0..=9_007_199_254_740_991.0).contains(&number)
        {
            number as u64
        } else {
            0
        };
        let Some(ticket) = arguments.get(1).to_string(scope) else {
            return;
        };
        let ticket = ticket.to_rust_string_lossy(scope);
        // The slot is independent of Session; it clones its Arc and releases
        // its short lock before calling the provider inside this VM callback.
        let provider = unsafe {
            &*external
                .value()
                .cast::<container_core::ApiDeliveryProviderSlot>()
        };
        let text = provider.claim_json(request_id, &ticket);
        if let Some(value) = v8::String::new(scope, &text) {
            result.set(value.into());
        }
    }

    fn install_sync_host_api(
        &mut self,
        provider: std::sync::Arc<dyn container_core::SyncHostApi>,
    ) -> Option<()> {
        if self.sync_host_api.is_some() {
            return None;
        }
        let provider = Box::new(provider);
        let pointer = provider.as_ref() as *const std::sync::Arc<dyn container_core::SyncHostApi>;
        let mut isolate = self.isolate.lock();
        v8::scope!(let scope,&mut *isolate);
        let context = v8::Local::new(scope, &self.context);
        v8::scope_with_context!(let scope,scope,context);
        let external = v8::External::new(scope, pointer.cast_mut().cast());
        let function = v8::Function::builder(Self::sync_host_callback)
            .data(external.into())
            .build(scope)?;
        let key = v8::String::new(scope, "__container_host_sync_call")?;
        if !context.global(scope).define_own_property(
            scope,
            key.into(),
            function.into(),
            v8::PropertyAttribute::READ_ONLY
                | v8::PropertyAttribute::DONT_DELETE
                | v8::PropertyAttribute::DONT_ENUM,
        )? {
            return None;
        }
        self.sync_host_api = Some(provider);
        Some(())
    }
    fn sync_host_callback(
        scope: &mut v8::PinScope,
        arguments: v8::FunctionCallbackArguments,
        mut result: v8::ReturnValue,
    ) {
        let Ok(external) = v8::Local::<v8::External>::try_from(arguments.data()) else {
            return;
        };
        if !arguments.get(0).is_string() || !arguments.get(1).is_string() {
            return;
        }
        let Some(name) = arguments.get(0).to_string(scope) else {
            return;
        };
        let Some(payload) = arguments.get(1).to_string(scope) else {
            return;
        };
        let name = name.to_rust_string_lossy(scope);
        let payload = payload.to_rust_string_lossy(scope);
        // The stable boxed Arc outlives the isolate and every callback. No
        // Session/provider borrow or V8 Locker is acquired inside this call.
        let provider = unsafe {
            &*external
                .value()
                .cast::<std::sync::Arc<dyn container_core::SyncHostApi>>()
        };
        let text = container_core::invoke_sync_host_api(provider.as_ref(), &name, &payload);
        if let Some(value) = v8::String::new(scope, &text) {
            result.set(value.into());
        }
    }

    fn compile_host_environment(&mut self, source: &str) -> Option<HostEnvironmentTransports> {
        let mut isolate = self.isolate.lock();
        v8::scope!(let scope, &mut *isolate);
        let context = v8::Local::new(scope, &self.context);
        v8::scope_with_context!(let scope, scope, context);
        let source = v8::String::new(scope, source)?;
        let script = v8::Script::compile(scope, source, None)?;
        let result = script.run(scope)?;
        let transports = v8::Local::<v8::Object>::try_from(result).ok()?;
        let installer_key = v8::String::new(scope, "installHostEnvironment")?;
        let installer = transports.get(scope, installer_key.into())?;
        let installer = v8::Local::<v8::Function>::try_from(installer).ok()?;
        let capture_key = v8::String::new(scope, "captureReceiverIncarnations")?;
        let capture = transports.get(scope, capture_key.into())?;
        let capture = v8::Local::<v8::Function>::try_from(capture).ok()?;
        let event_key = v8::String::new(scope, "createReceiverEventDispatcher")?;
        let event_factory = transports.get(scope, event_key.into())?;
        let event_factory = v8::Local::<v8::Function>::try_from(event_factory).ok()?;
        let channel_key = v8::String::new(scope, "bindEventChannel")?;
        let channel_binding = transports.get(scope, channel_key.into())?;
        let channel_binding = v8::Local::<v8::Function>::try_from(channel_binding).ok()?;
        let lifecycle_key = v8::String::new(scope, "dispatchLifecycleNotification")?;
        let lifecycle = transports.get(scope, lifecycle_key.into())?;
        let lifecycle = v8::Local::<v8::Function>::try_from(lifecycle).ok()?;
        let route_key = v8::String::new(scope, "dispatchRouteNotification")?;
        let route = transports.get(scope, route_key.into())?;
        let route = v8::Local::<v8::Function>::try_from(route).ok()?;
        Some(HostEnvironmentTransports {
            batch_call: {
                let key = v8::String::new(scope, "batchCall")?;
                let value = transports.get(scope, key.into())?;
                let function = v8::Local::<v8::Function>::try_from(value).ok()?;
                v8::Global::new(scope, function)
            },
            installer: v8::Global::new(scope, installer),
            incarnations: v8::Global::new(scope, capture),
            event_factory: v8::Global::new(scope, event_factory),
            channel_binding: v8::Global::new(scope, channel_binding),
            lifecycle_notification: v8::Global::new(scope, lifecycle),
            route_notification: v8::Global::new(scope, route),
            rejection_collector: {
                let key = v8::String::new(scope, "trackPromiseRejection")?;
                let value = transports.get(scope, key.into())?;
                let function = v8::Local::<v8::Function>::try_from(value).ok()?;
                v8::Global::new(scope, function)
            },
            flush_rejections: {
                let key = v8::String::new(scope, "flushUnhandledRejections")?;
                let value = transports.get(scope, key.into())?;
                let function = v8::Local::<v8::Function>::try_from(value).ok()?;
                v8::Global::new(scope, function)
            },
        })
    }

    fn bind_event_channel(&mut self, request_id: u64, page_id: u64) -> Result<bool, String> {
        const FAILED: &str = "event channel binding failed";
        let mut isolate = self.isolate.lock();
        v8::scope!(let scope, &mut *isolate);
        let context = v8::Local::new(scope, &self.context);
        v8::scope_with_context!(let scope, scope, context);
        v8::tc_scope!(let scope, scope);
        let bind = v8::Local::new(scope, self.event_channel_binding.as_ref().ok_or(FAILED)?);
        let request = v8::String::new(scope, &request_id.to_string()).ok_or(FAILED)?;
        let page = v8::String::new(scope, &page_id.to_string()).ok_or(FAILED)?;
        let receiver = v8::undefined(scope).into();
        let result = bind
            .call(scope, receiver, &[request.into(), page.into()])
            .ok_or(FAILED)?;
        if !result.is_boolean() {
            return Err(FAILED.into());
        }
        Ok(result.boolean_value(scope))
    }

    fn bind_receiver_event_dispatcher(&mut self) -> Option<v8::Global<v8::Function>> {
        let mut isolate = self.isolate.lock();
        v8::scope!(let scope, &mut *isolate);
        let context = v8::Local::new(scope, &self.context);
        v8::scope_with_context!(let scope, scope, context);
        let factory = v8::Local::new(scope, self.receiver_event.as_ref()?);
        let receiver = context.global(scope);
        let name = v8::String::new(scope, "__container_dispatch_owned_event")?;
        let dispatcher = receiver.get(scope, name.into())?;
        let result = factory.call(scope, receiver.into(), &[dispatcher])?;
        let invoke = v8::Local::<v8::Function>::try_from(result).ok()?;
        Some(v8::Global::new(scope, invoke))
    }

    fn prepare_page_mirror(&mut self, encoded: &str) -> Result<String, String> {
        const FAILED: &str = "page mirror preparation failed";
        let mut isolate = self.isolate.lock();
        v8::scope!(let scope, &mut *isolate);
        let context = v8::Local::new(scope, &self.context);
        v8::scope_with_context!(let scope, scope, context);
        v8::tc_scope!(let try_catch, scope);
        let installer = v8::Local::new(try_catch, self.host_environment.as_ref().ok_or(FAILED)?);
        let text = v8::String::new(try_catch, encoded).ok_or(FAILED)?;
        let payload = v8::json::parse(try_catch, text).ok_or(FAILED)?;
        let receiver = context.global(try_catch);
        let result = installer
            .call(try_catch, receiver.into(), &[payload])
            .ok_or(FAILED)?;
        let text = v8::Local::<v8::String>::try_from(result).map_err(|_| FAILED)?;
        Ok(text.to_rust_string_lossy(try_catch))
    }

    fn install_host_environment(
        &mut self,
        encoded: &str,
        module_command: bool,
    ) -> Result<(), container_core::EngineError> {
        // No exception coercion/reporting: even a thrown object's toString may
        // be application code. The installer has a fixed failure contract.
        const FAILED: &str = "host environment installation failed";
        let mut isolate = self.isolate.lock();
        v8::scope!(let scope, &mut *isolate);
        let context = v8::Local::new(scope, &self.context);
        v8::scope_with_context!(let scope, scope, context);
        v8::tc_scope!(let try_catch, scope);
        let installer = self.host_environment.as_ref().ok_or_else(|| {
            container_core::EngineError::new(container_core::EngineErrorCode::Call, FAILED)
        })?;
        let installer = v8::Local::new(try_catch, installer);
        let text = v8::String::new(try_catch, encoded)
            .ok_or_else(|| native_transport_error(try_catch, FAILED))?;
        let payload = v8::json::parse(try_catch, text)
            .ok_or_else(|| native_transport_error(try_catch, FAILED))?;
        let receiver = context.global(try_catch);
        let result = installer
            .call(try_catch, receiver.into(), &[payload])
            .ok_or_else(|| {
                let error = native_transport_error(try_catch, FAILED);
                if !module_command || error.code == container_core::EngineErrorCode::Interrupted {
                    return error;
                }
                // V8's captured Message is diagnostic data. Do not coerce the
                // guest exception or invoke its toString/getters while reporting.
                let message = try_catch
                    .message()
                    .map(|message| message.get(try_catch).to_rust_string_lossy(try_catch))
                    .unwrap_or_else(|| "native module command failed".into());
                container_core::EngineError::new(
                    container_core::EngineErrorCode::ModuleLoad,
                    message,
                )
            })?;
        if result.is_true() {
            Ok(())
        } else {
            Err(native_transport_error(try_catch, FAILED))
        }
    }

    fn dispatch_lifecycle_notification(
        &mut self,
        name: &str,
        encoded: &str,
    ) -> Result<bool, container_core::EngineError> {
        const FAILED: &str = "lifecycle notification dispatch failed";
        let mut isolate = self.isolate.lock();
        v8::scope!(let scope, &mut *isolate);
        let context = v8::Local::new(scope, &self.context);
        v8::scope_with_context!(let scope, scope, context);
        v8::tc_scope!(let try_catch, scope);
        let dispatch = self.lifecycle_notification.as_ref().ok_or_else(|| {
            container_core::EngineError::new(container_core::EngineErrorCode::Call, FAILED)
        })?;
        let dispatch = v8::Local::new(try_catch, dispatch);
        let name = v8::String::new(try_catch, name)
            .ok_or_else(|| native_transport_error(try_catch, FAILED))?;
        let text = v8::String::new(try_catch, encoded)
            .ok_or_else(|| native_transport_error(try_catch, FAILED))?;
        let payload = v8::json::parse(try_catch, text)
            .ok_or_else(|| native_transport_error(try_catch, FAILED))?;
        let receiver = context.global(try_catch);
        let result = dispatch
            .call(try_catch, receiver.into(), &[name.into(), payload])
            .ok_or_else(|| native_transport_error(try_catch, FAILED))?;
        if !result.is_boolean() {
            return Err(native_transport_error(try_catch, FAILED));
        }
        Ok(result.is_true())
    }

    fn dispatch_route_notification(
        &mut self,
        name: &str,
        encoded: &str,
    ) -> Result<bool, container_core::EngineError> {
        const FAILED: &str = "route notification dispatch failed";
        let mut isolate = self.isolate.lock();
        v8::scope!(let scope, &mut *isolate);
        let context = v8::Local::new(scope, &self.context);
        v8::scope_with_context!(let scope, scope, context);
        v8::tc_scope!(let try_catch, scope);
        let dispatch = self.route_notification.as_ref().ok_or_else(|| {
            container_core::EngineError::new(container_core::EngineErrorCode::Call, FAILED)
        })?;
        let dispatch = v8::Local::new(try_catch, dispatch);
        let name = v8::String::new(try_catch, name)
            .ok_or_else(|| native_transport_error(try_catch, FAILED))?;
        let text = v8::String::new(try_catch, encoded)
            .ok_or_else(|| native_transport_error(try_catch, FAILED))?;
        let receiver = context.global(try_catch);
        let result = dispatch
            .call(try_catch, receiver.into(), &[name.into(), text.into()])
            .ok_or_else(|| native_transport_error(try_catch, FAILED))?;
        if !result.is_boolean() {
            return Err(native_transport_error(try_catch, FAILED));
        }
        Ok(result.is_true())
    }

    fn capture_receiver_incarnations(
        &mut self,
        encoded: &str,
    ) -> Result<String, container_core::EngineError> {
        const FAILED: &str = "native receiver identity unavailable";
        let mut isolate = self.isolate.lock();
        v8::scope!(let scope, &mut *isolate);
        let context = v8::Local::new(scope, &self.context);
        v8::scope_with_context!(let scope, scope, context);
        v8::tc_scope!(let try_catch, scope);
        let capture = self.receiver_incarnations.as_ref().ok_or_else(|| {
            container_core::EngineError::new(container_core::EngineErrorCode::Call, FAILED)
        })?;
        let capture = v8::Local::new(try_catch, capture);
        let text = v8::String::new(try_catch, encoded)
            .ok_or_else(|| native_transport_error(try_catch, FAILED))?;
        let payload = v8::json::parse(try_catch, text)
            .ok_or_else(|| native_transport_error(try_catch, FAILED))?;
        let receiver = context.global(try_catch);
        let result = capture
            .call(try_catch, receiver.into(), &[payload])
            .ok_or_else(|| native_transport_error(try_catch, FAILED))?;
        // The trusted getter already encoded a private, null-prototype record.
        // Do not invoke an application's toString or JSON serialization hook.
        let text = v8::Local::<v8::String>::try_from(result)
            .map_err(|_| native_transport_error(try_catch, FAILED))?;
        Ok(text.to_rust_string_lossy(try_catch))
    }

    fn invoke_receiver_event(&mut self, encoded: &str) -> Result<String, String> {
        const FAILED: &str = "native receiver event invocation failed";
        let mut isolate = self.isolate.lock();
        v8::scope!(let scope, &mut *isolate);
        let context = v8::Local::new(scope, &self.context);
        v8::scope_with_context!(let scope, scope, context);
        v8::tc_scope!(let try_catch, scope);
        let invoke = v8::Local::new(try_catch, self.receiver_event.as_ref().ok_or(FAILED)?);
        let text = v8::String::new(try_catch, encoded).ok_or(FAILED)?;
        let payload = v8::json::parse(try_catch, text).ok_or(FAILED)?;
        let receiver = context.global(try_catch);
        let result = invoke
            .call(try_catch, receiver.into(), &[payload])
            .ok_or_else(|| exception_message(try_catch).unwrap_or_else(|| FAILED.into()))?;
        let text = v8::Local::<v8::String>::try_from(result).map_err(|_| FAILED)?;
        Ok(text.to_rust_string_lossy(try_catch))
    }

    fn call_batch(
        &mut self,
        module_id: Option<u64>,
        name: &str,
        args: &str,
    ) -> Result<String, String> {
        let mut isolate = self.isolate.lock();
        v8::scope!(let scope, &mut *isolate);
        let context = v8::Local::new(scope, &self.context);
        v8::scope_with_context!(let scope, scope, context);
        v8::tc_scope!(let try_catch, scope);
        let function = v8::Local::new(
            try_catch,
            self.batch_call
                .as_ref()
                .ok_or("V8 batch caller is unavailable")?,
        );
        let source =
            v8::String::new(try_catch, args).ok_or("V8 could not allocate argument batch")?;
        let values = v8::json::parse(try_catch, source).ok_or_else(|| {
            exception_message(try_catch)
                .unwrap_or_else(|| "V8 could not parse argument batch".into())
        })?;
        let module_id: v8::Local<v8::Value> = match module_id {
            Some(id) => v8::Number::new(try_catch, id as f64).into(),
            None => v8::null(try_catch).into(),
        };
        let name = v8::String::new(try_catch, name).ok_or("V8 could not allocate call target")?;
        let receiver = context.global(try_catch);
        let result = function
            .call(
                try_catch,
                receiver.into(),
                &[module_id, name.into(), values],
            )
            .ok_or_else(|| {
                exception_message(try_catch).unwrap_or_else(|| "V8 batch call failed".into())
            })?;
        let encoded = v8::Local::<v8::String>::try_from(result)
            .map_err(|_| "V8 batch call did not return JSON")?;
        Ok(encoded.to_rust_string_lossy(try_catch))
    }

    fn run_bootstrap(&mut self, name: &str, source: &str) -> Result<(), String> {
        // Setup scripts publish globals and have no return-value contract.
        // Their completion value can be a null-prototype object; coercing it
        // to String would throw even after setup itself completed correctly.
        self.run_script_value(source, false)
            .map(|_| ())
            .map_err(|message| format!("{name} bootstrap failed: {message}"))
    }

    #[cfg(test)]
    fn run_script(&mut self, source: &str) -> Result<String, String> {
        self.run_script_value(source, true)
    }

    fn run_script_value(&mut self, source: &str, encode_result: bool) -> Result<String, String> {
        let context_global = &self.context;
        let mut isolate = self.isolate.lock();
        v8::scope!(let scope, &mut *isolate);
        let context = v8::Local::new(scope, context_global);
        v8::scope_with_context!(let scope, scope, context);
        v8::tc_scope!(let try_catch, scope);
        let source = v8::String::new(try_catch, source)
            .ok_or_else(|| "V8 could not allocate script source".to_owned())?;
        let script = v8::Script::compile(try_catch, source, None).ok_or_else(|| {
            exception_message(try_catch).unwrap_or_else(|| "V8 script compilation failed".into())
        })?;
        let result = script.run(try_catch).ok_or_else(|| {
            exception_message(try_catch).unwrap_or_else(|| "V8 script execution failed".into())
        })?;
        if !encode_result {
            return Ok(String::new());
        }
        let result = result.to_string(try_catch).ok_or_else(|| {
            exception_message(try_catch).unwrap_or_else(|| "V8 result is not a string".into())
        })?;
        Ok(result.to_rust_string_lossy(try_catch))
    }
}

#[cfg(feature = "v8-native")]
fn exception_message(
    scope: &mut v8::PinnedRef<'_, v8::TryCatch<v8::HandleScope>>,
) -> Option<String> {
    if scope.has_terminated() || scope.is_execution_terminating() {
        if let Some(resources) =
            scope.get_slot::<std::sync::Arc<container_core::EngineTerminalResources>>()
        {
            resources.retire();
        }
    }
    scope
        .exception()
        .and_then(|exception| exception.to_string(scope))
        .map(|exception| exception.to_rust_string_lossy(scope))
}

#[cfg(all(test, feature = "v8-native"))]
#[path = "../api_delivery_tests.rs"]
mod api_delivery_tests;
#[cfg(all(test, feature = "v8-native"))]
#[path = "../console_tests.rs"]
mod console_tests;
#[cfg(all(test, feature = "v8-native"))]
#[path = "../event_channel_tests.rs"]
mod event_channel_tests;

#[cfg(all(test, feature = "v8-native"))]
mod canvas_tests {
    use super::V8Engine as Engine;
    include!("../../../container-core/src/canvas-tests.rs");
}

#[cfg(all(test, feature = "v8-native"))]
mod performance_tests {
    type NativeEngine = super::V8Engine;
    include!("../../../../fixtures/performance-engine.rs");
}

#[cfg(all(test, feature = "v8-native"))]
mod animation_tests {
    type NativeEngine = super::V8Engine;
    include!("../../../../fixtures/animation-engine.rs");
}

#[cfg(all(test, feature = "v8-native"))]
#[path = "../host_environment_tests.rs"]
mod host_environment_tests;
#[cfg(test)]
#[path = "../lib_tests.rs"]
mod tests;

#[cfg(all(test, feature = "v8-native"))]
mod receiver_incarnation_tests {
    type NativeEngine = super::V8Engine;
    include!("../../../../fixtures/receiver-incarnation-engine.rs");
}

#[cfg(all(test, feature = "v8-native"))]
mod storage_transaction_tests {
    type NativeEngine = super::V8Engine;
    include!("../../../../fixtures/storage-engine.rs");
}

#[cfg(all(test, feature = "v8-native"))]
mod media_query_tests {
    type NativeEngine = super::V8Engine;
    include!("../../../../fixtures/media-query-engine.rs");
}

#[cfg(all(test, feature = "v8-native"))]
mod basic_selector_query_engine_contract {
    type NativeEngine = super::V8Engine;
    include!("../../../../fixtures/selector-basic-engine.rs");
}

#[cfg(all(test, feature = "v8-native", not(target_arch = "wasm32")))]
mod turn_scheduler_tests {
    type NativeEngine = super::V8Engine;
    include!("../../../../fixtures/turn-scheduler-engine.rs");
}

#[cfg(all(test, feature = "v8-native", not(target_arch = "wasm32")))]
mod nexttick_owner_tests {
    type NativeEngine = super::V8Engine;
    include!("../../../../fixtures/nexttick-owner-engine.rs");
}

#[cfg(all(test, feature = "v8-native", not(target_arch = "wasm32")))]
mod nexttick_canvas_tests {
    type NativeEngine = super::V8Engine;
    include!("../../../../fixtures/nexttick-canvas-engine.rs");
}

#[cfg(all(test, feature = "v8-native", not(target_arch = "wasm32")))]
mod nexttick_framework_tests {
    type NativeEngine = super::V8Engine;
    include!("../../../../fixtures/nexttick-framework-engine.rs");
}

#[cfg(all(test, feature = "v8-native"))]
mod log_manager_tests {
    use super::V8Engine as Engine;
    include!("../../../container-core/src/log-manager-tests.rs");
}

#[cfg(all(test, feature = "v8-native"))]
#[path = "../buffer_url_retirement_tests.rs"]
mod buffer_url_retirement_tests;

