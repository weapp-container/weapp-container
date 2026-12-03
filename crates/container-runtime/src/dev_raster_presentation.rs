//! Opt-in presentation ownership for developer Web raster surfaces.
//!
//! This is a runtime primitive, not an attached Web transport. The owner must
//! bind the target to its live preview lease and immutable binary publication,
//! send the returned ticket with that publication, and submit the exact ticket
//! only after the browser's RAF drawing step. Queue admission is never an ACK.
use super::*;

/// Headless and existing embedding callers retain synchronous Raster semantics.
/// Explicit developer ownership is a one-way, pre-initialization opt-in API;
/// it does not add a field to public SessionConfig struct literals.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RasterPresentationPolicy {
    #[default]
    Synchronous,
    ExplicitDev,
}

/// The exact binary publication and live preview selected by its owner.
/// `frame_id` is the Web transport sequence; `source_frame_id` belongs to the
/// accepted renderer. They are intentionally independent identities.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DevRasterPresentationTarget {
    pub session_id: String,
    pub preview_id: String,
    #[serde(with = "decimal_u64")]
    pub preview_generation: u64,
    #[serde(with = "decimal_u64")]
    pub frame_id: u64,
    #[serde(with = "decimal_u64")]
    pub source_frame_id: u64,
    #[serde(with = "decimal_u64")]
    pub render_revision: u64,
    #[serde(with = "decimal_u64")]
    pub config_generation: u64,
    pub logical_width: u32,
    pub logical_height: u32,
    pub width: u32,
    pub height: u32,
}

/// Identities cross JavaScript as canonical decimal strings, never numbers.
mod decimal_u64 {
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(value: &u64, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&value.to_string())
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<u64, D::Error> {
        use serde::de::Error;

        let text = String::deserialize(deserializer)?;
        let value = text.parse::<u64>().map_err(D::Error::custom)?;
        if value.to_string() != text {
            return Err(D::Error::custom("expected canonical decimal u64 string"));
        }
        Ok(value)
    }
}

/// Issued by the runtime owner. The epoch is a decimal string so JavaScript
/// cannot round a large u64 into the identity of an earlier authorization.
/// It is returned unchanged by the browser; no fields are inferred from the
/// latest UI settings when acknowledging a frame.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DevRasterPresentationTicket {
    pub version: String,
    pub presentation_epoch: String,
    pub target: DevRasterPresentationTarget,
}

include!("dev_raster_presentation_modules/lease.rs");
