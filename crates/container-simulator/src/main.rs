use container_bridge::{op, BridgeBatch, BridgeEnvelope, EnvelopeKind};
use container_core::EngineKind;
use container_ir::{PresentationKey, RendererProfile};
use container_render_skia::PageRenderMode;

#[cfg(feature = "desktop-window")]
mod desktop;
#[cfg(any(
    feature = "desktop-window",
    all(test, feature = "quickjs-native", feature = "skia-raster")
))]
mod desktop_chrome;
#[cfg(any(feature = "desktop-window", all(test, feature = "quickjs-native")))]
mod desktop_mouse;
mod device_dev;
mod macos_qos;
#[cfg(all(feature = "native-webgl", target_os = "macos"))]
mod metal_window;
use container_runtime::engine_provider_compiled;
use container_simulator::browser_dev_runner::{
    run_browser_dev, BrowserDevReportLocation, BrowserDevRunConfig,
};
use container_simulator::dev::{DevConfig, DevEvent, DevSupervisor};
use container_simulator::presentation::{
    FrameCadence, PresentationRequest, PresentationSettings, RenderScale,
};
use container_simulator::web::{DevDiagnostic as WebDiagnostic, WebSurface};
use container_simulator::{Simulator, SimulatorConfig};
use serde_json::{json, Value};
use std::env;
use std::fs;
use std::io::{self, Read};
use std::path::PathBuf;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::time::Duration;

include!("main_modules/usage.rs");
include!("main_modules/run_web_dev.rs");
include!("main_modules/apply_web_presentation_candidate_with_control.rs");
include!("main_modules/spawn_browser_opener.rs");
