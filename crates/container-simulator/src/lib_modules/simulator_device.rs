impl Simulator {
    /// Device state published to `/api/state`.
    pub fn device_state(&self) -> Value {
        self.host
            .session()
            .map(|session| session.device_snapshot())
            .unwrap_or_else(|| {
                json!({
                    "brightness": 1.0,
                    "keepScreenOn": false,
                    "batteryLevel": 100,
                    "batteryCharging": false,
                    "vibrations": [],
                })
            })
    }

    /// Replace simulated brightness or battery from a launcher or player request.
    pub fn apply_device_request(&mut self, body: &[u8]) -> Result<(), SimulatorError> {
        let update = crate::dev_device::parse_device_update(body)
            .map_err(|error| SimulatorError::Config(error.message))?;
        let session = self.host.session_mut().ok_or(HostSessionError::NotLoaded)?;
        if let Some(brightness) = update.brightness {
            session
                .set_screen_brightness(brightness)
                .map_err(HostSessionError::from)
                .map_err(SimulatorError::from)?;
        }
        if let Some(level) = update.battery_level {
            session
                .set_battery(level, update.battery_charging.unwrap_or(false))
                .map_err(HostSessionError::from)
                .map_err(SimulatorError::from)?;
        }
        Ok(())
    }
}
