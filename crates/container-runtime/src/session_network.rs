use super::*;

impl Session {
    /// Current value returned by `wx.getNetworkType`.
    pub fn network_type(&self) -> NetworkType {
        self.provider.current_network_type()
    }

    /// Update the provider snapshot without delivering a status event.
    pub fn set_network_type(&mut self, network_type: NetworkType) -> Result<(), BridgeError> {
        self.provider
            .update_network_type(network_type)
            .map_err(provider_bridge_error)
    }
}
