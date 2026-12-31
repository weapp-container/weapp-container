//! A host-independent session runtime for portable WeChat mini-program builds.
//!
//! `Session` is the boundary between a host adapter and the three runtime
//! layers: AppService (the core lifecycle/page/data state), View (batched
//! invalidations), and Renderer (a deterministic software renderer by default).
//! Hosts exchange only [`container_bridge::BridgeEnvelope`] values, so the same
//! session can be driven from Web, desktop, JNI, Swift, or ArkTS bindings.

use container_bridge::{
    negotiate_protocol, op, BridgeBatch, BridgeEnvelope, BridgeError, BridgeErrorCode,
    CancellationRegistry, EnvelopeKind, ProtocolVersion,
};
use container_core::{
    dispatch_event, CallTarget, ContainerRuntime, DataPatch, DataPatchBatch, EngineKind,
    EventDispatch, EventInput, LifecycleEvent, ModuleId, PageEntry, PageId, RuntimeError, TimerId,
    TimerKind, ValueBatch,
};
use container_core::{EngineError, EngineErrorCode};
use container_ir::{
    decode_wxml, parse_wxss_length, CapabilitySupport, ContainerManifestV1, ManifestError,
    ModuleFormat, WxmlAst, WxmlNode, WxssDeclaration, WxssLengthUnit,
};
#[cfg(test)]
use container_ir::{
    parse_inline_wxss, WxssIr, WxssSelectorNode,
};
#[cfg(test)]
use container_render_skia::layout_tree;
use container_render_skia::{
    BoxSizing, CanvasFrame, Color, CornerRadius, DisplayMode, EdgeInsets, FlexDirection,
    LayoutStyle, PageRenderMode, PositionMode, Rect, RenderFrame, RenderNode, RenderSnapshot,
    RenderTargetSize, Renderer, SelectorError, SkiaRenderer, Transform2D,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
#[cfg(any(
    feature = "skia-gpu-gles",
    all(
        feature = "skia-gpu-metal",
        any(target_os = "macos", target_os = "ios")
    )
))]
use std::ffi::c_void;
use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, BTreeSet, VecDeque},
    fmt,
    sync::Arc,
};
use thiserror::Error;

#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
use std::time::{Instant, SystemTime, UNIX_EPOCH};
#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
use web_time::{Instant, SystemTime, UNIX_EPOCH};

mod animation_bindings;
mod animation_clock;
#[cfg(test)]
mod animation_integration_tests;
mod animation_native;
mod animation_playback;
mod animation_protocol;
#[cfg(all(test, any(feature = "quickjs-native", feature = "v8-native")))]
mod animation_provenance_tests;
mod animation_session;
mod animation_timeline;
mod async_host;
mod browser_query;
mod browser_transaction_finals;
mod browser_view;
mod buffer_urls;
#[cfg(test)]
mod capability_policy_tests;
mod checkbox_group;
#[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
mod native_query;
#[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
mod private_selector;
mod random_values;
mod route_transaction;
mod selector_geometry;
pub use async_host::{HostRequest, HOST_API_RESOURCE_MAX_BYTES};
mod chrome;
mod preview_builtin;
mod preview_chrome;
mod preview_wx;
mod tab_bar;
/// APIs requiring an explicitly attached system tabBar presenter.
pub const SYSTEM_TAB_BAR_APIS: [&str; 5] = tab_bar::APIS;
#[cfg(feature = "conformance-observation")]
mod conformance_observation;
#[cfg(feature = "conformance-observation")]
pub use conformance_observation::{
    ConformanceExceptionCapture, ConformanceGuestTurn, ConformanceInvocation,
    ConformancePageBinding,
};
mod components;
pub mod consent_authority;
pub mod consent_delivery;
pub use chrome::{resolve_page_chrome, ChromePage, PageChrome, TabBarChrome, TabBarItem};
mod dev_density;
mod dev_logical_resize;
mod dev_presentation;
mod dev_raster_presentation;
pub mod dev_reload;
mod distribution;
#[cfg(all(test, feature = "restricted-showcase", feature = "quickjs-native"))]
mod restricted_showcase_tests;
pub use distribution::{
    distribution_identity, is_restricted_showcase, restrict_published_capabilities,
    showcase_pack_allowed, DistributionIdentity,
};
mod engine_turn;
mod turn_scheduler;
pub use turn_scheduler::HostIdleOpportunity;
mod execution_health;
mod finite_notifications;
mod frame_input;
mod game_presentation;
mod host_environment;
mod host_geometry;
mod host_services;
mod plugin;
#[cfg(test)]
mod plugin_session_tests;
mod storage_transactions;
mod sync_files;
pub use sync_files::ManagedSyncFileSystem;
mod strict_provider;
pub use host_geometry::{merge_host_geometry, project_host_geometry, HOST_GEOMETRY_APIS};
pub use host_services::{
    host_api_catalog, host_api_descriptor, host_wire_bounded_integer, host_wire_u64,
    validate_host_services_config, HostAccount, HostApiCallContext, HostApiComponentTarget,
    HostApiDescriptor, HostApiEvent, HostApiFailure, HostBinaryHandle, HostComponentEvent,
    HostComponentFrame, HostComponentSnapshot, HostServicesConfig, TrustedApplication,
};
pub use plugin::{
    PluginApiDescriptor, PluginDescriptor, PluginError, PluginHostProvider, RuntimePlugin,
    PLUGIN_PROTOCOL_VERSION,
};
pub use strict_provider::StrictHostProvider;
mod host_layout;
pub use dev_density::{AcceptedDevDensity, PreparedDevDensity};
pub use dev_logical_resize::{
    AcceptedDevLogicalResize, DevLogicalResizeFailure, PreparedDevLogicalResize,
};
pub use dev_raster_presentation::{
    AcceptedDevRasterPresentation, DevRasterPresentationTarget, DevRasterPresentationTicket,
    PreparedDevRasterPresentation, RasterPresentationPolicy,
};
pub use execution_health::{ExecutionFault, ExecutionFaultDomain, ExecutionHealth};
mod images;
mod lifecycle_notifications;
mod modern_source_map;
mod navigation_layout;
pub use navigation_layout::NavigationLayoutRequest;
mod node_metadata;
mod observers;
mod owned_canvas;
#[cfg(all(feature = "native-webgl", target_os = "macos"))]
pub use container_engine_quickjs::MetalPreview;
#[cfg(all(feature = "native-webgl", target_os = "macos"))]
pub use owned_canvas::metal::{MetalDisposition, MetalPresentation};
pub mod provider;
mod render_backend;
mod scrolling;
mod skia_frame_authority;
mod slider;
mod style_borders;
mod style_compositing;
mod style_conditions;
mod style_flex;
mod style_stacking;
mod style_text;
mod text_controls;
mod style_transforms;
mod style_visibility;
mod styles;
mod view_document;
mod view_execution;
pub mod view_query;
mod view_topology;
mod window_metrics;
pub use browser_view::{
    BrowserCommitPermit, BrowserDocumentPermit, BrowserLiveTransactionRetention,
    BrowserLiveViewSubmission, BrowserPageInput, BrowserViewSubmission,
};
#[cfg(test)]
use components::RenderOwnership;
use components::{ManagedPage, RenderWork};
pub use engine_turn::EngineExecutionPolicy;
pub use frame_input::{ExternalFrameRecovery, ExternalFrameRecoveryExpected};
#[cfg(test)]
use node_metadata::{project_dataset, project_mark};
pub use provider::{
    DeviceInfoSnapshot, DeviceState, HostApiProvider, MiniProgramAccountInfo,
    MiniProgramRedirectRequest, NetworkType, ProviderContext, ProviderError, ProviderErrorCode,
    ProviderStart, SandboxProvider, ShareRequest, SocketState, SubscriptionSettingSnapshot,
    SystemInfoSnapshot, SystemSettingSnapshot, UserProfileSnapshot, VibrationRecord,
};
use render_backend::{
    AcceptedManifestFrame, AcceptedSkiaFrame, PreparedSkiaFrame, SkiaPageBackend,
    SkiaStylePreflight,
};
use skia_frame_authority::SkiaFrameAuthority;
pub use view_execution::{
    ViewExecutionMetrics, ViewExecutionPolicy, ViewFrontierMetrics, ViewPreparationMetrics,
    ViewScopeReleaseMetrics,
};
pub use window_metrics::{
    HostDeviceOrientation, HostDisplayMetrics, HostLayout, HostReservedRegion,
    HostReservedRegionKind, HostSafeArea, HostSafeInsets, HostVerticalBarEdge, HostWindowMetrics,
};

/// AppService is intentionally an alias to the host-independent core. Keeping
/// this name public makes the three-layer architecture explicit to bindings
/// without introducing a second page stack or data model.
pub type AppService = ContainerRuntime;

/// Immutable, content-verified bytes owned by one manifest/session. Cloning
/// the handle for rendering never clones resource byte buffers.
type RenderResources = Arc<BTreeMap<String, Vec<u8>>>;

/// Internal completion policy, supplied separately from untrusted event data.
/// Natural input/lifecycle dispatch keeps reporting user exceptions; an
/// explicit developer owner retirement must fail if a cancel callback fails.
#[derive(Clone, Copy, PartialEq, Eq)]
enum EventHandlerErrorPolicy {
    Report,
    Propagate,
}

/// Only listener/identity metadata on the hit ancestry is retained. A contact
/// never owns a clone of the complete render tree or any render resources.
#[derive(Clone, Debug)]
struct TouchRouteNode {
    identity: String,
    id: String,
    #[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
    public_id: Option<String>,
    key: Option<String>,
    tag: Option<String>,
    owner: Option<String>,
    component: Option<String>,
    attributes: BTreeMap<String, String>,
    dataset: BTreeMap<String, Value>,
    mark: BTreeMap<String, Value>,
}

impl TouchRouteNode {
    fn from_render(node: &RenderNode) -> Self {
        Self {
            identity: node.event_identity.as_ref().unwrap_or(&node.id).clone(),
            id: node.id.clone(),
            #[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
            public_id: node
                .event_identity
                .as_ref()
                .map(|_| node.attributes.get("id").cloned().unwrap_or_default()),
            key: node.key.clone(),
            tag: node.tag.clone(),
            owner: node.event_owner_scope_id.clone(),
            component: node.component_scope_id.clone(),
            attributes: node.attributes.clone(),
            dataset: node.dataset.clone(),
            mark: node.mark.clone(),
        }
    }

    fn same_identity(&self, node: &RenderNode) -> bool {
        self.identity == *node.event_identity.as_ref().unwrap_or(&node.id)
            && self.id == node.id
            && self.key == node.key
            && self.tag == node.tag
            && self.owner == node.event_owner_scope_id
            && self.component == node.component_scope_id
    }
}

#[derive(Clone, Debug)]
struct TouchRoute {
    page: Option<PageId>,
    nodes: Vec<TouchRouteNode>,
}

impl TouchRoute {
    fn node(&self, id: &str) -> Option<&TouchRouteNode> {
        self.nodes.iter().find(|node| node.identity == id)
    }
}

struct ResolvedTouchInput {
    value: Value,
    captured: Option<Arc<TouchRoute>>,
    slider: Option<slider::SliderAction>,
}

#[derive(Clone, Debug)]
struct CapturedTouch {
    route: Arc<TouchRoute>,
    last_input: Map<String, Value>,
    slider_active: bool,
    ended: bool,
}

/// Active gestures and end-to-tap leases have independent memory budgets.
/// Expired or unknown identified events are ignored, never re-hit-tested.
const MAX_ACTIVE_TOUCHES: usize = 64;
const MAX_ENDED_TOUCHES: usize = 64;

/// Whether the runtime was compiled with a native provider for the selected
/// JavaScript engine.  Host crates depend on this value rather than checking
/// their own feature flags: Cargo may unify features of the shared runtime
/// when the whole workspace is tested (for example, the simulator enables
/// QuickJS for its runtime dependency).
pub const fn engine_provider_compiled(engine: EngineKind) -> bool {
    match engine {
        EngineKind::Quickjs => cfg!(feature = "quickjs-native"),
        EngineKind::V8 => cfg!(feature = "v8-native"),
    }
}

/// A host category is kept as data so adding a native host does not alter the
/// bridge protocol or the portable manifest.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HostKind {
    Web,
    #[default]
    Desktop,
    Android,
    Ios,
    Harmony,
    MiniProgram,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HostMetadata {
    #[serde(default)]
    pub kind: HostKind,
    #[serde(default)]
    pub platform: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub user_agent: String,
    /// Optional host-provided geometry for the WeChat menu button. Hosts that
    /// do not know the native safe-area layout leave this unset. Production
    /// providers reject unavailable geometry; only the explicit development
    /// sandbox retains its deterministic zero rectangle.
    #[serde(
        rename = "menuButtonRect",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub menu_button_rect: Option<MenuButtonRect>,
    /// Optional logical viewport dimensions used by media-query providers.
    /// Zero keeps the deterministic sandbox's historical empty-window
    /// default; native hosts should inject their CSS-pixel dimensions.
    #[serde(rename = "windowWidth", default)]
    pub window_width: u32,
    #[serde(rename = "windowHeight", default)]
    pub window_height: u32,
    /// Optional complete host display observation. Production providers use
    /// only this accepted geometry and never infer screen/DPR from a viewport.
    /// The explicit development sandbox retains its deterministic geometry.
    #[serde(
        rename = "displayMetrics",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub display_metrics: Option<HostDisplayMetrics>,
}

/// Geometry returned by `wx.getMenuButtonBoundingClientRect`, expressed in
/// logical CSS pixels. Fractional values are preserved because browser and
/// native safe-area metrics can land between device pixels.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct MenuButtonRect {
    pub left: f64,
    pub right: f64,
    pub top: f64,
    pub bottom: f64,
    pub width: f64,
    pub height: f64,
}

impl Default for HostMetadata {
    fn default() -> Self {
        Self {
            kind: HostKind::Desktop,
            platform: std::env::consts::OS.to_string(),
            version: String::new(),
            user_agent: String::new(),
            menu_button_rect: None,
            window_width: 0,
            window_height: 0,
            display_metrics: None,
        }
    }
}

/// Configuration that is stable across hosts. An empty `capabilities` map
/// means that the host imposes no additional restriction; the manifest remains
/// the source of truth for capability support.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SessionConfig {
    #[serde(default = "default_session_id")]
    pub session_id: String,
    #[serde(default = "default_engine")]
    pub engine: EngineKind,
    /// Guest-visible mini-program compatibility profile, independent of the
    /// native container package release.
    #[serde(default = "default_compatibility_version")]
    pub compatibility_version: String,
    /// Page presentation ownership. Native GPU mode prepares resources at
    /// commit and leaves drawing to the host; raster remains the compatible
    /// headless/default path. This is separate from a page's semantic profile.
    #[serde(default)]
    pub page_render_mode: container_render_skia::PageRenderMode,
    #[serde(default)]
    pub renderer_override: Option<container_ir::RendererProfile>,
    /// Opt in to the owner-thread browser prepare/permit/present contract.
    /// This does not attach a DOM presenter or authorize legacy render ACKs.
    #[serde(default)]
    pub browser_view_enabled: bool,
    /// Opt-in AppService host-turn limits. Unconfigured sessions preserve the
    /// historical execution policy; unsupported engines reject finite limits.
    #[serde(default)]
    pub engine_execution: EngineExecutionPolicy,
    /// Finite isolated-View batch limits, including cold preparation. The
    /// default remains 50 ms; outer host-turn/request limits still take priority.
    #[serde(default)]
    pub view_execution: ViewExecutionPolicy,
    #[serde(default)]
    pub host: HostMetadata,
    #[serde(default)]
    pub capabilities: BTreeMap<String, CapabilitySupport>,
    /// Verify the manifest's content root when it is present. Validation is
    /// always performed, while this flag controls whether a missing root is
    /// accepted for development-generated manifests.
    #[serde(default)]
    pub require_integrity: bool,
}

fn default_engine() -> EngineKind {
    EngineKind::Quickjs
}

fn default_compatibility_version() -> String {
    "0.0.1".into()
}

fn default_session_id() -> String {
    "session-1".into()
}

impl Default for SessionConfig {
    fn default() -> Self {
        Self {
            session_id: default_session_id(),
            engine: EngineKind::Quickjs,
            compatibility_version: default_compatibility_version(),
            page_render_mode: container_render_skia::PageRenderMode::Raster,
            renderer_override: None,
            browser_view_enabled: false,
            engine_execution: EngineExecutionPolicy::default(),
            view_execution: ViewExecutionPolicy::default(),
            host: HostMetadata::default(),
            capabilities: BTreeMap::new(),
            require_integrity: false,
        }
    }
}

/// Borrowed facts about one accepted Skia publication. A retained frame may
/// belong to an older route; this observation grants no input, ready or browser
/// presentation authority. Reading it never allocates pixels or enters View.
#[derive(Clone, Copy, Debug)]
pub struct AcceptedPageObservation<'a> {
    pub render_revision: u64,
    pub frame: &'a RenderFrame,
    pub target: RenderTargetSize,
    pub snapshot: Option<&'a RenderSnapshot>,
}

impl<'a> AcceptedPageObservation<'a> {
    fn from_renderer(renderer: &'a SkiaRenderer) -> Option<Self> {
        Some(Self {
            render_revision: renderer.snapshot_revision(),
            frame: renderer.last_frame()?,
            target: renderer.accepted_render_target()?,
            snapshot: renderer.snapshot_ref(),
        })
    }
}

/// Passive page-backend facts. Context/surface attachment and allocation are
/// separate from browser presentation receipts and the current page's lifetime.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PageRenderStatus {
    pub mode: PageRenderMode,
    pub backend: &'static str,
    pub page_object_initialized: bool,
    pub last_render_ms: f64,
    pub native_surface: bool,
    pub gpu_surface: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ViewState {
    /// Public activity revision: accepted events and template mutations both
    /// advance this counter, independently of whether pixels need repainting.
    pub revision: u64,
    /// Accepted template-input changes only. Native scroll commits and event
    /// accounting must not invalidate WXML expressions or their View heaps.
    #[serde(default)]
    pub template_revision: u64,
    #[serde(default)]
    pub pending_patches: Vec<DataPatch>,
    #[serde(default)]
    pub event_count: u64,
    #[serde(default)]
    pub last_frame_id: Option<u64>,
}

impl ViewState {
    fn invalidate_template(&mut self) {
        self.revision = self.revision.saturating_add(1);
        self.template_revision = self.template_revision.saturating_add(1);
    }

    fn record_patches(&mut self, patches: &[DataPatch]) {
        self.record_owned_patches(patches.to_vec());
    }

    fn record_owned_patches(&mut self, patches: Vec<DataPatch>) {
        self.invalidate_template();
        self.pending_patches.extend(patches);
    }

    fn record_event_batch(&mut self, count: usize) {
        self.event_count = self.event_count.saturating_add(count as u64);
        if count != 0 {
            self.revision = self.revision.saturating_add(1);
        }
    }
}

#[derive(Debug, Error)]
pub enum SessionError {
    #[error("invalid manifest: {0}")]
    Manifest(#[from] ManifestError),
    #[error("manifest JSON: {0}")]
    ManifestJson(#[from] serde_json::Error),
    #[error("protocol negotiation failed: {0}")]
    Protocol(String),
    #[error("invalid session configuration: {0}")]
    Config(String),
    #[error("ERR_ENGINE: engine provider unavailable: {engine:?}")]
    EngineUnavailable { engine: EngineKind },
    #[error("ERR_ENGINE: isolated View provider creation failed: {0}")]
    ViewProvider(#[from] container_core::ViewEngineError),
    #[error("{0}")]
    EngineExecution(BridgeError),
    #[error("ERR_UNSUPPORTED_CAPABILITY: {0}")]
    UnsupportedCapability(String),
    #[error("ERR_UNTRUSTED_APPLICATION: {0}")]
    UntrustedApplication(String),
}

#[derive(Clone, Debug)]
struct LoadedModule {
    module_id: ModuleId,
    sha256: String,
    format: ModuleFormat,
    evaluated: bool,
}

/// Select the trusted native operation before entering the shared task boundary.
/// Module evaluation must never look up an application-replaceable global.
enum EngineTask<'a> {
    #[cfg(feature = "testing")]
    Testing(Value),
    Call {
        target: CallTarget,
        args: ValueBatch,
    },
    EvaluateModule(&'a str),
}

impl SessionError {
    fn bridge_error(&self) -> BridgeError {
        match self {
            Self::Manifest(_) | Self::ManifestJson(_) => {
                BridgeError::new(BridgeErrorCode::InvalidManifest, self.to_string())
            }
            Self::Protocol(_) => BridgeError::protocol(self.to_string()),
            Self::Config(_) => BridgeError::invalid(self.to_string()),
            Self::EngineUnavailable { .. } | Self::ViewProvider(_) => {
                BridgeError::new(BridgeErrorCode::Engine, self.to_string())
            }
            Self::EngineExecution(error) => error.clone(),
            Self::UnsupportedCapability(_) => {
                BridgeError::new(BridgeErrorCode::UnsupportedCapability, self.to_string())
            }
            Self::UntrustedApplication(_) => {
                BridgeError::new(BridgeErrorCode::PermissionDenied, self.to_string())
            }
        }
    }
}

/// The runtime session and its three coordinated layers.
pub struct Session {
    pub(crate) manifest: ContainerManifestV1,
    pub(crate) config: SessionConfig,
    pub(crate) protocol: ProtocolVersion,
    pub(crate) app_service: ContainerRuntime,
    pub(crate) engine_storage_stamp: Option<container_core::StorageStamp>,
    pub(crate) storage_transactions: storage_transactions::StorageTransactions,
    pub(crate) engine_host_environment: host_environment::HostEnvironmentMirror,
    pub(crate) engine_execution_fault: Option<BridgeError>,
    pub(crate) engine_turn_deadline: Option<Instant>,
    #[cfg(feature = "testing")]
    pub(crate) testing_time_ms: Option<u64>,
    #[cfg(feature = "conformance-observation")]
    pub(crate) conformance_guests: conformance_observation::ConformanceGuestState,
    pub(crate) animation_clock: animation_clock::AnimationClock,
    pub(crate) animation_writes: animation_bindings::WriteLedger,
    pub(crate) animation_bindings: animation_bindings::AnimationBindings,
    pub(crate) animation_playback: animation_playback::PlaybackState,
    pub(crate) pending_native_animations: Option<(u64, PreparedAnimations)>,
    pub(crate) retained_animation_scene: Option<render_backend::RetainedAnimationScene>,
    pub(crate) committed_animation_sample: Option<(u64, animation_protocol::ConsumedSample)>,
    pub(crate) native_animation_attempt: Option<(u64, u64)>,
    pub(crate) navigation_layout: navigation_layout::NavigationLayoutState,
    pub(crate) lifecycle_notifications: lifecycle_notifications::LifecycleNotifications,
    pub(crate) route_transactions: route_transaction::RouteTransactions,
    #[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
    pub(crate) private_selectors: private_selector::PrivateSelectorState,
    pub(crate) owned_canvases: owned_canvas::OwnedCanvasState,
    pub(crate) host_calls: async_host::HostCalls,
    pub(crate) host_services: host_services::HostServices,
    pub(crate) view: ViewState,
    pub(crate) skia_backend: SkiaPageBackend,
    pub(crate) accepted_view_document: Option<container_ir::ViewDocument>,
    /// Checked checkbox values keyed by page id and group occurrence.
    /// Values are the checkbox `value` strings, intersected with the boxes
    /// still in that group, so a later `setData` cannot resurrect a stale id.
    pub(crate) checkbox_checked: BTreeMap<(u64, String), BTreeSet<String>>,
    // Only a Session-owned manifest commit can associate the current concrete
    // renderer with its evaluated document. Legacy mutation retires this bit;
    // a replacement retains its own pixels/target but gains no page authority.
    pub(crate) accepted_skia_scene: bool,
    pub(crate) consumed_component_inputs: Option<components::ConsumedComponentInputs>,
    pub(crate) skia_frame_authority: Option<SkiaFrameAuthority>,
    pub(crate) committed_frame_input: Option<frame_input::CommittedFrameInput>,
    pub(crate) browser_view: browser_view::BrowserViewState,
    pub(crate) browser_live_finals:
        Option<(u64, browser_transaction_finals::BrowserTransactionFinals)>,
    pub(crate) browser_queries: browser_query::BrowserQueryState,
    #[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
    pub(crate) native_queries: native_query::NativeQueryState,
    // None is a permanent, fail-closed exhausted lifetime namespace.
    pub(crate) input_lifetime_revision: Option<u64>,
    pub(crate) scrolling: scrolling::ScrollRegistry,
    pub(crate) touch_contacts: BTreeMap<i64, CapturedTouch>,
    pub(crate) ended_touch_contacts: VecDeque<i64>,
    pub(crate) observers: RefCell<observers::ObserverRegistry>,
    pub(crate) observer_frame_page: Option<PageId>,
    pub(crate) observer_frame_valid: bool,
    pub(crate) presented_revision: Option<u64>,
    pub(crate) pending_presentation: Option<(Option<PageId>, u64, bool)>,
    pub(crate) dev_raster_presentation: dev_raster_presentation::DevRasterPresentationState,
    pub(crate) observer_observation_pending: bool,
    pub(crate) canvas_frame_sequence: u64,
    pub(crate) cancellation: CancellationRegistry,
    pub(crate) initialized: bool,
    /// Launch options are session state. They must be visible through
    /// App.onLaunch, App.onShow and wx.getLaunchOptionsSync while modules are
    /// evaluated during app.init.
    pub(crate) launch_options: Value,
    /// Whether the registered App.onLaunch hook has been dispatched for this
    /// session.  The flag prevents a repeated app.init handshake from firing
    /// user code twice while still allowing protocol-only sessions to start.
    pub(crate) app_launch_invoked: bool,
    pub(crate) cancelled: BTreeMap<String, bool>,
    /// Manifest module ID to the provider-local module ID.  The manifest is
    /// metadata only; source bytes are supplied by the host through the
    /// batched `module.load` operation and are checked against this map before
    /// execution.
    pub(crate) loaded_modules: BTreeMap<String, LoadedModule>,
    /// Native eager-root tasks still required by the initial module batch.
    /// Registration and successful dependency caches do not complete a root.
    pub(crate) pending_initialization_roots: BTreeSet<String>,
    /// Maps the registration index captured by the JS `Page` facade to the
    /// host page id. This lets asynchronous `setData` effects update the
    /// correct page even after another page is pushed.
    pub(crate) page_bindings: BTreeMap<usize, PageId>,
    /// Keeps the registration index for every live (or cached tab) page
    /// instance. A route may be pushed more than once, so a route/registration
    /// index is not a unique page identity; this reverse map preserves the
    /// instance selected by lifecycle hooks and `getCurrentPages()`.
    pub(crate) page_registration_ids: BTreeMap<PageId, usize>,
    pub(crate) page_initial_data: BTreeMap<PageId, Value>,
    /// Hidden tab roots retain their page id, query and data while another
    /// tab (or a non-tab page) is visible. The cache is owned by the session
    /// so every host observes identical switchTab semantics.
    pub(crate) cached_tabs: BTreeMap<String, PageEntry>,
    /// Definition indices keyed by route, resolved from named module ownership.
    pub(crate) page_module_indices: BTreeMap<String, usize>,
    /// Verified resources and concrete component occurrences are session
    /// state, shared by every surface and retained by safe template reloads.
    pub(crate) render_blobs: RenderResources,
    pub(crate) buffer_urls: Arc<container_core::BufferUrlStore>,
    pub(crate) log_manager: Arc<container_core::LogManagerJournal>,
    pub(crate) performance_lifetime: Arc<container_core::PerformanceLifetime>,
    pub(crate) chrome_catalog: RefCell<Option<chrome::ResolvedChromeCatalog>>,
    pub(crate) tab_bar_state: tab_bar::TabBarState,
    pub(crate) preview_chrome: preview_chrome::PreviewChrome,
    preview_wx: Option<preview_wx::PreviewWx>,
    /// Reset whenever the manifest changes. Old committed frames may remain
    /// visible, but their resource store cannot authorize the next manifest.
    pub(crate) render_resources_verified: bool,
    pub(crate) presentation_generation: u64,
    pub(crate) component_pages: BTreeMap<PageId, ManagedPage>,
    /// Direct manifest renders before page.push still own occurrence work.
    /// They never borrow another page's component scope or evaluation cache.
    pub(crate) standalone_render_work: RenderWork,
    /// The View realm is independent of AppService. Interior mutability lets
    /// the occurrence planner execute a whole reserved frontier while reading
    /// immutable component definitions; it never makes the engine Send/Sync.
    pub(crate) view_execution: RefCell<view_execution::ViewExecution>,
    pub(crate) view_deadline_ns: Cell<Option<u64>>,
    /// The current bridge turn's cancellation fence. Asynchronous DOM queries
    /// capture it before yielding; later result/ACK turns cannot rebind it.
    pub(crate) bridge_cancel_token: Option<String>,
    /// Page visibility belongs to the session rather than a surface. Kept
    /// separately from the component graph so a component attached later on
    /// a shown page receives its first show without replaying existing ones.
    pub(crate) component_visible_pages: BTreeMap<PageId, bool>,
    pub(crate) provider: PluginHostProvider,
    /// The selected native V8 isolate is owned by the session when the
    /// runtime is compiled with `v8-native`.  Keeping this here makes the
    /// host feature meaningful: loading a V8 manifest constructs the actual
    /// provider instead of only advertising metadata.
    #[cfg(feature = "v8-native")]
    pub(crate) v8_engine: Option<container_engine_v8::V8Engine>,
    /// The native QuickJS provider is optional for embedders.  A build
    /// without `quickjs-native` intentionally keeps the existing headless
    /// protocol session usable for tests and manifest inspection.
    #[cfg(feature = "quickjs-native")]
    pub(crate) quickjs_engine: Option<container_engine_quickjs::QuickJsEngine>,
}

/// Verified target/resource facts, independent of source AST or page data.
/// Backends may preflight these before View evaluation and retain the same
/// exact resource lease with the evaluated document afterwards.
struct ViewRenderInputs {
    page_input: Option<BrowserPageInput>,
    viewport: Rect,
    frame_id: u64,
    resources: RenderResources,
    template_id: String,
    route_path: String,
    style_roots: Vec<String>,
}

/// Source inputs belong only to the runtime's View/component evaluator.
struct ManifestViewInput {
    render: ViewRenderInputs,
    ast: WxmlAst,
    templates: BTreeMap<String, WxmlAst>,
    data: Value,
    animation_snapshot: Option<Arc<animation_bindings::ScopeSnapshot>>,
}

#[derive(Clone, Debug)]
struct PreparedAnimations {
    bindings: Option<animation_bindings::PreparedBindings>,
    playback: animation_playback::PreparedPlayback,
}

/// The only evaluated declaration tree passed to either backend. Source AST,
/// template maps, page data and planner ownership never cross this boundary.
struct PreparedViewDocument {
    input_sites: text_controls::InputSites,
    buffer_urls: Arc<container_core::BufferUrlStore>,
    input: ViewRenderInputs,
    document: container_ir::ViewDocument,
    animations: Option<PreparedAnimations>,
}

impl fmt::Debug for Session {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Session")
            .field("session_id", &self.config.session_id)
            .field("engine", &self.config.engine)
            .field("host", &self.config.host)
            .field("protocol", &self.protocol)
            .field("initialized", &self.initialized)
            .field("pages", &self.app_service.pages().len())
            .field("view", &self.view)
            .finish_non_exhaustive()
    }
}

mod event_module_helpers;
mod navigation_host_helpers;
mod render_helpers;
mod session_clipboard;
mod session_device;
mod session_dispatch;
mod session_effects;
mod session_engine;
mod session_events;
mod session_lifecycle;
mod session_location_events;
mod session_navigation;
mod session_network;
mod session_pages;
mod session_permission;
mod session_presentation;
mod session_provider_files;
mod session_render;
mod session_socket_events;
use event_module_helpers::*;
use navigation_host_helpers::*;
use render_helpers::*;

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;
#[cfg(all(
    test,
    any(feature = "quickjs-native", feature = "v8-native"),
    not(target_arch = "wasm32")
))]
mod turn_scheduler_native_tests;
