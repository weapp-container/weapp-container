//! Clipboard text shared by `wx.setClipboardData` and the DevTools panel.
//!
//! Headless and development sessions use the same sandbox clipboard. The
//! launcher and player can read it and replace it without touching the OS
//! clipboard.

use container_runtime::ProviderError;
use serde_json::Value;

pub(crate) const CLIPBOARD_LIMIT: usize = 8192;

pub(crate) fn parse_clipboard_update(body: &[u8]) -> Result<String, ProviderError> {
    let value: Value = serde_json::from_slice(body)
        .map_err(|_| ProviderError::invalid("clipboard request must be JSON"))?;
    let text = value
        .get("data")
        .and_then(Value::as_str)
        .ok_or_else(|| ProviderError::invalid("clipboard request requires data"))?;
    if text.len() > CLIPBOARD_LIMIT {
        return Err(ProviderError::invalid(
            "clipboard data must be at most 8192 bytes",
        ));
    }
    Ok(text.to_owned())
}
