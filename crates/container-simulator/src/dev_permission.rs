//! Development permission grants for location, camera, clipboard, device, and profile.
//!
//! A development session starts with location and camera granted so the
//! existing mock flows keep working. The launcher and player can deny them,
//! and the matching `wx` calls then fail with a permission error.

use container_runtime::ProviderError;
use serde_json::Value;

pub(crate) fn parse_permission_update(body: &[u8]) -> Result<(String, bool), ProviderError> {
    let value: Value = serde_json::from_slice(body)
        .map_err(|_| ProviderError::invalid("permission request must be JSON"))?;
    let permission = value
        .get("permission")
        .and_then(Value::as_str)
        .ok_or_else(|| ProviderError::invalid("permission request requires permission"))?;
    if !matches!(
        permission,
        "location" | "camera" | "clipboard" | "device" | "profile"
    ) {
        return Err(ProviderError::invalid(
            "permission must be location, camera, clipboard, device, or profile",
        ));
    }
    let granted = value
        .get("granted")
        .and_then(Value::as_bool)
        .ok_or_else(|| ProviderError::invalid("permission request requires granted"))?;
    Ok((permission.to_owned(), granted))
}
