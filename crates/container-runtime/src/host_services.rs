//! Explicit native API delegation. Configuration is supplied by the embedding
//! host before any application code executes; guest payloads never supply trust.
use super::*;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

/// JSON numbers cannot carry every u64 across JavaScript SDKs. Canonical output
/// uses decimal strings; legacy inputs are accepted only while exactly safe.
pub mod host_wire_u64 {
    use serde::{Deserialize, Deserializer, Serializer};
    pub fn serialize<S: Serializer>(value: &u64, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&value.to_string())
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<u64, D::Error> {
        let value = serde_json::Value::deserialize(deserializer)?;
        parse(value).map_err(serde::de::Error::custom)
    }
    fn parse(value: serde_json::Value) -> Result<u64, &'static str> {
        match value {
            serde_json::Value::String(value)
                if !value.is_empty()
                    && (value == "0" || !value.starts_with('0'))
                    && value.bytes().all(|byte| byte.is_ascii_digit()) =>
            {
                value
                    .parse()
                    .map_err(|_| "u64 decimal string is out of range")
            }
            serde_json::Value::Number(value) => value
                .as_u64()
                .filter(|value| *value <= 9_007_199_254_740_991)
                .ok_or("legacy u64 number must be an exactly safe nonnegative integer"),
            _ => Err("u64 must be a canonical decimal string or safe integer"),
        }
    }
    pub mod option {
        use super::*;
        pub fn serialize<S: Serializer>(
            value: &Option<u64>,
            serializer: S,
        ) -> Result<S::Ok, S::Error> {
            match value {
                Some(value) => serializer.serialize_some(&value.to_string()),
                None => serializer.serialize_none(),
            }
        }
        pub fn deserialize<'de, D: Deserializer<'de>>(
            deserializer: D,
        ) -> Result<Option<u64>, D::Error> {
            Option::<serde_json::Value>::deserialize(deserializer)?
                .map(super::parse)
                .transpose()
                .map_err(serde::de::Error::custom)
        }
    }
}

/// Decode bounded binary bytes or chunk indices from native numeric transports.
/// Exact JSON `1.0` is an integer value; strings, fractions and unsafe ranges
/// remain invalid. Do not use this for identity/epoch/sequence wire fields,
/// which must keep their existing canonical-string parsing.
pub fn host_wire_bounded_integer(value: &Value, maximum: usize) -> Option<usize> {
    if maximum as u128 > 9_007_199_254_740_991_u128 {
        return None;
    }
    value
        .as_f64()
        .filter(|number| {
            number.is_finite()
                && number.fract() == 0.0
                && *number >= 0.0
                && *number <= maximum as f64
        })
        .map(|number| number as usize)
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TrustedApplication {
    pub host_app_id: String,
    pub tenant_id: String,
    pub publisher_id: String,
    pub app_id: String,
    pub environment: String,
    pub version: String,
    pub pack_root: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HostAccount {
    pub principal_id: Option<String>,
    #[serde(with = "host_wire_u64")]
    pub epoch: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HostServicesConfig {
    pub application: TrustedApplication,
    pub account: HostAccount,
    #[serde(default)]
    pub apis: Vec<String>,
    #[serde(default)]
    pub sync_values: BTreeMap<String, Value>,
}

/// This context is minted from host configuration and the actual pending call.
/// It is never deserialized from application options.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HostApiCallContext {
    pub application: TrustedApplication,
    pub account: HostAccount,
    pub session_id: String,
    pub call_id: String,
    pub api: String,
    #[serde(default, with = "host_wire_u64::option")]
    pub deadline_ns: Option<u64>,
    pub cancel_token: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub component_target: Option<HostApiComponentTarget>,
}

/// Resolved by the runtime from the accepted component ownership graph.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HostApiComponentTarget {
    #[serde(with = "host_wire_u64")]
    pub page_id: u64,
    pub node_id: String,
    pub owner_scope_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HostApiFailure {
    pub code: ProviderErrorCode,
    pub message: String,
    #[serde(default)]
    pub retryable: bool,
    /// Original API fields, including numeric errCode and exact errMsg.
    #[serde(default)]
    pub details: BTreeMap<String, Value>,
}

impl From<ProviderError> for HostApiFailure {
    fn from(error: ProviderError) -> Self {
        Self {
            code: error.code,
            message: error.message,
            retryable: error.retryable,
            details: BTreeMap::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostApiDescriptor {
    pub name: String,
    pub kind: String,
    #[serde(default)]
    pub owner: String,
    #[serde(default)]
    pub permission: Option<String>,
    #[serde(default)]
    pub factory: Option<String>,
    #[serde(default)]
    pub object_type: Option<String>,
    #[serde(default)]
    pub event: Option<String>,
    #[serde(default)]
    pub counterpart: Option<String>,
    #[serde(flatten)]
    pub metadata: BTreeMap<String, Value>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Catalog {
    schema_version: u32,
    apis: Vec<HostApiDescriptor>,
}

pub fn host_api_catalog() -> &'static [HostApiDescriptor] {
    static CATALOG: OnceLock<Vec<HostApiDescriptor>> = OnceLock::new();
    CATALOG.get_or_init(|| {
        let catalog: Catalog = serde_json::from_str(include_str!("host-api-catalog.json"))
            .expect("checked-in host API catalog must be valid");
        assert_eq!(catalog.schema_version, 1, "unsupported host API catalog");
        catalog.apis
    })
}

pub fn host_api_descriptor(name: &str) -> Option<&'static HostApiDescriptor> {
    host_api_catalog()
        .iter()
        .find(|descriptor| descriptor.name == name)
}

pub(super) fn runtime_owned(name: &str) -> bool {
    finite_notifications::OFF_APIS.contains(&name)
        || route_transaction::APIS.contains(&name)
        || is_storage_api(name)
        || is_timer_api(name)
        || is_navigation_api(name)
        || is_selector_query_api(name)
        || is_observer_api(name)
        || matches!(
            name,
            "wx.nextTick"
                | "wx.createWorker"
                | "object:Worker.onError"
                | "object:Worker.onMessage"
                | "object:Worker.postMessage"
                | "object:Worker.terminate"
                | "wx.requestIdleCallback"
                | "wx.cancelIdleCallback"
                | "wx.onError"
                | "wx.offError"
                | "wx.onPageNotFound"
                | "wx.offPageNotFound"
                | "wx.onUnhandledRejection"
                | "wx.offUnhandledRejection"
                | "wx.getLogManager"
                | "wx.onWindowResize"
                | "wx.offWindowResize"
                | "wx.onHostLayoutChange"
                | "wx.offHostLayoutChange"
                | "wx.onAppShow"
                | "wx.offAppShow"
                | "wx.onAppHide"
                | "wx.offAppHide"
                | "wx.onBeforePageUnload"
                | "wx.offBeforePageUnload"
                | "wx.onAfterPageUnload"
                | "wx.offAfterPageUnload"
                | "wx.canIUse"
                | "wx.getRandomValues"
                | "wx.createBufferURL"
                | "wx.revokeBufferURL"
                | "wx.canvas.draw"
                | "getCurrentPages"
                | "wx.getLaunchOptionsSync"
                | "wx.getEnterOptionsSync"
        )
}

#[derive(Default)]
pub(super) struct HostServices {
    pub(super) config: Option<HostServicesConfig>,
    sync_binding: Option<Arc<sync_files::SyncBinding>>,
    pub(super) registered: BTreeSet<String>,
    // Negotiation-only old SDK cleanup declarations. Never native handlers.
    pub(super) compatibility_cleanup_apis: BTreeSet<String>,
    subscriptions: BTreeMap<String, NativeSubscription>,
    pub(super) finite_notification_registrations:
        BTreeMap<String, finite_notifications::Registration>,
    pub(super) finite_notification_object_retirements: BTreeSet<String>,
    objects: BTreeMap<String, NativeObject>,
    component_calls: BTreeMap<String, HostApiComponentTarget>,
    operations: BTreeMap<String, NativeOperation>,
    retained_calls: BTreeSet<String>,
    snapshots: Arc<Mutex<BTreeMap<String, Value>>>,
    binaries: BTreeMap<String, HostBinary>,
    binary_bytes: usize,
    component_sequences: BTreeMap<(u64, String, String), u64>,
    phone_buttons: BTreeSet<(u64, String)>,
    component_presentation: RefCell<Vec<HostComponentSnapshot>>,
    component_frame_sequences: BTreeMap<(u64, String), u64>,
    component_repaint_revision: Option<u64>,
    sandbox_fallback: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HostComponentEvent {
    pub session_id: String,
    #[serde(with = "host_wire_u64")]
    pub account_epoch: u64,
    pub node_id: String,
    pub event: String,
    #[serde(with = "host_wire_u64")]
    pub sequence: u64,
    pub value: Value,
}

/// Bounded straight, tightly packed RGBA8 pixels for a trusted media slot.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HostComponentFrame {
    pub session_id: String,
    #[serde(with = "host_wire_u64")]
    pub account_epoch: u64,
    #[serde(with = "host_wire_u64")]
    pub page_id: u64,
    pub node_id: String,
    #[serde(with = "host_wire_u64")]
    pub sequence: u64,
    pub width: u32,
    pub height: u32,
    pub format: String,
    pub pixels: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HostComponentSnapshot {
    pub session_id: String,
    #[serde(with = "host_wire_u64")]
    pub account_epoch: u64,
    #[serde(with = "host_wire_u64")]
    pub page_id: u64,
    #[serde(with = "host_wire_u64")]
    pub revision: u64,
    pub node_id: String,
    pub tag: String,
    pub attributes: BTreeMap<String, String>,
    pub owner_scope_id: Option<String>,
    pub local_bounds: Rect,
    pub bounds: Rect,
    pub transform: Transform2D,
    pub clips: Vec<container_render_skia::NativeComponentClip>,
    pub paint_order: usize,
    pub z_index: i32,
    pub opacity: f32,
    pub visible: bool,
}

#[derive(Debug)]
pub(super) struct NativeComponentTarget {
    pub(super) page_id: u64,
    pub(super) node_id: String,
    pub(super) tag: String,
    pub(super) attributes: BTreeMap<String, String>,
    pub(super) route: NativeComponentRoute,
}

#[derive(Debug)]
pub(super) enum NativeComponentRoute {
    Raster {
        route: TouchRoute,
    },
    Browser {
        key: container_ir::PresentationKey,
        receiver: Option<Value>,
        event: Value,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HostBinaryHandle {
    pub id: String,
    pub byte_length: usize,
    pub session_id: String,
    #[serde(with = "host_wire_u64")]
    pub account_epoch: u64,
}

struct HostBinary {
    bytes: Vec<u8>,
    references: u16,
}
static NEXT_BINARY_ID: AtomicU64 = AtomicU64::new(1);

struct NativeSubscription {
    api: String,
    object_id: Option<String>,
    sequence: u64,
    call_id: Option<String>,
}

struct NativeObject {
    object_type: String,
    parent_id: Option<String>,
    call_id: String,
    component_target: Option<HostApiComponentTarget>,
}

enum NativeOperation {
    Create {
        object_id: String,
        terminal_task: bool,
    },
    Subscribe {
        subscription_id: String,
    },
    Unsubscribe {
        creator_call_id: String,
    },
    Destroy {
        object_id: String,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HostApiEvent {
    pub session_id: String,
    #[serde(with = "host_wire_u64")]
    pub account_epoch: u64,
    pub subscription_id: String,
    #[serde(with = "host_wire_u64")]
    pub sequence: u64,
    pub value: Value,
    #[serde(default)]
    pub object_id: Option<String>,
    #[serde(default)]
    pub event: Option<String>,
}

struct DelegatingProvider {
    fallback: Box<dyn HostApiProvider>,
    registered: BTreeSet<String>,
    sync_values: Arc<Mutex<BTreeMap<String, Value>>>,
    host_app_id: String,
    /// The simulator's memory producer supplements an existing preview; it
    /// is not an exclusive native implementation of the entire API catalog.
    preview_memory_source: bool,
    /// Test hosts keep the development sandbox for APIs the test did not mock.
    /// Production embeddings leave this false so host-owned APIs stay native.
    sandbox_fallback: bool,
}

pub(super) fn observed_host_result(
    name: &str,
    value: Value,
    host: &HostMetadata,
    host_app_id: Option<&str>,
) -> Result<Value, ProviderError> {
    let mut result =
        merge_host_geometry(name, Some(value), host)?.ok_or_else(|| ProviderError {
            code: ProviderErrorCode::Unsupported,
            message: format!("accepted host snapshot is unavailable: {name}"),
            retryable: false,
        })?;
    if let Some(host_app_id) = host_app_id.filter(|_| {
        matches!(
            name,
            "wx.getAppBaseInfo"
                | "wx.getSystemInfo"
                | "wx.getSystemInfoAsync"
                | "wx.getSystemInfoSync"
        )
    }) {
        let object = result
            .as_object_mut()
            .ok_or_else(|| ProviderError::invalid("host system snapshot must be an object"))?;
        object.insert("host".into(), json!({"appId":host_app_id}));
    }
    Ok(result)
}

impl DelegatingProvider {
    fn overlay_capabilities(
        &self,
        mut result: BTreeMap<String, CapabilitySupport>,
    ) -> BTreeMap<String, CapabilitySupport> {
        let snapshots = self.sync_values.lock().expect("host snapshot lock");
        // A missing native implementation is unavailable, even when a pack's
        // broad compiler inventory describes that API as partially supported.
        for descriptor in host_api_catalog() {
            if descriptor.owner == "runtime" || runtime_owned(&descriptor.name) {
                continue;
            }
            if self.preview_memory_source && !self.registered.contains(&descriptor.name) {
                // Preserve the underlying provider's explicit denials, but don't
                // manufacture a denial for an API negotiated by the preview.
                continue;
            }
            let support = if snapshots.contains_key(&descriptor.name) {
                CapabilitySupport::Full
            } else if self.registered.contains(&descriptor.name)
                && descriptor.kind != "syncSnapshot"
            {
                CapabilitySupport::Partial
            } else if self.fallback.name() == "sandbox" && !self.sandbox_fallback {
                CapabilitySupport::Unsupported
            } else {
                result
                    .get(&descriptor.name)
                    .copied()
                    .unwrap_or(CapabilitySupport::Unsupported)
            };
            result.insert(descriptor.name.clone(), support);
        }
        for name in snapshots.keys() {
            result.insert(name.clone(), CapabilitySupport::Full);
        }
        for name in ["wx.getSystemInfo", "wx.getSystemInfoAsync"] {
            if snapshots.contains_key("wx.getSystemInfoSync") && !self.registered.contains(name) {
                result.insert(name.into(), CapabilitySupport::Partial);
            }
        }
        result
    }

    fn blocks_unregistered_host_api(&self, name: &str, context: &ProviderContext) -> bool {
        if !host_api_descriptor(name).is_some_and(|descriptor| descriptor.owner == "host") {
            return false;
        }
        if self.sandbox_fallback && !self.registered.contains(name) {
            return false;
        }
        self.fallback.name() == "sandbox"
            || self
                .fallback
                .capabilities_for_host(&context.host)
                .get(name)
                .copied()
                .unwrap_or(CapabilitySupport::Unsupported)
                == CapabilitySupport::Unsupported
    }

    fn snapshot(&self, name: &str) -> Option<Value> {
        let snapshots = self.sync_values.lock().expect("host snapshot lock");
        snapshots
            .get(name)
            .or_else(|| {
                (matches!(name, "wx.getSystemInfo" | "wx.getSystemInfoAsync")
                    && !self.registered.contains(name))
                .then(|| snapshots.get("wx.getSystemInfoSync"))
                .flatten()
            })
            .cloned()
    }

    fn observed_result(
        &self,
        name: &str,
        value: Value,
        context: &ProviderContext,
    ) -> Result<Value, ProviderError> {
        observed_host_result(name, value, &context.host, Some(&self.host_app_id))
    }
}

impl HostApiProvider for DelegatingProvider {
    fn stable_sync_capabilities(&self) -> bool {
        self.fallback.stable_sync_capabilities()
    }

    fn name(&self) -> &'static str {
        "registered-host-services"
    }

    fn capabilities(&self) -> BTreeMap<String, CapabilitySupport> {
        self.overlay_capabilities(self.fallback.capabilities())
    }

    fn capabilities_for_host(&self, host: &HostMetadata) -> BTreeMap<String, CapabilitySupport> {
        let fallback = self.fallback.capabilities_for_host(host);
        let mut result = self.overlay_capabilities(fallback.clone());
        for name in crate::HOST_GEOMETRY_APIS {
            if matches!(name, "wx.getSystemInfo" | "wx.getSystemInfoAsync")
                && self.registered.contains(name)
            {
                // A real asynchronous handler can obtain OS fields even while
                // the first complete window observation is still pending.
                continue;
            }
            let snapshot = self.snapshot(name);
            let supplied = snapshot.is_some();
            let support = match merge_host_geometry(name, snapshot, host) {
                Ok(Some(_)) => CapabilitySupport::Partial,
                Ok(None)
                    if !supplied
                        && (self.sandbox_fallback || self.fallback.name() != "sandbox") =>
                {
                    fallback
                        .get(name)
                        .copied()
                        .unwrap_or(CapabilitySupport::Unsupported)
                }
                _ => CapabilitySupport::Unsupported,
            };
            result.insert(name.into(), support);
        }
        result
    }

    fn sync_file_snapshot(&self) -> BTreeMap<String, Vec<u8>> {
        self.fallback.sync_file_snapshot()
    }
    fn supports_sync_filesystem(&self) -> bool {
        self.fallback.supports_sync_filesystem()
    }
    fn provider_file(&self, path: &str) -> Option<Vec<u8>> {
        self.fallback.provider_file(path)
    }
    fn store_provider_file(&mut self, path: &str, bytes: Vec<u8>) -> Result<(), ProviderError> {
        self.fallback.store_provider_file(path, bytes)
    }
    fn cancel(&mut self, token: &str) -> bool {
        self.fallback.cancel(token)
    }
    fn update_network_type(&mut self, value: NetworkType) -> Result<(), ProviderError> {
        self.fallback.update_network_type(value)
    }

    fn current_network_type(&self) -> NetworkType {
        self.fallback.current_network_type()
    }

    fn device_snapshot(&self) -> Value {
        self.fallback.device_snapshot()
    }

    fn set_screen_brightness(&mut self, value: f64) -> Result<(), ProviderError> {
        self.fallback.set_screen_brightness(value)
    }

    fn set_battery(&mut self, level: u8, charging: bool) -> Result<(), ProviderError> {
        self.fallback.set_battery(level, charging)
    }

    fn permission_snapshot(&self) -> Value {
        self.fallback.permission_snapshot()
    }

    fn set_permission(&mut self, permission: &str, granted: bool) -> Result<(), ProviderError> {
        self.fallback.set_permission(permission, granted)
    }

    fn location_updates_active(&self) -> bool {
        self.fallback.location_updates_active()
    }

    fn clipboard_text(&self) -> String {
        self.fallback.clipboard_text()
    }

    fn replace_clipboard(&mut self, text: String) -> Result<(), ProviderError> {
        self.fallback.replace_clipboard(text)
    }

    fn call(
        &mut self,
        name: &str,
        payload: &Map<String, Value>,
        context: &ProviderContext,
    ) -> Result<Value, ProviderError> {
        if let Some(value) = self.snapshot(name) {
            return self.observed_result(name, value, context);
        }
        if self.registered.contains(name) {
            return Err(ProviderError {
                code: ProviderErrorCode::Unsupported,
                message: format!("{name} requires asynchronous native completion"),
                retryable: false,
            });
        }
        if self.blocks_unregistered_host_api(name, context) {
            // Accepted core geometry is a host implementation in its own right.
            // Do not enter the sandbox to obtain invented device/system fields.
            if let Some(value) = project_host_geometry(name, &context.host)? {
                return self.observed_result(name, value, context);
            }
            return Err(ProviderError {
                code: ProviderErrorCode::Unsupported,
                message: format!("{name} has no registered native implementation"),
                retryable: false,
            });
        }
        let value = self.fallback.call(name, payload, context)?;
        self.observed_result(name, value, context)
    }

    fn start_call(
        &mut self,
        name: &str,
        payload: &Map<String, Value>,
        context: &ProviderContext,
    ) -> ProviderStart {
        let snapshot = self.snapshot(name).is_some();
        if self.registered.contains(name) && !snapshot {
            return ProviderStart::Pending;
        }
        if snapshot {
            return ProviderStart::Ready(self.call(name, payload, context));
        }
        if self.blocks_unregistered_host_api(name, context) {
            return ProviderStart::Ready(self.call(name, payload, context));
        }
        match self.fallback.start_call(name, payload, context) {
            ProviderStart::Ready(Ok(value)) => {
                ProviderStart::Ready(self.observed_result(name, value, context))
            }
            other => other,
        }
    }
}

struct NormalizedHostServices {
    config: HostServicesConfig,
    registered: BTreeSet<String>,
    compatibility_cleanup_apis: BTreeSet<String>,
}

pub fn validate_host_services_config(config: &HostServicesConfig) -> Result<(), BridgeError> {
    normalize_host_services_config(config.clone(), |_| false).map(|_| ())
}

fn normalize_host_services_config(
    mut config: HostServicesConfig,
    plugin_available: impl Fn(&str) -> bool,
) -> Result<NormalizedHostServices, BridgeError> {
    for value in [
        &config.application.host_app_id,
        &config.application.tenant_id,
        &config.application.publisher_id,
        &config.application.app_id,
    ] {
        if value.trim().is_empty() || value.len() > 512 {
            return Err(BridgeError::invalid(
                "trusted application identity must be nonempty and bounded",
            ));
        }
    }
    if !matches!(
        config.application.environment.as_str(),
        "develop" | "trial" | "release"
    ) || (!config.application.pack_root.is_empty()
        && (config.application.pack_root.len() != 64
            || !config
                .application
                .pack_root
                .bytes()
                .all(|c| c.is_ascii_hexdigit())))
        || config.application.version.len() > 512
        || config
            .account
            .principal_id
            .as_ref()
            .is_some_and(|id| id.trim().is_empty() || id.len() > 512)
    {
        return Err(BridgeError::invalid(
            "invalid trusted application or account identity",
        ));
    }
    if config.apis.len() > 16384 || config.sync_values.len() > 4096 {
        return Err(BridgeError::invalid("native API registry exceeds limits"));
    }
    let mut registered = BTreeSet::new();
    let mut compatibility_cleanup_apis = BTreeSet::new();
    for name in &config.apis {
        if PluginDescriptor::is_reserved_name(name) {
            if !plugin_available(name) || !registered.insert(name.clone()) {
                return Err(BridgeError::invalid(format!(
                    "unavailable or duplicate plugin API {name}"
                )));
            }
            continue;
        }
        let descriptor = host_api_descriptor(name)
            .ok_or_else(|| BridgeError::invalid(format!("unknown native API {name}")))?;
        if descriptor.metadata.get("baseline").and_then(Value::as_str)
            == Some("newer-than-baseline")
        {
            return Err(BridgeError::invalid(format!(
                "{name} is newer than the pinned compatibility baseline"
            )));
        }
        if finite_notifications::LEGACY_INNER_AUDIO_OFF_APIS.contains(&name.as_str()) {
            if !compatibility_cleanup_apis.insert(name.clone()) {
                return Err(BridgeError::invalid(format!("duplicate native API {name}")));
            }
            continue;
        }
        if descriptor.owner == "runtime"
            && descriptor.metadata.get("component") != Some(&Value::Bool(true))
            || runtime_owned(name)
            || (descriptor.kind == "syncLocal"
                && descriptor.metadata.get("property") != Some(&Value::Bool(true))
                && !sync_files::is_sync_filesystem(name))
        {
            return Err(BridgeError::invalid(format!(
                "{name} is owned by the runtime"
            )));
        }
        if !registered.insert(name.clone()) {
            return Err(BridgeError::invalid(format!("duplicate native API {name}")));
        }
    }
    // Package identity comes from the trusted installation, never pack JS.
    let account_api = "wx.getAccountInfoSync".to_owned();
    if host_api_descriptor(&account_api).is_some() {
        registered.insert(account_api.clone());
        config.sync_values.insert(
            account_api,
            json!({"miniProgram": {
            "appId": config.application.app_id, "envVersion": config.application.environment,
            "version": config.application.version }, "plugin": {}}),
        );
    }
    for (name, value) in &config.sync_values {
        let descriptor = host_api_descriptor(name)
            .ok_or_else(|| BridgeError::invalid(format!("unknown snapshot API {name}")))?;
        if (descriptor.kind != "syncSnapshot" && name != "wx.getAccountInfoSync")
            || runtime_owned(name)
            || descriptor.metadata.get("baseline").and_then(Value::as_str)
                == Some("newer-than-baseline")
        {
            return Err(BridgeError::invalid(format!(
                "{name} is not a registered synchronous snapshot"
            )));
        }
        registered.insert(name.clone());
        if serde_json::to_vec(value)
            .map_err(|e| BridgeError::invalid(e.to_string()))?
            .len()
            > 1024 * 1024
        {
            return Err(BridgeError::invalid("native snapshot exceeds byte budget"));
        }
    }
    for name in &registered {
        if host_api_descriptor(name).is_some_and(|descriptor| descriptor.kind == "syncSnapshot")
            && !config.sync_values.contains_key(name)
        {
            return Err(BridgeError::invalid(format!(
                "{name} requires an installed synchronous snapshot"
            )));
        }
    }
    config.apis = registered.iter().cloned().collect();
    Ok(NormalizedHostServices {
        config,
        registered,
        compatibility_cleanup_apis,
    })
}

include!("host_services_modules/host_component_services.rs");
include!("host_services_modules/host_api_services.rs");

fn binary_unavailable() -> BridgeError {
    BridgeError::new(
        BridgeErrorCode::Cancelled,
        "native binary handle is unknown, released, or belongs to a retired owner",
    )
}

fn native_boolean_attribute(attributes: &BTreeMap<String, String>, name: &str) -> bool {
    attributes
        .get(name)
        .is_some_and(|value| !matches!(value.as_str(), "false" | "0"))
}

fn native_component_event_allowed(tag: &str, event: &str) -> bool {
    match tag {
        "camera" => matches!(event, "initdone" | "stop" | "error" | "scancode"),
        "video" => matches!(
            event,
            "play"
                | "pause"
                | "ended"
                | "timeupdate"
                | "fullscreenchange"
                | "waiting"
                | "error"
                | "loadedmetadata"
                | "progress"
                | "controlstoggle"
                | "enterpictureinpicture"
                | "leavepictureinpicture"
                | "seekcomplete"
        ),
        "audio" => matches!(event, "error" | "play" | "pause" | "ended" | "timeupdate"),
        "map" => matches!(
            event,
            "markertap"
                | "labeltap"
                | "callouttap"
                | "controltap"
                | "regionchange"
                | "poitap"
                | "updated"
                | "anchorpointtap"
        ),
        "live-player" | "live-pusher" => matches!(
            event,
            "statechange" | "netstatus" | "error" | "fullscreenchange" | "audiovolumenotify"
        ),
        _ => false,
    }
}

fn native_id<'a>(payload: &'a Map<String, Value>, key: &str) -> Result<&'a str, BridgeError> {
    payload
        .get(key)
        .and_then(Value::as_str)
        .filter(|id| {
            !id.is_empty()
                && id.len() <= 256
                && id.bytes().all(|byte| {
                    byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b':' | b'.')
                })
        })
        .ok_or_else(|| BridgeError::invalid(format!("native operation requires bounded {key}")))
}

fn validate_native_api_payload(
    name: &str,
    payload: &Map<String, Value>,
) -> Result<(), ProviderError> {
    if host_api_descriptor(name)
        .is_some_and(|api| api.metadata.get("property") == Some(&Value::Bool(true)))
        && (payload.get("action").and_then(Value::as_str) != Some("set")
            || !host_api_descriptor(name)
                .is_some_and(|api| api.metadata.get("writable") == Some(&Value::Bool(true))))
    {
        return Err(ProviderError::invalid(
            "native property is read-only or requires a set command",
        ));
    }
    fn validate_binary(
        value: &Value,
        depth: usize,
        bytes: &mut usize,
    ) -> Result<(), ProviderError> {
        if depth > 64 {
            return Err(ProviderError::invalid(
                "native payload nesting limit exceeded",
            ));
        }
        match value {
            Value::Object(object) => validate_object(object, depth, bytes)?,
            Value::Array(array) => {
                for value in array {
                    validate_binary(value, depth + 1, bytes)?;
                }
            }
            _ => {}
        }
        Ok(())
    }
    fn validate_object(
        object: &Map<String, Value>,
        depth: usize,
        bytes: &mut usize,
    ) -> Result<(), ProviderError> {
        if let Some(marker) = object.get("__weappBinary") {
            let marker = marker
                .as_object()
                .ok_or_else(|| ProviderError::invalid("invalid native binary marker"))?;
            let data = marker
                .get("bytes")
                .and_then(Value::as_array)
                .ok_or_else(|| ProviderError::invalid("guest binary data must use inline bytes"))?;
            if object.len() != 1
                || marker.len() != 2
                || marker.get("type").and_then(Value::as_str) != Some("ArrayBuffer")
                || data.len() > 1024 * 1024 - *bytes
                || data
                    .iter()
                    .any(|byte| byte.as_u64().is_none_or(|byte| byte > 255))
            {
                return Err(ProviderError::invalid("invalid or oversized guest binary data"));
            }
            *bytes += data.len();
        } else {
            for value in object.values() {
                validate_binary(value, depth + 1, bytes)?;
            }
        }
        Ok(())
    }
    validate_object(payload, 0, &mut 0)?;
    match name {
        "wx.getUserProfile" => {
            if payload
                .get("desc")
                .and_then(Value::as_str)
                .is_none_or(|desc| desc.trim().is_empty())
            {
                return Err(ProviderError::invalid(
                    "getUserProfile requires a non-empty desc",
                ));
            }
        }
        "wx.authorize" => {
            if payload
                .get("scope")
                .and_then(Value::as_str)
                .is_none_or(|scope| scope.trim().is_empty())
            {
                return Err(ProviderError::invalid(
                    "authorize requires a non-empty scope",
                ));
            }
        }
        "wx.getSetting" | "wx.openSetting"
            if payload
                .get("withSubscriptions")
                .is_some_and(|v| !v.is_boolean()) =>
        {
            return Err(ProviderError::invalid(
                "withSubscriptions must be a boolean",
            ));
        }
        _ => {}
    }
    Ok(())
}
