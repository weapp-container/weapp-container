use super::*;

impl Session {
    #[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
    pub(super) fn append_engine_effects(
        &mut self,
        messages: &mut Vec<BridgeEnvelope>,
    ) -> Result<(), BridgeError> {
        let source = match self.config.engine {
            EngineKind::Quickjs => "quickjs",
            EngineKind::V8 => "v8",
        };
        let mut all_effects = Vec::new();
        let mut errors = Vec::new();
        // A host result may resume a Promise which queues another API call.
        // Drain the continuation to quiescence rather than silently leaving
        // valid navigation chains pending after an arbitrary four batches.
        // On budget exhaustion the next batch remains in the engine queue.
        // Report a timeout event after the consumed trace: the synchronous
        // host call has completed, but its continuation is not quiescent.
        // Returning Err here would discard callers' local trace buffers and
        // make dispatch's exception cleanup drain a second budget.
        let mut quiescent = false;
        let mut stop = None;
        for _ in 0..1024 {
            if let Err(error) = self.ensure_engine_execution_healthy() {
                stop = Some(error);
                break;
            }
            if self.view_deadline_ns.get().is_some_and(deadline_expired) {
                stop = Some(BridgeError::new(
                    BridgeErrorCode::Timeout,
                    "engine effect continuation deadline has expired",
                ));
                break;
            }
            self.drain_browser_query_completions()?;
            self.ensure_engine_environment_current()?;
            if let Err(error) = self.reconcile_finite_notification_cancellations() {
                // Preserve accepted storage intent when cancellation settlement
                // fails through a guest-modified resolver/continuation.
                stop = Some(self.reconcile_engine_storage().err().unwrap_or(error));
                break;
            }
            self.reconcile_observer_queries()?;
            self.drain_private_selector_queries()?;
            let effects = match self.config.engine {
                EngineKind::Quickjs => {
                    #[cfg(feature = "quickjs-native")]
                    {
                        let engine = self.quickjs_engine.as_mut().ok_or_else(|| {
                            BridgeError::new(
                                BridgeErrorCode::Engine,
                                "QuickJS native provider is unavailable",
                            )
                        })?;
                        engine.drain_host_events().map_err(|error| {
                            engine_bridge_error(error.into_core_error(), BridgeErrorCode::Engine)
                        })
                    }
                    #[cfg(not(feature = "quickjs-native"))]
                    {
                        return Ok(());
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
                        engine.drain_host_events().map_err(|error| {
                            engine_bridge_error(error.into_core_error(), BridgeErrorCode::Engine)
                        })
                    }
                    #[cfg(not(feature = "v8-native"))]
                    {
                        return Ok(());
                    }
                }
            };
            // Public conversion can run guest toJSON, including off(). Retire
            // private native resources before handling either conversion result.
            if let Err(error) = self.reconcile_finite_notification_cancellations() {
                stop = Some(self.reconcile_engine_storage().err().unwrap_or(error));
                break;
            }
            let effects = match effects {
                Ok(effects) => effects,
                Err(error) => {
                    // A failed public toJSON must not strand successful sync
                    // writes or let a later host write overtake them.
                    if let Err(storage_error) = self.reconcile_engine_storage() {
                        stop = Some(storage_error);
                        break;
                    }
                    stop = Some(error);
                    break;
                }
            };
            for effect in &effects {
                if self.consume_animation_write_effects(effect)? {
                    self.view.invalidate_template();
                }
            }
            if let Err(error) = self.commit_engine_storage(&effects) {
                all_effects.extend(effects);
                stop = Some(error);
                break;
            }
            // The ordinary drain runs guest jobs. Capture requests produced by
            // those jobs before deciding that this continuation is quiescent.
            let private_queries = self.drain_private_selector_queries()?;
            let has_effects = effects.iter().any(|value| {
                value.as_object().is_some_and(|object| {
                    object
                        .get("__storageTransactions")
                        .and_then(Value::as_array)
                        .is_some_and(|records| !records.is_empty())
                        || object
                            .get("__componentMutations")
                            .and_then(Value::as_object)
                            .is_some_and(|records| !records.is_empty())
                        || object.get("console").is_some_and(|console| {
                            console
                                .get("entries")
                                .and_then(Value::as_array)
                                .is_some_and(|items| !items.is_empty())
                                || console.get("dropped").and_then(Value::as_u64).unwrap_or(0) > 0
                        })
                        || object
                            .get("events")
                            .and_then(Value::as_array)
                            .is_some_and(|events| !events.is_empty())
                        || object
                            .get("errors")
                            .and_then(Value::as_array)
                            .is_some_and(|values| !values.is_empty())
                })
            });
            if !has_effects {
                // A private completion may have queued more private queries or
                // guest effects after the public batch was captured. Consume a
                // fresh bounded turn before declaring this task quiescent.
                if private_queries {
                    continue;
                }
                // Consume pending writes before measuring a presented frame.
                // One completion may queue fresh setData/API effects; take a
                // new ordinary drain turn before considering another query.
                if self.drain_native_query_completions()? {
                    continue;
                }
                // Canvas consumes the retained declaration only after all
                // earlier public writes and query callbacks have quiesced.
                // One completion may synchronously setData or enqueue work;
                // return to the public drain before another owned draw.
                if self.drain_private_owned_canvases()? {
                    continue;
                }
                quiescent = true;
                break;
            }
            errors.extend(
                effects
                    .iter()
                    .filter_map(Value::as_object)
                    .filter_map(|object| object.get("errors"))
                    .filter_map(Value::as_array)
                    .flat_map(|values| values.iter().cloned()),
            );
            let applied = self.apply_engine_effects(&effects);
            all_effects.extend(effects);
            if let Err(error) = applied {
                stop = Some(error);
                break;
            }
            self.append_scroll_notifications(messages);
        }
        if !quiescent && stop.is_none() {
            stop = Some(BridgeError::new(
                BridgeErrorCode::Timeout,
                "engine effect continuation reached 1024 batches; queued work is retained until the next host turn",
            ));
        }
        self.append_host_completions(messages);
        if !all_effects.is_empty() {
            messages.push(BridgeEnvelope::event(
                self.config.session_id.clone(),
                op::EVENT_BATCH,
                json!({"source": source, "effects": all_effects}),
            ));
        }
        // Log-only turns and failed public toJSON still reach the real native /
        // Web diagnostic consumer. Each journal drain includes the escaped wire
        // byte budget, and preserves an unconsumed tail for the next host turn.
        let logs = self.log_manager.take();
        if !logs.records.is_empty() || logs.dropped > 0 || logs.faulted {
            let entries: Vec<Value> = logs.records.into_iter().map(|record| {
                json!({"level": record["level"], "message": record.to_string(), "source": "logManager"})
            }).collect();
            messages.push(BridgeEnvelope::event(
                self.config.session_id.clone(), op::EVENT_BATCH,
                json!({"source": source, "effects": [{"console": {"entries": entries, "dropped": logs.dropped, "faulted": logs.faulted, "source": "logManager"}}]}),
            ));
        }
        if !errors.is_empty() {
            messages.push(BridgeEnvelope::event(
                self.config.session_id.clone(),
                op::ERROR,
                json!({"source": source, "errors": errors}),
            ));
        }
        if let Some(error) = stop {
            messages.push(self.error_envelope(&error, String::new(), op::ERROR));
        }
        Ok(())
    }

    #[cfg(not(any(feature = "quickjs-native", feature = "v8-native")))]
    pub(super) fn append_engine_effects(
        &mut self,
        messages: &mut Vec<BridgeEnvelope>,
    ) -> Result<(), BridgeError> {
        let _ = messages;
        Ok(())
    }

    #[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
    pub(super) fn apply_engine_effects(&mut self, effects: &[Value]) -> Result<(), BridgeError> {
        // RequestTask.abort() can be issued in the same engine turn as the
        // queued api.call. Apply cancellations first so a provider observes
        // the token before dispatch; otherwise an in-flight deterministic
        // request could succeed merely because the effect list happened to
        // contain api.call before api.cancel.
        for envelope in effects {
            let Some(object) = envelope.as_object() else {
                continue;
            };
            if let Some(events) = object.get("events").and_then(Value::as_array) {
                for event in events {
                    let Some(event_object) = event.as_object() else {
                        continue;
                    };
                    if event_object.get("type").and_then(Value::as_str) != Some("api.cancel") {
                        continue;
                    }
                    if let Some(token) = event_object.get("cancelToken").and_then(Value::as_str) {
                        self.cancel_request_token(token)?;
                    }
                }
            }
        }
        for envelope in effects {
            let Some(object) = envelope.as_object() else {
                continue;
            };
            // This member is overwritten from the retained native transport
            // after public JSON conversion, before effect consumption commits.
            let mut component_mutation_scopes = BTreeSet::new();
            if let Some(records) = object
                .get("__componentMutations")
                .and_then(Value::as_object)
            {
                for record in records.values().filter_map(Value::as_object) {
                    let Some(scope) = record.get("scopeId").and_then(Value::as_str) else {
                        continue;
                    };
                    component_mutation_scopes.insert(scope);
                    if !self.component_mutation_was_consumed(scope, record) {
                        self.invalidate_component_scope(scope);
                    }
                }
            }
            if let Some(events) = object.get("events").and_then(Value::as_array) {
                for event in events {
                    let Some(event_object) = event.as_object() else {
                        continue;
                    };
                    match event_object.get("type").and_then(Value::as_str) {
                        Some("component.property.patch") => {
                            if let Some(scope) = event_object.get("scopeId").and_then(Value::as_str)
                            {
                                // Public effects remain trace data. Only native
                                // private ledger records can suppress duplicate
                                // dirty; malformed/forged public events stay dirty.
                                if !component_mutation_scopes.contains(scope) {
                                    self.invalidate_component_scope(scope);
                                }
                            }
                        }
                        Some("data.patch.batch") => {
                            let Some(patches_value) = event_object.get("patches") else {
                                continue;
                            };
                            let patches: Vec<DataPatch> =
                                serde_json::from_value(patches_value.clone()).map_err(|error| {
                                    BridgeError::invalid(format!(
                                        "native engine setData produced invalid patches: {error}"
                                    ))
                                })?;
                            let page_id = event_object
                                .get("pageId")
                                .and_then(Value::as_u64)
                                .map(PageId)
                                .or_else(|| {
                                    event_object
                                        .get("pageIndex")
                                        .and_then(Value::as_u64)
                                        .and_then(|index| {
                                            self.page_id_for_registration(index as usize)
                                        })
                                })
                                .or_else(|| self.app_service.pages().current().map(|page| page.id));
                            if let Some(page_id) = page_id {
                                // A callback can queue `setData` and then
                                // unload its page in the same bridge turn.
                                // We preserve the callback ordering but drop
                                // the stale patch once the page no longer
                                // belongs to the stack, matching the host
                                // runtime's disposed-page behavior.
                                if self.app_service.pages().get(page_id).is_some() {
                                    self.app_service
                                        .apply_data_patch_batch(&DataPatchBatch {
                                            page_id,
                                            patches: patches.clone(),
                                        })
                                        .map_err(|error| {
                                            runtime_error(error, BridgeErrorCode::InvalidRequest)
                                        })?;
                                    self.view.record_patches(&patches);
                                }
                            }
                        }
                        // Storage public events are trace data. Only native
                        // captured intent may mutate core state (precommitted
                        // before this fallible public event pass).
                        Some("storage.patch.batch") => {}
                        Some("navigation") => {
                            if let Some(name) = event_object.get("op").and_then(Value::as_str) {
                                let options = event_object
                                    .get("options")
                                    .cloned()
                                    .unwrap_or_else(|| json!({}));
                                self.apply_navigation_effect(name, &options)?;
                            }
                        }
                        Some("api.call") => {
                            self.apply_api_effect(event_object)?;
                        }
                        // Cancellation was applied in the pre-pass above;
                        // retaining the event in the batch keeps host traces
                        // auditable without dispatching it as an API call.
                        Some("api.cancel") => {}
                        Some("host.unsubscribe") => {
                            if let Some(id) =
                                event_object.get("subscriptionId").and_then(Value::as_str)
                            {
                                self.cancel_native_subscription(id)?;
                            }
                        }
                        Some("host.message") => self.queue_host_message(
                            event_object.get("payload").cloned().unwrap_or(Value::Null),
                        )?,
                        Some("api.sync") => {
                            let name = event_object
                                .get("name")
                                .and_then(Value::as_str)
                                .ok_or_else(|| {
                                    BridgeError::invalid(
                                        "native engine synchronous API call is missing name",
                                    )
                                })?;
                            let options = event_object
                                .get("options")
                                .and_then(Value::as_object)
                                .cloned()
                                .unwrap_or_default();
                            self.provider
                                .call(
                                    name,
                                    &options,
                                    &ProviderContext {
                                        session_id: self.config.session_id.clone(),
                                        host: self.config.host.clone(),
                                        now_ns: unix_now_ns(),
                                        deadline_ns: None,
                                        cancel_token: None,
                                        cancelled: false,
                                    },
                                )
                                .map_err(provider_bridge_error)?;
                        }
                        _ => {}
                    }
                }
            }
        }
        Ok(())
    }

    #[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
    pub(super) fn apply_api_effect(
        &mut self,
        event: &Map<String, Value>,
    ) -> Result<(), BridgeError> {
        let id = event
            .get("id")
            .and_then(Value::as_u64)
            .ok_or_else(|| BridgeError::invalid("native engine API call is missing id"))?;
        let name = event
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| BridgeError::invalid("native engine API call is missing name"))?;
        let options = event
            .get("options")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        if id >= private_selector::FIRST_PRIVATE_ID {
            return Err(BridgeError::invalid(
                "public API request cannot use a private selector identity",
            ));
        }
        if name == "wx.canvas.draw" {
            // Canvas commits are runtime-owned. They must remain synchronous
            // even when a host service registry happens to include the API.
            let context = self.provider_context(&options, 60_000)?;
            let result = provider::validate_canvas_draw_payload(&options, &context)
                .map_err(provider_bridge_error)
                .and_then(|mut value| {
                    let surface = self.commit_canvas_draw(&options)?;
                    if let Some(object) = value.as_object_mut() {
                        object.insert("surface".into(), surface);
                    }
                    Ok(value)
                });
            return self.resolve_engine_api(id, name, result);
        }
        if name == random_values::API {
            let result = self.random_values_api_result(&options, None, None);
            return self.resolve_engine_api(id, name, result);
        }
        if self.host_service_registered(name) {
            if self.effective_capability(name) == CapabilitySupport::Unsupported {
                return self.resolve_engine_api(
                    id,
                    name,
                    Err(BridgeError::new(
                        BridgeErrorCode::UnsupportedCapability,
                        format!("{name} is unsupported on this session"),
                    )),
                );
            }
            if host_api_descriptor(name).is_some_and(|descriptor| descriptor.kind == "syncSnapshot")
            {
                let context = self.provider_context(&options, 60_000)?;
                let result = self
                    .provider
                    .call(name, &options, &context)
                    .map_err(provider_bridge_error);
                return self.resolve_engine_api(id, name, result);
            }
            let result = self
                .validate_host_service_call(name, &options)
                .and_then(|()| {
                    if self.effective_capability(name) == CapabilitySupport::Unsupported {
                        return Err(BridgeError::new(
                            BridgeErrorCode::UnsupportedCapability,
                            format!("{name} is unsupported on this session"),
                        ));
                    }
                    let context = self.provider_context(&options, 60_000)?;
                    self.queue_host_call(
                        name,
                        Value::Object(options.clone()),
                        context,
                        async_host::CallTargetKind::Engine {
                            id,
                            name: name.to_owned(),
                        },
                    )
                });
            return match result {
                Ok(_) => Ok(()),
                Err(error) => self.resolve_engine_api(id, name, Err(error)),
            };
        }
        if name == "weappContainer.invoke" {
            let method = options.get("method").and_then(Value::as_str).unwrap_or("");
            let result = if !self.has_host_method(method) {
                Err(BridgeError::new(
                    BridgeErrorCode::UnsupportedCapability,
                    format!("host method {method} is not registered"),
                ))
            } else {
                self.provider_context(&options, 30_000).and_then(|context| {
                    self.queue_host_call(
                        method,
                        options.get("payload").cloned().unwrap_or(Value::Null),
                        context,
                        async_host::CallTargetKind::Engine {
                            id,
                            name: name.to_owned(),
                        },
                    )
                })
            };
            return match result {
                Ok(_) => Ok(()),
                Err(error) => self.resolve_engine_api(id, name, Err(error)),
            };
        }
        if self.navigation_layout.enabled && navigation_layout::is_structural_navigation(name) {
            let request = navigation_layout::engine_navigation_request(
                &self.config.session_id,
                name,
                &options,
            )?;
            return match self.enqueue_navigation(
                request,
                name,
                options,
                navigation_layout::NavigationCompletion::Engine {
                    id,
                    name: name.to_owned(),
                },
            ) {
                Ok(()) => Ok(()),
                Err(error) => self.resolve_engine_api(id, name, Err(error)),
            };
        }
        let (value, error) = if name == "wx.pageScrollTo" {
            let deadline = options
                .get("deadlineNs")
                .or_else(|| options.get("deadline_ns"))
                .and_then(Value::as_u64);
            let cancel = options
                .get("cancelToken")
                .or_else(|| options.get("cancel_token"))
                .and_then(Value::as_str);
            match self.page_scroll_to(&options, deadline, cancel) {
                Ok(value) => (value, Value::Null),
                Err(error) => (
                    Value::Null,
                    json!({"code":error.code,"errMsg":format!("pageScrollTo:fail {}",error.message),"message":error.message,"retryable":error.retryable}),
                ),
            }
        } else if is_navigation_api(name) {
            match self.navigation_effect_result_with_request(
                name,
                &Value::Object(options.clone()),
                Some(id),
            ) {
                Ok(result) => (json!({"errMsg": result["errMsg"]}), Value::Null),
                Err(error) => (
                    Value::Null,
                    json!({
                        "code": error.code,
                        "errMsg": format!("{}:fail {}", name.trim_start_matches("wx."), error.message),
                        "message": error.message,
                        "retryable": error.retryable,
                        "api": name,
                    }),
                ),
            }
        } else if tab_bar::is_api(name) {
            let deadline = options
                .get("deadlineNs")
                .or_else(|| options.get("deadline_ns"))
                .and_then(Value::as_u64);
            let cancel = options
                .get("cancelToken")
                .or_else(|| options.get("cancel_token"))
                .and_then(Value::as_str);
            let result = self.tab_bar_api_result(name, &options, deadline, cancel);
            return self.resolve_engine_api(id, name, result);
        } else if is_observer_api(name) {
            match self.observer_effect_result(name, &options) {
                Ok(value) => (value, Value::Null),
                Err(error) => (
                    Value::Null,
                    json!({"code":error.code,"message":error.message,"errMsg":format!("{name}:fail {}",error.message),"retryable":error.retryable}),
                ),
            }
        } else if name == "wx.createSelectorQuery" {
            if self.browser_route_active() {
                match self.enqueue_browser_query(id, event.get("owner"), &options) {
                    Ok(()) => return Ok(()),
                    Err(error) => {
                        self.resolve_browser_query_api(id, Err(error))?;
                        return Ok(());
                    }
                }
            }
            return self.dispatch_native_query(id, event.get("owner"), &options);
        } else {
            let result = if matches!(name, "wx.getLaunchOptionsSync" | "wx.getEnterOptionsSync") {
                Ok(self.launch_options.clone())
            } else {
                let context = match self.provider_context(&options, 60_000) {
                    Ok(context) => context,
                    Err(error) => return self.resolve_engine_api(id, name, Err(error)),
                };
                if context.cancelled {
                    return self.resolve_engine_api(
                        id,
                        name,
                        Err(BridgeError::new(
                            BridgeErrorCode::Cancelled,
                            "host call cancelled",
                        )),
                    );
                }
                let started = if name == "wx.canvas.draw" {
                    // Canvas commits are runtime-owned synchronous transactions;
                    // a transport completion must not skip the renderer commit.
                    ProviderStart::Ready(provider::validate_canvas_draw_payload(&options, &context))
                } else {
                    self.provider.start_call(name, &options, &context)
                };
                match started {
                    ProviderStart::Ready(result) => result,
                    ProviderStart::Pending => {
                        let queued = self.queue_host_call(
                            name,
                            Value::Object(options.clone()),
                            context,
                            async_host::CallTargetKind::Engine {
                                id,
                                name: name.to_owned(),
                            },
                        );
                        return match queued {
                            Ok(_) => Ok(()),
                            Err(error) => self.resolve_engine_api(id, name, Err(error)),
                        };
                    }
                }
            };
            match result {
                Ok(mut value) => {
                    if name == "wx.canvas.draw" {
                        match self.commit_canvas_draw(&options) {
                            Ok(surface) => {
                                if let Some(object) = value.as_object_mut() {
                                    object.insert("surface".into(), surface);
                                }
                                (value, Value::Null)
                            }
                            Err(error) => (
                                Value::Null,
                                json!({
                                    "code": error.code,
                                    "errMsg": format!("{name}:fail {error}"),
                                    "message": error.to_string(),
                                    "retryable": false,
                                }),
                            ),
                        }
                    } else {
                        (value, Value::Null)
                    }
                }
                Err(error) => {
                    let bridge = provider_bridge_error(error);
                    (
                        Value::Null,
                        json!({
                            "code": bridge.code,
                            "errMsg": format!("{name}:fail {}", bridge.message),
                            "message": bridge.message,
                            "retryable": bridge.retryable,
                        }),
                    )
                }
            }
        };
        self.call_engine(
            CallTarget::Global {
                name: "__container_resolve_api".into(),
            },
            vec![json!(id), value, error],
        )?;
        Ok(())
    }

    #[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
    pub(super) fn apply_navigation_effect(
        &mut self,
        name: &str,
        options: &Value,
    ) -> Result<(), BridgeError> {
        self.navigation_effect_result(name, options).map(|_| ())
    }

    #[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
    pub(super) fn navigation_effect_result(
        &mut self,
        name: &str,
        options: &Value,
    ) -> Result<Value, BridgeError> {
        self.navigation_effect_result_with_request(name, options, None)
    }

    #[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
    pub(super) fn navigation_effect_result_with_request(
        &mut self,
        name: &str,
        options: &Value,
        engine_request_id: Option<u64>,
    ) -> Result<Value, BridgeError> {
        let payload = object_payload(options)?;
        let mut request = BridgeEnvelope::request(
            self.config.session_id.clone(),
            "engine-navigation",
            op::API_CALL,
            options.clone(),
        );
        if let Some(value) = payload
            .get("deadlineNs")
            .or_else(|| payload.get("deadline_ns"))
        {
            request.deadline_ns = Some(value.as_u64().ok_or_else(|| {
                BridgeError::invalid("navigation deadlineNs must be an unsigned integer")
            })?);
        }
        if let Some(value) = payload
            .get("cancelToken")
            .or_else(|| payload.get("cancel_token"))
        {
            request.cancel_token = Some(
                value
                    .as_str()
                    .ok_or_else(|| BridgeError::invalid("navigation cancelToken must be a string"))?
                    .to_owned(),
            );
        }
        request.validate()?;
        self.navigation_result(&request, name, payload, engine_request_id)
    }

    /// Parse the wire representation accepted by `app.init` and
    /// `module.load`.  A source is normally UTF-8 text; an optional `bytes`
    /// array keeps the operation usable for binary-safe FFI serializers.
    pub(super) fn load_modules_value(&mut self, value: &Value) -> Result<(), BridgeError> {
        let values = match value {
            Value::Array(values) => values,
            Value::Object(object) => object
                .get("modules")
                .and_then(Value::as_array)
                .ok_or_else(|| BridgeError::invalid("module.load requires modules array"))?,
            _ => return Err(BridgeError::invalid("module.load requires modules array")),
        };
        if values.is_empty() {
            return Err(BridgeError::new(
                BridgeErrorCode::ModuleLoad,
                "module.load requires at least one module",
            ));
        }

        // Validate every declaration before invoking the provider.  This
        // makes malformed batches deterministic and avoids loading a module
        // that follows an unknown ID or digest mismatch.
        let mut pending = Vec::with_capacity(values.len());
        for value in values {
            let object = object_payload(value)?;
            let id = object
                .get("id")
                .or_else(|| object.get("moduleId"))
                .and_then(Value::as_str)
                .ok_or_else(|| {
                    BridgeError::new(BridgeErrorCode::ModuleLoad, "module id is required")
                })?;
            let declaration = self
                .manifest
                .modules
                .iter()
                .find(|module| module.id == id)
                .ok_or_else(|| {
                    BridgeError::new(
                        BridgeErrorCode::ModuleLoad,
                        format!("module {id} is not declared in the manifest"),
                    )
                })?;
            let bytes = if let Some(source) = object.get("source").and_then(Value::as_str) {
                source.as_bytes().to_vec()
            } else if let Some(bytes) = object.get("bytes") {
                serde_json::from_value::<Vec<u8>>(bytes.clone()).map_err(|e| {
                    BridgeError::new(
                        BridgeErrorCode::ModuleLoad,
                        format!("module {id} bytes are invalid: {e}"),
                    )
                })?
            } else {
                return Err(BridgeError::new(
                    BridgeErrorCode::ModuleLoad,
                    format!("module {id} requires source or bytes"),
                ));
            };
            let digest = container_ir::hex_digest(&bytes);
            if digest != declaration.sha256 {
                return Err(BridgeError::new(
                    BridgeErrorCode::ModuleLoad,
                    format!(
                        "module {id} SHA-256 mismatch: expected {}, got {digest}",
                        declaration.sha256
                    ),
                ));
            }
            pending.push((
                id.to_string(),
                declaration.format,
                declaration.sha256.clone(),
                bytes,
            ));
        }

        // Validate the graph before registering factories. CommonJS cycles
        // are evaluated by the shared JS cache; cycles containing ESM remain
        // explicitly unsupported by the current static ESM adapter.
        let mut pending_by_id = BTreeMap::new();
        for (id, format, sha256, bytes) in pending {
            if pending_by_id.contains_key(&id) {
                return Err(BridgeError::new(
                    BridgeErrorCode::ModuleLoad,
                    format!("module {id} is declared more than once in the load batch"),
                ));
            }
            pending_by_id.insert(id, (format, sha256, bytes));
        }
        let load_order = self.module_load_order(&pending_by_id)?;

        let dependency_ids = self
            .manifest
            .modules
            .iter()
            .flat_map(|module| module.dependencies.iter().cloned())
            .collect::<BTreeSet<_>>();
        let entry_id = module_reference_id(&self.manifest.app.entry_module);
        let route_ids = self
            .manifest
            .routes
            .iter()
            .map(|route| module_reference_id(&route.entry_module))
            .collect::<BTreeSet<_>>();
        let component_modules = self.managed_module_ids();
        let worker_prefix = self
            .declared_workers_dir()?
            .map(|dir| format!("module:{dir}/"));
        let mut roots = load_order
            .iter()
            .filter(|id| {
                if worker_prefix
                    .as_deref()
                    .is_some_and(|prefix| id.starts_with(prefix) && id.ends_with(".js"))
                {
                    return false;
                }
                **id == entry_id
                    || route_ids.contains(*id)
                    || component_modules.contains(*id)
                    || !dependency_ids.contains(*id)
            })
            .cloned()
            .collect::<Vec<_>>();

        // Translate and syntax-check every factory before registration, so a
        // malformed later declaration cannot execute a partial application.
        for id in &load_order {
            if let Some(existing) = self.loaded_modules.get(id) {
                if existing.sha256 != pending_by_id[id].1 {
                    return Err(BridgeError::new(
                        BridgeErrorCode::ModuleLoad,
                        format!("module {id} was already loaded with a different digest"),
                    ));
                }
            }
        }
        let mut prepared = Vec::new();
        let mut json_sources = Vec::new();
        for id in load_order {
            let (format, sha256, bytes) = pending_by_id
                .remove(&id)
                .expect("module load order must reference pending modules");
            if self.loaded_modules.contains_key(&id) {
                continue;
            }
            let source = match format {
                ModuleFormat::Json => {
                    let json = std::str::from_utf8(&bytes).map_err(|e| {
                        BridgeError::new(BridgeErrorCode::ModuleLoad, e.to_string())
                    })?;
                    json_sources.push(json.to_owned());
                    format!(
                        "module.exports = JSON.parse({});",
                        serde_json::to_string(json).map_err(|e| BridgeError::new(
                            BridgeErrorCode::ModuleLoad,
                            e.to_string()
                        ))?
                    )
                    .into_bytes()
                }
                ModuleFormat::Esm => self.transpile_esm_module(&bytes, &id)?,
                ModuleFormat::Commonjs => bytes,
            };
            let source = String::from_utf8(source).map_err(|error| {
                BridgeError::new(
                    BridgeErrorCode::ModuleLoad,
                    format!("module {id} is not UTF-8: {error}"),
                )
            })?;
            prepared.push((id, format, sha256, source));
        }
        if !prepared.is_empty() {
            self.call_engine_with_error_code(
                CallTarget::Global {
                    name: "__container_validate_module_sources".into(),
                },
                vec![
                    json!(prepared
                        .iter()
                        .map(|(_, _, _, source)| source)
                        .collect::<Vec<_>>()),
                    json!(json_sources),
                ],
                BridgeErrorCode::ModuleLoad,
            )?;
        }
        if !route_ids.is_empty() {
            let mut route_counts = BTreeMap::<String, usize>::new();
            for route in &self.manifest.routes {
                *route_counts
                    .entry(module_reference_id(&route.entry_module))
                    .or_default() += 1;
            }
            self.call_engine(
                CallTarget::Global {
                    name: "__container_configure_page_modules".into(),
                },
                vec![json!(route_ids), json!(route_counts)],
            )?;
        }
        if !component_modules.is_empty() {
            self.call_engine(
                CallTarget::Global {
                    name: "__container_configure_component_modules".into(),
                },
                vec![json!(component_modules)],
            )?;
        }
        if !self.initialized {
            // Source/graph validation above is side-effect free. From the
            // first factory registration onward, even an interrupted native
            // install must retain every eager-root startup obligation.
            self.pending_initialization_roots
                .extend(roots.iter().cloned());
        }
        for (id, format, sha256, source) in prepared {
            let declaration = self
                .manifest
                .modules
                .iter()
                .find(|module| module.id == id)
                .expect("load order references a declared module");
            let dependencies = declaration.dependencies.clone();
            let module_id = self.register_engine_module(
                &id,
                source.as_bytes(),
                &dependencies,
                format == ModuleFormat::Esm,
            )?;
            self.loaded_modules.insert(
                id,
                LoadedModule {
                    module_id,
                    sha256,
                    format,
                    evaluated: false,
                },
            );
        }
        // App/page/component roots and unreferenced legacy batch roots are
        // eager. A sorted dependency inventory is not the page registration
        // order: explicit page roots follow app.json/manifest route order.
        // A real require may still evaluate a dependency earlier, and the
        // module cache keeps that registration from running twice.
        let mut route_order = BTreeMap::new();
        for (index, route) in self.manifest.routes.iter().enumerate() {
            route_order
                .entry(module_reference_id(&route.entry_module))
                .or_insert(index);
        }
        if !self.initialized {
            roots.extend(self.pending_initialization_roots.iter().cloned());
        }
        let mut unique_roots = BTreeSet::new();
        roots.retain(|id| unique_roots.insert(id.clone()));
        roots.sort_by_key(|id| {
            (
                id != &entry_id,
                route_order.get(id).copied().unwrap_or(usize::MAX),
            )
        });
        for id in roots {
            self.evaluate_engine_module(&id)?;
            self.pending_initialization_roots.remove(&id);
        }
        self.resolve_loaded_page_modules()
    }
}
