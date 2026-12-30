//! Real `wx.uploadFile` and `wx.downloadFile` HTTP for development sessions.

use crate::dev_network::{network_error, request, response_header_map, unix_now_ns, MAX_BODY};
use container_runtime::{HostApiProvider, ProviderError, SandboxProvider};
use reqwest::{
    header::{HeaderMap, HeaderName, HeaderValue, CONTENT_TYPE},
    multipart::{Form, Part},
    Client, Url,
};
use serde_json::{json, Map, Value};
use std::time::Duration;

pub(super) fn validate_transfer(
    name: &str,
    payload: &Map<String, Value>,
    sandbox: &SandboxProvider,
) -> Result<(), ProviderError> {
    let url = payload
        .get("url")
        .and_then(Value::as_str)
        .filter(|url| !url.is_empty())
        .ok_or_else(|| ProviderError::invalid(format!("{name} requires url")))?;
    parse_http_url(url)?;
    if name == "wx.uploadFile" {
        let file_path = payload
            .get("filePath")
            .and_then(Value::as_str)
            .filter(|path| !path.is_empty())
            .ok_or_else(|| ProviderError::invalid("wx.uploadFile requires filePath"))?;
        payload
            .get("name")
            .and_then(Value::as_str)
            .filter(|name| !name.is_empty())
            .ok_or_else(|| ProviderError::invalid("wx.uploadFile requires name"))?;
        if sandbox.provider_file(file_path).is_none() {
            return Err(ProviderError::invalid(format!(
                "wx.uploadFile file not found: {file_path}"
            )));
        }
    }
    Ok(())
}

pub(super) async fn dispatch_http(
    client: &Client,
    payload: Value,
    deadline_ns: Option<u64>,
    file: Option<Vec<u8>>,
) -> Result<Value, ProviderError> {
    match payload.get("api").and_then(Value::as_str) {
        Some("wx.uploadFile") => {
            upload(client, payload, deadline_ns, file.unwrap_or_default()).await
        }
        Some("wx.downloadFile") => download(client, payload, deadline_ns).await,
        _ => request(client, payload, deadline_ns).await,
    }
}

async fn upload(
    client: &Client,
    payload: Value,
    deadline_ns: Option<u64>,
    file: Vec<u8>,
) -> Result<Value, ProviderError> {
    let body = payload
        .as_object()
        .ok_or_else(|| ProviderError::invalid("upload payload must be an object"))?;
    let url = parse_http_url(
        body.get("url")
            .and_then(Value::as_str)
            .ok_or_else(|| ProviderError::invalid("wx.uploadFile requires url"))?,
    )?;
    let field = body
        .get("name")
        .and_then(Value::as_str)
        .ok_or_else(|| ProviderError::invalid("wx.uploadFile requires name"))?;
    let file_path = body
        .get("filePath")
        .and_then(Value::as_str)
        .unwrap_or("file");
    let file_name = file_path
        .rsplit(['/', '\\'])
        .next()
        .filter(|name| !name.is_empty())
        .unwrap_or("file");
    let mut form = Form::new().part(
        field.to_owned(),
        Part::bytes(file).file_name(file_name.to_owned()),
    );
    if let Some(fields) = body.get("formData").and_then(Value::as_object) {
        for (key, value) in fields {
            form = form.text(key.clone(), form_text(value));
        }
    }
    let timeout = request_timeout(body, deadline_ns, "upload")?;
    let response = client
        .post(url)
        .headers(request_headers(body)?)
        .timeout(timeout)
        .multipart(form)
        .send()
        .await
        .map_err(network_error)?;
    let status = response.status().as_u16();
    let headers = response_header_map(response.headers());
    let bytes = read_body(response).await?;
    Ok(json!({
        "data": String::from_utf8_lossy(&bytes),
        "statusCode": status,
        "header": headers,
        "errMsg": "uploadFile:ok"
    }))
}

async fn download(
    client: &Client,
    payload: Value,
    deadline_ns: Option<u64>,
) -> Result<Value, ProviderError> {
    let body = payload
        .as_object()
        .ok_or_else(|| ProviderError::invalid("download payload must be an object"))?;
    let url = parse_http_url(
        body.get("url")
            .and_then(Value::as_str)
            .ok_or_else(|| ProviderError::invalid("wx.downloadFile requires url"))?,
    )?;
    let timeout = request_timeout(body, deadline_ns, "download")?;
    let response = client
        .get(url)
        .headers(request_headers(body)?)
        .timeout(timeout)
        .send()
        .await
        .map_err(network_error)?;
    let status = response.status().as_u16();
    let headers = response_header_map(response.headers());
    let bytes = read_body(response).await?;
    let temp_file_path = body
        .get("filePath")
        .and_then(Value::as_str)
        .filter(|path| !path.is_empty())
        .map(normalize_path)
        .unwrap_or_else(|| format!("temp/{}", container_ir::hex_digest(&bytes)));
    Ok(json!({
        "statusCode": status,
        "tempFilePath": temp_file_path,
        "header": headers,
        "errMsg": "downloadFile:ok",
        "body": bytes,
    }))
}

fn parse_http_url(url: &str) -> Result<Url, ProviderError> {
    let url = Url::parse(url).map_err(|error| ProviderError::invalid(error.to_string()))?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(ProviderError::invalid(
            "request supports HTTP(S) URLs without embedded credentials",
        ));
    }
    Ok(url)
}

fn request_timeout(
    body: &Map<String, Value>,
    deadline_ns: Option<u64>,
    label: &str,
) -> Result<Duration, ProviderError> {
    let timeout_ms = body
        .get("timeout")
        .and_then(Value::as_u64)
        .unwrap_or(60_000);
    if timeout_ms == 0 {
        return Err(ProviderError::invalid(format!(
            "{label} timeout must be positive"
        )));
    }
    let mut timeout = Duration::from_millis(timeout_ms);
    if let Some(deadline) = deadline_ns {
        let remaining = deadline
            .checked_sub(unix_now_ns())
            .ok_or_else(|| ProviderError::timeout(format!("{label} deadline expired")))?;
        timeout = timeout.min(Duration::from_nanos(remaining));
    }
    Ok(timeout)
}

fn request_headers(body: &Map<String, Value>) -> Result<HeaderMap, ProviderError> {
    let mut headers = HeaderMap::new();
    let Some(value) = body.get("header") else {
        return Ok(headers);
    };
    let values = value
        .as_object()
        .ok_or_else(|| ProviderError::invalid("header must be an object"))?;
    for (name, value) in values {
        if name.eq_ignore_ascii_case(CONTENT_TYPE.as_str()) {
            continue;
        }
        let value = value
            .as_str()
            .ok_or_else(|| ProviderError::invalid("header values must be strings"))?;
        headers.insert(
            HeaderName::from_bytes(name.as_bytes())
                .map_err(|error| ProviderError::invalid(error.to_string()))?,
            HeaderValue::from_str(value)
                .map_err(|error| ProviderError::invalid(error.to_string()))?,
        );
    }
    Ok(headers)
}

async fn read_body(mut response: reqwest::Response) -> Result<Vec<u8>, ProviderError> {
    if response
        .content_length()
        .is_some_and(|length| length > MAX_BODY as u64)
    {
        return Err(ProviderError::invalid("response body exceeds 8 MiB"));
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(network_error)? {
        if bytes.len().saturating_add(chunk.len()) > MAX_BODY {
            return Err(ProviderError::invalid("response body exceeds 8 MiB"));
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

fn form_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn normalize_path(path: &str) -> String {
    path.replace('\\', "/")
        .trim_start_matches("wxfile://")
        .trim_start_matches('/')
        .to_string()
}
