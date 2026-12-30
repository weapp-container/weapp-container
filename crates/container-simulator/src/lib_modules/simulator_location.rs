impl Simulator {
    /// Simulated development location published to `/api/state`.
    pub fn location_state(&self) -> Option<Value> {
        let location = self.dev_location.as_ref()?;
        let current = location.lock().ok()?;
        Some(crate::dev_location::location_state(&current))
    }

    /// Replace the simulated development location.
    pub fn apply_location_request(&mut self, body: &[u8]) -> Result<(), SimulatorError> {
        let next = crate::dev_location::parse_location_update(body)
            .map_err(|error| SimulatorError::Config(error.message))?;
        let location = self
            .dev_location
            .as_ref()
            .ok_or_else(|| SimulatorError::Config("development location is unavailable".into()))?;
        let mut current = location
            .lock()
            .map_err(|_| SimulatorError::Config("development location is unavailable".into()))?;
        *current = next;
        drop(current);
        let batch = self.deliver_location_update()?;
        if !batch.messages.is_empty() {
            self.record_dev_console(&batch);
        }
        Ok(())
    }
}
