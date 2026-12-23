impl Simulator {
    /// Pending development scan published to `/api/state`.
    pub fn scan_code_state(&self) -> Option<Value> {
        self.pending_scan
            .as_ref()
            .map(crate::dev_scan::scan_state)
    }

    /// Complete or cancel the pending development scan.
    pub fn apply_scan_request(&mut self, body: &[u8]) -> Result<BridgeBatch, SimulatorError> {
        let (call_id, cancel, submission) =
            crate::dev_scan::parse_scan_request(body).map_err(|error| {
                SimulatorError::Config(error.message)
            })?;
        let Some(pending) = self.pending_scan.clone() else {
            return Ok(BridgeBatch::new(Vec::new()));
        };
        if pending.call_id != call_id {
            return Ok(BridgeBatch::new(Vec::new()));
        }
        self.pending_scan = None;
        let result = if cancel {
            Err(container_runtime::ProviderError::cancelled("cancel"))
        } else {
            crate::dev_scan::scan_result(
                &pending,
                submission
                    .as_ref()
                    .expect("scan submission is present when the request is not a cancel"),
            )
        };
        let session = self.host.session_mut().ok_or(HostSessionError::NotLoaded)?;
        let batch = session
            .complete_host_call(&pending.call_id, result)
            .map_err(HostSessionError::from)
            .map_err(SimulatorError::from)?;
        self.record_dev_console(&batch);
        Ok(batch)
    }

    fn hold_scan_code(
        &mut self,
        call_id: String,
        payload: &Map<String, Value>,
    ) -> Result<(), container_runtime::ProviderError> {
        if self.pending_scan.is_some() {
            return Err(container_runtime::ProviderError::invalid(
                "a scan is already open",
            ));
        }
        let mut pending = crate::dev_scan::validate_scan_code(payload)?;
        pending.call_id = call_id;
        self.pending_scan = Some(pending);
        Ok(())
    }
}
