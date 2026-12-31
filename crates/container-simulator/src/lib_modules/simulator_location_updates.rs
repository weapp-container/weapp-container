impl Simulator {
    /// Whether the current session is delivering location updates.
    pub fn location_updates_active(&self) -> bool {
        self.host
            .session()
            .is_some_and(|session| session.location_updates_active())
    }

    /// Deliver the current location when updates are active and the sample changed.
    pub(crate) fn deliver_location_update(&mut self) -> Result<BridgeBatch, SimulatorError> {
        if std::mem::take(&mut self.dev_wx.location_denied) {
            let session = self.host.session_mut().ok_or(HostSessionError::NotLoaded)?;
            // GeolocationPositionError.PERMISSION_DENIED. Only the native
            // permission owner can generate this terminal observation.
            return Ok(session.preview_event("location", json!({
                "api":"wx.onLocationChangeError", "value":{"errCode":1}
            }))?);
        }
        let active = self.location_updates_active();
        if !active {
            self.last_location_update = None;
            return Ok(BridgeBatch::new(Vec::new()));
        }
        let sample = self.current_location_sample();
        if self.last_location_update.as_ref() == Some(&sample) {
            return Ok(BridgeBatch::new(Vec::new()));
        }
        let Some(session) = self.host.session_mut() else {
            return Ok(BridgeBatch::new(Vec::new()));
        };
        let batch = match session.notify_location_change(sample.clone()) {
            Ok(batch) => batch,
            Err(error) if error.code == container_bridge::BridgeErrorCode::UnsupportedCapability => {
                return Ok(BridgeBatch::new(Vec::new()));
            }
            Err(error) => return Err(SimulatorError::from(HostSessionError::from(error))),
        };
        self.last_location_update = Some(sample);
        Ok(batch)
    }

    fn current_location_sample(&self) -> Value {
        if let Some(location) = self.dev_location.as_ref() {
            if let Ok(current) = location.lock() {
                return crate::dev_location::location_state(&current);
            }
        }
        crate::dev_location::headless_location_sample()
    }
}
