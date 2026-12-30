impl Simulator {
    /// Whether this simulator session has an active real host memory-pressure
    /// producer registered for ordinary `wx.onMemoryWarning`.
    pub fn memory_warning_provider_available(&self) -> bool {
        self.memory_warning.is_some()
    }

    /// Number of active native `wx.onMemoryWarning` host subscriptions.
    pub fn active_memory_warning_subscriptions(&self) -> usize {
        self.memory_warning
            .as_ref()
            .map_or(0, SimulatorMemoryWarningHost::active_subscription_count)
    }

    /// Deliver one controlled memory-pressure level (`5`, `10`, or `15`) through
    /// the same host subscription pipeline as real macOS memory pressure events.
    /// Fails when no memory-pressure provider is attached or the level is invalid.
    pub fn inject_memory_warning(&mut self, level: u8) -> Result<BridgeBatch, SimulatorError> {
        if !self.started {
            return Err(SimulatorError::Config(
                "memory warning injection requires a started session".into(),
            ));
        }
        let mut batch = BridgeBatch::new(Vec::new());
        self.service_memory_warning(&mut batch)?;
        let Some(host) = self.memory_warning.as_mut() else {
            return Err(SimulatorError::Config(
                "ERR_UNSUPPORTED_CAPABILITY: memory warning provider is unavailable on this session"
                    .into(),
            ));
        };
        let session = self.host.session_mut().ok_or(HostSessionError::NotLoaded)?;
        let delivered = host.inject_level(level, session)?;
        batch.messages.extend(delivered.messages);
        // Reconcile any re-entrant subscribe/unsubscribe issued by listeners.
        self.service_memory_warning(&mut batch)?;
        if !batch.messages.is_empty() {
            self.record_dev_console(&batch);
        }
        Ok(batch)
    }

    /// Drain `wx.onMemoryWarning` host subscription calls/cancellations and any
    /// queued OS memory-pressure events without dropping unrelated host requests.
    pub(crate) fn service_memory_warning(
        &mut self,
        batch: &mut BridgeBatch,
    ) -> Result<(), SimulatorError> {
        if self.memory_warning.is_none() {
            return Ok(());
        }
        let session = self.host.session_mut().ok_or(HostSessionError::NotLoaded)?;
        let requests = session.take_host_requests();
        let host = self
            .memory_warning
            .as_mut()
            .expect("checked memory warning host");
        for request in requests {
            if let Some(remaining) = host.handle_request(request, session, batch)? {
                self.pending_host_requests.push(remaining);
            }
        }
        let delivered = host.drain_and_dispatch(session)?;
        if !delivered.messages.is_empty() {
            batch.messages.extend(delivered.messages);
            // A listener may call `wx.onMemoryWarning` or `wx.offMemoryWarning`
            // while handling a warning; reconcile those requests right away.
            let follow_up = session.take_host_requests();
            for request in follow_up {
                if let Some(remaining) = host.handle_request(request, session, batch)? {
                    self.pending_host_requests.push(remaining);
                }
            }
        }
        Ok(())
    }
}
