//! Simulated device state for brightness, battery, and vibration inspection.
//!
//! The page can change brightness, keep-screen-on, and vibration through the
//! existing `wx` APIs. The launcher and player can also set brightness and
//! battery so a later page read sees the new values.

use container_runtime::ProviderError;
use serde_json::Value;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct DeviceUpdate {
    pub brightness: Option<f64>,
    pub battery_level: Option<u8>,
    pub battery_charging: Option<bool>,
}

pub(crate) fn parse_device_update(body: &[u8]) -> Result<DeviceUpdate, ProviderError> {
    let value: Value = serde_json::from_slice(body)
        .map_err(|_| ProviderError::invalid("device request must be JSON"))?;
    let brightness = match value.get("brightness") {
        None => None,
        Some(value) => {
            let brightness = value.as_f64().ok_or_else(|| {
                ProviderError::invalid("device brightness must be a number between 0 and 1")
            })?;
            if !brightness.is_finite() || !(0.0..=1.0).contains(&brightness) {
                return Err(ProviderError::invalid(
                    "device brightness must be a number between 0 and 1",
                ));
            }
            Some(brightness)
        }
    };
    let battery_level = match value.get("batteryLevel") {
        None => None,
        Some(value) => {
            let level = value.as_u64().ok_or_else(|| {
                ProviderError::invalid("device batteryLevel must be an integer between 0 and 100")
            })?;
            if level > 100 {
                return Err(ProviderError::invalid(
                    "device batteryLevel must be an integer between 0 and 100",
                ));
            }
            Some(level as u8)
        }
    };
    let battery_charging =
        match value.get("batteryCharging") {
            None => None,
            Some(value) => Some(value.as_bool().ok_or_else(|| {
                ProviderError::invalid("device batteryCharging must be a boolean")
            })?),
        };
    if brightness.is_none() && battery_level.is_none() && battery_charging.is_none() {
        return Err(ProviderError::invalid(
            "device request requires brightness or battery",
        ));
    }
    if battery_charging.is_some() && battery_level.is_none() {
        return Err(ProviderError::invalid(
            "device batteryCharging requires batteryLevel",
        ));
    }
    Ok(DeviceUpdate {
        brightness,
        battery_level,
        battery_charging,
    })
}
