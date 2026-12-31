use super::*;

impl Session {
    pub(super) fn set_component_page_visibility(
        &mut self,
        page: PageId,
        visible: bool,
    ) -> Result<(), BridgeError> {
        self.ensure_component_page_reusable(page)?;
        let previous = self.component_visible_pages.insert(page, visible);
        if previous.unwrap_or(false) == visible {
            return Ok(());
        }
        self.animation_bindings.set_visibility(page.0, visible);
        self.animation_playback
            .set_visibility(page.0, visible, self.animation_clock.now())?;
        self.pending_native_animations = None;
        // Consume the transition before user code. The engine separately
        // consumes each occurrence's hook before invoking it, so a thrown
        // hook cannot cause a later render or repeated host event to replay.
        self.dispatch_component_page_lifetime(
            page,
            if visible { "show" } else { "hide" },
            Vec::new(),
        )
    }

    /// Keep the JavaScript `getCurrentPages()` view aligned with the Rust page
    /// stack before invoking a page lifecycle hook.  The engine receives only
    /// registration indices and serializable route/query metadata; page
    /// objects themselves stay inside the isolate so callers retain identity,
    /// `setData`, and page methods without a per-property bridge round trip.
    pub(super) fn sync_current_pages(&mut self) -> Result<(), BridgeError> {
        if self.navigation_layout.enabled {
            return self.sync_current_pages_trusted();
        }
        #[cfg(not(any(feature = "quickjs-native", feature = "v8-native")))]
        {
            Ok(())
        }
        #[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
        {
            let metadata = self
                .app_service
                .pages()
                .iter()
                .map(|page| {
                    let index = self.page_registration_index_for_id(&page.path, page.id);
                    let options = page
                        .query
                        .iter()
                        .map(|(key, value)| (key.clone(), Value::String(value.clone())))
                        .collect::<Map<String, Value>>();
                    json!({
                        "index": index,
                        "instanceId": page.id.0,
                        "route": page.path,
                        "options": Value::Object(options),
                        "data": self.page_initial_data.get(&page.id),
                    })
                })
                .collect::<Vec<_>>();
            let indices = metadata
                .iter()
                .filter_map(|entry| entry.get("index").cloned())
                .collect::<Vec<_>>();
            let snapshots = self.call_engine(
                CallTarget::Global {
                    name: "__container_set_current_pages".into(),
                },
                vec![Value::Array(indices), Value::Array(metadata)],
            )?;
            for snapshot in snapshots
                .iter()
                .filter_map(|value| value.get("created"))
                .filter_map(Value::as_array)
                .flatten()
            {
                let Some(id) = snapshot
                    .get("instanceId")
                    .and_then(Value::as_u64)
                    .map(PageId)
                else {
                    continue;
                };
                if let Some(page) = self.app_service.pages_mut().get_mut(id) {
                    page.data = snapshot.get("data").cloned().unwrap_or_else(|| json!({}));
                    self.page_initial_data.remove(&id);
                }
            }
            Ok(())
        }
    }

    pub(super) fn invoke_app_hook(
        &mut self,
        name: &str,
        args: ValueBatch,
    ) -> Result<Value, BridgeError> {
        if !self.engine_provider_available() || self.loaded_modules.is_empty() {
            return Ok(Value::Null);
        }
        let notification = match name {
            "onShow" => Some("show"),
            "onHide" => Some("hide"),
            _ => None,
        };
        let notification_payload = args.first().cloned().unwrap_or_else(|| json!({}));
        let hook_result = self.call_engine(
            CallTarget::Global {
                name: "__container_invoke_app".into(),
            },
            vec![json!(name), Value::Array(args)],
        );
        // The lifecycle transition already happened. App hook failures do not
        // suppress independently registered app-wide listeners.
        let notification_result = notification
            .map(|kind| self.dispatch_lifecycle_notification(kind, &notification_payload))
            .transpose();
        let values = hook_result?;
        notification_result?;
        Ok(values.into_iter().next().unwrap_or(Value::Null))
    }

    pub(super) fn invoke_page_path_hook(
        &mut self,
        path: &str,
        name: &str,
        args: ValueBatch,
    ) -> Result<Value, BridgeError> {
        let page_id = self
            .app_service
            .pages()
            .iter()
            .rev()
            .find(|page| page.path == path)
            .map(|page| page.id);
        if let Some(page_id) = page_id {
            return self.invoke_page_hook_for_id(page_id, name, args);
        }
        let index = self.page_registration_index(path);
        self.invoke_page_hook(index, name, args)
    }

    #[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
    pub(super) fn event_page_registration_index(&self, value: &Value) -> usize {
        let Some(object) = value.as_object() else {
            return self
                .app_service
                .pages()
                .current()
                .map(|page| self.page_registration_index(&page.path))
                .unwrap_or(0);
        };
        if let Some(index) = object
            .get("pageIndex")
            .or_else(|| object.get("page_index"))
            .and_then(Value::as_u64)
        {
            return index as usize;
        }
        if let Some(page_id) = object
            .get("pageId")
            .or_else(|| object.get("page_id"))
            .and_then(Value::as_u64)
            .map(PageId)
        {
            if let Some((index, _)) = self
                .page_bindings
                .iter()
                .find(|(_, bound)| **bound == page_id)
            {
                return *index;
            }
        }
        self.app_service
            .pages()
            .current()
            .map(|page| self.page_registration_index(&page.path))
            .unwrap_or(0)
    }

    #[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
    pub(super) fn invoke_page_event(
        &mut self,
        index: usize,
        event: Value,
    ) -> Result<Value, BridgeError> {
        self.invoke_page_event_with_error_policy(index, event, EventHandlerErrorPolicy::Report)
    }

    #[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
    pub(super) fn invoke_page_event_with_error_policy(
        &mut self,
        index: usize,
        event: Value,
        error_policy: EventHandlerErrorPolicy,
    ) -> Result<Value, BridgeError> {
        if !self.engine_provider_available() || self.loaded_modules.is_empty() {
            return Ok(Value::Null);
        }
        self.sync_current_pages()?;
        let values = self.call_engine(
            CallTarget::Global {
                name: "__container_invoke_page_event".into(),
            },
            vec![
                json!(index),
                event,
                json!(error_policy == EventHandlerErrorPolicy::Propagate),
            ],
        )?;
        Ok(Value::Array(values))
    }

    /// Live-document input carries the actual receivers captured when that
    /// document was prepared. The native transport validates them before each
    /// listener, including after handler lookup can run application getters.
    /// One event remains one JS task: jobs drain only after the complete native
    /// dispatch, and failure effects are handled by the normal outer turn.
    #[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
    pub(super) fn invoke_browser_receiver_event(
        &mut self,
        page_id: u64,
        expected: &Value,
        event: &Value,
        error_policy: EventHandlerErrorPolicy,
    ) -> Result<Value, BridgeError> {
        self.ensure_engine_execution_healthy()?;
        self.sync_current_pages()?;
        self.ensure_engine_environment_current()?;
        let rethrow = error_policy == EventHandlerErrorPolicy::Propagate;
        let values = match self.config.engine {
            EngineKind::Quickjs => {
                #[cfg(feature = "quickjs-native")]
                {
                    let engine = self.quickjs_engine.as_mut().ok_or_else(|| {
                        BridgeError::new(BridgeErrorCode::Engine, "QuickJS provider unavailable")
                    })?;
                    let result = engine
                        .invoke_receiver_event(page_id, expected, event, rethrow)
                        .map(|value| vec![value])
                        .map_err(|error| error.into_core_error());
                    if engine.is_execution_faulted() {
                        result
                            .map_err(|error| engine_bridge_error(error, BridgeErrorCode::Engine))?
                    } else {
                        let checkpoint = container_core::JsEngine::drain_microtasks(engine);
                        complete_engine_task(result, checkpoint)
                            .map_err(|error| engine_bridge_error(error, BridgeErrorCode::Engine))?
                    }
                }
                #[cfg(not(feature = "quickjs-native"))]
                {
                    let _ = (page_id, expected, event, rethrow);
                    return Err(BridgeError::new(
                        BridgeErrorCode::Engine,
                        "live receiver dispatch requires native QuickJS",
                    ));
                }
            }
            EngineKind::V8 => {
                #[cfg(feature = "v8-native")]
                {
                    let engine = self.v8_engine.as_mut().ok_or_else(|| {
                        BridgeError::new(BridgeErrorCode::Engine, "V8 provider unavailable")
                    })?;
                    let result = engine
                        .invoke_receiver_event(page_id, expected, event, rethrow)
                        .map(|value| vec![value])
                        .map_err(|error| {
                            let code = if error == container_engine_v8::EngineError::Interrupted {
                                container_core::EngineErrorCode::Interrupted
                            } else {
                                container_core::EngineErrorCode::Call
                            };
                            container_core::EngineError::new(code, error.to_string())
                        });
                    let checkpoint = container_core::JsEngine::drain_microtasks(engine);
                    complete_engine_task(result, checkpoint)
                        .map_err(|error| engine_bridge_error(error, BridgeErrorCode::Engine))?
                }
                #[cfg(not(feature = "v8-native"))]
                {
                    let _ = (page_id, expected, event, rethrow);
                    return Err(BridgeError::new(
                        BridgeErrorCode::Engine,
                        "live receiver dispatch requires native V8",
                    ));
                }
            }
        };
        let outcome = values.into_iter().next().ok_or_else(|| {
            BridgeError::new(
                BridgeErrorCode::Engine,
                "receiver dispatch omitted its result",
            )
        })?;
        if outcome.get("version").and_then(Value::as_str) != Some("1.0")
            || !outcome.get("results").is_some_and(Value::is_array)
        {
            return Err(BridgeError::new(
                BridgeErrorCode::Engine,
                "invalid native receiver dispatch outcome",
            ));
        }
        match outcome.get("retired").and_then(Value::as_bool) {
            Some(false) => {
                self.verify_browser_event_receivers(page_id, expected)?;
                Ok(outcome["results"].clone())
            }
            Some(true) => {
                // A real receiver retirement is a hard input boundary, even
                // when a callback directly changed the JS instance registry
                // without queuing a navigation effect. Keep completed writes,
                // but never authorize further input using these old pixels.
                self.invalidate_browser_presentation();
                Err(BridgeError::new(
                    BridgeErrorCode::Cancelled,
                    "browser event receiver retired during dispatch",
                ))
            }
            None => Err(BridgeError::new(
                BridgeErrorCode::Engine,
                "native receiver dispatch omitted its retirement state",
            )),
        }
    }

    pub(super) fn ensure_initialized(&self) -> Result<(), BridgeError> {
        if self.initialized {
            Ok(())
        } else {
            Err(BridgeError::invalid("session must receive app.init first"))
        }
    }

    pub(super) fn handle_lifecycle(
        &mut self,
        request: &BridgeEnvelope,
    ) -> Result<Vec<BridgeEnvelope>, BridgeError> {
        let result = self.handle_lifecycle_transition(request);
        let retirement =
            if self.app_service.lifecycle().state() == container_core::LifecycleState::Destroyed {
                self.retire_lifecycle_notifications()
            } else {
                Ok(())
            };
        match result {
            Err(error) => Err(error),
            Ok(messages) => retirement.map(|()| messages),
        }
    }

    pub(super) fn handle_lifecycle_transition(
        &mut self,
        request: &BridgeEnvelope,
    ) -> Result<Vec<BridgeEnvelope>, BridgeError> {
        self.ensure_initialized()?;
        let event = parse_lifecycle(request.payload.get("event").unwrap_or(&request.payload))?;
        let hide_options = if event == LifecycleEvent::Hide {
            let source = request.payload.get("options").unwrap_or(&request.payload);
            let mut options = Map::new();
            if let Some(reason) = source.get("reason") {
                if !reason.as_u64().is_some_and(|reason| reason <= 3) {
                    return Err(BridgeError::invalid("app hide reason must be 0, 1, 2 or 3"));
                }
                options.insert("reason".into(), reason.clone());
            }
            Value::Object(options)
        } else {
            Value::Null
        };
        if matches!(event, LifecycleEvent::Hide | LifecycleEvent::Unload) {
            self.suspend_host_components();
            let contacts = self.cancel_all_browser_contacts("app-hidden");
            self.invalidate_browser_presentation();
            contacts?;
            let ids = self.touch_contacts.keys().copied().collect::<Vec<_>>();
            self.cancel_touch_ids(&ids, "app-hidden")?;
        }
        if event == LifecycleEvent::Unload {
            self.retire_all_owned_canvases();
            // The old Session is terminal. A known-poisoned View must never
            // execute guest cleanup, but its independent healthy AppService
            // still owns component detached hooks, host calls and onUnload.
            self.retire_faulted_view_authority();
            self.view_execution.borrow_mut().retire_poisoned();
            self.close_host_calls_in_turn()?;
            self.component_visible_pages.clear();
            for page in self.component_pages.keys().copied().collect::<Vec<_>>() {
                self.retire_page_components(page)?;
            }
            self.retire_standalone_view_scopes()?;
        }
        let previous_state = self.app_service.lifecycle().state();
        let state = self
            .app_service
            .dispatch_lifecycle(event)
            .map_err(|e| runtime_error(e, BridgeErrorCode::InvalidRequest))?;
        if self.engine_provider_available() {
            self.sync_engine_capabilities()?;
        }
        // `app.init` owns the one-shot launch callback.  A lifecycle launch
        // received later does not invoke onLaunch a second time; it performs
        // the initial onShow before any page is pushed. Later visibility
        // changes retain callback return values for conformance traces.
        let hook_name = match event {
            LifecycleEvent::Launch => "onLaunch",
            LifecycleEvent::Show => "onShow",
            LifecycleEvent::Hide => "onHide",
            LifecycleEvent::Unload => "onUnload",
        };
        // WeChat supplies launch/show options as the first callback argument.
        // Initial launch/show share normalized session launch options. Resume
        // can supply updated options in its envelope. Hide carries the fixed
        // optional reason enum; unload has no documented options argument.
        let hook_args = if event == LifecycleEvent::Launch {
            vec![self.launch_options.clone()]
        } else if event == LifecycleEvent::Show {
            vec![request
                .payload
                .get("options")
                .or_else(|| request.payload.get("launchOptions"))
                .cloned()
                .unwrap_or_else(|| self.launch_options.clone())]
        } else if event == LifecycleEvent::Hide {
            vec![hide_options]
        } else {
            Vec::new()
        };
        let duplicate_visibility =
            matches!(event, LifecycleEvent::Show | LifecycleEvent::Hide) && previous_state == state;
        let hook_result =
            if duplicate_visibility || event == LifecycleEvent::Launch && self.app_launch_invoked {
                Ok(Value::Null)
            } else {
                self.invoke_app_hook(hook_name, hook_args.clone())
            };
        // Launch enters Active. Its first foreground callback belongs here,
        // before the host pushes a page; a later redundant Show cannot move
        // App.onShow behind Page.onLoad/onShow or invoke it twice.
        let initial_show = if event == LifecycleEvent::Launch {
            self.invoke_app_hook("onShow", hook_args)
        } else {
            Ok(Value::Null)
        };
        // App foreground/background visibility affects only the page at the
        // top of the stack. Cached tabs and covered pages remain hidden.
        // App resumes before its currently visible Page. Navigation already
        // handles covered/cached pages, so only a genuine foreground change
        // invokes this page's callback. That hook also owns the matching
        // component pageLifetimes notification and consumes it exactly once.
        let visibility_result = if matches!(event, LifecycleEvent::Show | LifecycleEvent::Hide)
            && !duplicate_visibility
        {
            if let Some(page) = self.app_service.pages().current().map(|page| page.id) {
                let page_result = self.invoke_page_hook_for_id(page, hook_name, Vec::new());
                // The application transition is already committed even if
                // Page.onHide throws before its usual component notification.
                let component_result =
                    self.set_component_page_visibility(page, event == LifecycleEvent::Show);
                page_result.map(|_| ()).and(component_result)
            } else {
                Ok(())
            }
        } else {
            Ok(())
        };
        if self.manifest.is_game() && self.engine_provider_available() && !duplicate_visibility {
            let game_event = match event {
                LifecycleEvent::Launch | LifecycleEvent::Show => Some("show"),
                LifecycleEvent::Hide => Some("hide"),
                LifecycleEvent::Unload => None,
            };
            if let Some(event_type) = game_event {
                let options = if event_type == "show" {
                    request
                        .payload
                        .get("options")
                        .or_else(|| request.payload.get("launchOptions"))
                        .cloned()
                        .unwrap_or_else(|| self.launch_options.clone())
                } else {
                    Value::Null
                };
                self.call_engine(
                    CallTarget::Global {
                        name: "__container_dispatch_game_event".into(),
                    },
                    vec![json!({"type": event_type, "options": options})],
                )?;
            }
        }
        // The core foreground/background transition was committed before
        // App user code. A thrown hook must not leave components with the
        // opposite visibility; return the original hook error afterwards.
        let hook_result = hook_result?;
        let initial_show = initial_show?;
        visibility_result?;
        if event == LifecycleEvent::Launch {
            self.app_launch_invoked = true;
        }
        let mut hooks = serde_json::Map::from_iter([(hook_name.into(), hook_result)]);
        if event == LifecycleEvent::Launch {
            hooks.insert("onShow".into(), initial_show);
        }
        let payload = json!({
            "ok": true,
            "event": event,
            "state": state,
            "sequence": self.app_service.lifecycle().sequence(),
            "hooks": hooks,
            "duplicateVisibility": duplicate_visibility,
        });
        let mut messages = vec![
            self.response(request, payload),
            self.diagnostic(
                request,
                "info",
                "lifecycle",
                json!({"event": event, "state": state, "hook": hook_name}),
            ),
        ];
        self.append_engine_effects(&mut messages)?;
        Ok(messages)
    }

    pub(super) fn handle_page_push(
        &mut self,
        request: &BridgeEnvelope,
    ) -> Result<Vec<BridgeEnvelope>, BridgeError> {
        self.ensure_initialized()?;
        self.validate_navigation_liveness(request)?;
        let payload = object_payload(&request.payload)?.clone();
        if self.navigation_layout.enabled && !self.app_service.pages().is_empty() {
            return self.handle_navigation_api(request, "wx.navigateTo", &payload);
        }
        let prepared = self.prepare_route_transaction(
            "wx.navigateTo",
            &payload,
            route_transaction::RouteOrigin::NativePush,
        )?;
        let mut messages = self.finish_route_transaction(prepared, |session, payload| {
            let mut request = request.clone();
            request.payload = Value::Object(payload.clone());
            session.validate_navigation_liveness(&request)?;
            session.handle_page_push_in_route(&request)
        })?;
        self.append_engine_effects(&mut messages)?;
        Ok(messages)
    }

    pub(super) fn handle_page_push_in_route(
        &mut self,
        request: &BridgeEnvelope,
    ) -> Result<Vec<BridgeEnvelope>, BridgeError> {
        self.ensure_initialized()?;
        if self.navigation_layout.enabled && !self.app_service.pages().is_empty() {
            let payload = object_payload(&request.payload)?.clone();
            return self.handle_navigation_api(request, "wx.navigateTo", &payload);
        }
        let payload = object_payload(&request.payload)?;
        let path = payload
            .get("path")
            .and_then(Value::as_str)
            .ok_or_else(|| BridgeError::invalid("page.push requires path"))?;
        validate_page_input(path, payload)?;
        let initial_data = payload.get("data").cloned();
        let previous = self.app_service.pages().current().cloned();
        let previous_on_hide = previous
            .as_ref()
            .map(|page| self.invoke_page_hook_for_id(page.id, "onHide", Vec::new()))
            .transpose()?;
        let id = self
            .app_service
            .push_page(path)
            .map_err(|e| runtime_error(e, BridgeErrorCode::InvalidRequest))?;
        self.bind_page_registration(path, id);
        set_query(&mut self.app_service, id, payload.get("query"))?;
        if let Some(data) = initial_data {
            self.page_initial_data.insert(id, data.clone());
            if let Some(page) = self.app_service.pages_mut().get_mut(id) {
                page.data = data;
            }
        }
        let query = self.page_query_value(id);
        let hooks = json!({
            "previousOnHide": previous_on_hide.unwrap_or(Value::Null),
            "onLoad": self.invoke_page_hook_for_id(id, "onLoad", vec![query])?,
            "onShow": self.invoke_page_hook_for_id(id, "onShow", Vec::new())?,
            // The first ready notification is emitted after the page has
            // entered the visible stack. Keeping it in the same hook batch
            // preserves lifecycle order without a per-callback bridge turn.
            "onReady": self.invoke_page_hook_for_id(id, "onReady", Vec::new())?,
        });
        self.view.invalidate_template();
        let messages = vec![
            self.response(
                request,
                with_page_hooks(page_payload(&self.app_service, id, true)?, hooks)?,
            ),
            self.diagnostic(
                request,
                "info",
                "page pushed",
                json!({"pageId": id.0, "path": path}),
            ),
        ];
        Ok(messages)
    }

    pub(super) fn handle_page_replace(
        &mut self,
        request: &BridgeEnvelope,
    ) -> Result<Vec<BridgeEnvelope>, BridgeError> {
        self.ensure_initialized()?;
        self.validate_navigation_liveness(request)?;
        let payload = object_payload(&request.payload)?.clone();
        if self.navigation_layout.enabled {
            return self.handle_navigation_api(request, "wx.redirectTo", &payload);
        }
        let prepared = self.prepare_route_transaction(
            "wx.redirectTo",
            &payload,
            route_transaction::RouteOrigin::NativeReplace,
        )?;
        let mut messages = self.finish_route_transaction(prepared, |session, payload| {
            let mut request = request.clone();
            request.payload = Value::Object(payload.clone());
            session.validate_navigation_liveness(&request)?;
            session.handle_page_replace_in_route(&request)
        })?;
        self.append_engine_effects(&mut messages)?;
        Ok(messages)
    }

    pub(super) fn handle_page_replace_in_route(
        &mut self,
        request: &BridgeEnvelope,
    ) -> Result<Vec<BridgeEnvelope>, BridgeError> {
        self.ensure_initialized()?;
        if self.navigation_layout.enabled {
            let payload = object_payload(&request.payload)?.clone();
            return self.handle_navigation_api(request, "wx.redirectTo", &payload);
        }
        let payload = object_payload(&request.payload)?;
        let path = payload
            .get("path")
            .and_then(Value::as_str)
            .ok_or_else(|| BridgeError::invalid("page.replace requires path"))?;
        validate_page_input(path, payload)?;
        let initial_data = payload.get("data").cloned();
        let previous = self.app_service.pages().current().cloned();
        let previous_on_unload = previous
            .as_ref()
            .map(|page| self.invoke_page_hook_for_id(page.id, "onUnload", Vec::new()))
            .transpose()?;
        let id = self
            .app_service
            .replace_page(path)
            .map_err(|e| runtime_error(e, BridgeErrorCode::InvalidRequest))?;
        // A replaced page is disposed before its replacement is exposed.  Do
        // not leave the old registration id addressable by delayed events or
        // setData effects after its onUnload hook has run.
        if let Some(previous) = previous {
            self.unbind_page(previous.id)?;
        }
        self.bind_page_registration(path, id);
        set_query(&mut self.app_service, id, payload.get("query"))?;
        if let Some(data) = initial_data {
            self.page_initial_data.insert(id, data.clone());
            if let Some(page) = self.app_service.pages_mut().get_mut(id) {
                page.data = data;
            }
        }
        self.flush_unload_notifications()?;
        let query = self.page_query_value(id);
        let hooks = json!({
            "previousOnUnload": previous_on_unload.unwrap_or(Value::Null),
            "onLoad": self.invoke_page_hook_for_id(id, "onLoad", vec![query])?,
            "onShow": self.invoke_page_hook_for_id(id, "onShow", Vec::new())?,
            "onReady": self.invoke_page_hook_for_id(id, "onReady", Vec::new())?,
        });
        self.view.invalidate_template();
        let messages = vec![
            self.response(
                request,
                with_page_hooks(page_payload(&self.app_service, id, true)?, hooks)?,
            ),
            self.diagnostic(
                request,
                "info",
                "page replaced",
                json!({"pageId": id.0, "path": path}),
            ),
        ];
        Ok(messages)
    }

    pub(super) fn handle_page_pop(
        &mut self,
        request: &BridgeEnvelope,
    ) -> Result<Vec<BridgeEnvelope>, BridgeError> {
        self.ensure_initialized()?;
        self.validate_navigation_liveness(request)?;
        let payload = object_payload(&request.payload)?.clone();
        if self.navigation_layout.enabled {
            return self.handle_navigation_api(request, "wx.navigateBack", &payload);
        }
        // A private final-page clear has no resulting route. Keep its legacy
        // unload/response contract without publishing a fabricated AppRoute.
        if self.app_service.pages().len() <= 1 {
            let mut messages = self.with_route_notifications(|session| {
                session.validate_navigation_liveness(request)?;
                session.handle_page_pop_in_route(request)
            })?;
            self.append_engine_effects(&mut messages)?;
            return Ok(messages);
        }
        let prepared = self.prepare_route_transaction(
            "wx.navigateBack",
            &payload,
            route_transaction::RouteOrigin::NativePop,
        )?;
        let mut messages = self.finish_route_transaction(prepared, |session, payload| {
            let mut request = request.clone();
            request.payload = Value::Object(payload.clone());
            session.validate_navigation_liveness(&request)?;
            session.handle_page_pop_in_route(&request)
        })?;
        self.append_engine_effects(&mut messages)?;
        Ok(messages)
    }

    pub(super) fn handle_page_pop_in_route(
        &mut self,
        request: &BridgeEnvelope,
    ) -> Result<Vec<BridgeEnvelope>, BridgeError> {
        self.ensure_initialized()?;
        if self.navigation_layout.enabled {
            let payload = object_payload(&request.payload)?.clone();
            return self.handle_navigation_api(request, "wx.navigateBack", &payload);
        }
        if let Some(page) = self.app_service.pages().current().map(|page| page.id) {
            self.cancel_touches_for_page(page, "page-popped")?;
        }
        let page = self.app_service.pages().current().cloned().ok_or_else(|| {
            runtime_error(RuntimeError::NoCurrentPage, BridgeErrorCode::InvalidRequest)
        })?;
        let page_index = self.page_registration_index_for_id(&page.path, page.id);
        let on_unload =
            self.invoke_page_hook_for_id_with_index(page.id, page_index, "onUnload", Vec::new())?;
        self.app_service
            .pop_page()
            .map_err(|e| runtime_error(e, BridgeErrorCode::InvalidRequest))?;
        self.unbind_page(page.id)?;
        self.flush_unload_notifications()?;
        let on_show = self
            .app_service
            .pages()
            .current()
            .cloned()
            .map(|current| self.invoke_page_path_hook(&current.path, "onShow", Vec::new()))
            .transpose()?
            .unwrap_or(Value::Null);
        self.view.invalidate_template();
        let messages = vec![
        self.response(
            request,
            json!({"ok": true, "page": page, "hooks": {"onUnload": on_unload, "onShow": on_show}}),
        ),
        self.diagnostic(
            request,
            "info",
            "page popped",
            json!({"pageId": page.id.0, "path": page.path}),
        ),
    ];
        Ok(messages)
    }

    pub(super) fn handle_data_patch(
        &mut self,
        request: &BridgeEnvelope,
    ) -> Result<Vec<BridgeEnvelope>, BridgeError> {
        self.ensure_initialized()?;
        let payload = object_payload(&request.payload)?;
        let page_id = parse_page_id(payload.get("pageId").or_else(|| payload.get("page_id")))?;
        let patches_value = payload
            .get("patches")
            .ok_or_else(|| BridgeError::invalid("data.patch.batch requires patches"))?;
        let patches = Vec::<DataPatch>::deserialize(patches_value)
            .map_err(|e| BridgeError::invalid(format!("invalid patches: {e}")))?;
        if self.app_service.pages().get(page_id).is_none() {
            return Err(BridgeError::invalid(format!("unknown page {}", page_id.0)));
        }
        let normalized = patches
            .iter()
            .map(|patch| {
                let tokens = patch.path_tokens().ok_or_else(|| {
                    BridgeError::invalid(format!("invalid data path: {}", patch.path))
                })?;
                Ok(json!([
                    tokens,
                    patch.op == container_core::DataPatchOp::Delete,
                    patch.value
                ]))
            })
            .collect::<Result<Vec<_>, BridgeError>>()?;
        let animation_write = self.prepare_animation_host_write(page_id, &patches)?;
        let mutation = (|| -> Result<_, BridgeError> {
            // Host-originated mutations and JS setData share one ordered batch
            // boundary. Mirror the batch inside the isolate before publishing it
            // to Rust/View; otherwise the next handler reads stale this.data and
            // can overwrite the host's accepted changes. This mirror deliberately
            // bypasses setData, observers and effects, avoiding an echo loop.
            if self.engine_provider_available() && !self.loaded_modules.is_empty() {
                self.sync_current_pages()?;
                let mirrored = self.call_engine(
                    CallTarget::Global {
                        name: "__container_apply_page_data_batch".into(),
                    },
                    vec![json!(page_id.0), Value::Array(normalized)],
                )?;
                if mirrored.first() != Some(&Value::Bool(true)) {
                    return Err(BridgeError::new(
                        BridgeErrorCode::Engine,
                        format!(
                            "page {} has no JavaScript instance for data synchronization",
                            page_id.0
                        ),
                    ));
                }
            }
            let batch = DataPatchBatch { page_id, patches };
            let changed = self
                .app_service
                .apply_data_patch_batch(&batch)
                .map_err(|e| runtime_error(e, BridgeErrorCode::InvalidRequest))?;
            Ok((changed, batch))
        })();
        let (changed, batch) = match mutation {
            Ok(value) => {
                self.finish_animation_host_write(animation_write, true)?;
                value
            }
            Err(error) => {
                self.finish_animation_host_write(animation_write, false)?;
                return Err(error);
            }
        };
        let patch_count = batch.patches.len();
        self.view.record_owned_patches(batch.patches);
        Ok(vec![self.response(request, json!({"ok": true, "pageId": page_id.0, "changed": changed, "revision": self.view.revision})), self.diagnostic(request, "debug", "data patch batch applied", json!({"pageId": page_id.0, "patches": patch_count, "changed": changed}))])
    }

    // Test the current committed path, not caller-supplied flags. A disabled
    // button can contain nested label nodes or become disabled during a press.
    fn disabled_activation(&self, value: &Value) -> bool {
        if !matches!(
            value.get("type").and_then(Value::as_str),
            Some("tap" | "longpress" | "confirm")
        ) {
            return false;
        }
        let Some(id) = value.get("target").and_then(Value::as_str) else {
            return false;
        };
        self.skia_backend
            .renderer
            .last_frame()
            .and_then(|frame| find_render_path(&frame.root, id))
            .is_some_and(|path| {
                path.iter().any(|node| {
                    node.tag.as_deref() == Some("button")
                        && node
                            .attributes
                            .get("disabled")
                            .is_some_and(|v| !matches!(v.as_str(), "false" | "0"))
                })
            })
    }

    pub(super) fn handle_event_batch(
        &mut self,
        request: &BridgeEnvelope,
    ) -> Result<Vec<BridgeEnvelope>, BridgeError> {
        self.ensure_initialized()?;
        if self.browser_route_active() {
            return Err(BridgeError::new(
                BridgeErrorCode::UnsupportedCapability,
                "DOM input requires a versioned browser View event batch",
            ));
        }
        if !self.is_current_frame_presented() {
            return Err(BridgeError::new(
                BridgeErrorCode::Cancelled,
                "input awaits current frame presentation",
            ));
        }

        let event_values = match &request.payload {
            Value::Array(values) => values.clone(),
            Value::Object(map) => map
                .get("events")
                .and_then(Value::as_array)
                .cloned()
                .ok_or_else(|| {
                    BridgeError::invalid("event.batch payload must be an array or {events}")
                })?,
            _ => {
                return Err(BridgeError::invalid(
                    "event.batch payload must be an array or {events}",
                ));
            }
        };
        let mut event_count = 0usize;
        let mut dispatches = Vec::new();
        let mut hook_results: Vec<Value> = Vec::new();
        for value in event_values {
            let Some(ResolvedTouchInput {
                value,
                captured,
                slider,
            }) = self.resolve_touch_input(value)?
            else {
                continue;
            };
            if self.is_host_slider_notification(&value) || self.disabled_activation(&value) {
                continue;
            }
            let Some(value) = self.prepare_text_input(value) else {
                continue;
            };
            let control_page = self.current_page_id();
            let pending_checkbox = if slider.is_none()
                && value.get("type").and_then(Value::as_str) == Some("tap")
            {
                value
                    .get("target")
                    .and_then(Value::as_str)
                    .and_then(|target| self.preview_render_checkbox(target))
            } else {
                None
            };
            let (event, event_dispatches, hook_result) =
                self.dispatch_view_event(value.clone(), captured.as_deref())?;
            self.accept_text_input(control_page, &event);
            if event.event_type == "tap" {
                self.maybe_authorize_phone_tap(&event.target)?;
            }
            let slider_event = if let Some(action) = slider {
                action.notification(self, &event, hook_result.as_ref())
            } else {
                self.apply_scroll_default(
                    &value,
                    &event,
                    &event_dispatches,
                    hook_result.as_ref(),
                    captured.as_deref(),
                )?;
                None
            };
            event_count += 1;
            dispatches.extend(event_dispatches);
            if let Some(result) = hook_result {
                hook_results.push(result);
            }
            if let Some(value) = slider_event {
                let (_, route, result) = self.dispatch_view_event(value, captured.as_deref())?;
                event_count += 1;
                dispatches.extend(route);
                if let Some(result) = result {
                    hook_results.push(result);
                }
            }
            if let Some(change) = pending_checkbox {
                if self.current_page_id() == control_page {
                    let change_value = json!({
                        "type": "change",
                        "target": change.group_id,
                        "detail": {"value": change.values},
                        "bubbles": true
                    });
                    if let Ok((_, change_dispatches, change_hook)) =
                        self.dispatch_view_event(change_value, None)
                    {
                        self.commit_checkbox(control_page, &change);
                        event_count += 1;
                        dispatches.extend(change_dispatches);
                        if let Some(result) = change_hook {
                            hook_results.push(result);
                        }
                    }
                }
            }
        }
        self.view.record_event_batch(event_count);
        let mut messages = vec![
            self.response(
                request,
                json!({"ok": true, "events": event_count, "dispatches": dispatches, "hooks": hook_results, "revision": self.view.revision}),
            ),
            self.diagnostic(
                request,
                "debug",
                "event batch consumed",
                json!({"events": event_count}),
            ),
        ];
        self.append_scroll_notifications(&mut messages);
        self.append_engine_effects(&mut messages)?;
        Ok(messages)
    }
}
