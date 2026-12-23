impl Simulator {
    /// Current network type published to `/api/state`.
    pub fn network_status_state(&self) -> Value {
        let network_type = self
            .host
            .session()
            .map(|session| session.network_type())
            .unwrap_or(container_runtime::NetworkType::Wifi);
        json!({
            "networkType": network_type.as_str(),
            "isConnected": network_type != container_runtime::NetworkType::None,
        })
    }

    /// Replace the simulated network type and notify registered listeners.
    pub fn apply_network_status_request(&mut self, body: &[u8]) -> Result<(), SimulatorError> {
        let network_type = crate::dev_network_status::parse_network_status_update(body)
            .map_err(|error| SimulatorError::Config(error.message))?;
        let session = self.host.session_mut().ok_or(HostSessionError::NotLoaded)?;
        if session.network_type() == network_type {
            return Ok(());
        }
        let batch = match session.notify_network_status_change(network_type) {
            Ok(batch) => Some(batch),
            Err(error)
                if error.code == container_bridge::BridgeErrorCode::UnsupportedCapability =>
            {
                session
                    .set_network_type(network_type)
                    .map_err(HostSessionError::from)
                    .map_err(SimulatorError::from)?;
                None
            }
            Err(error) => {
                return Err(SimulatorError::from(HostSessionError::from(error)));
            }
        };
        if let Some(batch) = batch {
            self.record_dev_console(&batch);
        }
        Ok(())
    }
}
