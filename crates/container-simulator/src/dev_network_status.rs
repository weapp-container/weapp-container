//! Simulated network type for `wx.getNetworkType` and status listeners.
//!
//! Headless and development sessions share the sandbox network snapshot. The
//! launcher and player can replace it, and a change is delivered to
//! `wx.onNetworkStatusChange`.

use container_runtime::{NetworkType, ProviderError};
use serde_json::Value;
use std::str::FromStr;

pub(crate) fn parse_network_status_update(body: &[u8]) -> Result<NetworkType, ProviderError> {
    let value: Value = serde_json::from_slice(body)
        .map_err(|_| ProviderError::invalid("network status request must be JSON"))?;
    let network_type = value
        .get("networkType")
        .and_then(Value::as_str)
        .ok_or_else(|| ProviderError::invalid("network status request requires networkType"))?;
    NetworkType::from_str(network_type)
}
