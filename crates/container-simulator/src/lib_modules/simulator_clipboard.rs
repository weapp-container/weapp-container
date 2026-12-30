impl Simulator {
    /// Clipboard text published to `/api/state`.
    pub fn clipboard_state(&self) -> Value {
        json!({
            "data": self
                .host
                .session()
                .map(|session| session.clipboard_text())
                .unwrap_or_default()
        })
    }

    /// Replace the session clipboard from a launcher or player request.
    pub fn apply_clipboard_request(&mut self, body: &[u8]) -> Result<(), SimulatorError> {
        let text = crate::dev_clipboard::parse_clipboard_update(body)
            .map_err(|error| SimulatorError::Config(error.message))?;
        let session = self.host.session_mut().ok_or(HostSessionError::NotLoaded)?;
        session
            .replace_clipboard(text)
            .map_err(HostSessionError::from)
            .map_err(SimulatorError::from)
    }
}
