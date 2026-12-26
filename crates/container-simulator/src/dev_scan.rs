//! Development `wx.scanCode` waits for a launcher or player result.
//!
//! Headless runs keep the sandbox scan. A development session leaves the call
//! pending until a result is submitted or the scan is cancelled.

use container_runtime::ProviderError;
use serde_json::{json, Map, Value};

const MAX_SCAN_TEXT: usize = 4096;
const SCAN_TYPES: &[&str] = &[
    "QR_CODE",
    "AZTEC",
    "CODABAR",
    "CODE_39",
    "CODE_93",
    "CODE_128",
    "DATA_MATRIX",
    "EAN_8",
    "EAN_13",
    "ITF",
    "MAXICODE",
    "PDF_417",
    "RSS_14",
    "RSS_EXPANDED",
    "UPC_A",
    "UPC_E",
    "UPC_EAN_EXTENSION",
    "WX_CODE",
];

#[derive(Clone, Debug)]
pub(super) struct PendingScan {
    pub call_id: String,
    pub only_from_camera: bool,
    pub scan_types: Vec<String>,
}

pub(super) struct ScanSubmission {
    pub result: String,
    pub scan_type: String,
    pub char_set: String,
    pub path: String,
    pub raw_data: String,
}

pub(super) fn validate_scan_code(
    payload: &Map<String, Value>,
) -> Result<PendingScan, ProviderError> {
    let only_from_camera = match payload.get("onlyFromCamera") {
        None => false,
        Some(Value::Bool(value)) => *value,
        Some(_) => {
            return Err(ProviderError::invalid(
                "wx.scanCode onlyFromCamera must be a boolean",
            ))
        }
    };
    let scan_types = match payload.get("scanType") {
        None => vec![
            "barCode".into(),
            "qrCode".into(),
            "datamatrix".into(),
            "pdf417".into(),
        ],
        Some(value) => {
            let values = value
                .as_array()
                .ok_or_else(|| ProviderError::invalid("wx.scanCode scanType must be an array"))?;
            const ALLOWED: &[&str] = &["barCode", "qrCode", "datamatrix", "pdf417"];
            if values.is_empty()
                || values
                    .iter()
                    .any(|item| item.as_str().is_none_or(|item| !ALLOWED.contains(&item)))
            {
                return Err(ProviderError::invalid(
                    "wx.scanCode scanType contains an unsupported value",
                ));
            }
            values
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        }
    };
    Ok(PendingScan {
        call_id: String::new(),
        only_from_camera,
        scan_types,
    })
}

pub(super) fn scan_state(pending: &PendingScan) -> Value {
    json!({
        "callId": pending.call_id,
        "name": "wx.scanCode",
        "onlyFromCamera": pending.only_from_camera,
        "scanType": pending.scan_types,
    })
}

pub(super) fn parse_scan_request(
    body: &[u8],
) -> Result<(String, bool, Option<ScanSubmission>), ProviderError> {
    let value: Value = serde_json::from_slice(body)
        .map_err(|_| ProviderError::invalid("scan request must be JSON"))?;
    let call_id = value
        .get("callId")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| ProviderError::invalid("scan request requires callId"))?
        .to_owned();
    if value.get("cancel").and_then(Value::as_bool) == Some(true) {
        return Ok((call_id, true, None));
    }
    let result = required_text(&value, "result")?;
    let scan_type = optional_text(&value, "scanType")?.unwrap_or_else(|| "QR_CODE".into());
    if !SCAN_TYPES.contains(&scan_type.as_str()) {
        return Err(ProviderError::invalid(
            "scan request scanType is not a supported scan result type",
        ));
    }
    let char_set = optional_text(&value, "charSet")?.unwrap_or_else(|| "utf-8".into());
    let path = optional_text(&value, "path")?.unwrap_or_default();
    let raw_data = match optional_text(&value, "rawData")? {
        Some(raw_data) => raw_data,
        None => base64_encode(result.as_bytes()),
    };
    Ok((
        call_id,
        false,
        Some(ScanSubmission {
            result,
            scan_type,
            char_set,
            path,
            raw_data,
        }),
    ))
}

pub(super) fn scan_result(
    pending: &PendingScan,
    submission: &ScanSubmission,
) -> Result<Value, ProviderError> {
    if !scan_type_allowed(&pending.scan_types, &submission.scan_type) {
        return Err(ProviderError::invalid(
            "scan result type is outside the requested scanType",
        ));
    }
    Ok(json!({
        "result": submission.result,
        "scanType": submission.scan_type,
        "charSet": submission.char_set,
        "path": submission.path,
        "rawData": submission.raw_data,
        "errMsg": "scanCode:ok",
    }))
}

fn scan_type_allowed(requested: &[String], scan_type: &str) -> bool {
    requested.iter().any(|item| match item.as_str() {
        "qrCode" => matches!(scan_type, "QR_CODE" | "WX_CODE"),
        "datamatrix" => scan_type == "DATA_MATRIX",
        "pdf417" => scan_type == "PDF_417",
        "barCode" => !matches!(scan_type, "QR_CODE" | "WX_CODE" | "DATA_MATRIX" | "PDF_417"),
        _ => false,
    })
}

fn required_text(value: &Value, key: &str) -> Result<String, ProviderError> {
    let text = value
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .ok_or_else(|| ProviderError::invalid(format!("scan request requires {key}")))?;
    if text.len() > MAX_SCAN_TEXT {
        return Err(ProviderError::invalid(format!(
            "scan request {key} exceeds {MAX_SCAN_TEXT} bytes"
        )));
    }
    Ok(text.to_owned())
}

fn optional_text(value: &Value, key: &str) -> Result<Option<String>, ProviderError> {
    match value.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => {
            if text.len() > MAX_SCAN_TEXT {
                return Err(ProviderError::invalid(format!(
                    "scan request {key} exceeds {MAX_SCAN_TEXT} bytes"
                )));
            }
            Ok(Some(text.clone()))
        }
        Some(_) => Err(ProviderError::invalid(format!(
            "scan request {key} must be a string"
        ))),
    }
}

pub(super) fn base64_encode(bytes: &[u8]) -> String {
    const TABLE: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut encoded = String::new();
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0];
        let b1 = chunk.get(1).copied().unwrap_or(0);
        let b2 = chunk.get(2).copied().unwrap_or(0);
        encoded.push(TABLE[(b0 >> 2) as usize] as char);
        encoded.push(TABLE[(((b0 & 0x03) << 4) | (b1 >> 4)) as usize] as char);
        if chunk.len() > 1 {
            encoded.push(TABLE[(((b1 & 0x0f) << 2) | (b2 >> 6)) as usize] as char);
        } else {
            encoded.push('=');
        }
        if chunk.len() > 2 {
            encoded.push(TABLE[(b2 & 0x3f) as usize] as char);
        } else {
            encoded.push('=');
        }
    }
    encoded
}
