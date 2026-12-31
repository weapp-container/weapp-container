use super::*;

impl Session {
    pub(super) fn resolve_loaded_page_modules(&mut self) -> Result<(), BridgeError> {
        // The default runtime is intentionally a headless protocol boundary.
        // It can initialize manifests and drive Rust-owned navigation without
        // a JavaScript provider, so there is no registration snapshot to
        // resolve until a native engine has actually loaded modules.
        if !self.engine_provider_available() || self.loaded_modules.is_empty() {
            return Ok(());
        }
        if !self.manifest.routes.is_empty() {
            let registrations = self
                .call_engine(
                    CallTarget::Global {
                        name: "__container_page_module_registrations".into(),
                    },
                    Vec::new(),
                )?
                .into_iter()
                .next()
                .unwrap_or(Value::Null);
            let mut routes_by_module = BTreeMap::<String, Vec<_>>::new();
            for route in &self.manifest.routes {
                routes_by_module
                    .entry(module_reference_id(&route.entry_module))
                    .or_default()
                    .push(route);
            }
            let mut resolved = BTreeMap::new();
            for (module_id, routes) in routes_by_module {
                if !self.loaded_modules.contains_key(&module_id) {
                    continue;
                }
                // Historical packs may bundle several routes in one module.
                // A sole Page definition is reusable; otherwise declarations
                // pair with that module's routes in stable manifest order.
                let definitions = registrations
                    .get(&module_id)
                    .and_then(Value::as_array)
                    .filter(|values| values.len() == 1 || values.len() == routes.len())
                    .and_then(|values| values.iter().map(Value::as_u64).collect::<Option<Vec<_>>>())
                    .ok_or_else(|| {
                        BridgeError::new(
                            BridgeErrorCode::ModuleLoad,
                            format!(
                                "page module {module_id} must register one Page definition or exactly {} route definitions",
                                routes.len()
                            ),
                        )
                    })?;
                for (offset, route) in routes.into_iter().enumerate() {
                    let index = definitions[if definitions.len() == 1 { 0 } else { offset }];
                    resolved.insert(route.path.clone(), index as usize);
                }
            }
            self.page_module_indices.extend(resolved);
        }
        Ok(())
    }

    pub(super) fn module_load_order(
        &self,
        pending: &BTreeMap<String, (ModuleFormat, String, Vec<u8>)>,
    ) -> Result<Vec<String>, BridgeError> {
        let mut state = BTreeMap::new();
        let mut order = Vec::with_capacity(pending.len());
        let mut visiting = Vec::new();
        for id in pending.keys() {
            visit_module_load_order(
                id,
                pending,
                &self.loaded_modules,
                &self.manifest,
                &mut state,
                &mut order,
                &mut visiting,
            )?;
        }
        Ok(order)
    }

    pub(super) fn transpile_esm_module(
        &self,
        bytes: &[u8],
        module_id: &str,
    ) -> Result<Vec<u8>, BridgeError> {
        transpile_esm_to_commonjs(bytes, module_id, |specifier| {
            let target = resolve_manifest_module_id(module_id, specifier, &self.manifest)?;
            let declaration = self
                .manifest
                .modules
                .iter()
                .find(|module| module.id == module_id)
                .ok_or_else(|| {
                    BridgeError::new(
                        BridgeErrorCode::ModuleLoad,
                        format!("module {module_id} is not declared in the manifest"),
                    )
                })?;
            if !declaration
                .dependencies
                .iter()
                .any(|dependency| dependency == &target)
            {
                return Err(BridgeError::new(
                    BridgeErrorCode::ModuleLoad,
                    format!(
                        "module {module_id} dependency {target} is missing from the manifest graph"
                    ),
                ));
            }
            Ok(target)
        })
    }

    pub(super) fn resolve_module_id(
        &self,
        value: &Value,
    ) -> Result<(String, ModuleId), BridgeError> {
        if let Some(id) = value.as_str() {
            let loaded = self.loaded_modules.get(id).ok_or_else(|| {
                BridgeError::new(
                    BridgeErrorCode::ModuleLoad,
                    format!("module {id} is not loaded"),
                )
            })?;
            return Ok((id.to_string(), loaded.module_id));
        }
        let provider_id = value.as_u64().ok_or_else(|| {
            BridgeError::invalid("moduleId must be a manifest module ID or provider module number")
        })?;
        let (manifest_id, loaded) = self
            .loaded_modules
            .iter()
            .find(|(_, module)| module.module_id.0 == provider_id)
            .ok_or_else(|| {
                BridgeError::new(
                    BridgeErrorCode::ModuleLoad,
                    format!("provider module {provider_id} is not loaded"),
                )
            })?;
        Ok((manifest_id.clone(), loaded.module_id))
    }

    pub(super) fn register_engine_module(
        &mut self,
        id: &str,
        source: &[u8],
        dependencies: &[String],
        esm: bool,
    ) -> Result<ModuleId, BridgeError> {
        self.ensure_engine_environment_current()?;
        match self.config.engine {
            EngineKind::Quickjs => {
                #[cfg(feature = "quickjs-native")]
                {
                    let engine = self.quickjs_engine.as_mut().ok_or_else(|| {
                        BridgeError::new(
                            BridgeErrorCode::Engine,
                            "QuickJS native provider is unavailable",
                        )
                    })?;
                    engine
                        .register_module_with_id(id, source, dependencies, esm)
                        .map_err(|error| engine_bridge_error(error, BridgeErrorCode::ModuleLoad))
                }
                #[cfg(not(feature = "quickjs-native"))]
                {
                    let _ = (id, source, dependencies, esm);
                    Err(BridgeError::new(
                        BridgeErrorCode::Engine,
                        "QuickJS native provider is unavailable in this build",
                    ))
                }
            }
            EngineKind::V8 => {
                #[cfg(feature = "v8-native")]
                {
                    let engine = self.v8_engine.as_mut().ok_or_else(|| {
                        BridgeError::new(
                            BridgeErrorCode::Engine,
                            "V8 native provider is unavailable",
                        )
                    })?;
                    engine
                        .register_module_with_id(id, source, dependencies, esm)
                        .map_err(|error| engine_bridge_error(error, BridgeErrorCode::ModuleLoad))
                }
                #[cfg(not(feature = "v8-native"))]
                {
                    let _ = (id, source, dependencies, esm);
                    Err(BridgeError::new(
                        BridgeErrorCode::Engine,
                        "V8 native provider is unavailable in this build",
                    ))
                }
            }
        }
    }

    pub(super) fn evaluate_engine_module(&mut self, id: &str) -> Result<(), BridgeError> {
        self.run_engine_task(EngineTask::EvaluateModule(id), BridgeErrorCode::ModuleLoad)
            .map(|_| {
                if let Some(module) = self.loaded_modules.get_mut(id) {
                    module.evaluated = true;
                }
            })
    }

    /// Explicit test-distribution control. All guest work uses the normal
    /// checkpoint, execution deadline and effect pipeline.
    #[cfg(feature = "testing")]
    pub fn testing_control(&mut self, input: Value) -> Result<(Value, BridgeBatch), BridgeError> {
        let mut output = Value::Null;
        let batch = self.with_engine_batch_turn(None, |session| {
            let values = session
                .run_engine_task(EngineTask::Testing(input.clone()), BridgeErrorCode::Engine)?;
            if input["action"] == "clock" {
                session.testing_time_ms = input["now"].as_u64();
            }
            let mut messages = Vec::new();
            session.append_engine_effects(&mut messages)?;
            output = values.into_iter().next().unwrap_or(Value::Null);
            Ok(BridgeBatch::new(messages))
        })?;
        Ok((output, batch))
    }

    pub(super) fn timer_now_ns(&self) -> u64 {
        #[cfg(feature = "testing")]
        if let Some(now) = self.testing_time_ms {
            return now.saturating_mul(1_000_000);
        }
        unix_now_ns()
    }

    pub(super) fn call_engine(
        &mut self,
        target: CallTarget,
        args: ValueBatch,
    ) -> Result<ValueBatch, BridgeError> {
        self.call_engine_with_error_code(target, args, BridgeErrorCode::Engine)
    }

    /// Classify failures from an actual native JS operation in its calling
    /// context, while preserving ERR_ENGINE when no provider exists. Mapping
    /// a completed BridgeError would conflate unavailable engines with bad
    /// module syntax or evaluation failures.
    pub(super) fn call_engine_with_error_code(
        &mut self,
        target: CallTarget,
        args: ValueBatch,
        default_code: BridgeErrorCode,
    ) -> Result<ValueBatch, BridgeError> {
        self.run_engine_task(EngineTask::Call { target, args }, default_code)
    }

    /// Calls and retained module evaluation share one task-end checkpoint and
    /// error boundary. An ordinary throw still drains jobs; a faulted provider
    /// must reject cleanup before entering guest code.
    pub(super) fn run_engine_task(
        &mut self,
        task: EngineTask<'_>,
        default_code: BridgeErrorCode,
    ) -> Result<ValueBatch, BridgeError> {
        self.ensure_engine_environment_current()?;
        let result = match self.config.engine {
            EngineKind::Quickjs => {
                #[cfg(feature = "quickjs-native")]
                {
                    let engine = self.quickjs_engine.as_mut().ok_or_else(|| {
                        BridgeError::new(
                            BridgeErrorCode::Engine,
                            "QuickJS native provider is unavailable",
                        )
                    })?;
                    let result = match task {
                        EngineTask::Call { target, args } => {
                            container_core::JsEngine::call(engine, target, args)
                        }
                        #[cfg(feature = "testing")]
                        EngineTask::Testing(input) => {
                            engine.testing_call(input).map(|value| vec![value])
                        }
                        EngineTask::EvaluateModule(id) => {
                            engine.evaluate_module_with_id(id).map(|()| Vec::new())
                        }
                    };
                    // An ordinary throw still ends a JavaScript task. Drain its
                    // queued jobs under this same host deadline, including on
                    // failure; a poisoned realm must never execute cleanup JS.
                    if engine.is_execution_faulted() {
                        return result.map_err(|error| engine_bridge_error(error, default_code));
                    }
                    let checkpoint = container_core::JsEngine::drain_microtasks(engine);
                    complete_engine_task(result, checkpoint)
                        .map_err(|error| engine_bridge_error(error, default_code))
                }
                #[cfg(not(feature = "quickjs-native"))]
                {
                    let _ = (task, default_code);
                    Err(BridgeError::new(
                        BridgeErrorCode::Engine,
                        "QuickJS native provider is unavailable in this build",
                    ))
                }
            }
            EngineKind::V8 => {
                #[cfg(feature = "v8-native")]
                {
                    let engine = self.v8_engine.as_mut().ok_or_else(|| {
                        BridgeError::new(
                            BridgeErrorCode::Engine,
                            "V8 native provider is unavailable",
                        )
                    })?;
                    let result = match task {
                        EngineTask::Call { target, args } => {
                            container_core::JsEngine::call(engine, target, args)
                        }
                        #[cfg(feature = "testing")]
                        EngineTask::Testing(_) => {
                            return Err(BridgeError::new(
                                BridgeErrorCode::UnsupportedCapability,
                                "testing requires QuickJS",
                            ))
                        }
                        EngineTask::EvaluateModule(id) => {
                            engine.evaluate_module_with_id(id).map(|()| Vec::new())
                        }
                    };
                    let checkpoint = container_core::JsEngine::drain_microtasks(engine);
                    complete_engine_task(result, checkpoint)
                        .map_err(|error| engine_bridge_error(error, default_code))
                }
                #[cfg(not(feature = "v8-native"))]
                {
                    let _ = (task, default_code);
                    Err(BridgeError::new(
                        BridgeErrorCode::Engine,
                        "V8 native provider is unavailable in this build",
                    ))
                }
            }
        }?;
        Ok(result)
    }

    pub(super) fn handle_cancel(
        &mut self,
        request: &BridgeEnvelope,
    ) -> Result<Vec<BridgeEnvelope>, BridgeError> {
        let payload = object_payload(&request.payload)?;
        let token = payload
            .get("cancelToken")
            .or_else(|| payload.get("cancel_token"))
            .and_then(Value::as_str)
            .or(request.cancel_token.as_deref())
            .ok_or_else(|| BridgeError::invalid("cancel requires cancelToken"))?;
        let known = self.cancel_request_token(token)?;
        let mut messages = vec![self.response(
            request,
            json!({"ok": true, "cancelToken": token, "cancelled": true, "known": known}),
        )];
        self.append_host_completions(&mut messages);
        if self.engine_provider_available() && !self.engine_execution_is_faulted() {
            self.append_engine_effects(&mut messages)?;
        }
        Ok(messages)
    }

    /// Both engine RequestTask.abort() effects and bridge cancel messages
    /// must update session gates and notify the provider, even when one of
    /// them already recognizes the token.
    pub(super) fn cancel_request_token(&mut self, token: &str) -> Result<bool, BridgeError> {
        let known_in_session = self.cancellation.cancel(token);
        let known_in_provider = self.provider.cancel(token);
        self.cancelled.insert(token.to_string(), true);
        let known_pending = self.cancel_host_token(token)?;
        Ok(known_in_session || known_in_provider || known_pending)
    }

    pub(super) fn handle_diagnostic(
        &mut self,
        request: &BridgeEnvelope,
    ) -> Result<Vec<BridgeEnvelope>, BridgeError> {
        Ok(vec![
            self.response(request, json!({"ok": true, "accepted": true, "executionFault": self.execution_fault(), "requiresRestart": self.execution_fault().is_some()}))
        ])
    }

    pub(super) fn handle_error_passthrough(
        &mut self,
        request: &BridgeEnvelope,
    ) -> Result<Vec<BridgeEnvelope>, BridgeError> {
        Ok(vec![self.response(
            request,
            json!({"ok": true, "accepted": true, "payload": request.payload}),
        )])
    }

    pub(super) fn effective_capabilities(&self) -> BTreeMap<String, CapabilitySupport> {
        self.effective_capabilities_including(&[])
    }

    pub(super) fn effective_capabilities_including(
        &self,
        additional: &[&str],
    ) -> BTreeMap<String, CapabilitySupport> {
        // Publish exactly the admission policy, from one provider inventory
        // snapshot. The key sources remain manifest + runtime-owned additions
        // + registered host extensions and their explicit legacy cleanup
        // declarations; a provider does not grant new keys.
        let provider = self.provider.capabilities_for_host(&self.config.host);
        let mut capabilities: BTreeMap<_, _> = self
            .manifest
            .capabilities
            .keys()
            .map(|name| {
                (
                    name.clone(),
                    self.effective_capability_with_provider(name, &provider),
                )
            })
            .collect();
        if let Some(preview) = &self.preview_wx {
            for name in preview.names() {
                capabilities.insert(
                    name.to_owned(),
                    self.effective_capability_with_provider(name, &provider),
                );
            }
        }
        for name in SYSTEM_TAB_BAR_APIS
            .into_iter()
            .chain(tab_bar::ITEM_APIS)
            .chain(["wx.createWorker"])
        {
            capabilities.insert(
                name.to_owned(),
                self.effective_capability_with_provider(name, &provider),
            );
        }
        for name in route_transaction::APIS {
            capabilities.insert(
                name.to_owned(),
                self.effective_capability_with_provider(name, &provider),
            );
        }
        for name in finite_notifications::OFF_APIS
            .into_iter()
            .chain(additional.iter().copied())
        {
            capabilities.insert(
                name.to_owned(),
                self.effective_capability_with_provider(name, &provider),
            );
        }
        for name in self
            .host_services
            .registered
            .iter()
            .chain(self.host_services.compatibility_cleanup_apis.iter())
        {
            capabilities.insert(
                name.clone(),
                self.effective_capability_with_provider(name, &provider),
            );
        }
        capabilities
    }

    // Window listeners consume the already accepted runtime geometry. Keep
    // each public method's own declaration and minimum trusted policy; a host
    // subscription registry or its counterpart cannot grant either method.
    pub(super) fn window_resize_capability(
        &self,
        name: &str,
        provider: &BTreeMap<String, CapabilitySupport>,
    ) -> Option<CapabilitySupport> {
        if !matches!(
            name,
            "wx.onWindowResize"
                | "wx.offWindowResize"
                | "wx.onHostLayoutChange"
                | "wx.offHostLayoutChange"
        ) {
            return None;
        }
        let manifest = self
            .manifest
            .capabilities
            .get(name)
            .copied()
            .unwrap_or(CapabilitySupport::Unsupported);
        let host = self
            .config
            .capabilities
            .get(name)
            .copied()
            .map_or(manifest, |value| min_support(manifest, value));
        Some(
            provider
                .get(name)
                .copied()
                .map_or(host, |value| min_support(host, value)),
        )
    }

    // Lifecycle listeners share one retained runtime owner. Each public method
    // retains its own declaration and host/provider minimum, independently of
    // its counterpart and generic host subscription descriptors.
    pub(super) fn lifecycle_notification_capability(
        &self,
        name: &str,
        provider: &BTreeMap<String, CapabilitySupport>,
    ) -> Option<CapabilitySupport> {
        if !matches!(
            name,
            "wx.onAppShow"
                | "wx.offAppShow"
                | "wx.onAppHide"
                | "wx.offAppHide"
                | "wx.onBeforePageUnload"
                | "wx.offBeforePageUnload"
                | "wx.onAfterPageUnload"
                | "wx.offAfterPageUnload"
        ) {
            return None;
        }
        let manifest = self
            .manifest
            .capabilities
            .get(name)
            .copied()
            .unwrap_or(CapabilitySupport::Unsupported);
        let host = self
            .config
            .capabilities
            .get(name)
            .copied()
            .map_or(manifest, |value| min_support(manifest, value));
        Some(
            provider
                .get(name)
                .copied()
                .map_or(host, |value| min_support(host, value)),
        )
    }

    // Public registration and removal have independent admission. Older packs
    // declare registration without removal; owner retirement always clears the hub
    // regardless of either public capability. Registration retains a Partial
    // ceiling for error projection/source and missing-page dispatch gaps.
    // Rejection registration also retains a Partial ceiling until
    // fixed-reference timing is certified.
    pub(super) fn error_notification_capability(
        &self,
        name: &str,
        provider: &BTreeMap<String, CapabilitySupport>,
    ) -> Option<CapabilitySupport> {
        if !matches!(
            name,
            "wx.onError"
                | "wx.offError"
                | "wx.onPageNotFound"
                | "wx.offPageNotFound"
                | "wx.onUnhandledRejection"
                | "wx.offUnhandledRejection"
        ) {
            return None;
        }
        let manifest = self
            .manifest
            .capabilities
            .get(name)
            .copied()
            .unwrap_or(CapabilitySupport::Unsupported);
        let host = self
            .config
            .capabilities
            .get(name)
            .copied()
            .map_or(manifest, |value| min_support(manifest, value));
        let support = provider
            .get(name)
            .copied()
            .map_or(host, |value| min_support(host, value));
        Some(
            if matches!(
                name,
                "wx.onError" | "wx.onPageNotFound" | "wx.onUnhandledRejection"
            ) {
                min_support(support, CapabilitySupport::Partial)
            } else {
                support
            },
        )
    }

    // Local diagnostic projection/retention is implemented. Exact WeChat
    // persistence/upload and arbitrary-value/budget parity remain Partial.
    pub(super) fn log_manager_capability(
        &self,
        name: &str,
        provider: &BTreeMap<String, CapabilitySupport>,
    ) -> Option<CapabilitySupport> {
        if !matches!(
            name,
            "wx.getLogManager"
                | "object:LogManager.debug"
                | "object:LogManager.info"
                | "object:LogManager.log"
                | "object:LogManager.warn"
        ) {
            return None;
        }
        if !self.engine_provider_available()
            || self.host_calls.is_closed()
            || !self.log_manager.is_active()
        {
            return Some(CapabilitySupport::Unsupported);
        }
        let declared = self
            .manifest
            .capabilities
            .get(name)
            .copied()
            .unwrap_or(CapabilitySupport::Unsupported);
        let host = self
            .config
            .capabilities
            .get(name)
            .copied()
            .map_or(declared, |value| min_support(declared, value));
        let support = provider
            .get(name)
            .copied()
            .map_or(host, |value| min_support(host, value));
        Some(min_support(support, CapabilitySupport::Partial))
    }

    pub(super) fn effective_capability(&self, name: &str) -> CapabilitySupport {
        let provider = self.provider.capabilities_for_host(&self.config.host);
        self.effective_capability_with_provider(name, &provider)
    }

    pub(super) fn effective_capability_with_provider(
        &self,
        name: &str,
        provider_capabilities: &BTreeMap<String, CapabilitySupport>,
    ) -> CapabilitySupport {
        if !distribution::showcase_capability_allowed(name) {
            return CapabilitySupport::Unsupported;
        }
        if PluginDescriptor::is_reserved_name(name) {
            if self.host_calls.is_closed() {
                return CapabilitySupport::Unsupported;
            }
            return self
                .registered_host_capability(name, provider_capabilities)
                .unwrap_or(CapabilitySupport::Unsupported);
        }
        if let Some(support) = self.preview_support(name, provider_capabilities) {
            return support;
        }
        if let Some(support) = self.finite_notification_capability(name, provider_capabilities) {
            return support;
        }
        if let Some(support) = self.lifecycle_notification_capability(name, provider_capabilities) {
            return support;
        }
        if let Some(support) = self.log_manager_capability(name, provider_capabilities) {
            return support;
        }
        if name == "wx.createWorker" {
            let native = match self.config.engine {
                EngineKind::Quickjs => cfg!(all(feature = "quickjs-native", target_os = "macos")),
                EngineKind::V8 => cfg!(feature = "v8-native"),
            };
            if !native
                || !self.engine_provider_available()
                || self.host_calls.is_closed()
                || self.app_service.lifecycle().state() == container_core::LifecycleState::Destroyed
            {
                return CapabilitySupport::Unsupported;
            }
            // 老包用 app.json 的 workers 目录声明脚本，不另列 API；显式拒绝仍优先。
            return [
                self.manifest.capabilities.get(name),
                self.config.capabilities.get(name),
                provider_capabilities.get(name),
            ]
            .into_iter()
            .flatten()
            .copied()
            .fold(CapabilitySupport::Partial, min_support);
        }
        if matches!(name, "wx.createBufferURL" | "wx.revokeBufferURL") {
            if !self.engine_provider_available()
                || self.host_calls.is_closed()
                || self.app_service.lifecycle().state() == container_core::LifecycleState::Destroyed
            {
                return CapabilitySupport::Unsupported;
            }
            let manifest = self
                .manifest
                .capabilities
                .get(name)
                .copied()
                .unwrap_or(CapabilitySupport::Unsupported);
            let host = self
                .config
                .capabilities
                .get(name)
                .copied()
                .map_or(manifest, |value| min_support(manifest, value));
            let support = provider_capabilities
                .get(name)
                .copied()
                .map_or(host, |value| min_support(host, value));
            // Provisional source ceiling until native/WASM consumer and declaration
            // acceptance gates run; other APIs are assessed at their own boundary.
            return min_support(support, CapabilitySupport::Partial);
        }
        if let Some(support) = self.window_resize_capability(name, provider_capabilities) {
            return support;
        }
        if let Some(support) = self.route_capability(name, provider_capabilities) {
            return support;
        }
        if let Some(support) = self.error_notification_capability(name, provider_capabilities) {
            return support;
        }
        if preview_chrome::APIS.contains(&name) && !self.config.capabilities.contains_key(name) {
            return CapabilitySupport::Unsupported;
        }
        // Emitting chrome metadata does not attach a presenter. Hosts opt in
        // only after installing a consumer for these dynamic system controls.
        if tab_bar::is_api(name)
            && (self.has_custom_tab_bar()
                || !self
                    .config
                    .capabilities
                    .get(name)
                    .is_some_and(|support| *support != CapabilitySupport::Unsupported))
        {
            return CapabilitySupport::Unsupported;
        }
        // A presenter admits the candidate contract; it cannot establish full
        // parity for the remaining exact-version indicator semantics.
        let ceiling =
            if tab_bar::is_api(name) || matches!(name, "wx.nextTick" | "wx.requestIdleCallback") {
                CapabilitySupport::Partial
            } else {
                CapabilitySupport::Full
            };
        if let Some(support) = self.registered_host_capability(name, provider_capabilities) {
            return min_support(support, ceiling);
        }
        if self.browser_api_unavailable(name) {
            return CapabilitySupport::Unsupported;
        }
        if matches!(
            name,
            "wx.fs.readFileSync"
                | "wx.fs.writeFileSync"
                | "wx.fs.accessSync"
                | "wx.fs.unlinkSync"
                | "wx.fs.readdirSync"
        ) && !self.provider.supports_sync_filesystem()
        {
            return CapabilitySupport::Unsupported;
        }
        let capability_key = if is_timer_api(name) {
            "wx.timer"
        } else if is_selector_query_api(name) {
            "wx.createSelectorQuery"
        } else {
            name
        };
        // File-system manager methods are exposed as `wx.fs.*` bridge
        // operations, while manifests historically declare the public
        // `wx.getFileSystemManager` capability. Resolve both spellings to the
        // most specific declaration so the JS manager can batch calls without
        // requiring every host to duplicate inventory entries.
        let capability_alias = if name.starts_with("wx.fs.")
            || matches!(
                name,
                "wx.saveFile"
                    | "wx.removeSavedFile"
                    | "wx.getFileInfo"
                    | "wx.getSavedFileInfo"
                    | "wx.getSavedFileList"
            ) {
            Some("wx.getFileSystemManager")
        } else if matches!(name, "wx.innerAudioContext" | "wx.audioContext") {
            Some(if name == "wx.audioContext" {
                "wx.createAudioContext"
            } else {
                "wx.createInnerAudioContext"
            })
        } else if name == "wx.videoContext" {
            Some("wx.createVideoContext")
        } else if matches!(name, "wx.createCameraContext" | "wx.cameraContext") {
            Some(if name == "wx.cameraContext" {
                "wx.createCameraContext"
            } else {
                "wx.cameraContext"
            })
        } else if matches!(name, "wx.socketTask.send" | "wx.socketTask.close") {
            Some("wx.connectSocket")
        } else {
            None
        };
        let manifest = self
            .manifest
            .capabilities
            .get(capability_key)
            .or_else(|| capability_alias.and_then(|alias| self.manifest.capabilities.get(alias)))
            .or_else(|| self.manifest.capabilities.get(name))
            .copied()
            .unwrap_or(CapabilitySupport::Unsupported);
        let support = self
            .config
            .capabilities
            .get(capability_key)
            .or_else(|| capability_alias.and_then(|alias| self.config.capabilities.get(alias)))
            .or_else(|| self.config.capabilities.get(name))
            .copied()
            .map_or(manifest, |host| min_support(manifest, host));
        // Secure random generation belongs to this runtime. Provider inventories
        // cannot replace or disable its entropy source; manifest/host policy above
        // remains authoritative for whether the application may call it.
        if name == random_values::API {
            return min_support(support, ceiling);
        }
        let provider = provider_capabilities
            .get(capability_key)
            .or_else(|| capability_alias.and_then(|alias| provider_capabilities.get(alias)))
            .or_else(|| provider_capabilities.get(name))
            .copied();
        let support = provider.map_or(support, |provider| min_support(support, provider));
        let support = if self.browser_route_active() && is_selector_query_api(name) {
            min_support(support, CapabilitySupport::Partial)
        } else {
            support
        };
        min_support(support, ceiling)
    }
}
