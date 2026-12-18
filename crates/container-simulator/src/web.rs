//! Local development surface for the Weapp Container simulator.
//!
//! [`WebSurface`] is deliberately dependency free.  It owns a non-blocking
//! TCP listener and serves a small browser UI, JSON state/snapshot endpoints,
//! a bridge POST endpoint, and an SSE event stream.  A development supervisor
//! keeps the runtime state in its own thread (or event loop) and uses the
//! [`WebSurfaceHandle`] to publish state and events without exposing runtime
//! internals to the browser.

use container_render_skia::{RenderFrame, RenderSnapshot, RenderTargetSize};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, VecDeque};
use std::io::{self, ErrorKind, Read, Write};
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream};
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant};

#[path = "web_dom.rs"]
mod dom;
#[path = "web_preview.rs"]
mod preview;
pub use preview::{PreviewFence, PreviewOwnerFence, PreviewRequest, QueuedBridgeRequest};
#[path = "web_sse_preview.rs"]
mod sse_preview;
pub use sse_preview::{PreviewControlReceipt, PreviewRetirement};
#[path = "web_strict_raster.rs"]
mod strict_raster;
pub use strict_raster::DevRasterWebSession;

#[cfg(test)]
#[path = "web_sse_preview_tests.rs"]
mod sse_preview_tests;

#[path = "web_resources.rs"]
mod resources;
use resources::ResourceRequestError;
pub use resources::{WebResourceBody, WebResourceResolution, WebResourceTarget};

#[cfg(test)]
#[path = "web_resources_tests.rs"]
mod resource_tests;

#[path = "web_dev_app.rs"]
mod dev_app;

#[cfg(windows)]
#[path = "web_windows_readiness.rs"]
mod windows_readiness;

#[path = "web_control_surface.rs"]
mod control;
pub use control::WebSurfaceDrainStatus;

#[cfg(test)]
#[path = "web_control_surface_tests.rs"]
mod control_tests;

#[cfg(test)]
#[path = "web_density_tests.rs"]
mod density_tests;

#[cfg(test)]
#[path = "web_logical_resize_tests.rs"]
mod logical_resize_tests;

#[cfg(test)]
#[path = "web_reservation_tests.rs"]
mod reservation_tests;

#[cfg(all(test, any(feature = "quickjs-native", feature = "v8-native")))]
fn enabled_native_test_engines() -> impl Iterator<Item = container_core::EngineKind> {
    [
        #[cfg(feature = "quickjs-native")]
        container_core::EngineKind::Quickjs,
        #[cfg(feature = "v8-native")]
        container_core::EngineKind::V8,
    ]
    .into_iter()
}

#[path = "web_raster_frame.rs"]
mod raster_frame;

include!("web_modules/max_request_bytes.rs");
include!("web_modules/web_surface_handle_take_render_presented.rs");
include!("web_modules/shared_retire_raster_publication.rs");
