use super::*;

impl Session {
    /// Current grants for location, camera, clipboard, device, and profile.
    pub fn permission_snapshot(&self) -> Value {
        self.provider.permission_snapshot()
    }

    /// Grant or deny one development permission.
    pub fn set_permission(&mut self, permission: &str, granted: bool) -> Result<(), BridgeError> {
        self.provider
            .set_permission(permission, granted)
            .map_err(provider_bridge_error)
    }
}
