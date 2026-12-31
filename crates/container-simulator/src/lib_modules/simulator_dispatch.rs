impl Simulator {
    /// Poll timers every host tick while independently capping automatic
    /// repaint. Explicit bridge/render operations retain their own semantics.
    pub fn pump_with_render(
        &mut self,
        now_ns: u64,
        allow_render: bool,
    ) -> Result<BridgeBatch, SimulatorError> {
        if !self.started
            || self.host.lifecycle_state().ok() == Some(container_core::LifecycleState::Destroyed)
        {
            #[cfg(target_os = "macos")]
            if let Some(clock) = self.display_clock.as_mut() {
                clock.stop();
            }
            return Ok(BridgeBatch::new(Vec::new()));
        }
        #[cfg(target_os = "macos")]
        let mut batch = match self.display_clock.as_mut() {
            Some(clock) => clock.poll(
                self.host.session_mut().ok_or(HostSessionError::NotLoaded)?,
                now_ns,
                allow_render,
            ),
            None => self.host.poll_timers(now_ns)?,
        };
        #[cfg(not(target_os = "macos"))]
        let mut batch = self.host.poll_timers(now_ns)?;
        self.service_memory_warning(&mut batch)?;
        if self.config.dev_network {
            self.service_dev_network(now_ns, &mut batch)?;
        } else if !self.config.host_fixtures.is_empty() {
            let mut requests = std::mem::take(&mut self.pending_host_requests);
            let session = self.host.session_mut().ok_or(HostSessionError::NotLoaded)?;
            requests.extend(session.take_host_requests());
            for request in requests {
                if let container_runtime::HostRequest::Call {
                    call_id,
                    method,
                    context: None,
                    ..
                } = request
                {
                    if let Some(result) = self.config.host_fixtures.response(&method) {
                        batch.messages.extend(
                            session
                                .complete_host_call(&call_id, result)
                                .map_err(HostSessionError::from)?
                                .messages,
                        );
                    }
                }
            }
        }
        if !batch.messages.is_empty() {
            let request_id = format!("sim-{}", self.next_request);
            self.next_request = self.next_request.saturating_add(1);
            self.trace.push(
                &BridgeEnvelope::request(
                    self.config.session_id.clone(),
                    request_id,
                    op::EVENT_BATCH,
                    json!({"source": "host-clock", "nowNs": now_ns, "events": []}),
                ),
                &batch,
            );
        }
        self.record_dev_console(&batch);
        let location_batch = self.deliver_location_update()?;
        if !location_batch.messages.is_empty() {
            self.record_dev_console(&location_batch);
            batch.messages.extend(location_batch.messages);
        }
        if self.manifest.is_game() {
            return Ok(batch);
        }
        let state = self.current_render_state();
        self.reconcile_browser_dev_pack();
        if allow_render
            && self.pending_browser_dev_pack.is_none()
            && state.is_some()
            && state != self.rendered_state
            && state != self.last_render_attempt
            && (self.current_renderer_profile() != RendererProfile::WebView
                || state != self.browser_requested_state)
        {
            if self.current_renderer_profile() != RendererProfile::WebView {
                self.last_render_attempt = state;
            }
            batch.messages.extend(self.render_current_page()?.messages);
        }
        Ok(batch)
    }

    fn service_dev_network(
        &mut self,
        now_ns: u64,
        batch: &mut BridgeBatch,
    ) -> Result<(), SimulatorError> {
        if self.dev_network.is_none() {
            self.dev_network = Some(
                DevNetworkRuntime::new().map_err(SimulatorError::Config)?,
            );
        }
        let completions = self
            .dev_network
            .as_mut()
            .expect("development network runtime")
            .take_results();
        {
            let session = self.host.session_mut().ok_or(HostSessionError::NotLoaded)?;
            for mut completion in completions {
                let mut store_error = None;
                if let Ok(value) = &mut completion.result {
                    if let Some(body) = value.get("body").and_then(Value::as_array) {
                        let bytes = body
                            .iter()
                            .filter_map(Value::as_u64)
                            .map(|byte| byte as u8)
                            .collect::<Vec<_>>();
                        let path = value
                            .get("tempFilePath")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_owned();
                        if let Err(error) = session.store_provider_file(&path, bytes) {
                            store_error = Some(error);
                        } else if let Some(object) = value.as_object_mut() {
                            object.remove("body");
                        }
                    }
                    if store_error.is_none() {
                        if let Some(object) = value.as_object_mut() {
                            let message = object
                                .get("errMsg")
                                .and_then(Value::as_str)
                                .unwrap_or("");
                            if message.starts_with("uploadFile:")
                                || message.starts_with("downloadFile:")
                            {
                                object.remove("header");
                            }
                        }
                    }
                }
                if let Some(error) = store_error {
                    completion.result = Err(error);
                }
                batch.messages.extend(
                    session
                        .complete_host_call(&completion.call_id, completion.result)
                        .map_err(HostSessionError::from)?
                        .messages,
                );
            }
            let notices = self
                .dev_network
                .as_mut()
                .expect("development network runtime")
                .take_socket_notices();
            for notice in notices {
                match notice {
                    crate::dev_network_socket::SocketNotice::Completion {
                        call_id, result, ..
                    } => {
                        batch.messages.extend(
                            session
                                .complete_host_call(&call_id, result)
                                .map_err(HostSessionError::from)?
                                .messages,
                        );
                    }
                    crate::dev_network_socket::SocketNotice::Event {
                        socket_id,
                        kind,
                        value,
                        ..
                    } => {
                        batch.messages.extend(
                            session
                                .deliver_socket_event(json!({
                                    "socketId": socket_id,
                                    "kind": kind,
                                    "value": value,
                                }))
                                .map_err(HostSessionError::from)?
                                .messages,
                        );
                    }
                }
            }
            batch.messages.extend(
                session
                    .poll_host_timeouts(now_ns)
                    .map_err(HostSessionError::from)?
                    .messages,
            );
            if session.pending_host_call_count() == 0 {
                self.pending_media = None;
                self.pending_scan = None;
                self.pending_choose_location = None;
            }
        }
        let mut requests = std::mem::take(&mut self.pending_host_requests);
        requests.extend(
            self.host
                .session_mut()
                .ok_or(HostSessionError::NotLoaded)?
                .take_host_requests(),
        );
        for request in requests {
            match request {
                #[cfg(feature = "quickjs-native")]
                container_runtime::HostRequest::Call {
                    call_id, method, payload, context: None, ..
                } if self.host.session().is_some_and(|session| session.preview_host_operation(&method)) => {
                    let result = self.dev_workers.call(&payload);
                    batch.messages.extend(self.host.session_mut().ok_or(HostSessionError::NotLoaded)?
                        .complete_host_call(&call_id, result)?.messages);
                }
                container_runtime::HostRequest::Call {
                    call_id,
                    method,
                    payload,
                    context: None,
                    ..
                } if self
                    .host
                    .session()
                    .is_some_and(|session| session.preview_browser_api(&method)) =>
                {
                    self.queue_preview_wx(call_id, method, payload, batch)?;
                }
                container_runtime::HostRequest::Call {
                    call_id,
                    method,
                    context: None,
                    ..
                } if !self.config.host_fixtures.is_empty()
                    && self.config.host_fixtures.response(&method).is_some() =>
                {
                    let result = self
                        .config
                        .host_fixtures
                        .response(&method)
                        .expect("fixture response");
                    let session = self.host.session_mut().ok_or(HostSessionError::NotLoaded)?;
                    batch.messages.extend(
                        session
                            .complete_host_call(&call_id, result)
                            .map_err(HostSessionError::from)?
                            .messages,
                    );
                }
                container_runtime::HostRequest::Call {
                    call_id,
                    method,
                    payload,
                    deadline_ns,
                    ..
                } if matches!(
                    method.as_str(),
                    "wx.request"
                        | "wx.uploadFile"
                        | "wx.downloadFile"
                        | "wx.connectSocket"
                        | "wx.socketTask.send"
                        | "wx.socketTask.close"
                        | "wx.chooseImage"
                        | "wx.chooseMedia"
                        | "wx.scanCode"
                        | "wx.chooseLocation"
                ) =>
                {
                    let start = if method == "wx.connectSocket" {
                        self.dev_network
                            .as_mut()
                            .expect("development network runtime")
                            .start_socket_connect(call_id.clone(), payload, deadline_ns)
                    } else if method == "wx.socketTask.send" {
                        self.dev_network
                            .as_mut()
                            .expect("development network runtime")
                            .start_socket_send(call_id.clone(), payload)
                    } else if method == "wx.socketTask.close" {
                        self.dev_network
                            .as_mut()
                            .expect("development network runtime")
                            .start_socket_close(call_id.clone(), payload)
                    } else if method == "wx.uploadFile" {
                        let path = payload
                            .get("filePath")
                            .and_then(Value::as_str)
                            .unwrap_or("");
                        let file = self
                            .host
                            .session()
                            .and_then(|session| session.provider_file(path));
                        match file {
                            Some(file) => self
                                .dev_network
                                .as_mut()
                                .expect("development network runtime")
                                .start_upload(call_id.clone(), payload, deadline_ns, file),
                            None => Err(container_runtime::ProviderError::invalid(format!(
                                "wx.uploadFile file not found: {path}"
                            ))),
                        }
                    } else if method == "wx.downloadFile" {
                        self.dev_network
                            .as_mut()
                            .expect("development network runtime")
                            .start_download(call_id.clone(), payload, deadline_ns)
                    } else if matches!(method.as_str(), "wx.chooseImage" | "wx.chooseMedia") {
                        payload.as_object().map_or_else(
                            || {
                                Err(container_runtime::ProviderError::invalid(
                                    "media picker payload must be an object",
                                ))
                            },
                            |payload| self.hold_media_picker(call_id.clone(), &method, payload),
                        )
                    } else if method == "wx.scanCode" {
                        payload.as_object().map_or_else(
                            || {
                                Err(container_runtime::ProviderError::invalid(
                                    "scan payload must be an object",
                                ))
                            },
                            |payload| self.hold_scan_code(call_id.clone(), payload),
                        )
                    } else if method == "wx.chooseLocation" {
                        payload.as_object().map_or_else(
                            || {
                                Err(container_runtime::ProviderError::invalid(
                                    "choose location payload must be an object",
                                ))
                            },
                            |payload| self.hold_choose_location(call_id.clone(), payload),
                        )
                    } else {
                        self.dev_network
                            .as_mut()
                            .expect("development network runtime")
                            .start(call_id.clone(), payload, deadline_ns)
                    };
                    if let Err(error) = start {
                        let session = self.host.session_mut().ok_or(HostSessionError::NotLoaded)?;
                        batch.messages.extend(
                            session
                                .complete_host_call(&call_id, Err(error))
                                .map_err(HostSessionError::from)?
                                .messages,
                        );
                    }
                }
                container_runtime::HostRequest::Cancel { call_id } => {
                    self.dev_wx.cancel(&call_id);
                    if let Some(network) = self.dev_network.as_mut() {
                        network.cancel(&call_id);
                    }
                    if self
                        .pending_media
                        .as_ref()
                        .is_some_and(|pending| pending.call_id == call_id)
                    {
                        self.pending_media = None;
                    }
                    if self
                        .pending_scan
                        .as_ref()
                        .is_some_and(|pending| pending.call_id == call_id)
                    {
                        self.pending_scan = None;
                    }
                    if self
                        .pending_choose_location
                        .as_ref()
                        .is_some_and(|pending| pending.call_id == call_id)
                    {
                        self.pending_choose_location = None;
                    }
                }
                _ => {}
            }
        }
        #[cfg(feature = "quickjs-native")]
        for event in self.dev_workers.drain() {
            let session = self.host.session_mut().ok_or(HostSessionError::NotLoaded)?;
            batch.messages.extend(session.preview_event("worker", event)?.messages);
        }
        self.flush_preview_wx(batch)
    }

    fn render_current_page(&mut self) -> Result<BridgeBatch, SimulatorError> {
        if self.current_renderer_profile() == RendererProfile::WebView {
            self.queue_browser_render()?;
            return Ok(BridgeBatch::new(Vec::new()));
        }
        self.browser_render_request = None;
        self.browser_requested_state = None;
        self.prepared_browser_state = None;
        // A DOM page never mutates the native render target. Navigation back
        // to a Skia route must therefore import the latest presentation size
        // before drawing, even if the session originally started in a browser.
        self.host
            .stage_skia_render_target(self.config.viewport, self.config.render_scale)?;
        let state = self.current_render_state();
        let page = self
            .host
            .session()
            .and_then(|session| session.app_service().pages().current())
            .ok_or_else(|| SimulatorError::Config("no visible page to render".into()))?;
        let template_id = self.template_for_route(&page.path)?;
        let style_ids = self.manifest.route_style_ids(&page.path)?;
        let rendered = self.dispatch_request(
            op::RENDER_COMMIT,
            json!({
                "templateId": template_id,
                // app.init and accepted reload commits verify and retain this
                // immutable resource map; do not recopy every blob each frame.
                "useSessionResources": true,
                "styleIds": style_ids,
                "viewport": self.config.viewport,
            }),
        )?;
        if render_commit_published(&rendered) {
            self.rendered_state = state;
        }
        Ok(rendered)
    }

    fn queue_browser_render(&mut self) -> Result<(), SimulatorError> {
        if !self.config.browser_view_enabled {
            return Err(SimulatorError::Bridge(container_bridge::BridgeError::new(
                container_bridge::BridgeErrorCode::UnsupportedCapability,
                "browser renderer requires an enabled browser presentation owner",
            )));
        }
        let page = self
            .host
            .session()
            .and_then(|session| session.app_service().pages().current())
            .ok_or_else(|| SimulatorError::Config("no visible browser page to render".into()))?;
        let render = json!({
            "templateId":self.template_for_route(&page.path)?,
            "useSessionResources":true,
            "styleIds":self.manifest.route_style_ids(&page.path)?,
            "viewport":self.config.viewport,
        });
        let revision = self.next_browser_render_revision;
        let next = revision.checked_add(1).ok_or_else(|| {
            SimulatorError::Config("browser render request revision exhausted".into())
        })?;
        self.browser_render_request = Some(BrowserRenderRequest {
            version: container_ir::VIEW_PRESENTATION_VERSION.into(),
            revision: revision.to_string(),
            render,
        });
        self.browser_requested_state = self.current_render_state();
        self.next_browser_render_revision = next;
        Ok(())
    }

    /// A staged development pack becomes visible only after the runtime's
    /// exact browser ACK. The supervisor uses this owner status to defer ready.
    pub fn browser_dev_pack_pending(&self) -> bool {
        self.pending_browser_dev_pack.is_some()
    }

    fn reconcile_browser_dev_pack(&mut self) {
        let Some(pending) = self.pending_browser_dev_pack.as_ref() else {
            return;
        };
        let Some(session) = self.host.session() else {
            return;
        };
        if session.browser_dev_presentation_pending() {
            return;
        }
        let committed = session.browser_dev_presentation_generation()
            == pending.accepted_generation
            && session.manifest().integrity.root == pending.manifest.integrity.root;
        let pending = self
            .pending_browser_dev_pack
            .take()
            .expect("pending development pack");
        if committed {
            self.root = pending.root;
            self.manifest = pending.manifest;
            self.blobs = pending.blobs;
            self.elapsed_ms = pending.elapsed_ms;
            let request_id = format!("sim-{}", self.next_request);
            self.next_request = self.next_request.saturating_add(1);
            self.trace.push(
                &BridgeEnvelope::request(
                    self.config.session_id.clone(),
                    request_id,
                    "view.reload",
                    json!({"integrity":self.manifest.integrity.root}),
                ),
                &BridgeBatch::new(Vec::new()),
            );
        } else {
            self.browser_render_request = pending.previous_request;
            self.browser_requested_state = pending.previous_requested_state;
            self.rendered_state = pending.previous_rendered_state;
            self.last_render_attempt = pending.previous_attempt;
            self.prepared_browser_state = pending.previous_prepared;
        }
    }

    fn current_render_state(&self) -> Option<RenderStateIdentity> {
        let session = self.host.session()?;
        let page = session.app_service().pages().current()?;
        Some((
            page.id.0,
            page.path.clone(),
            session.view().template_revision,
        ))
    }

    /// Dispatch one bridge envelope and retain its normalized trace according
    /// to the selected policy. This is the app embedding boundary shared by
    /// every platform sample; the returned batch is never truncated.
    /// A host receipt enters the same retained trace as bridge operations.
    /// Session/generation admission remains owned by the surface adapter.
    pub fn acknowledge_presentation(
        &mut self,
        revision: u64,
    ) -> Result<BridgeBatch, SimulatorError> {
        let request = BridgeEnvelope::request(
            self.session_id(),
            format!("presented-{revision}"),
            "view.presented",
            json!({"revision":revision}),
        );
        let bytes = self.host.acknowledge_presentation_json(revision)?;
        let batch: BridgeBatch = serde_json::from_slice(&bytes)?;
        self.trace.push(&request, &batch);
        Ok(batch)
    }

    pub fn dispatch(&mut self, request: BridgeEnvelope) -> Result<BridgeBatch, SimulatorError> {
        let was_active =
            self.host.lifecycle_state().ok() == Some(container_core::LifecycleState::Active);
        let consumed = (matches!(
            request.op.as_str(),
            op::VIEW_PREPARE | op::VIEW_LIVE_PREPARE
        ) && request.session_id == self.session_id()
            && self.current_renderer_profile() == RendererProfile::WebView)
            .then(|| self.current_render_state());
        let mut response = self.host.dispatch(request.clone())?;
        self.service_memory_warning(&mut response)?;
        let success = response.messages.iter().find(|message| {
            message.request_id == request.request_id
                && message.op == request.op
                && message.payload.get("ok") == Some(&Value::Bool(true))
        });
        if let Some(consumed) = consumed {
            // A failed attempt retains the pre-dispatch scheduling lower
            // bound. A successful candidate instead carries the runtime's
            // actual data snapshot: contact cancellation can re-read it, while
            // component/ready writes must still schedule the next document.
            self.last_render_attempt = consumed;
            self.prepared_browser_state = None;
            if let Some(key) = success
                .and_then(|message| message.payload.pointer("/submission/key"))
                .and_then(|key| serde_json::from_value::<PresentationKey>(key.clone()).ok())
            {
                let consumed = self
                    .host
                    .session()
                    .and_then(|session| session.browser_page_input(&key))
                    .filter(|input| input.viewport == self.config.viewport)
                    .map(|input| {
                        (
                            input.page_id.0,
                            input.route_path.clone(),
                            input.template_revision,
                        )
                    });
                self.last_render_attempt = consumed.clone();
                if consumed.is_none() {
                    // An explicit payload or a different logical viewport
                    // cannot satisfy the scheduled authoritative page render.
                    self.browser_requested_state = None;
                }
                self.prepared_browser_state = Some((key, consumed));
            }
        }
        if matches!(
            request.op.as_str(),
            op::VIEW_PRESENTED | op::VIEW_LIVE_PRESENTED
        ) && success.is_some()
        {
            if let Some((key, consumed)) = self.prepared_browser_state.as_ref() {
                let matches = request
                    .payload
                    .get("key")
                    .or_else(|| request.payload.pointer("/permit/key"))
                    .is_some_and(|request_key| {
                        serde_json::from_value::<PresentationKey>(request_key.clone())
                            .is_ok_and(|request_key| request_key == *key)
                    });
                if matches {
                    self.rendered_state = consumed.clone();
                    self.prepared_browser_state = None;
                }
            }
        }
        self.trace.push(&request, &response);
        self.record_dev_console(&response);
        self.reconcile_browser_dev_pack();
        if self.started
            && !was_active
            && self.host.lifecycle_state().ok() == Some(container_core::LifecycleState::Active)
            && self.current_renderer_profile() == RendererProfile::WebView
        {
            self.queue_browser_render()?;
        }
        Ok(response)
    }

    pub fn dispatch_json(
        &mut self,
        input: impl AsRef<[u8]>,
    ) -> Result<BridgeBatch, SimulatorError> {
        let value: Value = serde_json::from_slice(input.as_ref())?;
        if value.get("messages").is_some() {
            let batch: BridgeBatch = serde_json::from_value(value)?;
            let mut output = Vec::new();
            for request in batch.messages {
                output.extend(self.dispatch(request)?.messages);
            }
            Ok(BridgeBatch::new(output))
        } else {
            let request: BridgeEnvelope = serde_json::from_value(value)?;
            self.dispatch(request)
        }
    }

    /// Execute one JSONL script. Blank lines and `#` comments are ignored;
    /// each non-empty line is one envelope or `{messages:[...]}` batch.
    pub fn dispatch_jsonl(&mut self, source: &str) -> Result<Vec<BridgeBatch>, SimulatorError> {
        let mut output = Vec::new();
        for (index, line) in source.lines().enumerate() {
            let line_number = index + 1;
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            output.push(
                self.dispatch_json(line)
                    .map_err(|error| SimulatorError::Jsonl {
                        line: line_number,
                        message: error.to_string(),
                    })?,
            );
        }
        Ok(output)
    }

    pub fn write_trace(&self, path: impl AsRef<Path>) -> Result<(), SimulatorError> {
        let path = path.as_ref();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        // Stream the already encoded history instead of expanding every
        // blob byte back into a JSON Value and cloning the complete trace.
        let mut output = io::BufWriter::new(fs::File::create(path)?);
        output.write_all(b"{\"schemaVersion\":1,\"engine\":")?;
        serde_json::to_writer(&mut output, &self.config.engine)?;
        output.write_all(b",\"traceSummary\":")?;
        serde_json::to_writer(&mut output, &self.trace_summary())?;
        output.write_all(b",\"records\":[")?;
        for (index, record) in self.trace.records.iter().enumerate() {
            if index > 0 {
                output.write_all(b",")?;
            }
            output.write_all(&record.bytes)?;
        }
        output.write_all(b"]}\n")?;
        output.flush()?;
        Ok(())
    }

    pub fn write_snapshot(&self, path: impl AsRef<Path>) -> Result<(), SimulatorError> {
        let snapshot = if self.manifest.is_game() {
            self.host
                .canvas_snapshot("game")
                .map_err(SimulatorError::Host)?
        } else {
            self.host.render_snapshot().map_err(SimulatorError::Host)?
        };
        write_json(path, &snapshot)
    }

    pub fn report(&self, status: &str) -> SimulatorReport {
        let snapshot = (if self.manifest.is_game() {
            self.host.canvas_snapshot("game").ok()
        } else {
            self.host.render_snapshot_ref().ok().cloned()
        })
        .map(|snapshot| SnapshotSummary {
            frame_id: snapshot.frame_id,
            width: snapshot.width,
            height: snapshot.height,
            stride: snapshot.stride,
            format: snapshot.format.clone(),
            pixel_bytes: snapshot.pixels.len(),
        });
        SimulatorReport {
            schema_version: 1,
            session_id: self.config.session_id.clone(),
            status: status.to_owned(),
            engine: self.config.engine,
            compiler: self.manifest.compiler.clone(),
            route: if self.manifest.is_game() {
                None
            } else {
                self.host
                    .session()
                    .and_then(|session| session.app_service().pages().current())
                    .map(|page| page.path.clone())
                    .or_else(|| self.config.route.clone())
                    .or_else(|| self.manifest.routes.first().map(|route| route.path.clone()))
            },
            renderer: self.host.renderer_backend().ok().map(str::to_owned),
            lifecycle_state: self.host.lifecycle_state().ok().map(|state| format!("{state:?}")),
            trace_count: self.trace.len(),
            trace_summary: self.trace_summary(),
            elapsed_ms: self.elapsed_ms,
            snapshot,
            notes: [
                "Headless developer simulator only; this report does not certify WeChat DevTools, GPU, emulator, or device parity.".into(),
                "The same bridge batches and content-addressed blobs are consumed by native and Web hosts.".into(),
            ].into_iter().chain((self.trace.dropped_records > 0).then(|| {
                "TRACE_HISTORY_TRUNCATED: bounded development history is incomplete; use a separate full-retention run for complete conformance evidence.".into()
            })).collect(),
        }
    }

    fn dispatch_startup(&mut self, operation: &str, payload: Value) -> Result<(), SimulatorError> {
        let batch = self.dispatch_request(operation, payload)?;
        let failure = if operation == op::RENDER_COMMIT {
            dev_render_error(&batch)
        } else {
            bridge_batch_failure(&batch, operation)
        };
        if let Some(error) = failure {
            return Err(error);
        }
        self.dev_errors.extend(
            batch
                .messages
                .into_iter()
                .filter(|message| message.op == op::ERROR),
        );
        Ok(())
    }

    fn dispatch_request(
        &mut self,
        operation: &str,
        payload: Value,
    ) -> Result<BridgeBatch, SimulatorError> {
        let request_id = format!("sim-{}", self.next_request);
        self.next_request = self.next_request.saturating_add(1);
        self.dispatch(BridgeEnvelope::request(
            self.config.session_id.clone(),
            request_id,
            operation,
            payload,
        ))
    }

    fn selected_route(&self) -> Result<String, SimulatorError> {
        route_for_manifest(self.config.route.as_deref(), None, &self.manifest)
            .ok_or_else(|| SimulatorError::Config("manifest has no routes; pass --route".into()))
    }

    fn template_for_route(&self, route: &str) -> Result<String, SimulatorError> {
        let candidate = format!("template:{route}.wxml");
        if self
            .manifest
            .templates
            .iter()
            .any(|template| template.id == candidate)
        {
            return Ok(candidate);
        }
        self.manifest
            .templates
            .first()
            .map(|template| template.id.clone())
            .ok_or_else(|| SimulatorError::Config("manifest has no WXML templates".into()))
    }

    fn module_payload(&self) -> Result<Vec<Value>, SimulatorError> {
        let modules = self.manifest.modules.iter();
        #[cfg(feature = "quickjs-native")]
        let modules = modules.filter(|module| !self.dev_workers.owns_module(&module.id));
        modules.map(|module| {
                let pointer = format!("sha256:{}", module.sha256);
                let bytes =
                    self.blobs
                        .get(&pointer)
                        .ok_or_else(|| SimulatorError::MissingBlob {
                            pointer: pointer.clone(),
                        })?;
                Ok(json!({"id": module.id, "bytes": bytes}))
            })
            .collect()
    }

    fn render_blobs_value(&self) -> Value {
        Value::Object(
            self.blobs
                .iter()
                .map(|(pointer, bytes)| {
                    (
                        pointer.clone(),
                        Value::Array(bytes.iter().map(|byte| Value::from(*byte)).collect()),
                    )
                })
                .collect(),
        )
    }
}
