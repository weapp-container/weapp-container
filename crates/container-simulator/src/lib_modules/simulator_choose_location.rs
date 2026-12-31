impl Simulator {
    /// Pending development place choice published to `/api/state`.
    pub fn choose_location_state(&self) -> Option<Value> {
        self.pending_choose_location
            .as_ref()
            .map(crate::dev_choose_location::choose_location_state)
    }

    /// Last place opened by development `wx.openLocation`.
    pub fn opened_location_state(&self) -> Option<Value> {
        let opened = self.dev_opened_location.as_ref()?;
        let current = opened.lock().ok()?;
        current
            .as_ref()
            .map(crate::dev_choose_location::opened_location_state)
    }

    /// Last share request recorded by development `wx.shareAppMessage` / `wx.shareTimeline`.
    pub fn share_app_message_state(&self) -> Option<Value> {
        let shared = self.dev_last_share.as_ref()?;
        crate::dev_share::share_state(shared)
    }

    /// Complete or cancel the pending development place choice.
    pub fn apply_choose_location_request(
        &mut self,
        body: &[u8],
    ) -> Result<BridgeBatch, SimulatorError> {
        let (call_id, cancel, place) = crate::dev_choose_location::parse_choose_location_request(body)
            .map_err(|error| SimulatorError::Config(error.message))?;
        let Some(pending) = self.pending_choose_location.clone() else {
            return Ok(BridgeBatch::new(Vec::new()));
        };
        if pending.call_id != call_id {
            return Ok(BridgeBatch::new(Vec::new()));
        }
        self.pending_choose_location = None;
        let result = if cancel {
            Err(container_runtime::ProviderError::cancelled("cancel"))
        } else if self.permission_state()["location"] != true {
            Err(container_runtime::ProviderError::permission("location"))
        } else {
            Ok(crate::dev_choose_location::choose_location_result(
                place
                    .as_ref()
                    .expect("place is present when the request is not a cancel"),
            ))
        };
        let session = self.host.session_mut().ok_or(HostSessionError::NotLoaded)?;
        let batch = session
            .complete_host_call(&pending.call_id, result)
            .map_err(HostSessionError::from)
            .map_err(SimulatorError::from)?;
        self.record_dev_console(&batch);
        Ok(batch)
    }

    fn hold_choose_location(
        &mut self,
        call_id: String,
        payload: &Map<String, Value>,
    ) -> Result<(), container_runtime::ProviderError> {
        if self.pending_choose_location.is_some() {
            return Err(container_runtime::ProviderError::invalid(
                "a location choice is already open",
            ));
        }
        let mut pending = crate::dev_choose_location::validate_choose_location(payload)?;
        pending.call_id = call_id;
        self.pending_choose_location = Some(pending);
        Ok(())
    }
}
