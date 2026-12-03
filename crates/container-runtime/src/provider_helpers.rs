use super::*;

/// Validate and record a share request without pretending that a native
/// share sheet was shown or that the user completed a share. The deterministic
/// provider is intentionally side-effect free beyond this typed snapshot.
pub(super) fn share_call(
    provider: &mut SandboxProvider,
    name: &str,
    payload: &Map<String, Value>,
    context: &ProviderContext,
) -> Result<Value, ProviderError> {
    provider.check_operation_context(name, payload, context)?;
    if !provider.permissions.get("share").copied().unwrap_or(true) {
        return Err(ProviderError::permission("share"));
    }

    let optional_string = |key: &str| -> Result<Option<String>, ProviderError> {
        match payload.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::String(value)) => Ok(Some(value.clone())),
            Some(_) => Err(ProviderError::invalid(format!(
                "{name} {key} must be a string when provided"
            ))),
        }
    };
    let title = optional_string("title")?;
    let path = optional_string("path")?;
    if path.as_deref().is_some_and(|value| value.trim().is_empty()) {
        return Err(ProviderError::invalid(format!(
            "{name} path must be non-empty when provided"
        )));
    }
    let image_url = optional_string("imageUrl")?;
    let query = optional_string("query")?;
    let template_id = optional_string("templateId")?;
    if template_id
        .as_deref()
        .is_some_and(|value| value.trim().is_empty())
    {
        return Err(ProviderError::invalid(format!(
            "{name} templateId must be non-empty when provided"
        )));
    }
    let extra_data = match payload.get("extraData") {
        None | Some(Value::Null) => None,
        Some(Value::Object(value)) => Some(Value::Object(value.clone())),
        Some(_) => {
            return Err(ProviderError::invalid(format!(
                "{name} extraData must be an object when provided"
            )))
        }
    };
    let menus = match payload.get("menus") {
        None | Some(Value::Null) => None,
        Some(Value::Array(values)) => {
            let mut result = Vec::with_capacity(values.len());
            for value in values {
                let Some(value) = value.as_str() else {
                    return Err(ProviderError::invalid(format!(
                        "{name} menus must contain strings"
                    )));
                };
                if value.trim().is_empty() {
                    return Err(ProviderError::invalid(format!(
                        "{name} menus must contain non-empty strings"
                    )));
                }
                result.push(value.to_owned());
            }
            Some(result)
        }
        Some(_) => {
            return Err(ProviderError::invalid(format!(
                "{name} menus must be an array when provided"
            )))
        }
    };
    let request = ShareRequest {
        api: name.to_owned(),
        title,
        path,
        image_url,
        query,
        template_id,
        extra_data,
        menus,
    };
    provider.last_share = Some(request);
    Ok(json!({"errMsg": format!("{name}:ok")}))
}

pub(super) fn normalize_path(path: &str) -> String {
    path.replace('\\', "/")
        .trim_start_matches("wxfile://")
        .trim_start_matches('/')
        .to_string()
}

pub(super) fn nonnegative_number(value: &Value, name: &str) -> Result<f64, ProviderError> {
    let number = value
        .as_f64()
        .ok_or_else(|| ProviderError::invalid(format!("{name} must be a number")))?;
    if !number.is_finite() || number < 0.0 {
        return Err(ProviderError::invalid(format!(
            "{name} must be a finite non-negative number"
        )));
    }
    Ok(number)
}

pub(super) fn is_hex_color(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() == 7 && bytes[0] == b'#' && bytes[1..].iter().all(u8::is_ascii_hexdigit)
}

pub(super) fn hex_digest_md5(bytes: &[u8]) -> String {
    let digest = Md5::digest(bytes);
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub(super) fn hex_digest_sha1(bytes: &[u8]) -> String {
    let digest = Sha1::digest(bytes);
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub(crate) fn base64_encode(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut output = String::new();
    for chunk in bytes.chunks(3) {
        let a = chunk[0] as u32;
        let b = chunk.get(1).copied().unwrap_or(0) as u32;
        let c = chunk.get(2).copied().unwrap_or(0) as u32;
        let value = (a << 16) | (b << 8) | c;
        output.push(TABLE[((value >> 18) & 63) as usize] as char);
        output.push(TABLE[((value >> 12) & 63) as usize] as char);
        output.push(if chunk.len() > 1 {
            TABLE[((value >> 6) & 63) as usize] as char
        } else {
            '='
        });
        output.push(if chunk.len() > 2 {
            TABLE[(value & 63) as usize] as char
        } else {
            '='
        });
    }
    output
}

pub(super) fn base64_decode(value: &str) -> Option<Vec<u8>> {
    let mut output = Vec::with_capacity(value.len() * 3 / 4);
    let mut quartet = [0u8; 4];
    let mut count = 0;
    for byte in value.bytes().filter(|byte| !byte.is_ascii_whitespace()) {
        quartet[count] = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => 64,
            _ => return None,
        };
        count += 1;
        if count == 4 {
            if quartet[0] == 64 || quartet[1] == 64 {
                return None;
            }
            output.push((quartet[0] << 2) | (quartet[1] >> 4));
            if quartet[2] != 64 {
                output.push((quartet[1] << 4) | (quartet[2] >> 2));
                if quartet[3] != 64 {
                    output.push((quartet[2] << 6) | quartet[3]);
                }
            } else if quartet[3] != 64 {
                return None;
            }
            count = 0;
        }
    }
    if count != 0 {
        return None;
    }
    Some(output)
}

pub(super) fn response_body_bytes(value: Option<&Value>) -> Vec<u8> {
    match value {
        Some(Value::String(text)) => text.as_bytes().to_vec(),
        Some(value) => serde_json::to_vec(value).unwrap_or_default(),
        None => Vec::new(),
    }
}
