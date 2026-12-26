impl Simulator {
    /// Permission grants published to `/api/state`.
    pub fn permission_state(&self) -> Value {
        self.host
            .session()
            .map(|session| session.permission_snapshot())
            .unwrap_or_else(|| {
                json!({
                    "location": false,
                    "camera": false,
                    "clipboard": true,
                    "device": true,
                    "profile": false,
                })
            })
    }

    /// Grant or deny one development permission.
    pub fn apply_permission_request(&mut self, body: &[u8]) -> Result<(), SimulatorError> {
        let (permission, granted) = crate::dev_permission::parse_permission_update(body)
            .map_err(|error| SimulatorError::Config(error.message))?;
        let revoked = permission == "location" && !granted && self.location_updates_active();
        let session = self.host.session_mut().ok_or(HostSessionError::NotLoaded)?;
        session.set_permission(&permission, granted).map_err(HostSessionError::from)?;
        if revoked {
            self.last_location_update = None;
            self.dev_wx.location_denied = self.config.browser_view_enabled
                && self.config.dev_network && !self.manifest.is_game()
                && self.current_renderer_profile() == RendererProfile::WebView;
        }
        Ok(())
    }
}
