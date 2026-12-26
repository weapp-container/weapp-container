use super::*;

impl Session {
    pub(super) fn navigation_result_prepared(
        &mut self,
        request: &BridgeEnvelope,
        name: &str,
        engine_request_id: Option<u64>,
        prepared: route_transaction::PreparedRoute,
    ) -> Result<Value, BridgeError> {
        self.finish_route_transaction(prepared, |session, payload| {
            session.navigation_result_in_route(request, name, payload, engine_request_id)
        })
    }

    pub(super) fn navigation_result_in_route(
        &mut self,
        request: &BridgeEnvelope,
        name: &str,
        payload: &Map<String, Value>,
        engine_request_id: Option<u64>,
    ) -> Result<Value, BridgeError> {
        self.validate_navigation_admission(request, name)?;
        let result = self.perform_navigation(request, name, payload, engine_request_id)?;
        self.sync_current_pages()?;
        // Host-only chrome changes must not reevaluate stateful View scripts.
        if !matches!(
            name,
            "wx.setNavigationBarTitle" | "wx.setNavigationBarColor"
        ) {
            self.view.invalidate_template();
        }
        Ok(result)
    }

    // Shared admission must run before a guest before-route callback and be
    // rechecked immediately before committing a prepared/deferred operation.
    pub(super) fn validate_navigation_admission(
        &self,
        request: &BridgeEnvelope,
        name: &str,
    ) -> Result<(), BridgeError> {
        if self.effective_capability(name) == CapabilitySupport::Unsupported {
            return Err(BridgeError::new(
                BridgeErrorCode::UnsupportedCapability,
                format!("{name} is unsupported on this session"),
            ));
        }
        self.validate_navigation_liveness(request)
    }

    pub(super) fn validate_navigation_liveness(
        &self,
        request: &BridgeEnvelope,
    ) -> Result<(), BridgeError> {
        if request.deadline_ns.is_some_and(deadline_expired) {
            return Err(BridgeError::new(
                BridgeErrorCode::Timeout,
                "navigation request deadline has expired",
            ));
        }
        if let Some(token) = request.cancel_token.as_deref() {
            if self.is_cancelled(token) {
                return Err(BridgeError::new(
                    BridgeErrorCode::Cancelled,
                    format!("navigation request cancelled by token {token}"),
                ));
            }
        }
        Ok(())
    }

    pub(super) fn perform_navigation(
        &mut self,
        request: &BridgeEnvelope,
        name: &str,
        payload: &Map<String, Value>,
        engine_request_id: Option<u64>,
    ) -> Result<Value, BridgeError> {
        let raw_path = payload
            .get("url")
            .or_else(|| payload.get("path"))
            .and_then(Value::as_str)
            .map(str::to_owned);
        let (path, query_value) = navigation_target(
            &self.manifest,
            name,
            raw_path.as_deref(),
            payload.get("query"),
        )?;
        let query = Some(&query_value);
        let (page_id, action) = match name {
            "wx.navigateTo" => {
                let path =
                    path.ok_or_else(|| BridgeError::invalid("wx.navigateTo requires url"))?;
                if let Some(previous) = self.app_service.pages().current().cloned() {
                    self.invoke_page_hook_for_id(previous.id, "onHide", Vec::new())?;
                }
                let id = self
                    .app_service
                    .push_page(path.clone())
                    .map_err(|e| runtime_error(e, BridgeErrorCode::InvalidRequest))?;
                self.bind_page_registration(&path, id);
                set_query(&mut self.app_service, id, query)?;
                if matches!(request.op.as_str(), op::PAGE_PUSH | op::PAGE_REPLACE) {
                    if let Some(data) = payload.get("data") {
                        self.page_initial_data.insert(id, data.clone());
                        if let Some(page) = self.app_service.pages_mut().get_mut(id) {
                            page.data = data.clone();
                        }
                    }
                }
                self.commit_navigation_geometry()?;
                self.bind_navigation_event_channel(engine_request_id, id)?;
                let query_value = self.page_query_value(id);
                self.invoke_page_hook_for_id(id, "onLoad", vec![query_value])?;
                self.invoke_page_hook_for_id(id, "onShow", Vec::new())?;
                self.invoke_page_hook_for_id(id, "onReady", Vec::new())?;
                (id, "navigateTo")
            }
            "wx.redirectTo" => {
                let path =
                    path.ok_or_else(|| BridgeError::invalid("wx.redirectTo requires url"))?;
                if let Some(previous) = self.app_service.pages().current().cloned() {
                    self.invoke_page_hook_for_id(previous.id, "onUnload", Vec::new())?;
                }
                let old = self.app_service.pages().current().map(|page| page.id);
                let id = self
                    .app_service
                    .replace_page(path.clone())
                    .map_err(|e| runtime_error(e, BridgeErrorCode::InvalidRequest))?;
                if let Some(old) = old {
                    self.unbind_page(old)?;
                }
                self.bind_page_registration(&path, id);
                set_query(&mut self.app_service, id, query)?;
                if matches!(request.op.as_str(), op::PAGE_PUSH | op::PAGE_REPLACE) {
                    if let Some(data) = payload.get("data") {
                        self.page_initial_data.insert(id, data.clone());
                        if let Some(page) = self.app_service.pages_mut().get_mut(id) {
                            page.data = data.clone();
                        }
                    }
                }
                self.commit_navigation_geometry()?;
                let query_value = self.page_query_value(id);
                self.invoke_page_hook_for_id(id, "onLoad", vec![query_value])?;
                self.invoke_page_hook_for_id(id, "onShow", Vec::new())?;
                self.invoke_page_hook_for_id(id, "onReady", Vec::new())?;
                (id, "redirectTo")
            }
            "wx.reLaunch" => {
                let path =
                    path.ok_or_else(|| BridgeError::invalid(format!("{name} requires url")))?;
                self.unload_all_pages()?;
                let id = self
                    .app_service
                    .push_page(path.clone())
                    .map_err(|e| runtime_error(e, BridgeErrorCode::InvalidRequest))?;
                self.bind_page_registration(&path, id);
                set_query(&mut self.app_service, id, query)?;
                self.commit_navigation_geometry()?;
                let query_value = self.page_query_value(id);
                self.invoke_page_hook_for_id(id, "onLoad", vec![query_value])?;
                self.invoke_page_hook_for_id(id, "onShow", Vec::new())?;
                self.invoke_page_hook_for_id(id, "onReady", Vec::new())?;
                (id, "reLaunch")
            }
            "wx.switchTab" => {
                let path = path.ok_or_else(|| BridgeError::invalid("wx.switchTab requires url"))?;
                let (id, hooks) = self.switch_tab_page(&path, query)?;
                return Ok(json!({
                    "ok": true,
                    "name": name,
                    "support": self.effective_capability(name),
                    "errMsg": "switchTab:ok",
                    "pageId": id.0,
                    "page": self.app_service.pages().get(id),
                    "stackDepth": self.app_service.pages().len(),
                    "hooks": hooks,
                }));
            }
            "wx.navigateBack" => {
                let delta = payload
                    .get("delta")
                    .and_then(Value::as_u64)
                    .unwrap_or(1)
                    .max(1);
                let atomic = self.navigation_layout.committing;
                if atomic {
                    let departing = self
                        .app_service
                        .pages()
                        .iter()
                        .rev()
                        .take(
                            delta.min(self.app_service.pages().len().saturating_sub(1) as u64)
                                as usize,
                        )
                        .map(|page| page.id)
                        .collect::<Vec<_>>();
                    for page in departing {
                        self.invoke_page_hook_for_id(page, "onUnload", Vec::new())?;
                    }
                }
                let mut popped = Vec::new();
                for _ in 0..delta {
                    if self.app_service.pages().len() <= 1 {
                        break;
                    }
                    if let Some(page) = self.app_service.pages().current().map(|page| page.id) {
                        self.cancel_touches_for_page(page, "page-popped")?;
                    }
                    let page = self.app_service.pages().current().cloned().ok_or_else(|| {
                        runtime_error(RuntimeError::NoCurrentPage, BridgeErrorCode::InvalidRequest)
                    })?;
                    let page_index = self.page_registration_index_for_id(&page.path, page.id);
                    if !atomic {
                        self.invoke_page_hook_for_id_with_index(
                            page.id,
                            page_index,
                            "onUnload",
                            Vec::new(),
                        )?;
                    }
                    self.app_service
                        .pop_page()
                        .map_err(|e| runtime_error(e, BridgeErrorCode::InvalidRequest))?;
                    self.unbind_page(page.id)?;
                    popped.push(page);
                }
                let id = self
                    .app_service
                    .pages()
                    .current()
                    .ok_or(RuntimeError::NoCurrentPage)
                    .map_err(|e| runtime_error(e, BridgeErrorCode::InvalidRequest))?
                    .id;
                self.commit_navigation_geometry()?;
                if let Some(current) = self.app_service.pages().current().cloned() {
                    self.invoke_page_path_hook(&current.path, "onShow", Vec::new())?;
                }
                return Ok(json!({
                    "ok": true,
                    "name": name,
                    "support": self.effective_capability(name),
                    "errMsg": "navigateBack:ok",
                    "delta": popped.len(),
                    "pageId": id.0,
                    "stackDepth": self.app_service.pages().len(),
                }));
            }
            "wx.preloadPage" => {
                let path =
                    path.ok_or_else(|| BridgeError::invalid("wx.preloadPage requires url"))?;
                let route_exists = self.manifest.routes.iter().any(|route| route.path == path);
                if !route_exists {
                    return Err(BridgeError::invalid(format!("unknown route {path}")));
                }
                let id = self
                    .app_service
                    .pages()
                    .current()
                    .map(|page| page.id)
                    .unwrap_or(PageId(0));
                (id, "preloadPage")
            }
            "wx.setNavigationBarTitle" => {
                let title = payload
                    .get("title")
                    .and_then(Value::as_str)
                    .ok_or_else(|| {
                        BridgeError::invalid("wx.setNavigationBarTitle requires title")
                    })?;
                let id = self
                    .app_service
                    .pages()
                    .current()
                    .map(|page| page.id)
                    .ok_or_else(|| {
                        runtime_error(RuntimeError::NoCurrentPage, BridgeErrorCode::InvalidRequest)
                    })?;
                let context = ProviderContext {
                    session_id: self.config.session_id.clone(),
                    host: self.config.host.clone(),
                    now_ns: unix_now_ns(),
                    deadline_ns: request.deadline_ns,
                    cancel_token: request.cancel_token.clone(),
                    cancelled: request
                        .cancel_token
                        .as_deref()
                        .is_some_and(|token| self.is_cancelled(token)),
                };
                self.provider
                    .set_navigation_bar_title(title, &context)
                    .map_err(provider_bridge_error)?;
                self.app_service
                    .set_navigation_bar_title(id, title)
                    .map_err(|error| runtime_error(error, BridgeErrorCode::InvalidRequest))?;
                (id, "setNavigationBarTitle")
            }
            "wx.setNavigationBarColor" => {
                let front = payload
                    .get("frontColor")
                    .and_then(Value::as_str)
                    .filter(|value| matches!(*value, "#ffffff" | "#000000"))
                    .ok_or_else(|| BridgeError::invalid("frontColor must be #ffffff or #000000"))?;
                let background = payload
                    .get("backgroundColor")
                    .and_then(Value::as_str)
                    .filter(|value| {
                        value.len() == 7
                            && value.starts_with('#')
                            && value[1..].bytes().all(|b| b.is_ascii_hexdigit())
                    })
                    .ok_or_else(|| BridgeError::invalid("backgroundColor must be #RRGGBB"))?;
                let id = self
                    .app_service
                    .pages()
                    .current()
                    .ok_or_else(|| BridgeError::invalid("no current page"))?
                    .id;
                let context = ProviderContext {
                    session_id: self.config.session_id.clone(),
                    host: self.config.host.clone(),
                    now_ns: unix_now_ns(),
                    deadline_ns: request.deadline_ns,
                    cancel_token: request.cancel_token.clone(),
                    cancelled: request
                        .cancel_token
                        .as_deref()
                        .is_some_and(|token| self.is_cancelled(token)),
                };
                self.provider
                    .call(name, payload, &context)
                    .map_err(provider_bridge_error)?;
                self.app_service
                    .pages_mut()
                    .set_navigation_bar_color(
                        id,
                        container_core::NavigationBarColor {
                            front_color: front.to_owned(),
                            background_color: background.to_owned(),
                        },
                    )
                    .map_err(|error| BridgeError::invalid(error.to_string()))?;
                (id, "setNavigationBarColor")
            }
            _ => {
                return Err(BridgeError::invalid(format!(
                    "unsupported navigation API {name}"
                )));
            }
        };
        if name == "wx.setNavigationBarColor" {
            // Preserve the provider API response envelope used before chrome
            // became page-instance state, including result.errMsg.
            return Ok(
                json!({"ok":true,"name":name,"support":self.effective_capability(name),
                "provider":self.provider.name(),"result":{"errMsg":"setNavigationBarColor:ok"}}),
            );
        }
        let page = self.app_service.pages().get(page_id).cloned();
        Ok(json!({
            "ok": true,
            "name": name,
            "support": self.effective_capability(name),
            "errMsg": format!("{action}:ok"),
            "pageId": page_id.0,
            "page": page,
            "stackDepth": self.app_service.pages().len(),
        }))
    }

    pub(super) fn handle_storage_api(
        &mut self,
        request: &BridgeEnvelope,
        name: &str,
        payload: &Map<String, Value>,
    ) -> Result<Vec<BridgeEnvelope>, BridgeError> {
        self.reconcile_engine_storage()?;
        if matches!(name, "wx.batchGetStorage" | "wx.batchGetStorageSync") {
            let response = batch_get_storage_response(
                self.app_service.storage(),
                name,
                self.effective_capability(name),
                payload,
            )?;
            return Ok(vec![self.response(request, response)]);
        }
        let is_sync = name.ends_with("Sync");
        let is_set = matches!(name, "wx.setStorage" | "wx.setStorageSync");
        let is_get = matches!(name, "wx.getStorage" | "wx.getStorageSync");
        let is_info = matches!(name, "wx.getStorageInfo" | "wx.getStorageInfoSync");
        let is_remove = matches!(name, "wx.removeStorage" | "wx.removeStorageSync");
        let is_clear = matches!(name, "wx.clearStorage" | "wx.clearStorageSync");
        if matches!(name, "wx.setStorage" | "wx.getStorage") {
            match payload.get("encrypt") {
                Some(Value::Bool(true)) => {
                    return Err(BridgeError::new(
                        BridgeErrorCode::UnsupportedCapability,
                        "encrypted storage is not implemented",
                    ));
                }
                Some(Value::Bool(false)) | None => {}
                _ => return Err(BridgeError::invalid("storage encrypt must be a boolean")),
            }
        }
        if matches!(name, "wx.batchSetStorage" | "wx.batchSetStorageSync") {
            let entries = payload
                .get("kvList")
                .and_then(Value::as_array)
                .ok_or_else(|| BridgeError::invalid("batch storage requires kvList"))?;
            let mut operations = Vec::with_capacity(entries.len());
            for entry in entries {
                let key = entry
                    .get("key")
                    .and_then(Value::as_str)
                    .ok_or_else(|| BridgeError::invalid("batch storage entry requires key"))?;
                operations.push(container_core::StorageMutation::Set {
                    key: key.to_owned(),
                    value: entry
                        .get("value")
                        .cloned()
                        .map(container_core::StorageValue::Json)
                        .unwrap_or(container_core::StorageValue::Undefined),
                });
            }
            self.app_service
                .apply_storage_transaction(operations)
                .map_err(|error| BridgeError::invalid(error.to_string()))?;
            return Ok(vec![self.response(request, json!({
                "ok": true, "name": name, "support": self.effective_capability(name),
                "errMsg": format!("{name}:ok"),
                "result": if is_sync { Value::Null } else { json!({"errMsg": format!("{name}:ok")}) },
            }))]);
        }
        if is_info {
            let snapshot = self.app_service.storage().snapshot();
            let keys = snapshot.keys().cloned().collect::<Vec<_>>();
            let current_size = self.app_service.storage().usage().current_size_kib();
            return Ok(vec![self.response(
                request,
                json!({
                    "ok": true,
                    "name": name,
                    "support": self.effective_capability(name),
                    "errMsg": format!("{name}:ok"),
                    "result": {"keys": keys, "currentSize": current_size, "limitSize": 10240, "errMsg": "getStorageInfo:ok"},
                }),
            )]);
        }
        if is_clear {
            let removed = self.app_service.clear_storage();
            return Ok(vec![self.response(
                request,
                json!({
                    "ok": true,
                    "name": name,
                    "support": self.effective_capability(name),
                    "errMsg": format!("{name}:ok"),
                    "removed": removed,
                    "result": if is_sync { Value::Null } else { json!({"errMsg": format!("{name}:ok")}) },
                }),
            )]);
        }
        let key = payload
            .get("key")
            .and_then(Value::as_str)
            .ok_or_else(|| BridgeError::invalid(format!("{name} requires key")))?;
        if key.trim().is_empty() {
            return Err(BridgeError::invalid(format!("{name} key cannot be empty")));
        }
        if is_set {
            let value = payload
                .get("data")
                .or_else(|| payload.get("value"))
                .cloned();
            let is_undefined =
                payload.get("undefined").and_then(Value::as_bool) == Some(true) || value.is_none();
            if is_undefined {
                self.app_service
                    .set_storage_undefined(key)
                    .map_err(|error| BridgeError::invalid(error.to_string()))?;
            } else {
                self.app_service
                    .set_storage(key.to_string(), value.unwrap_or(Value::Null))
                    .map_err(|error| BridgeError::invalid(error.to_string()))?;
            }
            return Ok(vec![self.response(request, json!({
                "ok": true, "name": name, "support": self.effective_capability(name),
                "errMsg": format!("{name}:ok"),
                "result": if is_sync { Value::Null } else { json!({"errMsg": format!("{name}:ok")}) },
            }))]);
        }
        if is_get {
            let storage = self.app_service.storage();
            let found = storage.contains_key(key);
            let is_undefined = storage.is_undefined(key);
            let value = storage.get_cloned(key);
            let success = is_sync || found;
            let err_msg = if success {
                format!("{name}:ok")
            } else {
                format!("{name}:fail data not found")
            };
            let result = if is_sync {
                if found {
                    value.clone().unwrap_or(Value::Null)
                } else {
                    json!("")
                }
            } else if found {
                if is_undefined {
                    json!({"errMsg": err_msg})
                } else {
                    json!({"data": value, "errMsg": err_msg})
                }
            } else {
                Value::Null
            };
            let mut response = json!({
                "ok": success, "name": name, "support": self.effective_capability(name),
                "found": found, "undefined": is_undefined, "errMsg": err_msg,
                "result": result,
                "data": if is_sync && !found { json!("") } else { value.unwrap_or(Value::Null) },
            });
            if !success {
                response["error"] = json!({
                    "code": BridgeErrorCode::InvalidRequest,
                    "message": "data not found", "errMsg": err_msg, "api": name,
                    "retryable": false,
                });
            }
            return Ok(vec![self.response(request, response)]);
        }
        if is_remove {
            let removed = self.app_service.remove_storage(key).is_some();
            return Ok(vec![self.response(
                request,
                json!({
                    "ok": true,
                    "name": name,
                    "support": self.effective_capability(name),
                    "removed": removed,
                    "errMsg": format!("{name}:ok"),
                    "result": if is_sync { Value::Null } else { json!({"errMsg": format!("{name}:ok")}) },
                }),
            )]);
        }
        Err(BridgeError::invalid(format!("unknown storage API {name}")))
    }

    pub(super) fn handle_timer_api(
        &mut self,
        request: &BridgeEnvelope,
        name: &str,
        payload: &Map<String, Value>,
    ) -> Result<Vec<BridgeEnvelope>, BridgeError> {
        let is_set = matches!(name, "setTimeout" | "setInterval");
        if is_set {
            let delay_ms = parse_optional_u64(
                payload.get("delayMs").or_else(|| payload.get("delay")),
                "delayMs",
            )?
            .unwrap_or(0);
            let callback_id = payload
                .get("callbackId")
                .or_else(|| payload.get("callback_id"))
                .and_then(Value::as_str)
                .map(str::to_string);
            let kind = if name == "setTimeout" {
                TimerKind::Timeout
            } else {
                TimerKind::Interval
            };
            let timer_id = self.app_service.schedule_timer(
                kind,
                delay_ms,
                self.timer_now_ns(),
                callback_id.clone(),
            );
            return Ok(vec![self.response(
                request,
                json!({
                    "ok": true,
                    "name": name,
                    "support": self.effective_capability(name),
                    "timerId": timer_id.0,
                    "delayMs": delay_ms,
                    "callbackId": callback_id,
                    "result": timer_id.0,
                }),
            )]);
        }
        let timer_id = parse_optional_u64(
            payload
                .get("timerId")
                .or_else(|| payload.get("timer_id"))
                .or_else(|| payload.get("id")),
            "timerId",
        )?
        .ok_or_else(|| BridgeError::invalid(format!("{name} requires timerId")))?;
        let cancelled = self.app_service.cancel_timer(TimerId(timer_id));
        Ok(vec![self.response(
            request,
            json!({
                "ok": true,
                "name": name,
                "support": self.effective_capability(name),
                "timerId": timer_id,
                "cancelled": cancelled,
                "result": Value::Null,
            }),
        )])
    }

    /// Execute a one-shot `SelectorQuery` against the most recently committed
    /// render tree.  The JS-facing API normally builds a fluent query object;
    /// at the bridge boundary we represent that object as one JSON request so
    /// a host never performs a per-node round trip.  `all: true` is equivalent
    /// to `selectAll`, while the default returns the first match like
    /// `select`/`boundingClientRect`.
    pub(super) fn handle_selector_query(
        &mut self,
        request: &BridgeEnvelope,
        name: &str,
        payload: &Map<String, Value>,
    ) -> Result<Vec<BridgeEnvelope>, BridgeError> {
        if self.browser_route_active() {
            return Err(BridgeError::new(
                BridgeErrorCode::UnsupportedCapability,
                "DOM SelectorQuery requires an engine-captured live owner; direct bridge queries are unsupported",
            ));
        }
        let (selector, all, count, result) = self.selector_query_result(payload)?;
        Ok(vec![self.response(
            request,
            json!({
                "ok": true,
                "name": name,
                "support": self.effective_capability(name),
                "selector": selector,
                "all": all,
                "count": count,
                "result": result,
            }),
        )])
    }

    /// Resolve a selector query against the latest committed render tree.
    ///
    /// The same helper serves direct bridge calls and native engine effects so
    /// `wx.createSelectorQuery().exec()` has exactly one implementation of
    /// selector matching and geometry serialization.  `exec: true` wraps the
    /// operation result in the array shape used by the JavaScript API.
    pub(super) fn selector_query_result(
        &self,
        payload: &Map<String, Value>,
    ) -> Result<(String, bool, usize, Value), BridgeError> {
        self.selector_query_result_with_canvas(payload, false)
    }

    pub(super) fn selector_query_result_with_canvas(
        &self,
        payload: &Map<String, Value>,
        allow_canvas_node: bool,
    ) -> Result<(String, bool, usize, Value), BridgeError> {
        // Both bridge requests and native engine effects enter here. Native
        // effects do not pass through handle_api_call, so capability checks
        // must precede geometry access at this shared execution boundary.
        if self.effective_capability("wx.createSelectorQuery") == CapabilitySupport::Unsupported {
            return Err(BridgeError::new(
                BridgeErrorCode::UnsupportedCapability,
                "wx.createSelectorQuery is unsupported on this session",
            ));
        }
        if let Some(queries) = payload.get("queries") {
            let queries = queries.as_array().ok_or_else(|| {
                BridgeError::invalid("selector query batch queries must be an array")
            })?;
            let mut results = Vec::with_capacity(queries.len());
            let mut count = 0usize;
            for query in queries {
                let query = query.as_object().ok_or_else(|| {
                    BridgeError::invalid("selector query batch entries must be objects")
                })?;
                if query.contains_key("queries")
                    || query.contains_key("query")
                    || query
                        .get("exec")
                        .is_some_and(|value| value != &Value::Bool(false))
                {
                    return Err(BridgeError::invalid(
                        "selector query batch entries must be unwrapped operations",
                    ));
                }
                let (_, _, matched, result) =
                    self.project_selector_query(query, allow_canvas_node)?;
                count = count.saturating_add(matched);
                results.push(result);
            }
            // One isolate/provider call captures every selection against the
            // same committed frame. Preserve null and empty-array slots so
            // JavaScript can pair callbacks with the operation that queued it.
            return Ok(("batch".into(), true, count, Value::Array(results)));
        }
        self.project_selector_query(payload, allow_canvas_node)
    }

    #[cfg(test)]
    pub(super) fn selector_query_single_result(
        &self,
        payload: &Map<String, Value>,
    ) -> Result<(String, bool, usize, Value), BridgeError> {
        self.project_selector_query(payload, false)
    }

    fn project_selector_query(
        &self,
        payload: &Map<String, Value>,
        allow_canvas_node: bool,
    ) -> Result<(String, bool, usize, Value), BridgeError> {
        let query = payload
            .get("query")
            .filter(|value| value.is_object())
            .and_then(Value::as_object)
            .unwrap_or(payload);
        let target = query
            .get("target")
            .and_then(Value::as_str)
            .unwrap_or("node");
        if !matches!(target, "node" | "viewport") {
            return Err(BridgeError::invalid(format!(
                "unsupported selector query target: {target}"
            )));
        }
        let selector = query
            .get("selector")
            .or_else(|| query.get("select"))
            .and_then(Value::as_str)
            .filter(|selector| !selector.trim().is_empty());
        if target == "node" && selector.is_none() {
            return Err(BridgeError::invalid(
                "wx.createSelectorQuery requires selector",
            ));
        }
        let selector = selector.unwrap_or("viewport");
        let scope_id = selector_query_scope_id(query)?;
        let all = query.get("all").and_then(Value::as_bool).unwrap_or(false);
        let operation = query
            .get("operation")
            .and_then(Value::as_str)
            .unwrap_or("boundingClientRect");
        if !matches!(
            operation,
            "boundingClientRect" | "scrollOffset" | "fields" | "node"
        ) {
            return Err(BridgeError::invalid(format!(
                "unsupported selector query operation: {operation}"
            )));
        }
        if !self.is_current_frame_presented() {
            return Err(BridgeError::new(
                BridgeErrorCode::Render,
                "selector query awaits presentation",
            ));
        }
        let frame = self.skia_backend.renderer.last_frame().ok_or_else(|| {
            BridgeError::new(
                BridgeErrorCode::Render,
                "selector query requires a committed render frame",
            )
        })?;
        let nodes = if target == "viewport" {
            vec![&frame.root]
        } else {
            frame
                .query_scoped(selector, all, scope_id)
                .map_err(|error| match error {
                    SelectorError::Empty | SelectorError::Unsupported(_) => {
                        BridgeError::invalid(error.to_string())
                    }
                })?
        };
        let fields = parse_selector_fields(query.get("fields"))?;
        let geometries = frame.node_geometries();
        let values: Vec<Value> = nodes
            .iter()
            .map(|node| {
                let mut result = selector_result(node, fields.as_ref(), operation);
                if allow_canvas_node {
                    if let (Some(descriptor), Some(canvas)) = (
                        result.get_mut("node").and_then(Value::as_object_mut),
                        self.canvas_node_descriptor(node),
                    ) {
                        descriptor.insert("canvas2d".into(), canvas);
                    }
                }
                if target == "viewport" {
                    if let Some(object) = result.as_object_mut() {
                        // The page scroll model includes accepted content and at least
                        // its real client viewport; never derive content from size alone.
                        let (width, height) = node.scroll_content_extent();
                        for (key, extent) in [
                            (
                                "scrollWidth",
                                width.max(node.bounds.width).max(frame.viewport.width),
                            ),
                            (
                                "scrollHeight",
                                height.max(node.bounds.height).max(frame.viewport.height),
                            ),
                        ] {
                            if object.contains_key(key) {
                                object.insert(key.into(), json!(extent));
                            }
                        }
                    }
                }
                if operation != "scrollOffset" && operation != "node" {
                    if let Some(geometry) = geometries
                        .iter()
                        .find(|geometry| std::ptr::eq(geometry.node, *node))
                    {
                        if let Some(object) = result.as_object_mut() {
                            let rect = if target == "viewport" {
                                frame.viewport
                            } else {
                                geometry.bounds
                            };
                            for (key, value) in [
                                ("left", rect.x),
                                ("top", rect.y),
                                ("right", rect.x + rect.width),
                                ("bottom", rect.y + rect.height),
                                ("x", rect.x),
                                ("y", rect.y),
                                ("width", rect.width),
                                ("height", rect.height),
                            ] {
                                if object.get(key).is_some_and(Value::is_number) {
                                    object.insert(key.into(), json!(value));
                                }
                            }
                        }
                    }
                }
                result
            })
            .collect();
        let result = if all {
            Value::Array(values)
        } else {
            values.into_iter().next().unwrap_or(Value::Null)
        };
        let result = if target == "viewport" {
            reset_selector_viewport_identity(result)
        } else {
            result
        };
        let result = if query.get("exec").and_then(Value::as_bool).unwrap_or(false) {
            Value::Array(vec![result])
        } else {
            result
        };
        Ok((selector.to_owned(), all, nodes.len(), result))
    }

    pub(super) fn handle_api_result(
        &mut self,
        request: &BridgeEnvelope,
    ) -> Result<Vec<BridgeEnvelope>, BridgeError> {
        self.ensure_initialized()?;
        let payload = object_payload(&request.payload)?;
        let call_id = payload
            .get("callId")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
            .ok_or_else(|| BridgeError::invalid("api.result requires callId"))?;
        let result = if let Some(error) = payload.get("error").filter(|value| !value.is_null()) {
            Err(serde_json::from_value::<ProviderError>(error.clone())
                .map_err(|error| BridgeError::invalid(error.to_string()))?)
        } else {
            Ok(payload
                .get("result")
                .cloned()
                .ok_or_else(|| BridgeError::invalid("api.result requires result or error"))?)
        };
        let batch = self.complete_host_call(call_id, result)?;
        let accepted = !batch.messages.is_empty();
        let mut messages = vec![self.response(request, json!({"ok":true,"accepted":accepted}))];
        messages.extend(batch.messages);
        Ok(messages)
    }

    /// Load a batch of module sources supplied by a host.  The manifest owns
    /// the module ID, format, and expected digest; bridge payloads can only
    /// provide bytes for an already declared module.  This prevents a host or
    /// untrusted package from injecting an undeclared script into a session.
    pub(super) fn handle_module_load(
        &mut self,
        request: &BridgeEnvelope,
    ) -> Result<Vec<BridgeEnvelope>, BridgeError> {
        self.ensure_initialized()?;
        self.prepare_engine_environment()?;
        let modules = request.payload.get("modules").unwrap_or(&request.payload);
        self.load_modules_value(modules)?;
        let loaded = module_value_len(modules);
        let mut messages = vec![
            self.response(
                request,
                json!({
                    "ok": true,
                    "loaded": loaded,
                    "totalLoaded": self.loaded_modules.len(),
                }),
            ),
            self.diagnostic(
                request,
                "debug",
                "module batch loaded",
                json!({"loaded": loaded}),
            ),
        ];
        self.append_engine_effects(&mut messages)?;
        Ok(messages)
    }

    /// Call one exported CommonJS function.  Arguments and return values are
    /// always JSON batches at the Rust boundary, matching the core engine
    /// contract and avoiding per-value FFI calls.
    pub(super) fn handle_module_call(
        &mut self,
        request: &BridgeEnvelope,
    ) -> Result<Vec<BridgeEnvelope>, BridgeError> {
        self.ensure_initialized()?;
        // Refresh permission-scoped synchronous provider snapshots before a
        // module call.  This keeps readFileSync/accessSync coherent with
        // writes committed by the previous bridge turn while preserving the
        // single batched engine boundary.
        self.prepare_engine_environment()?;
        let payload = object_payload(&request.payload)?;
        let module_value = payload
            .get("moduleId")
            .or_else(|| payload.get("module_id"))
            .or_else(|| payload.get("id"))
            .ok_or_else(|| BridgeError::invalid("module.call requires moduleId"))?;
        let (manifest_id, module_id) = self.resolve_module_id(module_value)?;
        let export = payload
            .get("export")
            .or_else(|| payload.get("name"))
            .and_then(Value::as_str)
            .ok_or_else(|| BridgeError::invalid("module.call requires export"))?;
        let args: ValueBatch = match payload.get("args") {
            None => Vec::new(),
            Some(value) => serde_json::from_value(value.clone()).map_err(|e| {
                BridgeError::invalid(format!("module.call args must be an array: {e}"))
            })?,
        };
        let result = self.call_engine(
            CallTarget::Module {
                id: module_id,
                export: export.to_string(),
            },
            args,
        )?;
        let module_format = self
            .loaded_modules
            .get(&manifest_id)
            .map(|module| module.format);
        let mut messages = vec![self.response(
            request,
            json!({
                "ok": true,
                "moduleId": manifest_id,
                "providerModuleId": module_id.0,
                "format": module_format,
                "export": export,
                "result": result,
            }),
        )];
        self.append_engine_effects(&mut messages)?;
        Ok(messages)
    }
}
