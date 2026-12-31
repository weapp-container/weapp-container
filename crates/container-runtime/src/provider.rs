//! Host capability providers used by the AppService API registry.
//!
//! Providers are deliberately independent of any UI toolkit.  A host can
//! replace the deterministic sandbox with an implementation backed by its
//! network stack, filesystem, permission broker or native device APIs while
//! keeping the bridge envelope and error contract unchanged.

use crate::HostMetadata;
use container_ir::CapabilitySupport;
use md5::Md5;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use sha1::{Digest, Sha1};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderErrorCode {
    InvalidRequest,
    PermissionDenied,
    Timeout,
    Cancelled,
    Unsupported,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderError {
    pub code: ProviderErrorCode,
    pub message: String,
    #[serde(default)]
    pub retryable: bool,
}

impl ProviderError {
    pub fn invalid(message: impl Into<String>) -> Self {
        Self {
            code: ProviderErrorCode::InvalidRequest,
            message: message.into(),
            retryable: false,
        }
    }

    pub fn permission(permission: impl Into<String>) -> Self {
        Self {
            code: ProviderErrorCode::PermissionDenied,
            message: format!("permission denied: {}", permission.into()),
            retryable: false,
        }
    }

    pub fn timeout(message: impl Into<String>) -> Self {
        Self {
            code: ProviderErrorCode::Timeout,
            message: message.into(),
            retryable: true,
        }
    }

    pub fn cancelled(message: impl Into<String>) -> Self {
        Self {
            code: ProviderErrorCode::Cancelled,
            message: message.into(),
            retryable: false,
        }
    }
}

impl std::fmt::Display for ProviderError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?}: {}", self.code, self.message)
    }
}

impl std::error::Error for ProviderError {}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ProviderContext {
    pub session_id: String,
    pub host: HostMetadata,
    pub now_ns: u64,
    /// The bridge deadline is an absolute Unix timestamp in nanoseconds. A
    /// provider checks it again at its own boundary so native providers and
    /// the deterministic sandbox share the same timeout semantics.
    #[serde(default)]
    pub deadline_ns: Option<u64>,
    /// The cancellation token associated with this operation, when present.
    /// Providers may use it to cancel work that has already entered a host
    /// queue; the session also rejects cancelled requests before dispatch.
    #[serde(default)]
    pub cancel_token: Option<String>,
    /// Set by the session when a provider call is observed after cancellation.
    #[serde(default)]
    pub cancelled: bool,
}

/// An asynchronous provider either completes immediately or delegates to the host outbox.
/// Returning Pending never runs host work on the runtime thread.
#[derive(Clone, Debug, PartialEq)]
pub enum ProviderStart {
    Ready(Result<Value, ProviderError>),
    Pending,
}

/// Validate the runtime-owned Canvas transaction before Session commits it.
/// Canvas commands are checked here even when the host provider is strict,
/// because the provider owns native services while the runtime owns Canvas
/// command admission and surface submission.
pub(crate) fn validate_canvas_draw_payload(
    payload: &Map<String, Value>,
    context: &ProviderContext,
) -> Result<Value, ProviderError> {
    if context.cancelled {
        return Err(ProviderError::cancelled(
            "wx.canvas.draw:fail request cancelled",
        ));
    }
    if context
        .deadline_ns
        .is_some_and(|deadline| deadline <= context.now_ns)
    {
        return Err(ProviderError::timeout(
            "wx.canvas.draw:fail deadline exceeded",
        ));
    }
    let canvas_id = payload
        .get("canvasId")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| ProviderError::invalid("wx.canvas.draw requires canvasId"))?;
    let commands = payload
        .get("commands")
        .and_then(Value::as_array)
        .ok_or_else(|| ProviderError::invalid("wx.canvas.draw requires commands"))?;
    for command in commands {
        let object = command
            .as_object()
            .ok_or_else(|| ProviderError::invalid("canvas command must be an object"))?;
        let op = object
            .get("op")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| ProviderError::invalid("canvas command requires op"))?;
        if !matches!(
            op,
            "setFillStyle"
                | "setStrokeStyle"
                | "setLineWidth"
                | "setGlobalAlpha"
                | "setFontSize"
                | "setLineDash"
                | "setLineCap"
                | "setLineJoin"
                | "setMiterLimit"
                | "setShadow"
                | "setTextAlign"
                | "setTextBaseline"
                | "fillRect"
                | "strokeRect"
                | "clearRect"
                | "beginPath"
                | "closePath"
                | "moveTo"
                | "lineTo"
                | "arc"
                | "rect"
                | "fill"
                | "stroke"
                | "fillText"
                | "strokeText"
                | "drawImage"
                | "setGlobalCompositeOperation"
                | "setImageSmoothing"
                | "save"
                | "restore"
                | "translate"
                | "rotate"
                | "scale"
                | "setTransform"
                | "transform"
                | "clip"
                | "arcTo"
                | "quadraticCurveTo"
                | "bezierCurveTo"
        ) {
            return Err(ProviderError::invalid(format!(
                "unsupported canvas command {op}"
            )));
        }
        if !object.get("args").is_some_and(Value::is_array) {
            return Err(ProviderError::invalid("canvas command requires args"));
        }
        if op == "setLineDash" {
            let args = object
                .get("args")
                .and_then(Value::as_array)
                .expect("setLineDash args were validated as an array");
            let pattern = args.first().and_then(Value::as_array).ok_or_else(|| {
                ProviderError::invalid("setLineDash requires a numeric pattern array")
            })?;
            for value in pattern {
                let number = value.as_f64().ok_or_else(|| {
                    ProviderError::invalid(
                        "setLineDash pattern values must be finite non-negative numbers",
                    )
                })?;
                if !number.is_finite() || number < 0.0 {
                    return Err(ProviderError::invalid(
                        "setLineDash pattern values must be finite non-negative numbers",
                    ));
                }
            }
            if let Some(offset) = args.get(1) {
                let number = offset.as_f64().ok_or_else(|| {
                    ProviderError::invalid("setLineDash offset must be a finite number")
                })?;
                if !number.is_finite() {
                    return Err(ProviderError::invalid(
                        "setLineDash offset must be a finite number",
                    ));
                }
            }
        }
    }
    Ok(json!({
        "errMsg": "draw:ok",
        "canvasId": canvas_id,
        "commands": commands.len(),
        "reserve": payload.get("reserve").and_then(Value::as_bool).unwrap_or(false),
    }))
}

/// Host API boundary.  Implementations must keep calls deterministic for a
/// given context and must return a structured error instead of an empty
/// success value.
pub trait HostApiProvider: Send {
    fn name(&self) -> &'static str;

    fn capabilities(&self) -> BTreeMap<String, CapabilitySupport> {
        BTreeMap::new()
    }

    /// Capabilities whose availability depends on observations already accepted
    /// by this host session. The default preserves existing provider behavior.
    fn capabilities_for_host(&self, _host: &HostMetadata) -> BTreeMap<String, CapabilitySupport> {
        self.capabilities()
    }

    /// 仅当同一轮同步快照读取不会改变能力清单时才可返回 true。
    /// 清单不跨轮复用，安装前仍重新读取；动态宿主默认逐项校验。
    fn stable_sync_capabilities(&self) -> bool {
        false
    }

    /// Return a deterministic snapshot for synchronous filesystem calls made
    /// inside the JavaScript isolate.  Native providers can override this
    /// when they can expose a permission-scoped snapshot; the default keeps
    /// the boundary explicit and makes sync file APIs fail with the stable
    /// unavailable error instead of fabricating data.
    fn sync_file_snapshot(&self) -> BTreeMap<String, Vec<u8>> {
        BTreeMap::new()
    }

    /// Whether the provider can service synchronous file-manager methods.
    /// Providers that override [`Self::sync_file_snapshot`] must opt in here
    /// so `wx.canIUse` never advertises a facade backed by an empty fallback.
    fn supports_sync_filesystem(&self) -> bool {
        false
    }

    /// Read one provider file for a host-owned transfer such as `wx.uploadFile`.
    fn provider_file(&self, _path: &str) -> Option<Vec<u8>> {
        None
    }

    /// Store one provider file after a host-owned transfer such as `wx.downloadFile`.
    fn store_provider_file(&mut self, _path: &str, _bytes: Vec<u8>) -> Result<(), ProviderError> {
        Err(ProviderError::invalid("provider file store is unavailable"))
    }

    /// Mark a queued provider operation as cancelled. Synchronous providers
    /// may return `false`; asynchronous/native providers can override this to
    /// interrupt an in-flight request. The operation remains idempotent.
    fn cancel(&mut self, _token: &str) -> bool {
        false
    }

    /// Notify a provider that the host network changed. Native providers can
    /// override this hook to update their own network snapshot; the default is
    /// a no-op so a host may still deliver an explicit status event without
    /// requiring a mutable platform network service.
    fn update_network_type(&mut self, _network_type: NetworkType) -> Result<(), ProviderError> {
        Ok(())
    }

    /// Current value returned by `wx.getNetworkType`.
    fn current_network_type(&self) -> NetworkType {
        NetworkType::Wifi
    }

    /// Brightness, battery, keep-screen-on, and recent vibrations.
    fn device_snapshot(&self) -> Value {
        json!({
            "brightness": 1.0,
            "keepScreenOn": false,
            "batteryLevel": 100,
            "batteryCharging": false,
            "vibrations": [],
        })
    }

    /// Replace the value returned by `wx.getScreenBrightness`.
    fn set_screen_brightness(&mut self, _value: f64) -> Result<(), ProviderError> {
        Err(ProviderError::invalid("screen brightness is unavailable"))
    }

    /// Replace the values returned by `wx.getBatteryInfo`.
    fn set_battery(&mut self, _level: u8, _charging: bool) -> Result<(), ProviderError> {
        Err(ProviderError::invalid("battery is unavailable"))
    }

    /// Current grants for location, camera, clipboard, device, and profile.
    fn permission_snapshot(&self) -> Value {
        json!({
            "location": false,
            "camera": false,
            "clipboard": true,
            "device": true,
            "profile": false,
        })
    }

    /// Grant or deny one development permission.
    fn set_permission(&mut self, _permission: &str, _granted: bool) -> Result<(), ProviderError> {
        Err(ProviderError::invalid("permissions are unavailable"))
    }

    /// Report whether `wx.startLocationUpdate` is currently active.
    fn location_updates_active(&self) -> bool {
        false
    }

    /// Current text returned by `wx.getClipboardData`.
    fn clipboard_text(&self) -> String {
        String::new()
    }

    /// Replace the text returned by `wx.getClipboardData`.
    fn replace_clipboard(&mut self, _text: String) -> Result<(), ProviderError> {
        Err(ProviderError::invalid("clipboard is unavailable"))
    }

    /// Apply a page navigation-bar title through the host UI boundary.  The
    /// session owns the page instance and persists the title in its page
    /// stack; providers own native presentation and permission/deadline
    /// checks.  The default forwards to `call` so existing providers remain
    /// source-compatible while native providers can override the operation.
    fn set_navigation_bar_title(
        &mut self,
        title: &str,
        context: &ProviderContext,
    ) -> Result<Value, ProviderError> {
        let mut payload = Map::new();
        payload.insert("title".into(), Value::String(title.to_owned()));
        self.call("wx.setNavigationBarTitle", &payload, context)
    }

    /// Start an asynchronous call. Existing synchronous providers remain source-compatible.
    /// A Pending call is correlated and emitted by Session after this method returns.
    fn start_call(
        &mut self,
        name: &str,
        payload: &Map<String, Value>,
        context: &ProviderContext,
    ) -> ProviderStart {
        ProviderStart::Ready(self.call(name, payload, context))
    }

    fn call(
        &mut self,
        name: &str,
        payload: &Map<String, Value>,
        context: &ProviderContext,
    ) -> Result<Value, ProviderError>;
}

/// The network values exposed by `wx.getNetworkType` are a closed set in the
/// public runtime. Keeping the value typed inside the provider prevents a
/// host adapter from accidentally returning a browser-specific string (for
/// example `ethernet`) through the portable bridge.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NetworkType {
    Wifi,
    #[serde(rename = "5g")]
    FiveG,
    #[serde(rename = "4g")]
    FourG,
    #[serde(rename = "3g")]
    ThreeG,
    #[serde(rename = "2g")]
    TwoG,
    Unknown,
    None,
}

impl NetworkType {
    /// Return the stable public value used by `wx.getNetworkType` and
    /// `wx.onNetworkStatusChange`.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Wifi => "wifi",
            Self::FiveG => "5g",
            Self::FourG => "4g",
            Self::ThreeG => "3g",
            Self::TwoG => "2g",
            Self::Unknown => "unknown",
            Self::None => "none",
        }
    }
}

impl core::str::FromStr for NetworkType {
    type Err = ProviderError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.trim().to_ascii_lowercase().as_str() {
            "wifi" => Ok(Self::Wifi),
            "5g" => Ok(Self::FiveG),
            "4g" => Ok(Self::FourG),
            "3g" => Ok(Self::ThreeG),
            "2g" => Ok(Self::TwoG),
            "unknown" => Ok(Self::Unknown),
            "none" => Ok(Self::None),
            _ => Err(ProviderError::invalid(
                "wx.getNetworkType networkType must be wifi, 5g, 4g, 3g, 2g, unknown, or none"
                    .to_string(),
            )),
        }
    }
}

impl TryFrom<&str> for NetworkType {
    type Error = ProviderError;

    fn try_from(value: &str) -> Result<Self, Self::Error> {
        value.parse()
    }
}

/// A recorded device side effect. Native hosts can consume this typed record
/// to invoke their vibration service while the sandbox keeps the effect
/// deterministic and inspectable in conformance tests.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VibrationRecord {
    pub kind: String,
    pub duration_ms: u16,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceState {
    pub network_type: NetworkType,
    pub keep_screen_on: bool,
    pub location_updates: bool,
    pub vibrations: Vec<VibrationRecord>,
}

/// Host supplied fields for `wx.getDeviceInfo`.
///
/// The API is synchronous and must not infer platform details from the
/// process that happens to host the container.  Native adapters therefore
/// inject a snapshot through [`SandboxProvider::with_device_info`], while the
/// deterministic sandbox keeps every value explicit and stable.  `platform`
/// and `system` remain tied to the request's [`HostMetadata`] because those
/// are host lifecycle values; the rest of the device identity is provider
/// owned and can be populated from the native device service.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceInfoSnapshot {
    pub brand: String,
    pub model: String,
    pub abi: String,
    #[serde(rename = "cpuType")]
    pub cpu_type: String,
    #[serde(rename = "memorySize")]
    pub memory_size: u32,
    #[serde(rename = "benchmarkLevel")]
    pub benchmark_level: i32,
}

impl DeviceInfoSnapshot {
    fn validate(&self) -> Result<(), ProviderError> {
        for (field, value) in [
            ("brand", self.brand.as_str()),
            ("model", self.model.as_str()),
            ("abi", self.abi.as_str()),
            ("cpuType", self.cpu_type.as_str()),
        ] {
            if value.trim().is_empty() {
                return Err(ProviderError::invalid(format!(
                    "wx.getDeviceInfo {field} must be a non-empty string"
                )));
            }
        }
        if self.benchmark_level < -1 {
            return Err(ProviderError::invalid(
                "wx.getDeviceInfo benchmarkLevel must be -1 or greater",
            ));
        }
        Ok(())
    }
}

impl Default for DeviceInfoSnapshot {
    fn default() -> Self {
        Self {
            brand: "Weapp Container Sandbox".to_owned(),
            model: "container-sandbox".to_owned(),
            abi: "unknown".to_owned(),
            cpu_type: "unknown".to_owned(),
            memory_size: 0,
            benchmark_level: -1,
        }
    }
}

/// Provider-owned fields for the `wx.getSystemInfo*` family.
///
/// Window geometry, platform and system version remain owned by
/// [`HostMetadata`], because those values can change when the same runtime is
/// presented on another surface. The rest of the public snapshot is typed
/// here so a native provider can inject the values it actually observed
/// instead of inheriting the deterministic sandbox constants. The sandbox
/// defaults are intentionally explicit and keep the API at `partial` support
/// until every host supplies its own conformance evidence.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SystemInfoSnapshot {
    pub brand: String,
    pub model: String,
    #[serde(rename = "pixelRatio")]
    pub pixel_ratio: f64,
    pub language: String,
    #[serde(rename = "SDKVersion")]
    pub sdk_version: String,
    #[serde(rename = "statusBarHeight")]
    pub status_bar_height: u32,
    #[serde(rename = "deviceOrientation")]
    pub device_orientation: String,
    pub theme: String,
    #[serde(rename = "fontSizeSetting")]
    pub font_size_setting: f64,
}

impl SystemInfoSnapshot {
    fn validate(&self) -> Result<(), ProviderError> {
        for (field, value) in [
            ("brand", self.brand.as_str()),
            ("model", self.model.as_str()),
            ("language", self.language.as_str()),
            ("SDKVersion", self.sdk_version.as_str()),
            ("deviceOrientation", self.device_orientation.as_str()),
            ("theme", self.theme.as_str()),
        ] {
            if value.trim().is_empty() {
                return Err(ProviderError::invalid(format!(
                    "wx.getSystemInfo {field} must be a non-empty string"
                )));
            }
        }
        if !matches!(self.device_orientation.as_str(), "portrait" | "landscape") {
            return Err(ProviderError::invalid(
                "wx.getSystemInfo deviceOrientation must be portrait or landscape",
            ));
        }
        if !matches!(self.theme.as_str(), "light" | "dark") {
            return Err(ProviderError::invalid(
                "wx.getSystemInfo theme must be light or dark",
            ));
        }
        if !self.pixel_ratio.is_finite() || self.pixel_ratio <= 0.0 {
            return Err(ProviderError::invalid(
                "wx.getSystemInfo pixelRatio must be a finite number greater than 0",
            ));
        }
        if !self.font_size_setting.is_finite() || self.font_size_setting <= 0.0 {
            return Err(ProviderError::invalid(
                "wx.getSystemInfo fontSizeSetting must be a finite number greater than 0",
            ));
        }
        Ok(())
    }
}

impl Default for SystemInfoSnapshot {
    fn default() -> Self {
        Self {
            brand: "Weapp Container Sandbox".to_owned(),
            model: "container-sandbox".to_owned(),
            pixel_ratio: 1.0,
            language: "zh_CN".to_owned(),
            sdk_version: "3.17.4".to_owned(),
            status_bar_height: 0,
            device_orientation: "portrait".to_owned(),
            theme: "light".to_owned(),
            font_size_setting: 16.0,
        }
    }
}

/// Settings exposed by the synchronous `wx.getSystemSetting` API. Native
/// providers can replace this snapshot with their platform state while
/// keeping the portable result shape stable.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SystemSettingSnapshot {
    #[serde(rename = "bluetoothEnabled")]
    pub bluetooth_enabled: bool,
    #[serde(rename = "locationEnabled")]
    pub location_enabled: bool,
    #[serde(rename = "wifiEnabled")]
    pub wifi_enabled: bool,
    #[serde(rename = "deviceOrientation")]
    pub device_orientation: String,
}

impl Default for SystemSettingSnapshot {
    fn default() -> Self {
        Self {
            bluetooth_enabled: false,
            location_enabled: false,
            wifi_enabled: true,
            device_orientation: "portrait".to_owned(),
        }
    }
}

/// Provider-owned subscription authorization state returned when callers pass
/// `withSubscriptions: true` to `wx.getSetting` or `wx.openSetting`.
///
/// The sandbox keeps this state deterministic and injectable; native hosts can
/// replace it with their platform subscription service without changing the
/// bridge result shape.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubscriptionSettingSnapshot {
    #[serde(rename = "mainSwitch")]
    pub main_switch: bool,
    #[serde(rename = "itemSettings")]
    pub item_settings: BTreeMap<String, String>,
}

impl SubscriptionSettingSnapshot {
    fn validate(&self) -> Result<(), ProviderError> {
        for (template_id, setting) in &self.item_settings {
            if template_id.trim().is_empty() {
                return Err(ProviderError::invalid(
                    "wx.getSetting subscriptions itemSettings keys must be non-empty",
                ));
            }
            if !matches!(setting.as_str(), "accept" | "reject" | "ban") {
                return Err(ProviderError::invalid(format!(
                    "wx.getSetting subscription {template_id} must be accept, reject, or ban"
                )));
            }
        }
        Ok(())
    }
}

/// Account metadata exposed by `wx.getAccountInfoSync`. Native providers can
/// replace these values with the package's real mini-program identity while
/// retaining the stable public result shape.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MiniProgramAccountInfo {
    #[serde(rename = "appId")]
    pub app_id: String,
    #[serde(rename = "envVersion")]
    pub env_version: String,
    pub version: String,
}

/// Validated target metadata for the last `wx.redirectToMiniProgram` call.
///
/// The sandbox never opens another application. It records the accepted handoff
/// so development hosts and conformance fixtures can inspect exactly what a
/// native provider would receive, while keeping the public callback result
/// limited to WeChat's documented `{ errMsg }` envelope.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MiniProgramRedirectRequest {
    #[serde(rename = "appId")]
    pub app_id: String,
    pub path: String,
    #[serde(rename = "extraData")]
    pub extra_data: Value,
    #[serde(rename = "envVersion")]
    pub env_version: String,
}

impl MiniProgramRedirectRequest {
    fn from_payload(payload: &Map<String, Value>) -> Result<Self, ProviderError> {
        let app_id = payload
            .get("appId")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| {
                ProviderError::invalid("wx.redirectToMiniProgram requires a non-empty string appId")
            })?
            .to_owned();
        let path = match payload.get("path") {
            None | Some(Value::Null) => String::new(),
            Some(Value::String(value)) => value.clone(),
            Some(_) => {
                return Err(ProviderError::invalid(
                    "wx.redirectToMiniProgram path must be a string",
                ))
            }
        };
        let extra_data = match payload.get("extraData") {
            None | Some(Value::Null) => json!({}),
            Some(Value::Object(value)) => Value::Object(value.clone()),
            Some(_) => {
                return Err(ProviderError::invalid(
                    "wx.redirectToMiniProgram extraData must be an object",
                ))
            }
        };
        let env_version = match payload.get("envVersion") {
            None | Some(Value::Null) => "release".to_owned(),
            Some(Value::String(value)) if matches!(value.as_str(), "develop" | "trial" | "release") => {
                value.clone()
            }
            Some(Value::String(value)) => {
                return Err(ProviderError::invalid(format!(
                    "wx.redirectToMiniProgram envVersion must be develop, trial, or release (got {value})"
                )))
            }
            Some(_) => {
                return Err(ProviderError::invalid(
                    "wx.redirectToMiniProgram envVersion must be a string",
                ))
            }
        };
        Ok(Self {
            app_id,
            path,
            extra_data,
            env_version,
        })
    }
}

impl MiniProgramAccountInfo {
    /// Validate the public enum carried by `envVersion` before exposing an
    /// account snapshot to JavaScript.  WeChat documents only these three
    /// release channels; returning an arbitrary host value would make
    /// `getAccountInfoSync` claim a successful result that cannot be compared
    /// with the DevTools contract.
    fn validate(&self) -> Result<(), ProviderError> {
        if matches!(self.env_version.as_str(), "develop" | "trial" | "release") {
            Ok(())
        } else {
            Err(ProviderError::invalid(format!(
                "getAccountInfoSync:fail envVersion must be develop, trial, or release (got {})",
                self.env_version
            )))
        }
    }
}

/// User profile returned by `wx.getUserProfile` in the deterministic
/// provider.  Native providers can replace this snapshot with an account
/// service response while keeping the public field names and types stable.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserProfileSnapshot {
    #[serde(rename = "nickName")]
    pub nick_name: String,
    #[serde(rename = "avatarUrl")]
    pub avatar_url: String,
    pub gender: u8,
    pub country: String,
    pub province: String,
    pub city: String,
    pub language: String,
}

impl Default for UserProfileSnapshot {
    fn default() -> Self {
        Self {
            nick_name: "Weapp Container Sandbox".to_owned(),
            avatar_url: String::new(),
            gender: 0,
            country: "CN".to_owned(),
            province: String::new(),
            city: String::new(),
            language: "zh_CN".to_owned(),
        }
    }
}

impl Default for MiniProgramAccountInfo {
    fn default() -> Self {
        Self {
            app_id: String::new(),
            env_version: "develop".to_owned(),
            version: String::new(),
        }
    }
}

/// Third-party platform extension data exposed by `wx.getExtConfig*`.
/// Native providers can replace the deterministic object with the package's
/// injected snapshot while preserving the public result envelope.
pub type ExtConfigSnapshot = Value;

/// Observable UI state owned by the host provider.
///
/// The sandbox does not open native dialogs or overlays. It still records the
/// latest values and returns the same result shapes as the public `wx` APIs so
/// a host can replace this state machine with its own UI implementation
/// without changing the bridge contract.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct UiState {
    pub toast: Option<Value>,
    pub loading: Option<Value>,
    pub modal: Option<Value>,
    pub action_sheet: Option<Value>,
    pub page_scroll: Option<Value>,
    pub navigation_bar: Option<Value>,
    /// Last title sent to the native navigation-bar surface.  Page-specific
    /// persistence lives in `container-core::PageEntry`; this field is the
    /// host-visible presentation snapshot.
    pub navigation_bar_title: Option<String>,
    /// Local share-menu flag. This is not a WeChat share sheet.
    #[serde(default)]
    pub share_menu: Option<Value>,
    /// Local home-button flag. No home icon is drawn.
    #[serde(default)]
    pub home_button_hidden: bool,
}

/// A validated share request accepted by the deterministic provider.
///
/// The sandbox records this portable request for conformance and development
/// tooling, but never opens a native share sheet or claims that a user share
/// completed. Native providers can consume the same typed fields and replace
/// the result with their platform share lifecycle.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ShareRequest {
    pub api: String,
    pub title: Option<String>,
    pub path: Option<String>,
    pub image_url: Option<String>,
    pub query: Option<String>,
    pub template_id: Option<String>,
    pub extra_data: Option<Value>,
    pub menus: Option<Vec<String>>,
}

impl Default for DeviceState {
    fn default() -> Self {
        Self {
            network_type: NetworkType::Wifi,
            keep_screen_on: false,
            location_updates: false,
            vibrations: Vec::new(),
        }
    }
}

/// A deterministic provider for conformance and development.  It does not
/// touch the host filesystem or network.  Tests can seed responses and grant
/// named permissions, while native hosts can replace it through
/// [`crate::Session::set_provider`].
#[derive(Clone, Debug)]
pub struct SandboxProvider {
    files: BTreeMap<String, Vec<u8>>,
    /// Metadata is tracked separately from the byte store because only files
    /// created through saveFile are visible to getSavedFile* APIs.  This also
    /// keeps package/temp files seeded by a host out of the saved-file list.
    saved_files: BTreeMap<String, SavedFileMetadata>,
    responses: BTreeMap<String, Value>,
    permissions: BTreeMap<String, bool>,
    cancelled_tokens: BTreeMap<String, bool>,
    clipboard: String,
    device: DeviceState,
    device_info: DeviceInfoSnapshot,
    system_info: SystemInfoSnapshot,
    battery_level: u8,
    battery_charging: bool,
    /// Deterministic display brightness in the public 0..=1 range used by
    /// `wx.getScreenBrightness` and `wx.setScreenBrightness`. Native hosts
    /// can replace this field with their platform display service while
    /// preserving the typed provider contract.
    screen_brightness: f64,
    system_setting: SystemSettingSnapshot,
    subscription_setting: SubscriptionSettingSnapshot,
    account_info: MiniProgramAccountInfo,
    /// Last validated cross-mini-program handoff. The native provider may
    /// consume the same request to invoke platform navigation.
    last_mini_program_redirect: Option<MiniProgramRedirectRequest>,
    /// Last validated share request. The sandbox records the request but
    /// never opens a native share sheet or fabricates a user action.
    last_share: Option<ShareRequest>,
    /// Deterministic profile snapshot returned after the host grants the
    /// profile permission.  This remains separate from account metadata:
    /// `wx.getUserProfile` is consent-gated and may be backed by a distinct
    /// provider on native hosts.
    user_profile: UserProfileSnapshot,
    /// Deterministic account-session state used by `wx.login` and
    /// `wx.checkSession`.  A sandbox starts without a valid session, matching
    /// the public contract where `checkSession` must not succeed before a
    /// login or an injected host session has been established.
    login_code: String,
    account_session_valid: bool,
    ext_config: ExtConfigSnapshot,
    ui: UiState,
    /// Deterministic state for `wx.createInnerAudioContext` instances. A
    /// native provider can replace the state transitions with a real decoder
    /// and audio output while retaining the same command/result contract.
    audio_contexts: BTreeMap<String, InnerAudioState>,
    destroyed_audio_contexts: BTreeMap<String, bool>,
    /// Deterministic state for `wx.createVideoContext` instances. The
    /// provider models transport, seeking and fullscreen/status-bar state;
    /// native providers own decoder, surfaces and platform resources.
    video_contexts: BTreeMap<String, VideoContextState>,
    destroyed_video_contexts: BTreeMap<String, bool>,
    /// Deterministic state for `wx.createCameraContext` instances. The
    /// sandbox keeps context lifetime and option validation observable, but
    /// never fabricates image/video paths or camera frames. Native providers
    /// replace the resource operations while preserving this command shape.
    camera_contexts: BTreeMap<String, CameraContextState>,
    destroyed_camera_contexts: BTreeMap<String, bool>,
    /// Deterministic WebSocket state.  The sandbox models connection,
    /// outbound messages and close transitions without opening a host socket;
    /// native providers can replace transport while preserving this command
    /// and result contract.
    sockets: BTreeMap<String, SocketState>,
    next_socket_id: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct SavedFileMetadata {
    create_time_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct InnerAudioState {
    pub context_id: String,
    pub src: String,
    pub start_time: f64,
    pub autoplay: bool,
    pub looped: bool,
    pub volume: f64,
    pub playback_rate: f64,
    pub obey_mute_switch: bool,
    pub current_time: f64,
    pub duration: f64,
    pub paused: bool,
    pub buffered: f64,
    pub destroyed: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VideoContextState {
    pub context_id: String,
    pub video_id: String,
    pub position: f64,
    pub duration: f64,
    pub playback_rate: f64,
    pub playing: bool,
    pub fullscreen: bool,
    pub status_bar_visible: bool,
    pub danmu: Vec<Value>,
    pub destroyed: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CameraContextState {
    pub context_id: String,
    pub recording: bool,
    pub frame_streaming: bool,
    pub last_quality: String,
    pub record_timeout: u64,
    pub destroyed: bool,
}

impl CameraContextState {
    fn new(context_id: String) -> Self {
        Self {
            context_id,
            recording: false,
            frame_streaming: false,
            last_quality: "high".to_owned(),
            record_timeout: 30,
            destroyed: false,
        }
    }

    fn snapshot(&self, event: Option<&str>) -> Value {
        let mut value = json!({
            "contextId": self.context_id,
            "recording": self.recording,
            "frameStreaming": self.frame_streaming,
            "quality": self.last_quality,
            "timeout": self.record_timeout,
            "destroyed": self.destroyed,
            "errMsg": "cameraContext:ok",
        });
        if let Some(event) = event {
            value["event"] = Value::String(event.to_owned());
        }
        value
    }
}

impl VideoContextState {
    fn new(context_id: String, video_id: String) -> Self {
        Self {
            context_id,
            video_id,
            position: 0.0,
            duration: 0.0,
            playback_rate: 1.0,
            playing: false,
            fullscreen: false,
            status_bar_visible: true,
            danmu: Vec::new(),
            destroyed: false,
        }
    }

    fn snapshot(&self, event: Option<&str>) -> Value {
        let mut value = json!({
            "contextId": self.context_id,
            "videoId": self.video_id,
            "position": self.position,
            "duration": self.duration,
            "playbackRate": self.playback_rate,
            "playing": self.playing,
            "fullscreen": self.fullscreen,
            "statusBarVisible": self.status_bar_visible,
            "danmuCount": self.danmu.len(),
            "destroyed": self.destroyed,
            "errMsg": "createVideoContext:ok",
        });
        if let Some(event) = event {
            value["event"] = Value::String(event.to_owned());
        }
        value
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SocketState {
    pub socket_id: String,
    pub url: String,
    pub protocols: Vec<String>,
    pub ready_state: String,
    pub sent: Vec<Value>,
    pub close_code: Option<u16>,
    pub close_reason: String,
}

impl SocketState {
    fn new(socket_id: String, url: String, protocols: Vec<String>) -> Self {
        Self {
            socket_id,
            url,
            protocols,
            ready_state: "OPEN".to_owned(),
            sent: Vec::new(),
            close_code: None,
            close_reason: String::new(),
        }
    }
}

impl InnerAudioState {
    fn new(context_id: String) -> Self {
        Self {
            context_id,
            src: String::new(),
            start_time: 0.0,
            autoplay: false,
            looped: false,
            volume: 1.0,
            playback_rate: 1.0,
            obey_mute_switch: true,
            current_time: 0.0,
            duration: 0.0,
            paused: true,
            buffered: 0.0,
            destroyed: false,
        }
    }

    fn snapshot(&self, event: Option<&str>) -> Value {
        let mut value = json!({
            "contextId": self.context_id,
            "src": self.src,
            "startTime": self.start_time,
            "autoplay": self.autoplay,
            "loop": self.looped,
            "volume": self.volume,
            "playbackRate": self.playback_rate,
            "obeyMuteSwitch": self.obey_mute_switch,
            "currentTime": self.current_time,
            "duration": self.duration,
            "paused": self.paused,
            "buffered": self.buffered,
            "destroyed": self.destroyed,
            "errMsg": "innerAudioContext:ok",
        });
        if let Some(event) = event {
            value["event"] = Value::String(event.to_owned());
        }
        value
    }
}

impl Default for SandboxProvider {
    fn default() -> Self {
        Self {
            files: BTreeMap::new(),
            saved_files: BTreeMap::new(),
            responses: BTreeMap::new(),
            permissions: BTreeMap::new(),
            cancelled_tokens: BTreeMap::new(),
            clipboard: String::new(),
            device: DeviceState::default(),
            device_info: DeviceInfoSnapshot::default(),
            system_info: SystemInfoSnapshot::default(),
            battery_level: 100,
            battery_charging: false,
            screen_brightness: 1.0,
            system_setting: SystemSettingSnapshot::default(),
            subscription_setting: SubscriptionSettingSnapshot::default(),
            account_info: MiniProgramAccountInfo::default(),
            last_mini_program_redirect: None,
            last_share: None,
            user_profile: UserProfileSnapshot::default(),
            login_code: "weapp-sandbox-login-code".to_owned(),
            account_session_valid: false,
            ext_config: json!({}),
            ui: UiState::default(),
            audio_contexts: BTreeMap::new(),
            destroyed_audio_contexts: BTreeMap::new(),
            video_contexts: BTreeMap::new(),
            destroyed_video_contexts: BTreeMap::new(),
            camera_contexts: BTreeMap::new(),
            destroyed_camera_contexts: BTreeMap::new(),
            sockets: BTreeMap::new(),
            next_socket_id: 0,
        }
    }
}

#[path = "provider_config.rs"]
mod provider_config;
#[path = "provider_network.rs"]
mod provider_network;
#[path = "provider_platform.rs"]
mod provider_platform;
#[path = "provider_services.rs"]
mod provider_services;

#[path = "provider_dispatch.rs"]
mod provider_dispatch;

#[path = "provider_helpers.rs"]
mod provider_helpers;
pub(super) use provider_helpers::*;

#[cfg(test)]
#[path = "provider_tests.rs"]
mod tests;
