//! Local file selection for development `wx.chooseImage` and `wx.chooseMedia`.
//!
//! Headless runs keep the sandbox picker. A development session leaves the
//! call pending until the player or a test supplies files, then stores those
//! bytes as temporary provider files.

use container_runtime::ProviderError;
use serde_json::{json, Map, Value};

pub(super) const MAX_MEDIA_FILE_BYTES: usize = 2 * 1024 * 1024;
const MAX_MEDIA_FILES: usize = 9;

#[derive(Clone, Debug)]
pub(super) struct PendingMediaPick {
    pub call_id: String,
    pub name: String,
    pub count: usize,
    pub media_types: Vec<String>,
}

pub(super) struct ChosenMediaFile {
    pub name: String,
    pub bytes: Vec<u8>,
}

pub(super) fn validate_media_picker(
    name: &str,
    payload: &Map<String, Value>,
) -> Result<PendingMediaPick, ProviderError> {
    let count = match payload.get("count") {
        None => MAX_MEDIA_FILES,
        Some(Value::Number(value)) => value
            .as_u64()
            .filter(|value| (1..=MAX_MEDIA_FILES as u64).contains(value))
            .ok_or_else(|| {
                ProviderError::invalid(format!("{name} count must be an integer between 1 and 9"))
            })? as usize,
        Some(_) => {
            return Err(ProviderError::invalid(format!(
                "{name} count must be an integer between 1 and 9"
            )))
        }
    };
    if name == "wx.chooseMedia" {
        string_options(payload, "mediaType", &["image", "video", "mix"], name)?;
        string_options(payload, "sourceType", &["album", "camera"], name)?;
        if let Some(camera) = payload.get("camera") {
            let camera = camera.as_str().ok_or_else(|| {
                ProviderError::invalid("wx.chooseMedia camera must be front or back")
            })?;
            if !matches!(camera, "front" | "back") {
                return Err(ProviderError::invalid(
                    "wx.chooseMedia camera must be front or back",
                ));
            }
        }
    } else {
        string_options(payload, "sizeType", &["original", "compressed"], name)?;
        string_options(payload, "sourceType", &["album", "camera"], name)?;
    }
    let media_types = if name == "wx.chooseImage" {
        vec!["image".into()]
    } else {
        payload
            .get("mediaType")
            .and_then(Value::as_array)
            .map(|values| {
                values
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect::<Vec<_>>()
            })
            .filter(|values| !values.is_empty())
            .unwrap_or_else(|| vec!["image".into(), "video".into()])
    };
    Ok(PendingMediaPick {
        call_id: String::new(),
        name: name.to_owned(),
        count,
        media_types,
    })
}

pub(super) fn media_picker_state(pending: &PendingMediaPick) -> Value {
    json!({
        "callId": pending.call_id,
        "name": pending.name,
        "count": pending.count,
        "mediaType": pending.media_types,
    })
}

pub(super) fn parse_media_request(
    body: &[u8],
) -> Result<(String, bool, Vec<ChosenMediaFile>), ProviderError> {
    let value: Value = serde_json::from_slice(body)
        .map_err(|_| ProviderError::invalid("media request must be JSON"))?;
    let call_id = value
        .get("callId")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| ProviderError::invalid("media request requires callId"))?
        .to_owned();
    if value.get("cancel").and_then(Value::as_bool) == Some(true) {
        return Ok((call_id, true, Vec::new()));
    }
    let files = value
        .get("files")
        .and_then(Value::as_array)
        .ok_or_else(|| ProviderError::invalid("media request requires files"))?;
    if files.is_empty() {
        return Err(ProviderError::invalid("media request requires files"));
    }
    let mut chosen = Vec::new();
    for file in files {
        let name = file
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("media")
            .to_owned();
        let data = file
            .get("data")
            .and_then(Value::as_str)
            .ok_or_else(|| ProviderError::invalid("media file requires base64 data"))?;
        let bytes = decode_base64(data)?;
        if bytes.len() > MAX_MEDIA_FILE_BYTES {
            return Err(ProviderError::invalid(format!(
                "media file exceeds {MAX_MEDIA_FILE_BYTES} bytes"
            )));
        }
        chosen.push(ChosenMediaFile { name, bytes });
    }
    Ok((call_id, false, chosen))
}

pub(super) fn media_result(
    pending: &PendingMediaPick,
    files: &[(String, usize, String)],
) -> Result<Value, ProviderError> {
    if files.is_empty() || files.len() > pending.count {
        return Err(ProviderError::invalid(format!(
            "{} accepts 1 to {} files",
            pending.name, pending.count
        )));
    }
    let mut temp_files = Vec::new();
    let mut temp_paths = Vec::new();
    let mut saw_image = false;
    let mut saw_video = false;
    for (path, size, file_type) in files {
        if !pending.media_types.iter().any(|allowed| {
            allowed == "mix" || allowed == file_type || (allowed == "image" && file_type == "image")
        }) {
            return Err(ProviderError::invalid(format!(
                "{} does not accept {file_type} files",
                pending.name
            )));
        }
        saw_image |= file_type == "image";
        saw_video |= file_type == "video";
        temp_paths.push(Value::String(path.clone()));
        if pending.name == "wx.chooseImage" {
            temp_files.push(json!({"path": path, "size": size}));
        } else {
            temp_files.push(json!({
                "tempFilePath": path,
                "size": size,
                "fileType": file_type,
            }));
        }
    }
    let mut result = json!({
        "tempFiles": temp_files,
        "tempFilePaths": temp_paths,
        "errMsg": format!("{}:ok", pending.name),
    });
    if pending.name == "wx.chooseMedia" {
        result["type"] = json!(if saw_image && saw_video {
            "mix"
        } else if saw_video {
            "video"
        } else {
            "image"
        });
    }
    Ok(result)
}

pub(super) fn media_file_type(name: &str, bytes: &[u8]) -> &'static str {
    let lower = name.to_ascii_lowercase();
    if lower.ends_with(".mp4")
        || lower.ends_with(".mov")
        || lower.ends_with(".m4v")
        || bytes.starts_with(b"\0\0\0") && bytes.get(4..8) == Some(b"ftyp")
    {
        "video"
    } else {
        "image"
    }
}

fn string_options(
    payload: &Map<String, Value>,
    key: &str,
    allowed: &[&str],
    name: &str,
) -> Result<(), ProviderError> {
    let Some(value) = payload.get(key) else {
        return Ok(());
    };
    let values = value
        .as_array()
        .ok_or_else(|| ProviderError::invalid(format!("{name} {key} must be an array")))?;
    if values.is_empty()
        || values
            .iter()
            .any(|item| item.as_str().is_none_or(|item| !allowed.contains(&item)))
    {
        return Err(ProviderError::invalid(format!(
            "{name} {key} contains an unsupported value"
        )));
    }
    Ok(())
}

pub(super) fn decode_base64(input: &str) -> Result<Vec<u8>, ProviderError> {
    let filtered: Vec<u8> = input
        .bytes()
        .filter(|byte| !byte.is_ascii_whitespace())
        .collect();
    if !filtered.len().is_multiple_of(4) {
        return Err(ProviderError::invalid(
            "media file data is not valid base64",
        ));
    }
    let mut output = Vec::with_capacity(filtered.len() / 4 * 3);
    for chunk in filtered.as_chunks::<4>().0 {
        let mut values = [0_u8; 4];
        let mut padding = 0;
        for (index, byte) in chunk.iter().enumerate() {
            values[index] = match byte {
                b'A'..=b'Z' => byte - b'A',
                b'a'..=b'z' => byte - b'a' + 26,
                b'0'..=b'9' => byte - b'0' + 52,
                b'+' => 62,
                b'/' => 63,
                b'=' if index >= 2 => {
                    padding += 1;
                    0
                }
                _ => {
                    return Err(ProviderError::invalid(
                        "media file data is not valid base64",
                    ))
                }
            };
        }
        output.push((values[0] << 2) | (values[1] >> 4));
        if padding < 2 {
            output.push((values[1] << 4) | (values[2] >> 2));
        }
        if padding < 1 {
            output.push((values[2] << 6) | values[3]);
        }
    }
    Ok(output)
}
