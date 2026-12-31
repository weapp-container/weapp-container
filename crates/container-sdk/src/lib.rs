//! Native SDK ownership boundary. UI adapters own surfaces; this crate owns
//! verified pack startup, navigation, JS, persistence and asynchronous work.
mod chrome;
mod compatibility_profile;
mod dev_attempt;
mod game_input;
mod host_layout;
mod http;
pub use chrome::{ContentRect, HostChromeGeometry};
pub use compatibility_profile::{
    CompatibilityProfile, COMPATIBILITY_PROFILES, DEFAULT_COMPATIBILITY_VERSION,
};
pub use dev_attempt::{
    AcceptedPackIdentity, DevPackAttemptMissing, DevPackAttemptMissingStatus, DevPackAttemptQuery,
    DevPackAttemptReceipt,
};
pub use host_layout::{HostLayout, HostLayoutConfig, HostLayoutObservation, HostSurfaceIdentity};
mod account;
mod managed_files;
mod pack;
mod render_diagnostics;
#[cfg(all(test, feature = "restricted-showcase", feature = "quickjs-native"))]
mod restricted_showcase_tests;
mod retirement;
mod storage;
#[cfg(feature = "testing")]
pub mod testing;
pub use account::{
    storage_namespace, AccountSwitchPhase, AccountSwitchReceipt, HostAccountManager,
};
pub use container_runtime::{
    HostAccount, HostApiCallContext, HostApiDescriptor, HostApiEvent, HostApiFailure, HostApiProvider,
    HostComponentEvent, HostServicesConfig, PluginApiDescriptor, PluginDescriptor, ProviderContext,
    ProviderError, ProviderErrorCode, ProviderStart, RuntimePlugin, TrustedApplication,
    PLUGIN_PROTOCOL_VERSION,
};

use container_bridge::{op, BridgeBatch, BridgeEnvelope, EnvelopeKind};
pub use container_core::EngineKind;
pub use container_ir::CapabilitySupport;
use container_render_skia::{Rect, RenderFrame, RenderSnapshot, Renderer, SkiaRenderer};
pub use container_runtime::dev_reload::DevReloadKind;
use container_runtime::{
    engine_provider_compiled, HostRequest, HostWindowMetrics, Session, SessionConfig,
};
pub use container_runtime::{HostKind, HostMetadata};
pub use pack::PackSource;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    marker::PhantomData,
    path::PathBuf,
    rc::Rc,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
    thread::{self, ThreadId},
    time::{SystemTime, UNIX_EPOCH},
};

const MAX_EVENTS: usize = 512;
const MAX_HTTP_REQUESTS: usize = 64;
const MAX_RETIRED_HTTP_OWNERS: usize = 8;
static NEXT_SESSION: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, Serialize, Deserialize, thiserror::Error)]
#[error("{code}: {message}")]
pub struct SdkError {
    pub code: String,
    pub message: String,
}
impl SdkError {
    pub fn new(code: impl Into<String>, message: impl std::fmt::Display) -> Self {
        Self {
            code: code.into(),
            message: message.to_string(),
        }
    }
    pub fn code(&self) -> &str {
        &self.code
    }
    fn invalid(message: impl std::fmt::Display) -> Self {
        Self::new("ERR_INVALID_REQUEST", message)
    }
    fn pack(message: impl std::fmt::Display) -> Self {
        Self::new("ERR_INVALID_MANIFEST", message)
    }
    fn storage(message: impl std::fmt::Display) -> Self {
        Self::new("ERR_STORAGE", message)
    }
}
impl From<container_bridge::BridgeError> for SdkError {
    fn from(error: container_bridge::BridgeError) -> Self {
        Self::new(error.code.as_str(), error.message)
    }
}
impl From<container_runtime::SessionError> for SdkError {
    fn from(error: container_runtime::SessionError) -> Self {
        if matches!(
            error,
            container_runtime::SessionError::UntrustedApplication(_)
        ) {
            return Self::new("ERR_UNTRUSTED_APPLICATION", error);
        }
        Self::new("ERR_ENGINE", error)
    }
}

fn require_full_distribution() -> Result<(), SdkError> {
    if container_runtime::is_restricted_showcase() {
        return Err(SdkError::new("ERR_UNSUPPORTED_CAPABILITY",
            "development, inspection and installed-pack authorization are disabled in this distribution"));
    }
    Ok(())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct ContainerConfig {
    pub engine: EngineKind,
    /// Guest-visible SDK compatibility profile, independent of this package's
    /// native release version.
    pub compatibility_version: String,
    pub host: HostMetadata,
    pub session_id: Option<String>,
    pub storage_key: Option<String>,
    pub storage_root: Option<PathBuf>,
    /// Native-only managed files, independent from in-memory key/value storage.
    pub managed_files_root: Option<PathBuf>,
    /// None preserves the feature-selected legacy behavior. Explicit true
    /// requires a native GPU build; false requests the diagnostic raster path.
    pub gpu_required: Option<bool>,
    /// Opt-in bounded AppService console diagnostics for development clients.
    pub dev_diagnostics: bool,
    /// Embedding host has attached a system tabBar presenter for dynamic badges,
    /// dots and style. Event forwarding alone must leave this disabled.
    #[serde(skip_serializing_if = "system_tab_bar_disabled")]
    pub system_tab_bar: bool,
    /// Explicit opt-in: observed native metrics are committed with measured
    /// chrome, never by separate legacy commands.
    pub host_layout: Option<HostLayoutConfig>,
    /// Trusted installation/account metadata supplied by the embedding host.
    /// It is verified against the accepted pack, never inferred from guest JS.
    pub host_services: Option<HostServicesConfig>,
}
impl Default for ContainerConfig {
    fn default() -> Self {
        Self {
            engine: EngineKind::Quickjs,
            compatibility_version: DEFAULT_COMPATIBILITY_VERSION.into(),
            host: HostMetadata {
                window_width: 375,
                window_height: 667,
                ..HostMetadata::default()
            },
            session_id: None,
            storage_key: None,
            storage_root: None,
            managed_files_root: None,
            gpu_required: None,
            dev_diagnostics: false,
            system_tab_bar: false,
            host_layout: None,
            host_services: None,
        }
    }
}
fn system_tab_bar_disabled(value: &bool) -> bool {
    !value
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DevReloadResult {
    pub reload_kind: DevReloadKind,
    /// Startup/frame acceptance only. Native GPU presentation is acknowledged
    /// independently and is never implied by this result.
    pub state: Value,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct LoadOptions {
    pub route: Option<String>,
    pub options: Map<String, Value>,
    /// Optional measured layout for a replacement candidate. It becomes live
    /// only after successful startup; the accepted owner is not resized first.
    pub initial_host_chrome: Option<HostChromeGeometry>,
    pub initial_host_layout: Option<HostLayout>,
}

struct NativeProvider {
    compatibility_version: String,
}
impl NativeProvider {
    fn new(compatibility_version: impl Into<String>) -> Self {
        Self {
            compatibility_version: compatibility_version.into(),
        }
    }

    fn metadata(&self, name: &str, host: &HostMetadata) -> Option<Value> {
        if !matches!(
            name,
            "wx.getSystemInfo" | "wx.getSystemInfoAsync" | "wx.getSystemInfoSync"
        ) {
            return None;
        }
        let mut observed = json!({"SDKVersion":self.compatibility_version.as_str()});
        if !host.platform.is_empty() {
            observed["platform"] = json!(host.platform);
        }
        if !host.version.is_empty() {
            observed["system"] = json!(host.version);
        }
        Some(observed)
    }
}
impl HostApiProvider for NativeProvider {
    fn name(&self) -> &'static str {
        "weapp-sdk"
    }
    fn capabilities(&self) -> BTreeMap<String, CapabilitySupport> {
        [
            "wx.request",
            "wx.getSystemInfo",
            "wx.getSystemInfoAsync",
            "wx.getSystemInfoSync",
            "wx.getWindowInfo",
            "wx.getDeviceInfo",
            "wx.getAppBaseInfo",
            "wx.getSystemSetting",
            "wx.getMenuButtonBoundingClientRect",
            "wx.setNavigationBarTitle",
            "wx.setNavigationBarColor",
        ]
        .into_iter()
        .map(|name| (name.into(), CapabilitySupport::Partial))
        .collect()
    }
    fn capabilities_for_host(&self, host: &HostMetadata) -> BTreeMap<String, CapabilitySupport> {
        let mut capabilities = self.capabilities();
        if host.platform.is_empty() && host.version.is_empty() {
            capabilities.insert("wx.getDeviceInfo".into(), CapabilitySupport::Unsupported);
        }
        for name in container_runtime::HOST_GEOMETRY_APIS {
            let support =
                if container_runtime::merge_host_geometry(name, self.metadata(name, host), host)
                    .is_ok_and(|value| value.is_some())
                {
                    CapabilitySupport::Partial
                } else {
                    CapabilitySupport::Unsupported
                };
            capabilities.insert(name.into(), support);
        }
        capabilities
    }
    fn call(
        &mut self,
        name: &str,
        _: &Map<String, Value>,
        context: &ProviderContext,
    ) -> Result<Value, ProviderError> {
        if matches!(
            name,
            "wx.setNavigationBarTitle" | "wx.setNavigationBarColor"
        ) {
            // Runtime validates and commits page-instance state; this provider
            // authorizes the host chrome observation consumed by native UI.
            return Ok(json!({"errMsg":format!("{}:ok", name.trim_start_matches("wx."))}));
        }
        let host = &context.host;
        if matches!(
            name,
            "wx.getSystemInfo"
                | "wx.getSystemInfoAsync"
                | "wx.getSystemInfoSync"
                | "wx.getWindowInfo"
                | "wx.getSystemSetting"
                | "wx.getMenuButtonBoundingClientRect"
        ) {
            // Real non-geometry metadata can be partial before first layout;
            // physical screen/DPR still require a complete accepted display.
            if let Some(value) =
                container_runtime::merge_host_geometry(name, self.metadata(name, host), host)?
            {
                return Ok(value);
            }
        }
        if name == "wx.getDeviceInfo" {
            let mut observed = Map::new();
            if !host.platform.is_empty() {
                observed.insert("platform".into(), json!(host.platform));
            }
            if !host.version.is_empty() {
                observed.insert("system".into(), json!(host.version));
            }
            if !observed.is_empty() {
                return Ok(Value::Object(observed));
            }
        }
        if name == "wx.getAppBaseInfo" {
            return Ok(json!({"SDKVersion":self.compatibility_version.as_str()}));
        }
        Err(ProviderError {
            code: ProviderErrorCode::Unsupported,
            message: format!("native capability unavailable: {name}"),
            retryable: false,
        })
    }
    fn start_call(
        &mut self,
        name: &str,
        payload: &Map<String, Value>,
        context: &ProviderContext,
    ) -> ProviderStart {
        if name == "wx.request" {
            ProviderStart::Pending
        } else {
            ProviderStart::Ready(self.call(name, payload, context))
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
struct RenderInputIdentity {
    page_id: u64,
    route: String,
    view_revision: u64,
    input_lifetime: Option<u64>,
}

struct Active {
    session: Session,
    pack: pack::VerifiedPack,
    request: u64,
    rendered: Option<RenderInputIdentity>,
    foreground: bool,
    stored_stamp: Option<container_core::StorageStamp>,
    pending_console: Vec<Value>,
}
impl Active {
    fn request_batch(&mut self, operation: &str, payload: Value) -> Result<BridgeBatch, SdkError> {
        self.request = self
            .request
            .checked_add(1)
            .ok_or_else(|| SdkError::invalid("request sequence exhausted"))?;
        let batch = self.session.dispatch(BridgeEnvelope::request(
            self.session.config().session_id.clone(),
            format!("sdk-{}", self.request),
            operation,
            payload,
        ));
        self.pending_console.extend(console_events(&batch));
        if self.pending_console.len() > MAX_EVENTS {
            self.pending_console
                .drain(..self.pending_console.len() - MAX_EVENTS);
        }
        Ok(batch)
    }
    fn dispatch(&mut self, operation: &str, payload: Value) -> Result<BridgeBatch, SdkError> {
        let batch = self.request_batch(operation, payload)?;
        validate_batch(&batch)?;
        if !batch.messages.iter().any(|m| {
            m.kind == EnvelopeKind::Response
                && m.op == operation
                && m.payload.get("ok") == Some(&Value::Bool(true))
        }) {
            return Err(SdkError::new(
                "ERR_ENGINE",
                format!("missing acknowledgement for {operation}"),
            ));
        }
        Ok(batch)
    }
    fn token(&self) -> Option<RenderInputIdentity> {
        self.session
            .app_service()
            .pages()
            .current()
            .map(|p| RenderInputIdentity {
                page_id: p.id.0,
                route: p.path.clone(),
                view_revision: self.session.view().revision,
                // Hiding or retiring a presenter revokes its coordinate
                // authority even when the page and template data are unchanged.
                // A new accepted frame must own the current input lifetime.
                input_lifetime: self.session.input_lifetime_revision(),
            })
    }
    fn render(&mut self, force: bool) -> Result<bool, SdkError> {
        if self.pack.manifest.is_game() {
            return self
                .session
                .prepare_game_presentation(force)
                .map_err(SdkError::from);
        }
        let token = self.token();
        if token.is_none() || (!force && token == self.rendered) {
            return Ok(false);
        }
        let route = token.as_ref().unwrap().route.clone();
        let frame = self
            .session
            .view()
            .last_frame_id
            .unwrap_or(0)
            .checked_add(1)
            .ok_or_else(|| SdkError::new("ERR_RENDER", "frame sequence exhausted"))?;
        let host = &self.session.config().host;
        let mut payload = json!({"templateId":self.pack.template(&route)?,"styleIds":self.pack.manifest.route_style_ids(&route).map_err(SdkError::pack)?,
            "viewport":Rect{x:0.,y:0.,width:host.window_width as f32,height:host.window_height as f32},"frameId":frame});
        if self.session.can_reuse_render_resources() {
            payload["useSessionResources"] = Value::Bool(true);
        } else {
            // app.init and accepted render commits authorize Session's lease.
            // A changed manifest (including rollback) must submit and verify
            // its own pack before that lease can be reused again.
            payload["blobs"] = self.pack.blobs();
        }
        let batch = self.request_batch(op::RENDER_COMMIT, payload)?;
        let accepted = batch.messages.iter().any(|message| {
            message.kind == EnvelopeKind::Response
                && message.op == op::RENDER_COMMIT
                && message.payload.get("ok") == Some(&Value::Bool(true))
                && message.payload.get("frameId").and_then(Value::as_u64) == Some(frame)
        });
        if accepted {
            self.rendered = token;
        }
        validate_batch(&batch)?;
        if !accepted {
            return Err(SdkError::new(
                "ERR_RENDER",
                "render returned no accepted frame acknowledgement",
            ));
        }
        Ok(true)
    }
}

type PluginFactory = dyn Fn(&TrustedApplication, &HostAccount) -> Box<dyn RuntimePlugin>;

/// A thread-affine application session, independent from a particular UI
/// toolkit. It is deliberately !Send/!Sync. All callbacks are queued events.
pub struct ContainerSession {
    #[cfg(any(test, feature = "testing"))]
    test_view_execution: Option<container_runtime::ViewExecutionPolicy>,
    #[cfg(feature = "testing")]
    test_options: Option<testing::TestOptions>,
    config: ContainerConfig,
    owner: ThreadId,
    base_id: String,
    sdk_owner_id: u64,
    generation: u64,
    active: Option<Active>,
    methods: BTreeSet<String>,
    plugin_factories: BTreeMap<String, Box<PluginFactory>>,
    storage: Option<storage::PersistentStorage>,
    managed_file_scope: Option<managed_files::ManagedFileScope>,
    http: Option<http::HttpService>,
    retired_http: Vec<http::HttpService>,
    http_calls: BTreeSet<String>,
    events: VecDeque<Value>,
    revision: u64,
    observed_frame: Option<(String, u64)>,
    observed_navigation: Option<(String, Vec<(u64, String)>)>,
    observed_chrome: Option<Value>,
    observed_execution_health: Option<Value>,
    observed_pending_navigation: Option<Value>,
    chrome_revision: u64,
    host_chrome: Option<HostChromeGeometry>,
    preview_occluded: bool,
    observed_viewport: (u32, u32),
    observed_window_metrics: Option<HostWindowMetrics>,
    staged_chrome_pending: bool,
    host_layout_state: host_layout::HostLayoutState,
    accepted_pack_revision: u64,
    dev_attempts: dev_attempt::DevAttemptJournal,
    snapshot_cache: Option<(u64, u32, u32, Arc<RenderSnapshot>)>,
    render_diagnostics: render_diagnostics::RenderDiagnostics,
    surface: Option<String>,
    closed: bool,
    closing: Option<u64>,
    close_result: Option<Result<(), String>>,
    account_manager: Option<HostAccountManager>,
    account_switch: Option<account::PendingAccountSwitch>,
    account_receipts: VecDeque<AccountSwitchReceipt>,
    identity_rebuilding: bool,
    application_revision: account::ApplicationRevision,
    pending_host_apis: BTreeMap<String, (String, Option<u64>)>,
    authorized_applications: BTreeMap<String, TrustedApplication>,
    _thread_affinity: PhantomData<Rc<()>>,
}

fn pin_compatibility_snapshots(version: &str, values: &mut BTreeMap<String, Value>) {
    for name in ["wx.getSystemInfoSync", "wx.getAppBaseInfo"] {
        if let Some(Value::Object(snapshot)) = values.get_mut(name) {
            snapshot.insert("SDKVersion".into(), json!(version));
        }
    }
}

include!("lib_modules/session_startup.rs");
include!("lib_modules/session_bridge.rs");
include!("lib_modules/session_lifecycle.rs");
include!("lib_modules/session_storage.rs");

impl Drop for ContainerSession {
    fn drop(&mut self) {
        if self.identity_blocked() {
            self.retire_revoked_active();
        } else {
            self.retire_active();
        }
        if !self.retired_http.is_empty() {
            let leases = std::sync::Arc::new((self.storage.take(), self.managed_file_scope.take()));
            for http in &mut self.retired_http {
                http.retain_until_drained(leases.clone());
            }
        }
    }
}

// The engine produces only bounded strings using captured intrinsics. Do not
// forward arbitrary API payloads or AppService state into device diagnostics.
fn console_events(batch: &BridgeBatch) -> Vec<Value> {
    let mut result = Vec::new();
    for message in &batch.messages {
        if message.op != op::EVENT_BATCH {
            continue;
        }
        let Some(effects) = message.payload.get("effects").and_then(Value::as_array) else {
            continue;
        };
        for effect in effects {
            let Some(console) = effect.get("console") else {
                continue;
            };
            if let Some(entries) = console.get("entries").and_then(Value::as_array) {
                for entry in entries.iter().take(128) {
                    if result.len() >= MAX_EVENTS - 1 {
                        result.push(json!({"type":"console","sessionId":message.session_id,"level":"warn","message":"Additional console batches dropped by SDK diagnostic budget"}));
                        return result;
                    }
                    if let (Some(level), Some(text)) = (
                        entry.get("level").and_then(Value::as_str),
                        entry.get("message").and_then(Value::as_str),
                    ) {
                        result.push(json!({"type":"console","sessionId":message.session_id,"level":level,"message":text}));
                    }
                }
            }
            if let Some(dropped) = console
                .get("dropped")
                .and_then(Value::as_u64)
                .filter(|count| *count > 0)
            {
                result.push(json!({"type":"console","sessionId":message.session_id,"level":"warn","message":format!("{dropped} console messages dropped by diagnostic budget")}));
            }
        }
    }
    result
}

fn validate_batch(batch: &BridgeBatch) -> Result<(), SdkError> {
    for message in &batch.messages {
        if message.op == op::ERROR
            || (message.kind == EnvelopeKind::Response
                && message.payload.get("ok") == Some(&Value::Bool(false)))
        {
            let error = message
                .payload
                .get("error")
                .or_else(|| {
                    message
                        .payload
                        .get("errors")
                        .and_then(Value::as_array)
                        .and_then(|errors| errors.first())
                })
                .unwrap_or(&message.payload);
            let message = error
                .get("message")
                .and_then(Value::as_str)
                .or_else(|| error.get("errMsg").and_then(Value::as_str))
                .unwrap_or("runtime operation failed");
            let message = match error.get("api").and_then(Value::as_str) {
                Some(api) if !message.contains(api) => format!("{api}: {message}"),
                _ => message.to_owned(),
            };
            return Err(SdkError::new(
                error
                    .get("code")
                    .and_then(Value::as_str)
                    .unwrap_or("ERR_ENGINE"),
                message,
            ));
        }
    }
    Ok(())
}
fn bounded_wire_integer(value: &Value, maximum: usize, name: &str) -> Result<usize, SdkError> {
    container_runtime::host_wire_bounded_integer(value, maximum).ok_or_else(|| {
        SdkError::invalid(format!(
            "{name} must be an exact nonnegative integer at most {maximum}"
        ))
    })
}

fn required_str<'a>(value: &'a Value, key: &str) -> Result<&'a str, SdkError> {
    value
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| SdkError::invalid(format!("{key} must be a string")))
}
fn required_u32(value: &Value, key: &str) -> Result<u32, SdkError> {
    value
        .get(key)
        .and_then(Value::as_u64)
        .and_then(|n| u32::try_from(n).ok())
        .ok_or_else(|| SdkError::invalid(format!("{key} must be a UInt32")))
}
pub fn clock_now_ns() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos()
        .min(u64::MAX as u128) as u64
}

#[cfg(all(test, feature = "quickjs-native"))]
mod tests;

#[cfg(all(test, feature = "quickjs-native"))]
mod storage_stamp_tests {
    use super::*;
    use container_core::MemoryStorage;

    #[test]
    fn persistence_queues_replacement_store_with_equal_numeric_revision() {
        let directory = tempfile::tempdir().unwrap();
        let key = "replacement-store";
        let config = ContainerConfig {
            storage_root: Some(directory.path().into()),
            storage_key: Some(key.into()),
            host: HostMetadata {
                window_width: 375,
                window_height: 667,
                display_metrics: Some(container_runtime::HostDisplayMetrics {
                    pixel_ratio: 1.0,
                    screen_width: 375,
                    screen_height: 747,
                    status_bar_height: 24.0,
                    screen_top: 0.0,
                    safe_area: None,
                    device_orientation: container_runtime::HostDeviceOrientation::Portrait,
                    host_layout: None,
                }),
                ..HostMetadata::default()
            },
            ..ContainerConfig::default()
        };
        let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/hosts/ios/Sources/WeappContainerSmoke/Resources/portable-pack");
        let mut sdk = ContainerSession::new(config.clone()).unwrap();
        sdk.load(
            PackSource::Directory(fixture.clone()),
            LoadOptions::default(),
        )
        .unwrap();

        let mut first = MemoryStorage::default();
        first.set("value", json!("first")).unwrap();
        first.set("typed", Value::Null).unwrap();
        let revision = first.revision();
        let first_stamp = first.stamp();
        *sdk.active
            .as_mut()
            .unwrap()
            .session
            .app_service_mut()
            .storage_mut() = first;
        sdk.flush_storage().unwrap();
        let path = directory
            .path()
            .join(format!("{}.json", container_ir::hex_digest(key.as_bytes())));
        let persisted: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(persisted["values"]["value"], "first");
        assert_eq!(persisted["undefinedKeys"], json!([]));

        let mut replacement = MemoryStorage::default();
        replacement.set("value", json!("replacement")).unwrap();
        replacement.set_undefined("typed").unwrap();
        assert_eq!(replacement.revision(), revision);
        assert_ne!(replacement.stamp(), first_stamp);
        let expected = replacement.snapshot_state();
        *sdk.active
            .as_mut()
            .unwrap()
            .session
            .app_service_mut()
            .storage_mut() = replacement;
        assert_eq!(
            sdk.active.as_ref().unwrap().session.storage_revision(),
            revision
        );
        sdk.flush_storage().unwrap();
        let persisted: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(
            persisted,
            json!({"values":{"typed":null,"value":"replacement"},"undefinedKeys":["typed"]})
        );
        sdk.close().unwrap();

        let mut reopened = ContainerSession::new(config).unwrap();
        reopened
            .load(PackSource::Directory(fixture), LoadOptions::default())
            .unwrap();
        assert_eq!(
            reopened.active.as_ref().unwrap().session.storage_snapshot(),
            expected
        );
        reopened.close().unwrap();
    }
}

#[cfg(test)]
mod log_manager_consumer_tests {
    use super::*;
    #[test]
    fn log_manager_near_100kib_record_reaches_actual_sdk_consumer_unchanged() {
        let text = "x".repeat(100000);
        let record = json!({"version":1,"source":"logManager","level":"info","kind":"explicit","name":"LogManager.info","arguments":{"roots":[0],"nodes":[{"type":"string","value":text}]}});
        let message = record.to_string();
        let batch = BridgeBatch::new(vec![BridgeEnvelope::event(
            "log-manager",
            op::EVENT_BATCH,
            json!({"source":"quickjs","effects":[{"console":{"source":"logManager","entries":[{"level":"info","message":message}]}}]}),
        )]);
        let events = console_events(&batch);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0]["level"], "info");
        assert_eq!(events[0]["message"], message);
        let decoded: Value = serde_json::from_str(events[0]["message"].as_str().unwrap()).unwrap();
        assert_eq!(
            decoded["arguments"]["nodes"][0]["value"]
                .as_str()
                .unwrap()
                .len(),
            100000
        );
        assert_eq!(decoded, record);
    }
}
