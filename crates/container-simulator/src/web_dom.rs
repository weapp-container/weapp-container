//! Owner-thread DOM publication; preview lease authority lives in web_preview.
use super::{
    preview::{decimal, PreviewState},
    PreviewFence, QueuedBridgeRequest, WebSurfaceHandle, MAX_FRAME_BYTES, MAX_REQUEST_BYTES,
};
use container_ir::{PresentationKey, RendererProfile, ViewDocument};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::sync::Arc;

include!("web_dom_modules/max_dom_resources.rs");
include!("web_dom_modules/canvas_frames.rs");
