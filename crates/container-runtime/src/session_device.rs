use super::*;

impl Session {
    /// Brightness, battery, keep-screen-on, and recent vibrations.
    pub fn device_snapshot(&self) -> Value {
        self.provider.device_snapshot()
    }

    /// Replace the value returned by `wx.getScreenBrightness`.
    pub fn set_screen_brightness(&mut self, value: f64) -> Result<(), BridgeError> {
        self.provider
            .set_screen_brightness(value)
            .map_err(provider_bridge_error)
    }

    /// Replace the values returned by `wx.getBatteryInfo`.
    pub fn set_battery(&mut self, level: u8, charging: bool) -> Result<(), BridgeError> {
        self.provider
            .set_battery(level, charging)
            .map_err(provider_bridge_error)
    }
}
