impl ContainerSession {
    fn poll_storage(&mut self) {
        self.poll_http_retirement();
        // Storage closing releases its lock on its worker, so do not even
        // start that close until every retired network executor has exited.
        if self.closing.is_some() && self.http.is_none() && self.retired_http.is_empty() {
            self.managed_file_scope.take();
            if let Some(storage) = &self.storage {
                if !storage.is_closing() {
                    match storage.begin_close() {
                        Ok(ticket) => self.closing = Some(ticket),
                        Err(error) => self.close_result = Some(Err(error.message)),
                    }
                }
            }
        }
        let events = self
            .storage
            .as_ref()
            .map(|s| s.take_events())
            .unwrap_or_default();
        for event in events {
            // A close begun during account retirement awaits the existing writer
            // instead of issuing a second barrier. Its late failures still own
            // the close result, including unticketed writes.
            if self.closing == Some(0) {
                if let Err(error) = &event.result {
                    self.close_result = Some(Err(error.clone()));
                }
            }
            if let Some(pending) = self.account_switch.as_mut() {
                if let Err(error) = &event.result {
                    pending.storage_error = Some(error.clone());
                }
            }
            if event.ticket == self.closing && self.closing.is_some() {
                self.close_result = Some(event.result);
            } else if let Some(ticket) = event.ticket {
                self.push_event(json!({"type":"storageFlushed","ticket":ticket,"ok":event.result.is_ok(),"error":event.result.err().map(SdkError::storage)}));
            } else if let Err(error) = event.result {
                self.push_event(json!({"type":"error","error":SdkError::storage(error)}));
            }
        }
        if self.closing.is_some()
            && self.close_result.is_some()
            && self.http.is_none()
            && self.retired_http.is_empty()
            && self.storage.as_ref().is_none_or(|s| s.is_released())
        {
            let result = self.close_result.take().unwrap();
            self.storage.take();
            self.closing = None;
            self.closed = true;
            self.push_event(json!({"type":"closed","ok":result.is_ok(),"error":result.err().map(SdkError::storage)}));
        }
    }
    fn dispatch_effects(&mut self) -> Result<(), SdkError> {
        let requests = self
            .active
            .as_mut()
            .map(|a| a.session.take_host_requests())
            .unwrap_or_default();
        let mut failure = None;
        for request in requests {
            // The entire outbox has already been drained. A failed user
            // continuation must not discard later host work or cancellations.
            if let Err(error) = self.dispatch_effect(request) {
                if failure.is_none() {
                    failure = Some(error);
                }
            }
        }
        failure.map_or(Ok(()), Err)
    }
    fn dispatch_effect(&mut self, request: HostRequest) -> Result<(), SdkError> {
        match request {
            HostRequest::Call {
                call_id,
                method,
                payload,
                deadline_ns,
                cancel_token,
                context,
            } => {
                if context.is_some() && method == "weappContainer.identity.logout" {
                    self.pending_host_apis
                        .insert(call_id.clone(), (method.clone(), deadline_ns));
                }
                if method == "wx.request"
                    && !self
                        .config
                        .host_services
                        .as_ref()
                        .is_some_and(|config| config.apis.contains(&method))
                {
                    if self.http_calls.len() >= MAX_HTTP_REQUESTS {
                        let batch = self.active_mut()?.session.complete_host_call(
                            &call_id,
                            Err(ProviderError::invalid("HTTP concurrency limit exceeded")),
                        )?;
                        self.observe_batch(&batch)?;
                    } else {
                        match self
                            .http
                            .as_ref()
                            .ok_or_else(|| SdkError::new("ERR_NETWORK", "HTTP owner is retired"))
                            .and_then(|http| http.start(call_id.clone(), payload, deadline_ns))
                        {
                            Ok(()) => {
                                self.http_calls.insert(call_id);
                            }
                            Err(error) => {
                                let batch = self.active_mut()?.session.complete_host_call(
                                    &call_id,
                                    Err(ProviderError::invalid(error.message)),
                                )?;
                                self.observe_batch(&batch)?;
                            }
                        }
                    }
                } else {
                    let retain =
                        container_runtime::host_api_descriptor(&method).is_some_and(|descriptor| {
                            matches!(descriptor.kind.as_str(), "object" | "task")
                                || (descriptor.kind == "subscription"
                                    && descriptor
                                        .name
                                        .rsplit('.')
                                        .next()
                                        .is_some_and(|name| name.starts_with("on")))
                        });
                    self.push_event(json!({"type":"hostCall","callId":call_id,"method":method,"payload":payload,"deadlineNs":deadline_ns.map(|deadline|deadline.to_string()),"cancelToken":cancel_token,"context":context,"retainUntilCancelled":retain}));
                }
            }
            HostRequest::Message { payload } => {
                self.push_event(json!({"type":"message","message":payload}))
            }
            HostRequest::Cancel { call_id } => {
                self.pending_host_apis.remove(&call_id);
                if let Some(http) = &self.http {
                    http.cancel(&call_id);
                }
                self.http_calls.remove(&call_id);
                self.push_event(json!({"type":"hostCallCancelled","callId":call_id}));
            }
        }
        Ok(())
    }
    fn retire_revoked_active(&mut self) {
        if let Some(mut active) = self.active.take() {
            for request in active.session.revoke_host_services() {
                if let HostRequest::Cancel { call_id } = request {
                    self.push_event(json!({"type":"hostCallCancelled","callId":call_id,"reason":"account_revoked"}));
                }
            }
        }
        self.pending_host_apis.clear();
        self.begin_http_retirement();
    }
    fn retire_active(&mut self) {
        self.pending_host_apis.clear();
        // Freeze provenance before taking the runtime. Event consumers can
        // drain these errors after a replacement has already become active.
        let identity = self.accepted_pack_metadata();
        if let Some(mut active) = self.active.take() {
            if active.session.execution_fault().is_some() {
                for request in active.session.revoke_host_services() {
                    if let HostRequest::Cancel { call_id } = request {
                        self.push_event(json!({"type":"hostCallCancelled","callId":call_id,"reason":"execution_fault"}));
                    }
                }
                self.begin_http_retirement();
                return;
            }
            let navigation = active
                .session
                .cancel_all_navigation("SDK runtime retired")
                .map_err(SdkError::from);
            self.observe_retirement_result(
                navigation,
                identity.as_ref(),
                retirement::RetirementOperation::CancelNavigation,
            );
            let host_calls = active.session.cancel_host_calls().map_err(SdkError::from);
            self.observe_retirement_result(
                host_calls,
                identity.as_ref(),
                retirement::RetirementOperation::CancelHostCalls,
            );
            for request in active.session.take_host_requests() {
                if let HostRequest::Cancel { call_id } = request {
                    self.push_event(json!({"type":"hostCallCancelled","callId":call_id}));
                }
            }
        }
        self.begin_http_retirement();
    }

    fn begin_http_retirement(&mut self) {
        self.http_calls.clear();
        if let Some(mut http) = self.http.take() {
            http.begin_shutdown();
            if !http.poll_drained() {
                self.retired_http.push(http);
            }
        }
        self.poll_http_retirement();
    }
    fn poll_http_retirement(&mut self) -> bool {
        self.retired_http.retain_mut(|http| !http.poll_drained());
        self.http.is_none() && self.retired_http.is_empty()
    }

    fn cancel_active_navigation(&mut self, reason: &str) {
        if self
            .active
            .as_ref()
            .is_some_and(|active| active.session.execution_fault().is_some())
        {
            return;
        }
        let identity = self.accepted_pack_metadata();
        let cancelled = self
            .active
            .as_mut()
            .map(|active| active.session.cancel_all_navigation(reason));
        if let Some(result) = cancelled {
            self.observe_retirement_result(
                result.map_err(SdkError::from),
                identity.as_ref(),
                retirement::RetirementOperation::CancelNavigation,
            );
        }
    }

}
