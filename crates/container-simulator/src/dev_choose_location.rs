//! Development `wx.chooseLocation` waits for a submitted place.
//!
//! Headless runs keep the sandbox permission and the empty place. A development
//! session leaves `wx.chooseLocation` pending until a place is submitted or the
//! choice is cancelled. `wx.openLocation` completes immediately and records the
//! place the page asked to open.

use container_runtime::ProviderError;
use serde_json::{json, Map, Value};
use std::sync::{Arc, Mutex};

const MAX_PLACE_TEXT: usize = 256;

pub(super) type SharedOpenedLocation = Arc<Mutex<Option<OpenedLocation>>>;

#[derive(Clone, Debug)]
pub(super) struct PendingChooseLocation {
    pub call_id: String,
    pub latitude: Option<f64>,
    pub longitude: Option<f64>,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct ChosenPlace {
    pub name: String,
    pub address: String,
    pub latitude: f64,
    pub longitude: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct OpenedLocation {
    pub latitude: f64,
    pub longitude: f64,
    pub scale: f64,
    pub name: String,
    pub address: String,
}

pub(super) fn shared_opened_location() -> SharedOpenedLocation {
    Arc::new(Mutex::new(None))
}

pub(super) fn validate_choose_location(
    payload: &Map<String, Value>,
) -> Result<PendingChooseLocation, ProviderError> {
    Ok(PendingChooseLocation {
        call_id: String::new(),
        latitude: optional_coordinate(payload, "wx.chooseLocation", "latitude", -90.0, 90.0)?,
        longitude: optional_coordinate(payload, "wx.chooseLocation", "longitude", -180.0, 180.0)?,
    })
}

pub(super) fn choose_location_state(pending: &PendingChooseLocation) -> Value {
    json!({
        "callId": pending.call_id,
        "name": "wx.chooseLocation",
        "latitude": pending.latitude,
        "longitude": pending.longitude,
    })
}

pub(super) fn parse_choose_location_request(
    body: &[u8],
) -> Result<(String, bool, Option<ChosenPlace>), ProviderError> {
    let value: Value = serde_json::from_slice(body)
        .map_err(|_| ProviderError::invalid("choose location request must be JSON"))?;
    let call_id = value
        .get("callId")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| ProviderError::invalid("choose location request requires callId"))?
        .to_owned();
    if value.get("cancel").and_then(Value::as_bool) == Some(true) {
        return Ok((call_id, true, None));
    }
    let object = value
        .as_object()
        .ok_or_else(|| ProviderError::invalid("choose location request must be an object"))?;
    Ok((
        call_id,
        false,
        Some(ChosenPlace {
            name: optional_text(object, "name")?,
            address: optional_text(object, "address")?,
            latitude: required_coordinate(object, "latitude", -90.0, 90.0)?,
            longitude: required_coordinate(object, "longitude", -180.0, 180.0)?,
        }),
    ))
}

pub(super) fn choose_location_result(place: &ChosenPlace) -> Value {
    json!({
        "name": place.name,
        "address": place.address,
        "latitude": place.latitude,
        "longitude": place.longitude,
        "errMsg": "chooseLocation:ok",
    })
}

pub(super) fn open_location_result(
    payload: &Map<String, Value>,
    opened: &SharedOpenedLocation,
) -> Result<Value, ProviderError> {
    let place = OpenedLocation {
        latitude: required_coordinate(payload, "latitude", -90.0, 90.0).map_err(|_| {
            ProviderError::invalid("wx.openLocation latitude must be a number between -90 and 90")
        })?,
        longitude: required_coordinate(payload, "longitude", -180.0, 180.0).map_err(|_| {
            ProviderError::invalid(
                "wx.openLocation longitude must be a number between -180 and 180",
            )
        })?,
        scale: open_location_scale(payload)?,
        name: optional_open_text(payload, "name")?,
        address: optional_open_text(payload, "address")?,
    };
    let mut current = opened
        .lock()
        .map_err(|_| ProviderError::invalid("development location is unavailable"))?;
    *current = Some(place);
    Ok(json!({"errMsg": "openLocation:ok"}))
}

pub(super) fn opened_location_state(place: &OpenedLocation) -> Value {
    json!({
        "latitude": place.latitude,
        "longitude": place.longitude,
        "scale": place.scale,
        "name": place.name,
        "address": place.address,
    })
}

fn open_location_scale(payload: &Map<String, Value>) -> Result<f64, ProviderError> {
    match payload.get("scale") {
        None => Ok(18.0),
        Some(value) => {
            let scale = value
                .as_f64()
                .filter(|scale| scale.is_finite())
                .ok_or_else(|| {
                    ProviderError::invalid(
                        "wx.openLocation scale must be a number between 5 and 18",
                    )
                })?;
            if !(5.0..=18.0).contains(&scale) {
                return Err(ProviderError::invalid(
                    "wx.openLocation scale must be a number between 5 and 18",
                ));
            }
            Ok(scale)
        }
    }
}

fn optional_coordinate(
    payload: &Map<String, Value>,
    api: &str,
    key: &str,
    min: f64,
    max: f64,
) -> Result<Option<f64>, ProviderError> {
    match payload.get(key) {
        None => Ok(None),
        Some(_) => required_coordinate(payload, key, min, max)
            .map(Some)
            .map_err(|_| {
                ProviderError::invalid(format!(
                    "{api} {key} must be a number between {min} and {max}"
                ))
            }),
    }
}

fn required_coordinate(
    payload: &Map<String, Value>,
    key: &str,
    min: f64,
    max: f64,
) -> Result<f64, ProviderError> {
    let number = payload
        .get(key)
        .and_then(Value::as_f64)
        .filter(|number| number.is_finite())
        .ok_or_else(|| {
            ProviderError::invalid(format!("choose location request requires a finite {key}"))
        })?;
    if !(min..=max).contains(&number) {
        return Err(ProviderError::invalid(format!(
            "choose location {key} must be between {min} and {max}"
        )));
    }
    Ok(number)
}

fn optional_text(payload: &Map<String, Value>, key: &str) -> Result<String, ProviderError> {
    match payload.get(key) {
        None | Some(Value::Null) => Ok(String::new()),
        Some(Value::String(text)) => {
            if text.len() > MAX_PLACE_TEXT {
                return Err(ProviderError::invalid(format!(
                    "choose location request {key} exceeds {MAX_PLACE_TEXT} bytes"
                )));
            }
            Ok(text.clone())
        }
        Some(_) => Err(ProviderError::invalid(format!(
            "choose location request {key} must be a string"
        ))),
    }
}

fn optional_open_text(payload: &Map<String, Value>, key: &str) -> Result<String, ProviderError> {
    match payload.get(key) {
        None | Some(Value::Null) => Ok(String::new()),
        Some(Value::String(text)) => {
            if text.len() > MAX_PLACE_TEXT {
                return Err(ProviderError::invalid(format!(
                    "wx.openLocation {key} exceeds {MAX_PLACE_TEXT} bytes"
                )));
            }
            Ok(text.clone())
        }
        Some(_) => Err(ProviderError::invalid(format!(
            "wx.openLocation {key} must be a string"
        ))),
    }
}
