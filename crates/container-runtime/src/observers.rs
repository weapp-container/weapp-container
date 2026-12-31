//! Session-owned subscriptions. A registration acknowledges ownership; only
//! accepted render or host viewport observations produce measurements.
use super::*;
use container_render_skia::RenderNodeGeometry;
use std::collections::HashMap;

include!("observers_modules/subscription_key.rs");
include!("observers_modules/browser_intersection.rs");
include!("observers_modules/session_implementation_observer_scope_is_live.rs");
include!("observers_modules/intersection_implementation_parse.rs");
