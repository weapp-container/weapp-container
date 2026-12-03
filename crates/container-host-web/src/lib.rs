//! Web host metadata and lifecycle boundary.
//!
//! CanvasKit/WASM integration is intentionally feature-gated. The default crate is
//! useful for protocol and capability tests without requiring a browser toolchain.

use container_bridge::{BridgeBatch, BridgeEnvelope};
use container_core::LifecycleState;
use container_core::{EngineKind, StorageSnapshot};
use container_host_common::{HostSession, HostSessionError};
use container_ir::CapabilitySupport;
use container_ir::PresentationKey;
use container_render_skia::RenderSnapshot;
use container_runtime::{engine_provider_compiled, HostKind, SessionConfig};
use container_runtime::{HostApiProvider, ProviderContext, ProviderError, ProviderErrorCode};
use std::collections::BTreeMap;

/// The browser embedding never inherits deterministic sandbox identity, files or
/// hardware. Only real configuration snapshots are available before an
/// explicit browser host adapter installs the host-services protocol.
struct BrowserNativeProvider {
    compatibility_version: String,
}
impl HostApiProvider for BrowserNativeProvider {
    fn name(&self) -> &'static str {
        "browser-native"
    }
    fn capabilities(&self) -> BTreeMap<String, CapabilitySupport> {
        [
            "wx.getSystemInfo",
            "wx.getSystemInfoAsync",
            "wx.getSystemInfoSync",
            "wx.getWindowInfo",
            "wx.getDeviceInfo",
            "wx.getAppBaseInfo",
            "wx.getSystemSetting",
            "wx.setNavigationBarTitle",
            "wx.setNavigationBarColor",
        ]
        .into_iter()
        .map(|name| (name.into(), CapabilitySupport::Partial))
        .collect()
    }
    fn call(
        &mut self,
        name: &str,
        _: &serde_json::Map<String, serde_json::Value>,
        context: &ProviderContext,
    ) -> Result<serde_json::Value, ProviderError> {
        let host = &context.host;
        match name {
            "wx.getSystemInfo"
            | "wx.getSystemInfoAsync"
            | "wx.getSystemInfoSync"
            | "wx.getWindowInfo" => {
                let mut value = serde_json::json!({"windowWidth":host.window_width,"windowHeight":host.window_height});
                if name != "wx.getWindowInfo" {
                    value["platform"] = serde_json::json!(host.platform);
                    value["system"] = serde_json::json!(host.version);
                    value["SDKVersion"] = serde_json::json!(self.compatibility_version);
                }
                if matches!(name, "wx.getSystemInfo" | "wx.getSystemInfoAsync") {
                    value["errMsg"] =
                        serde_json::json!(format!("{}:ok", name.trim_start_matches("wx.")));
                }
                if let Some(display) = &host.display_metrics {
                    for (key, field) in serde_json::to_value(display)
                        .expect("serializable host metrics")
                        .as_object()
                        .unwrap()
                    {
                        value[key] = field.clone();
                    }
                }
                Ok(value)
            }
            "wx.getDeviceInfo" => {
                Ok(serde_json::json!({"platform":host.platform,"system":host.version}))
            }
            "wx.getAppBaseInfo" => Ok(
                serde_json::json!({"SDKVersion":self.compatibility_version,"host":host.kind,"version":host.version,"enableDebug":false}),
            ),
            "wx.getSystemSetting" => Ok(host
                .display_metrics
                .as_ref()
                .map(|display| serde_json::json!({"deviceOrientation":display.device_orientation}))
                .unwrap_or(serde_json::json!({}))),
            // The runtime commits navigation chrome state. A browser host may
            // render that state; this does not claim an OS action.
            "wx.setNavigationBarTitle" | "wx.setNavigationBarColor" => {
                Ok(serde_json::json!({"errMsg":format!("{}:ok",name.trim_start_matches("wx."))}))
            }
            _ => Err(ProviderError {
                code: ProviderErrorCode::Unsupported,
                message: format!("browser capability is not installed: {name}"),
                retryable: false,
            }),
        }
    }
}

mod renderer_transition;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WebBackend {
    Stub,
    CanvasKitWasm,
    ExternalFrameExport,
    BrowserViewExport,
}

/// Selection of the Rust page presentation boundary. An external presenter
/// proves its own rendering separately; exporting frames never claims a GPU.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum WebRendererMode {
    #[default]
    Software,
    ExternalFrame,
    /// Export evaluated documents to an explicitly attached DOM transaction
    /// client. Legacy callers force WebView; explicit policy separates this
    /// transport selection from each route's semantic renderer profile.
    BrowserView,
}

impl WebRendererMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Software => "software",
            Self::ExternalFrame => "external-frame",
            Self::BrowserView => "browser-view",
        }
    }
}

/// An explicit semantic choice, independent of the frame/document transport.
/// Absence retains the legacy low-level browser-view force behavior.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WebRendererPolicy {
    Manifest,
    Force {
        profile: container_ir::RendererProfile,
    },
}

impl WebRendererPolicy {
    fn parse(value: &serde_json::Value) -> Result<Self, String> {
        let invalid = || {
            "ERR_RENDER: renderer_policy must be {mode:manifest} or {mode:force,profile}"
                .to_string()
        };
        let object = value.as_object().ok_or_else(invalid)?;
        match object.get("mode").and_then(serde_json::Value::as_str) {
            Some("manifest") if object.len() == 1 => Ok(Self::Manifest),
            Some("force") if object.len() == 2 => {
                let profile = object.get("profile").ok_or_else(invalid)?;
                Ok(Self::Force {
                    profile: serde_json::from_value(profile.clone()).map_err(|_| invalid())?,
                })
            }
            _ => Err(invalid()),
        }
    }

    fn to_json(self) -> serde_json::Value {
        match self {
            Self::Manifest => serde_json::json!({"mode":"manifest"}),
            Self::Force { profile } => serde_json::json!({"mode":"force","profile":profile}),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WebSessionOptions {
    pub renderer_mode: WebRendererMode,
}

impl WebSessionOptions {
    /// WASM keeps host-only presentation options outside the shared runtime
    /// SessionConfig. Invalid selections must not silently select software.
    pub fn parse_config_json(json: &str) -> Result<(SessionConfig, Self), String> {
        let (config, options, policy) = Self::parse_config_json_with_policy(json)?;
        if policy.is_some() {
            return Err("ERR_RENDER: renderer_policy requires parse_config_json_with_policy and the explicit policy load method".into());
        }
        Ok((config, options))
    }

    /// Explicit policy has its own result instead of changing the legacy public
    /// options struct or silently dropping policy through a two-value parser.
    pub fn parse_config_json_with_policy(
        json: &str,
    ) -> Result<(SessionConfig, Self, Option<WebRendererPolicy>), String> {
        let mut value: serde_json::Value = serde_json::from_str(json).map_err(|error| {
            format!("ERR_INVALID_MANIFEST: invalid session configuration: {error}")
        })?;
        let renderer_mode =
            match value.get("renderer_mode") {
                None => WebRendererMode::Software,
                Some(serde_json::Value::String(mode)) if mode == "software" => {
                    WebRendererMode::Software
                }
                Some(serde_json::Value::String(mode)) if mode == "external-frame" => {
                    WebRendererMode::ExternalFrame
                }
                Some(serde_json::Value::String(mode)) if mode == "browser-view" => {
                    WebRendererMode::BrowserView
                }
                Some(_) => return Err(
                    "ERR_RENDER: renderer_mode must be software, external-frame or browser-view"
                        .into(),
                ),
            };
        let renderer_policy = value
            .get("renderer_policy")
            .map(WebRendererPolicy::parse)
            .transpose()?;
        if let Some(object) = value.as_object_mut() {
            object.remove("renderer_mode");
            object.remove("renderer_policy");
        }
        let config = serde_json::from_value(value).map_err(|error| {
            format!("ERR_INVALID_MANIFEST: invalid session configuration: {error}")
        })?;
        Ok((config, Self { renderer_mode }, renderer_policy))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HostCapabilities {
    pub web: bool,
    pub native_surface: bool,
    pub renderer: &'static str,
    /// The document/geometry/permit protocol is selected. This is a host
    /// configuration fact, not evidence that a real DOM was presented.
    pub browser_view: bool,
    /// CanvasKit may use a browser GPU context, but this crate has no
    /// attached context until the WASM adapter reports one.
    pub gpu_surface: bool,
    pub quickjs: bool,
    pub v8: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HostInfo {
    pub platform: &'static str,
    pub backend: WebBackend,
    pub capabilities: HostCapabilities,
}

impl HostInfo {
    pub const fn current() -> Self {
        Self {
            platform: "web",
            // A Cargo flag reserves adapter APIs; a live external presenter
            // must report its own surface receipt after rendering a frame.
            backend: WebBackend::Stub,
            capabilities: HostCapabilities {
                web: true,
                native_surface: false,
                renderer: "software-fallback",
                browser_view: false,
                gpu_surface: false,
                // Protocol-only headless sessions do not advertise a JS
                // provider. Query the shared runtime because Cargo can
                // enable its providers through another workspace consumer.
                quickjs: engine_provider_compiled(EngineKind::Quickjs),
                // Session construction also checks that the compiled V8
                // provider actually creates a native isolate.
                v8: engine_provider_compiled(EngineKind::V8),
            },
        }
    }
}

#[derive(Debug, Default)]
pub struct WebHost {
    initialized: bool,
    session: HostSession,
    renderer_mode: WebRendererMode,
    renderer_policy: Option<WebRendererPolicy>,
    // Ordinary ready/effects errors do not fault the engine. A duplicate ACK
    // returns an empty batch, so remember input blocking for this exact token.
    external_ack_blocked: Option<(u64, bool)>,
    presenter_generation: Option<u64>,
    development_sandbox: bool,
    text_font: Option<container_render_skia::PortableFontData>,
}

include!("web_host.rs");

/// JavaScript-facing WASM wrapper. The wrapper exposes complete JSON bridge
/// batches so a browser integration can keep the runtime on one thread.
#[cfg(feature = "wasm")]
#[wasm_bindgen::prelude::wasm_bindgen]
pub struct WebWasmHost {
    inner: WebHost,
}

#[cfg(feature = "wasm")]
#[wasm_bindgen::prelude::wasm_bindgen]
include!("web_wasm_host.rs");

#[cfg(test)]
#[cfg(test)]
#[path = "web_host_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "external_presentation_contract_tests.rs"]
mod external_presentation_contract_tests;
