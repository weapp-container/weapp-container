impl Simulator {
    /// Pending development media picker published to `/api/state`.
    pub fn media_picker_state(&self) -> Option<Value> {
        self.pending_media
            .as_ref()
            .map(crate::dev_media::media_picker_state)
    }

    /// Complete or cancel the pending development media picker.
    pub fn apply_media_request(&mut self, body: &[u8]) -> Result<BridgeBatch, SimulatorError> {
        let (call_id, cancel, files) =
            crate::dev_media::parse_media_request(body).map_err(|error| {
                SimulatorError::Config(error.message)
            })?;
        let Some(pending) = self.pending_media.clone() else {
            return Ok(BridgeBatch::new(Vec::new()));
        };
        if pending.call_id != call_id {
            return Ok(BridgeBatch::new(Vec::new()));
        }
        self.pending_media = None;
        let result = if cancel {
            Err(container_runtime::ProviderError::cancelled("cancel"))
        } else {
            self.store_chosen_media(&pending, files)
        };
        let session = self.host.session_mut().ok_or(HostSessionError::NotLoaded)?;
        let batch = session
            .complete_host_call(&pending.call_id, result)
            .map_err(HostSessionError::from)
            .map_err(SimulatorError::from)?;
        self.record_dev_console(&batch);
        Ok(batch)
    }

    fn store_chosen_media(
        &mut self,
        pending: &crate::dev_media::PendingMediaPick,
        files: Vec<crate::dev_media::ChosenMediaFile>,
    ) -> Result<Value, container_runtime::ProviderError> {
        let mut stored = Vec::new();
        for file in files {
            let file_type = crate::dev_media::media_file_type(&file.name, &file.bytes);
            let path = format!("temp/{}", container_ir::hex_digest(&file.bytes));
            let size = file.bytes.len();
            let session = self
                .host
                .session_mut()
                .ok_or_else(|| container_runtime::ProviderError::invalid("session is not loaded"))?;
            session.store_provider_file(&path, file.bytes)?;
            stored.push((path, size, file_type.to_owned()));
        }
        crate::dev_media::media_result(pending, &stored)
    }

    fn hold_media_picker(
        &mut self,
        call_id: String,
        name: &str,
        payload: &Map<String, Value>,
    ) -> Result<(), container_runtime::ProviderError> {
        if self.pending_media.is_some() {
            return Err(container_runtime::ProviderError::invalid(
                "a media picker is already open",
            ));
        }
        let mut pending = crate::dev_media::validate_media_picker(name, payload)?;
        pending.call_id = call_id;
        self.pending_media = Some(pending);
        Ok(())
    }
}
