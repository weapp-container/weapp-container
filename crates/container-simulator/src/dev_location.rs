//! Simulated coordinates for development `wx.getLocation`.
//!
//! Headless runs keep the sandbox zero coordinate and the location permission.
//! A development session returns the launcher or player mock and does not
//! require that permission.

use container_runtime::ProviderError;
use serde_json::{json, Map, Value};
use std::sync::{Arc, Mutex};

pub(super) type SharedLocation = Arc<Mutex<SimulatedLocation>>;

#[derive(Clone, Debug, PartialEq)]
pub(super) struct SimulatedLocation {
    pub latitude: f64,
    pub longitude: f64,
    pub speed: f64,
    pub accuracy: f64,
    pub altitude: f64,
    pub vertical_accuracy: f64,
    pub horizontal_accuracy: f64,
}

impl Default for SimulatedLocation {
    fn default() -> Self {
        Self {
            latitude: 0.0,
            longitude: 0.0,
            speed: 0.0,
            accuracy: 0.0,
            altitude: 0.0,
            vertical_accuracy: 0.0,
            horizontal_accuracy: 0.0,
        }
    }
}

pub(super) fn shared_location() -> SharedLocation {
    Arc::new(Mutex::new(SimulatedLocation::default()))
}

pub(super) fn location_state(location: &SimulatedLocation) -> Value {
    json!({
        "latitude": location.latitude,
        "longitude": location.longitude,
        "speed": location.speed,
        "accuracy": location.accuracy,
        "altitude": location.altitude,
        "verticalAccuracy": location.vertical_accuracy,
        "horizontalAccuracy": location.horizontal_accuracy,
    })
}

pub(super) fn validate_get_location(payload: &Map<String, Value>) -> Result<(), ProviderError> {
    match payload.get("type") {
        None => {}
        Some(Value::String(value)) if matches!(value.as_str(), "wgs84" | "gcj02") => {}
        Some(Value::String(value)) => {
            return Err(ProviderError::invalid(format!(
                "wx.getLocation type must be wgs84 or gcj02, got {value}"
            )))
        }
        Some(_) => {
            return Err(ProviderError::invalid(
                "wx.getLocation type must be a string",
            ))
        }
    }
    match payload.get("altitude") {
        None | Some(Value::Bool(_)) => Ok(()),
        Some(_) => Err(ProviderError::invalid(
            "wx.getLocation altitude must be a boolean",
        )),
    }
}

pub(super) fn location_result(
    payload: &Map<String, Value>,
    location: &SharedLocation,
) -> Result<Value, ProviderError> {
    validate_get_location(payload)?;
    let current = location
        .lock()
        .map_err(|_| ProviderError::invalid("development location is unavailable"))?
        .clone();
    let mut result = location_state(&current);
    if let Some(object) = result.as_object_mut() {
        object.insert("errMsg".into(), json!("getLocation:ok"));
    }
    Ok(result)
}

/// Coarsen at the provider boundary: precise coordinates and metadata
/// must never enter a page callback or its bridge trace.
pub(super) fn fuzzy_location_result(
    payload: &Map<String, Value>,
    location: &SharedLocation,
) -> Result<Value, ProviderError> {
    validate_get_location(payload)?;
    let point = location
        .lock()
        .map_err(|_| ProviderError::invalid("development location is unavailable"))?;
    let coarse = |value: f64| (value * 100.0).round() / 100.0;
    Ok(
        json!({"errMsg":"getFuzzyLocation:ok","latitude":coarse(point.latitude),
        "longitude":coarse(point.longitude)}),
    )
}

pub(super) fn location_update_result(
    name: &str,
    payload: &Map<String, Value>,
    sandbox: &mut container_runtime::SandboxProvider,
) -> Result<Value, ProviderError> {
    if name == "wx.startLocationUpdate" {
        match payload.get("type") {
            None => {}
            Some(Value::String(value)) if matches!(value.as_str(), "wgs84" | "gcj02") => {}
            Some(Value::String(value)) => {
                return Err(ProviderError::invalid(format!(
                    "wx.startLocationUpdate type must be wgs84 or gcj02, got {value}"
                )))
            }
            Some(_) => {
                return Err(ProviderError::invalid(
                    "wx.startLocationUpdate type must be a string",
                ))
            }
        }
        sandbox.set_location_updates(true);
        return Ok(json!({"errMsg": "startLocationUpdate:ok"}));
    }
    sandbox.set_location_updates(false);
    Ok(json!({"errMsg": "stopLocationUpdate:ok"}))
}

pub(super) fn headless_location_sample() -> Value {
    location_state(&SimulatedLocation::default())
}

pub(crate) fn parse_location_update(body: &[u8]) -> Result<SimulatedLocation, ProviderError> {
    let value: Value = serde_json::from_slice(body)
        .map_err(|_| ProviderError::invalid("location request must be JSON"))?;
    let latitude = required_number(&value, "latitude")?;
    let longitude = required_number(&value, "longitude")?;
    if !(-90.0..=90.0).contains(&latitude) {
        return Err(ProviderError::invalid(
            "location latitude must be between -90 and 90",
        ));
    }
    if !(-180.0..=180.0).contains(&longitude) {
        return Err(ProviderError::invalid(
            "location longitude must be between -180 and 180",
        ));
    }
    Ok(SimulatedLocation {
        latitude,
        longitude,
        speed: optional_number(&value, "speed")?,
        accuracy: optional_number(&value, "accuracy")?,
        altitude: optional_number(&value, "altitude")?,
        vertical_accuracy: optional_number(&value, "verticalAccuracy")?,
        horizontal_accuracy: optional_number(&value, "horizontalAccuracy")?,
    })
}

fn required_number(value: &Value, key: &str) -> Result<f64, ProviderError> {
    let number = value
        .get(key)
        .and_then(Value::as_f64)
        .ok_or_else(|| ProviderError::invalid(format!("location request requires {key}")))?;
    if !number.is_finite() {
        return Err(ProviderError::invalid(format!(
            "location {key} must be a finite number"
        )));
    }
    Ok(number)
}

fn optional_number(value: &Value, key: &str) -> Result<f64, ProviderError> {
    match value.get(key) {
        None => Ok(0.0),
        Some(_) => required_number(value, key),
    }
}
