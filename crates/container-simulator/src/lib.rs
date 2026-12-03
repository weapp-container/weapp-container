//! A deterministic developer simulator for packed `weapp-vite` applications.
//!
//! The simulator deliberately uses the same [`container_host_common::HostSession`]
//! as native and Web hosts.  It adds only development concerns: loading a pack
//! directory, supplying content-addressed module/WXML/WXSS blobs, a virtual
//! viewport, and a traceable JSONL dispatch loop.  It does not claim to be the
//! official WeChat DevTools runtime or a GPU/device conformance result.

use container_bridge::{op, BridgeBatch, BridgeEnvelope, BridgeError};
use container_core::EngineKind;
use container_host_common::{HostSession, HostSessionError};
use container_ir::{
    hex_digest, ContainerManifestV1, ManifestError, PresentationKey, RendererProfile,
};
use container_render_skia::{Rect, RenderTargetSize};
use container_runtime::{
    engine_provider_compiled, HostKind, HostMetadata, RasterPresentationPolicy, SessionConfig,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, VecDeque};
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;
use thiserror::Error;

pub mod web;

/// Resolve the repository or extracted DevTools directory that owns this
/// executable's scripts, compiler, and renderer resources.
pub fn tool_distribution_root() -> PathBuf {
    let packaged = std::env::current_exe().ok().and_then(|executable| {
        executable.ancestors().find_map(|directory| {
            (directory.join("weapp-devtools.json").is_file()
                && directory
                    .join("tools/container-manifest/bin/container-pack.mjs")
                    .is_file())
            .then(|| directory.to_path_buf())
        })
    });
    packaged.unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../.."))
}

/// Strict, opt-in browser control transport. This does not elect a preview,
/// construct a Worker, or enable browser watch development by itself.
pub mod web_control;

pub mod presentation;

pub mod dev;

/// The shared, explicitly configured Browser Worker development loop. Owns
/// preparation, publication and the original authenticated shutdown barriers.
pub mod browser_dev_runner;

/// Browser development ownership coordination. This does not construct a
/// runtime or enable the browser development CLI by itself.
pub mod browser_dev_coordinator;

/// Bounded, replayable receipts for the browser development owner loop.
pub mod browser_dev_control;

mod browser_dev_control_lane;
/// Opt-in serial owner for managed browser stages and authenticated control.
/// Browser close correlation is an explicit policy selected by the runner.
pub mod browser_dev_owner;

/// Finite, owned artifact preparation. Static results grant no runtime or
/// presentation readiness and require independent publication validation.
pub mod browser_dev_artifact_job;

mod browser_dev_aggregate_store;
mod browser_dev_read;
mod browser_dev_runtime_preparation;
/// Capture a finite tool's retained runtime as immutable, owner-bound static
/// bytes. This grants no runtime, presentation, or publication authority.
pub mod browser_dev_runtime_receipt;

// A consuming static stage receipt. This does not enable stage admission,
// publication, HTTP serving, Worker execution or presentation by itself.
mod browser_dev_stage_receipt;

mod owned_process;

mod dev_density;
mod dev_logical_resize;
mod dev_reload;

/// Shared reload scope used by native SDKs and development surfaces.
pub use container_runtime::dev_reload::DevReloadKind;

#[derive(Debug, Error)]
pub enum SimulatorError {
    #[error("pack path is not a directory: {0}")]
    InvalidPack(PathBuf),
    #[error("I/O while reading pack: {0}")]
    Io(#[from] io::Error),
    #[error("manifest JSON: {0}")]
    ManifestJson(#[from] serde_json::Error),
    #[error("manifest validation: {0}")]
    Manifest(#[from] ManifestError),
    #[error("host session: {0}")]
    Host(#[from] HostSessionError),
    #[error("bridge: {0}")]
    Bridge(#[from] BridgeError),
    #[error("pack blob {pointer} is missing")]
    MissingBlob { pointer: String },
    #[error("pack blob {pointer} has digest {actual}, expected {expected}")]
    BlobDigest {
        pointer: String,
        expected: String,
        actual: String,
    },
    #[error("simulator configuration: {0}")]
    Config(String),
    /// The caller explicitly selected an engine that this simulator binary
    /// was not compiled to provide.  Keep this as a simulator-level error so
    /// `run`, `dispatch`, and `dev` expose the same stable `ERR_ENGINE`
    /// boundary instead of accidentally constructing a different engine.
    #[error(
        "ERR_ENGINE: requested engine provider is not compiled: enable `{feature}`",
        feature = engine_feature(*engine)
    )]
    EngineUnavailable { engine: EngineKind },
    #[error("JSONL line {line}: {message}")]
    Jsonl { line: usize, message: String },
}

/// Compare two manifests while ignoring their compiler revision and integrity
/// root (both are expected to change for every successful build).  The
/// resulting classification is deterministic and is also used by the Web and
/// desktop development surfaces to decide whether to preserve UI state.
pub use container_runtime::dev_reload::classify_manifest_reload;

fn unix_time_ns() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos()
        .min(u128::from(u64::MAX)) as u64
}

fn route_for_manifest(
    configured: Option<&str>,
    current: Option<&str>,
    manifest: &ContainerManifestV1,
) -> Option<String> {
    // Public mini-program URLs are commonly written with a leading slash
    // (`/pages/index/index`), while app.json and the portable manifest store
    // route paths without it.  Normalize only at this selection boundary and
    // return the manifest's canonical spelling so page registration, template
    // lookup and reload diagnostics all use one stable route identity.
    let find = |candidate: Option<&str>| {
        let candidate = candidate?.trim().trim_start_matches('/');
        manifest
            .routes
            .iter()
            .find(|route| route.path == candidate)
            .map(|route| route.path.clone())
    };
    find(configured)
        .or_else(|| find(current))
        .or_else(|| manifest.routes.first().map(|route| route.path.clone()))
}

mod host_fixtures;
pub use host_fixtures::HostFixtures;

#[derive(Clone, Debug)]
pub struct SimulatorConfig {
    pub engine: EngineKind,
    /// Page pixels are optional: external and GPU presenters consume accepted
    /// frames without causing an implicit software snapshot during dev ticks.
    pub page_render_mode: container_render_skia::PageRenderMode,
    pub renderer_override: Option<container_ir::RendererProfile>,
    /// Enable browser owner transactions. Automatic presentation only queues
    /// requests and produces no Skia frame; lifecycle component preparation
    /// may still evaluate View inputs before the browser owner transacts.
    pub browser_view_enabled: bool,
    pub session_id: String,
    pub viewport: Rect,
    /// Physical page raster density, independent from logical viewport/DPR.
    pub render_scale: f64,
    pub route: Option<String>,
    pub launch_options: Value,
    pub initial_data: Value,
    pub host_fixtures: HostFixtures,
    /// Finite View execution policy forwarded to the runtime, including across
    /// development reloads. Defaults to the runtime's 50 ms batch limit; outer
    /// engine and bridge deadlines can only shorten this allowance.
    pub view_execution: container_runtime::ViewExecutionPolicy,
}

impl Default for SimulatorConfig {
    fn default() -> Self {
        Self {
            engine: EngineKind::Quickjs,
            page_render_mode: container_render_skia::PageRenderMode::Raster,
            renderer_override: None,
            browser_view_enabled: false,
            session_id: "simulator-1".to_owned(),
            viewport: Rect {
                x: 0.0,
                y: 0.0,
                width: 375.0,
                height: 667.0,
            },
            render_scale: 1.0,
            route: None,
            launch_options: json!({}),
            initial_data: json!({}),
            host_fixtures: HostFixtures::default(),
            view_execution: container_runtime::ViewExecutionPolicy::default(),
        }
    }
}

/// Trace retention is independent of the runtime session. Headless runs keep
/// complete evidence by default; long-running development sessions use a
/// bounded recent history and expose every loss in [`TraceSummary`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(tag = "mode", rename_all = "camelCase")]
pub enum TraceRetention {
    #[default]
    Full,
    Bounded {
        #[serde(rename = "maxRecords")]
        max_records: usize,
        #[serde(rename = "maxBytes")]
        max_bytes: usize,
    },
}

impl TraceRetention {
    /// Keep at most 1,024 encoded records and 8 MiB of record payloads.
    pub const fn development() -> Self {
        Self::Bounded {
            max_records: 1024,
            max_bytes: 8 * 1024 * 1024,
        }
    }
}

/// Coverage of the normalized trace, including evictions and oversized
/// records. `complete == false` must not be used as complete conformance
/// evidence, even after retention is changed back to `Full`.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TraceSummary {
    pub schema_version: u32,
    pub retention: TraceRetention,
    pub complete: bool,
    pub total_records: u64,
    pub retained_records: usize,
    pub retained_bytes: usize,
    pub dropped_records: u64,
    pub dropped_bytes: u64,
    pub first_sequence: Option<u64>,
    pub last_sequence: Option<u64>,
    pub diagnostic_code: Option<&'static str>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct TraceRecord {
    sequence: u64,
    request: BridgeEnvelope,
    response: BridgeBatch,
}

#[derive(Debug)]
struct EncodedTraceRecord {
    sequence: u64,
    bytes: Box<[u8]>,
}

/// Store compact encoded records, rather than retaining each render payload's
/// expanded `serde_json::Value` arrays (including every blob byte). The byte
/// limit covers these owned allocations; the record limit bounds deque and
/// metadata overhead. Caller-owned requests/responses and the live runtime
/// are outside this history budget.
#[derive(Debug, Default)]
struct TraceHistory {
    retention: TraceRetention,
    records: VecDeque<EncodedTraceRecord>,
    bytes: usize,
    total_records: u64,
    dropped_records: u64,
    dropped_bytes: u64,
}

impl TraceHistory {
    fn len(&self) -> usize {
        self.records.len()
    }

    fn set_retention(&mut self, retention: TraceRetention) {
        self.retention = retention;
        self.evict();
        // Reclaim a formerly larger allocation when the caller lowers the
        // budget, without reallocating the deque on every steady-state push.
        self.records.shrink_to_fit();
    }

    fn push(&mut self, request: &BridgeEnvelope, response: &BridgeBatch) {
        self.total_records = self.total_records.saturating_add(1);
        self.encode(self.total_records, request, response);
    }

    fn encode(&mut self, sequence: u64, request: &BridgeEnvelope, response: &BridgeBatch) {
        #[derive(Serialize)]
        struct Wire<'a> {
            sequence: u64,
            request: &'a BridgeEnvelope,
            response: &'a BridgeBatch,
        }
        // Continue counting an oversized record without allocating its full
        // serialized representation. This also avoids a transient full trace
        // clone on every frame while preserving a precise dropped byte count.
        let limit = match self.retention {
            TraceRetention::Full => None,
            TraceRetention::Bounded { max_bytes, .. } => Some(max_bytes),
        };
        let mut writer = TraceEncoder {
            bytes: Vec::new(),
            count: 0,
            limit,
        };
        serde_json::to_writer(
            &mut writer,
            &Wire {
                sequence,
                request,
                response,
            },
        )
        .expect("bridge trace records are serializable");
        if limit.is_some_and(|limit| writer.count > limit) {
            self.dropped_records = self.dropped_records.saturating_add(1);
            self.dropped_bytes = self.dropped_bytes.saturating_add(writer.count as u64);
            return;
        }
        self.bytes += writer.bytes.len();
        self.records.push_back(EncodedTraceRecord {
            sequence,
            bytes: writer.bytes.into_boxed_slice(),
        });
        self.evict();
    }

    fn evict(&mut self) {
        let TraceRetention::Bounded {
            max_records,
            max_bytes,
        } = self.retention
        else {
            return;
        };
        while self.records.len() > max_records || self.bytes > max_bytes {
            if let Some(record) = self.records.pop_front() {
                self.bytes -= record.bytes.len();
                self.dropped_records = self.dropped_records.saturating_add(1);
                self.dropped_bytes = self.dropped_bytes.saturating_add(record.bytes.len() as u64);
            }
        }
    }

    fn append(&mut self, next: Self, request_offset: u64) {
        let sequence_offset = self.total_records;
        self.total_records = self.total_records.saturating_add(next.total_records);
        self.dropped_records = self.dropped_records.saturating_add(next.dropped_records);
        self.dropped_bytes = self.dropped_bytes.saturating_add(next.dropped_bytes);
        for record in next.records {
            let mut record: TraceRecord = serde_json::from_slice(&record.bytes)
                .expect("retained trace records contain valid JSON");
            record.sequence = sequence_offset.saturating_add(record.sequence);
            rebase_trace_request_ids(&mut record, request_offset);
            self.encode(record.sequence, &record.request, &record.response);
        }
    }

    fn summary(&self) -> TraceSummary {
        TraceSummary {
            schema_version: 1,
            retention: self.retention,
            complete: self.dropped_records == 0,
            total_records: self.total_records,
            retained_records: self.records.len(),
            retained_bytes: self.bytes,
            dropped_records: self.dropped_records,
            dropped_bytes: self.dropped_bytes,
            first_sequence: self.records.front().map(|record| record.sequence),
            last_sequence: self.records.back().map(|record| record.sequence),
            diagnostic_code: (self.dropped_records > 0).then_some("TRACE_HISTORY_TRUNCATED"),
        }
    }
}

struct TraceEncoder {
    bytes: Vec<u8>,
    count: usize,
    limit: Option<usize>,
}

impl Write for TraceEncoder {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.count = self.count.saturating_add(bytes.len());
        if self.limit.is_none_or(|limit| self.count <= limit) {
            self.bytes.extend_from_slice(bytes);
        } else if !self.bytes.is_empty() {
            // Free the partial buffer as soon as this record cannot fit.
            self.bytes = Vec::new();
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct SimulatorReport {
    #[serde(rename = "schemaVersion")]
    pub schema_version: u32,
    #[serde(rename = "sessionId")]
    pub session_id: String,
    pub status: String,
    pub engine: EngineKind,
    /// Compiler identity carried by the verified active pack, rather than
    /// inferred from whichever vendor checkout happens to be nearby.
    pub compiler: container_ir::CompilerInfo,
    pub route: Option<String>,
    pub renderer: Option<String>,
    #[serde(rename = "lifecycleState")]
    pub lifecycle_state: Option<String>,
    #[serde(rename = "traceCount")]
    pub trace_count: usize,
    #[serde(rename = "traceSummary")]
    pub trace_summary: TraceSummary,
    #[serde(rename = "elapsedMs")]
    pub elapsed_ms: u128,
    pub snapshot: Option<SnapshotSummary>,
    pub notes: Vec<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct SnapshotSummary {
    pub frame_id: u64,
    pub width: u32,
    pub height: u32,
    pub stride: u32,
    pub format: String,
    #[serde(rename = "pixelBytes")]
    pub pixel_bytes: usize,
}

/// Latest owner-thread request to prepare a browser document. The revision is
/// a canonical decimal string and increases monotonically within one session.
/// Page data is read when `view.prepare` executes, never captured in this queue.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BrowserRenderRequest {
    pub version: String,
    pub revision: String,
    pub render: Value,
}

/// Page instance, route, and template revision consumed by one View evaluation.
type RenderStateIdentity = (u64, String, u64);

#[derive(Debug)]
struct PendingBrowserDevPack {
    root: PathBuf,
    manifest: ContainerManifestV1,
    blobs: BTreeMap<String, Vec<u8>>,
    elapsed_ms: u128,
    accepted_generation: u64,
    previous_request: Option<BrowserRenderRequest>,
    previous_requested_state: Option<RenderStateIdentity>,
    previous_rendered_state: Option<RenderStateIdentity>,
    previous_attempt: Option<RenderStateIdentity>,
    previous_prepared: Option<(PresentationKey, Option<RenderStateIdentity>)>,
}

#[derive(Debug)]
pub struct Simulator {
    root: PathBuf,
    manifest: ContainerManifestV1,
    blobs: BTreeMap<String, Vec<u8>>,
    host: HostSession,
    config: SimulatorConfig,
    /// Stable prefix for full development reload session identifiers.
    /// Template/style updates keep the current id; a JavaScript/config
    /// restart receives a new id so stale host envelopes cannot target it.
    session_base_id: String,
    session_generation: u64,
    next_request: u64,
    trace: TraceHistory,
    /// Error events consumed by internal startup/reload dispatches instead
    /// of being returned to a surface through dispatch or pump.
    dev_errors: Vec<BridgeEnvelope>,
    started: bool,
    elapsed_ms: u128,
    /// Unix time of the last host-clock pump. Headless scripts advance this
    /// explicitly; live surfaces keep their own event-loop clock.
    host_clock_ns: u64,
    /// Identity and View revision used for the last manifest-backed frame.
    /// Checking this small token avoids cloning page data on every idle tick.
    rendered_state: Option<RenderStateIdentity>,
    /// Automatic rendering consumes each invalidation once, including failed
    /// attempts. The accepted frame remains separate: retrying unchanged input
    /// cannot repair it and can repeatedly execute stateful View expressions.
    last_render_attempt: Option<RenderStateIdentity>,
    browser_render_request: Option<BrowserRenderRequest>,
    browser_requested_state: Option<RenderStateIdentity>,
    next_browser_render_revision: u64,
    prepared_browser_state: Option<(PresentationKey, Option<RenderStateIdentity>)>,
    pending_browser_dev_pack: Option<PendingBrowserDevPack>,
}

impl Simulator {
    /// Load a `container-pack` output directory.
    pub fn from_pack_dir(
        path: impl AsRef<Path>,
        config: SimulatorConfig,
    ) -> Result<Self, SimulatorError> {
        Self::from_pack_dir_with_raster_policy(path, config, RasterPresentationPolicy::Synchronous)
    }

    /// Load a developer Raster session whose ready/input authority requires
    /// exact owner-issued presentation receipts. The policy is enabled before
    /// app.init and follows the current Session across development reloads.
    /// This does not attach HTTP/RAF/input consumers or change the CLI default.
    pub fn from_dev_raster_pack_dir(
        path: impl AsRef<Path>,
        config: SimulatorConfig,
    ) -> Result<Self, SimulatorError> {
        Self::from_pack_dir_with_raster_policy(path, config, RasterPresentationPolicy::ExplicitDev)
    }

    fn from_pack_dir_with_raster_policy(
        path: impl AsRef<Path>,
        config: SimulatorConfig,
        policy: RasterPresentationPolicy,
    ) -> Result<Self, SimulatorError> {
        let root = path.as_ref().to_path_buf();
        if !root.is_dir() {
            return Err(SimulatorError::InvalidPack(root));
        }
        if config.session_id.trim().is_empty() {
            return Err(SimulatorError::Config("session_id cannot be empty".into()));
        }
        if !engine_provider_compiled(config.engine) {
            return Err(SimulatorError::EngineUnavailable {
                engine: config.engine,
            });
        }
        let ValidatedPack {
            manifest_bytes,
            manifest,
            blobs,
        } = read_validated_pack(&root)?;
        let host_config = SessionConfig {
            session_id: config.session_id.clone(),
            engine: config.engine,
            page_render_mode: config.page_render_mode,
            renderer_override: config.renderer_override,
            browser_view_enabled: config.browser_view_enabled,
            view_execution: config.view_execution.clone(),
            host: HostMetadata {
                kind: HostKind::Desktop,
                platform: "simulator".to_owned(),
                version: "weapp-simulator/0.1".to_owned(),
                window_width: config.viewport.width.max(0.0) as u32,
                window_height: config.viewport.height.max(0.0) as u32,
                ..HostMetadata::default()
            },
            ..SessionConfig::default()
        };
        let mut host = HostSession::from_manifest_json(&manifest_bytes, host_config)?;
        if !config.host_fixtures.is_empty() {
            host.session_mut()
                .ok_or(HostSessionError::NotLoaded)?
                .set_host_methods(config.host_fixtures.methods())
                .map_err(HostSessionError::from)?;
        }
        match policy {
            RasterPresentationPolicy::Synchronous => {}
            RasterPresentationPolicy::ExplicitDev => host
                .session_mut()
                .ok_or(HostSessionError::NotLoaded)?
                .enable_dev_raster_presentation()?,
        }
        let route = route_for_manifest(config.route.as_deref(), None, &manifest);
        let profile = config.renderer_override.unwrap_or_else(|| {
            manifest.renderer_profile_for_route(route.as_deref().unwrap_or_default())
        });
        if profile == RendererProfile::WebView {
            RenderTargetSize::for_viewport(config.viewport, config.render_scale)
                .map_err(HostSessionError::from)?;
        } else {
            host.validate_skia_render_target(config.viewport, config.render_scale)?;
            host.stage_skia_render_target(config.viewport, config.render_scale)?;
        }
        let session_base_id = config.session_id.clone();
        Ok(Self {
            root,
            manifest,
            blobs,
            host,
            config,
            session_base_id,
            session_generation: 0,
            next_request: 1,
            trace: TraceHistory::default(),
            dev_errors: Vec::new(),
            started: false,
            elapsed_ms: 0,
            host_clock_ns: 0,
            rendered_state: None,
            last_render_attempt: None,
            browser_render_request: None,
            browser_requested_state: None,
            next_browser_render_revision: 1,
            prepared_browser_state: None,
            pending_browser_dev_pack: None,
        })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn manifest(&self) -> &ContainerManifestV1 {
        &self.manifest
    }

    /// Return the active bridge session identifier for host input adapters.
    ///
    /// Web and desktop surfaces use this to construct pointer envelopes that
    /// enter the same session as lifecycle, data and render messages. Keeping
    /// the value here avoids hard-coding the default `simulator-1` id in a
    /// surface implementation.
    pub fn session_id(&self) -> &str {
        &self.config.session_id
    }

    pub fn host(&self) -> &HostSession {
        &self.host
    }

    pub fn host_mut(&mut self) -> &mut HostSession {
        &mut self.host
    }

    pub fn viewport(&self) -> Rect {
        self.config.viewport
    }

    pub fn render_scale(&self) -> f64 {
        self.config.render_scale
    }

    pub fn current_renderer_profile(&self) -> RendererProfile {
        if let Some(profile) = self.config.renderer_override {
            return profile;
        }
        if let Some(page) = self
            .host
            .session()
            .and_then(|session| session.app_service().pages().current())
        {
            return self.manifest.renderer_profile_for_route(&page.path);
        }
        // Before startup, use the same canonical route selection as run().
        // Public route options may contain a leading slash or name a route
        // removed by a reload; profile selection must follow the actual page.
        let route = route_for_manifest(self.config.route.as_deref(), None, &self.manifest);
        self.manifest
            .renderer_profile_for_route(route.as_deref().unwrap_or_default())
    }

    /// Whether the retained manifest scene belongs to the visible Skia page.
    /// Navigation changes page authority before its next scheduled render;
    /// an older native frame can still exist while a DOM page owns the View.
    /// Presentation settings may be staged in that interval, but must not
    /// repaint or publish the previous page as the new page's accepted scene.
    pub fn has_current_skia_scene(&self) -> bool {
        self.host
            .session()
            .is_some_and(|session| session.has_current_skia_scene())
    }

    /// Reading a request does not consume it. Owners compare its revision and
    /// dispatch `view.prepare` through this simulator when ready to transact.
    pub fn browser_render_request(&self) -> Option<&BrowserRenderRequest> {
        (self.current_renderer_profile() == RendererProfile::WebView)
            .then_some(self.browser_render_request.as_ref())
            .flatten()
    }

    /// End old browser input authority before a primary preview transfer or
    /// disconnect. Cancellation hooks settle before the next document request.
    pub fn retire_browser_preview(&mut self, reason: &str) -> Result<BridgeBatch, SimulatorError> {
        let batch = self.host.retire_browser_preview(reason)?;
        self.record_preview_retirement(batch, reason)
    }

    /// Trusted owner-lane retirement for either presenter. It consumes
    /// software touch/scroll captures as well as browser contacts, without
    /// cloning a Session or starting a second runtime.
    pub fn retire_dev_preview(&mut self, reason: &str) -> Result<BridgeBatch, SimulatorError> {
        let batch = self.host.retire_dev_preview(reason)?;
        self.record_preview_retirement(batch, reason)
    }

    fn record_preview_retirement(
        &mut self,
        batch: BridgeBatch,
        reason: &str,
    ) -> Result<BridgeBatch, SimulatorError> {
        self.reconcile_browser_dev_pack();
        let request_id = format!("sim-{}", self.next_request);
        self.next_request = self.next_request.saturating_add(1);
        self.trace.push(
            &BridgeEnvelope::request(
                self.config.session_id.clone(),
                request_id,
                "view.retire",
                json!({"reason":reason}),
            ),
            &batch,
        );
        if self.current_renderer_profile() == RendererProfile::WebView {
            self.prepared_browser_state = None;
            self.rendered_state = None;
            self.last_render_attempt = None;
            self.browser_requested_state = None;
            if self.started {
                self.queue_browser_render()?;
            }
        }
        Ok(batch)
    }

    /// Apply development presentation settings on the runtime's owning thread.
    /// Density alone repaints the accepted tree, preserving stateful View
    /// expressions and device pixelRatio. Logical resize invokes host hooks.
    /// Target/backend validation happens before callbacks or state mutation.
    pub fn apply_presentation(
        &mut self,
        viewport: Rect,
        render_scale: f64,
    ) -> Result<BridgeBatch, SimulatorError> {
        if viewport.width <= 0.0
            || viewport.height <= 0.0
            || viewport.width.fract() != 0.0
            || viewport.height.fract() != 0.0
            || viewport.x != 0.0
            || viewport.y != 0.0
        {
            return Err(SimulatorError::Config(
                "presentation requires positive integer logical dimensions at origin".into(),
            ));
        }
        if self.current_renderer_profile() == RendererProfile::WebView {
            RenderTargetSize::for_viewport(viewport, render_scale)
                .map_err(HostSessionError::from)?;
            if viewport == self.config.viewport {
                // Browser density/zoom does not evaluate the View program or
                // mutate simulated device DPR. DOM owns its physical pixels.
                self.config.render_scale = render_scale;
                return Ok(BridgeBatch::new(Vec::new()));
            }
            let bytes = match self
                .host
                .notify_viewport_resize_json(viewport.width as u32, viewport.height as u32)
            {
                Ok(bytes) => bytes,
                Err(error) => {
                    // An engine/boundary failure can occur after provider
                    // geometry and old input authority changed. JavaScript
                    // hook diagnostics normally return an accepted batch.
                    // For this transport failure restore host dimensions,
                    // retaining all application side effects, and request a
                    // fresh browser transaction for the accepted dimensions.
                    self.reconcile_browser_dev_pack();
                    let restore = self.host.notify_viewport_resize_json(
                        self.config.viewport.width as u32,
                        self.config.viewport.height as u32,
                    );
                    self.prepared_browser_state = None;
                    if self.started && self.current_renderer_profile() == RendererProfile::WebView {
                        self.queue_browser_render()?;
                    }
                    return Err(match restore {
                        Ok(_) => SimulatorError::Host(error),
                        Err(restore) => SimulatorError::Config(format!(
                            "{error}; restoring browser viewport reported: {restore}"
                        )),
                    });
                }
            };
            let batch = serde_json::from_slice(&bytes)?;
            self.reconcile_browser_dev_pack();
            self.config.viewport = viewport;
            self.config.render_scale = render_scale;
            self.prepared_browser_state = None;
            if self.started && self.current_renderer_profile() == RendererProfile::WebView {
                self.queue_browser_render()?;
            }
            return Ok(batch);
        }
        self.host
            .validate_skia_render_target(viewport, render_scale)?;
        if viewport == self.config.viewport {
            if self.host.repaint_current_skia_page(render_scale)?.is_none() {
                // The first scene is scheduled by the normal owner pump.
                // Stage its validated target without evaluating View early
                // or committing a retained frame from a different page.
                self.host.stage_skia_render_target(viewport, render_scale)?;
            }
            self.config.render_scale = render_scale;
            return Ok(BridgeBatch::new(Vec::new()));
        }
        self.apply_skia_logical_resize(viewport, render_scale)
    }

    /// Replace the loaded pack during development and execute its deterministic
    /// startup sequence.  A fully constructed candidate is prepared before it
    /// replaces the current instance, so invalid manifests or missing blobs
    /// leave the previous running app untouched.
    pub fn apply_dev_pack(
        &mut self,
        path: impl AsRef<Path>,
    ) -> Result<(DevReloadKind, SimulatorReport), SimulatorError> {
        self.reconcile_browser_dev_pack();
        if self.pending_browser_dev_pack.is_some() {
            return Err(SimulatorError::Config(
                "browser development pack awaits its presentation outcome".into(),
            ));
        }
        let reload_started = Instant::now();
        // Session is the only policy source. In particular, a caller may have
        // used the runtime's pre-init opt-in through host_mut; no simulator
        // mirror flag/config may silently reset it during candidate startup.
        let previous_session = self.host.session().ok_or(HostSessionError::NotLoaded)?;
        let raster_policy = previous_session.raster_presentation_policy();
        // Public dispatch/host access can activate a Session before run()
        // reaches its final simulator bookkeeping, including partial startup.
        // Replacing that runtime under the same identity would let stale
        // same-valued tickets/envelopes target the replacement.
        let previously_active = self.started
            || previous_session.initialized()
            || !previous_session.app_service().pages().is_empty();
        let mut next =
            Self::from_pack_dir_with_raster_policy(&path, self.config.clone(), raster_policy)?;
        next.set_trace_retention(self.trace.retention);
        let game_transition = self.manifest.is_game() || next.manifest.is_game();
        let reload = if !game_transition
            && (!previously_active || self.started)
            && classify_manifest_reload(&self.manifest, &next.manifest) == DevReloadKind::InPlace
            && !dev_reload::requires_view_script_restart(
                &self.manifest,
                &self.blobs,
                &next.manifest,
                &next.blobs,
            )
            && !dev_reload::requires_component_restart(
                &self.manifest,
                &self.blobs,
                &next.manifest,
                &next.blobs,
            ) {
            DevReloadKind::InPlace
        } else {
            DevReloadKind::Restart
        };
        // Keep the configured route when it still exists, otherwise preserve
        // the visible page if the new pack contains it, and finally fall back
        // to the first declared route. This makes a route deletion during HMR
        // deterministic instead of accidentally rendering an unrelated first
        // template under an invalid path.
        let current_route = self
            .host
            .session()
            .and_then(|session| session.app_service().pages().current())
            .map(|page| page.path.as_str());
        let selected_route = if next.manifest.is_game() {
            None
        } else {
            Some(
                route_for_manifest(next.config.route.as_deref(), current_route, &next.manifest)
                    .ok_or_else(|| {
                        SimulatorError::Config("manifest has no routes; pass --route".into())
                    })?,
            )
        };
        next.config.route = selected_route.clone();
        // Full restarts receive a new session id before their isolated startup
        // run. This lets the candidate validate the exact bridge identity that
        // will be published to Web/desktop hosts, while stale envelopes from
        // the previous session fail the runtime session check.
        let next_generation = if previously_active && reload == DevReloadKind::Restart {
            self.session_generation.checked_add(1).ok_or_else(|| {
                SimulatorError::Config(
                    "ERR_RENDER: development session generation exhausted".into(),
                )
            })?
        } else {
            self.session_generation
        };
        if previously_active && reload == DevReloadKind::Restart {
            next.config.session_id = format!("{}-reload-{}", self.session_base_id, next_generation);
            next =
                Self::from_pack_dir_with_raster_policy(path, next.config.clone(), raster_policy)?;
            next.set_trace_retention(self.trace.retention);
            next.config.route = selected_route;
        }
        // A pristine pre-run runtime has no state to keep. An activated runtime
        // without completed simulator bookkeeping was classified Restart above
        // and must retire with a fresh identity before its host is replaced.
        if !self.started || reload == DevReloadKind::Restart {
            // Full startup belongs only to a replacement session. Replaying
            // app modules or lifecycle hooks while validating a style/template
            // update would duplicate initialization effects in a throwaway
            // instance, even though the live AppService remains unchanged.
            next.run()?;
            if previously_active {
                if raster_policy == RasterPresentationPolicy::ExplicitDev {
                    self.retire_dev_preview("session-restarted")?;
                } else if self.current_renderer_profile() == RendererProfile::WebView {
                    self.retire_browser_preview("session-restarted")?;
                }
            }
            // Keep the supervisor's normalized trace across a full session
            // restart.  `next` is intentionally isolated while it is
            // validated and started, but replacing the running instance must
            // not erase the history that the Web/desktop diagnostics expose.
            // Request sequencing also remains monotonic so a new session
            // cannot reuse an id that already appears in the trace.
            let previous_next_request = self.next_request;
            let candidate_requests = next.next_request.saturating_sub(1);
            self.trace
                .append(next.trace, previous_next_request.saturating_sub(1));
            self.dev_errors = next.dev_errors;
            self.root = next.root;
            self.manifest = next.manifest;
            self.blobs = next.blobs;
            self.host = next.host;
            self.config = next.config;
            self.session_generation = next_generation;
            self.next_request = previous_next_request.saturating_add(candidate_requests);
            self.started = next.started;
            self.elapsed_ms = next.elapsed_ms;
            self.host_clock_ns = next.host_clock_ns;
            self.rendered_state = next.rendered_state;
            self.last_render_attempt = next.last_render_attempt;
            self.browser_render_request = next.browser_render_request;
            self.browser_requested_state = next.browser_requested_state;
            self.next_browser_render_revision = next.next_browser_render_revision;
            self.prepared_browser_state = next.prepared_browser_state;
            self.pending_browser_dev_pack = None;
            return Ok((reload, self.report("passed")));
        }

        if self.current_renderer_profile() == RendererProfile::WebView {
            let route = self
                .host
                .session()
                .and_then(|session| session.app_service().pages().current())
                .map(|page| page.path.clone())
                .ok_or_else(|| {
                    SimulatorError::Config("no visible browser page to reload".into())
                })?;
            let payload = json!({
                "templateId":next.template_for_route(&route)?,
                "blobs":next.render_blobs_value(),
                "styleIds":next.manifest.route_style_ids(&route)?,
                "viewport":self.config.viewport,
            });
            // Candidate preflight projects accepted component snapshots and
            // validated style IR. Browser layout/pixels are never synthesized
            // here. Rejected input leaves the old metadata and lease intact.
            let accepted_generation = self
                .host
                .session()
                .expect("live session")
                .browser_dev_presentation_generation()
                .checked_add(1)
                .ok_or_else(|| SimulatorError::Config("development generation exhausted".into()))?;
            let revision = self.next_browser_render_revision;
            let next_revision = revision.checked_add(1).ok_or_else(|| {
                SimulatorError::Config("browser render request revision exhausted".into())
            })?;
            let batch = self
                .host
                .replace_browser_dev_presentation(&mut next.host, &payload)?;
            self.dev_errors = batch
                .messages
                .into_iter()
                .filter(|message| message.op == op::ERROR)
                .collect();
            let mut render = payload;
            let object = render.as_object_mut().expect("development render object");
            object.remove("blobs");
            object.insert("useSessionResources".into(), json!(true));
            self.next_browser_render_revision = next_revision;
            self.pending_browser_dev_pack = Some(PendingBrowserDevPack {
                root: next.root,
                manifest: next.manifest,
                blobs: next.blobs,
                elapsed_ms: reload_started.elapsed().as_millis(),
                accepted_generation,
                previous_request: self.browser_render_request.take(),
                previous_requested_state: self.browser_requested_state.take(),
                previous_rendered_state: self.rendered_state.take(),
                previous_attempt: self.last_render_attempt.take(),
                previous_prepared: self.prepared_browser_state.take(),
            });
            self.browser_render_request = Some(BrowserRenderRequest {
                version: container_ir::VIEW_PRESENTATION_VERSION.into(),
                revision: revision.to_string(),
                render,
            });
            self.browser_requested_state = self.current_render_state();
            return Ok((reload, self.report("staged")));
        }

        // Prepare and accept one isolated presentation candidate. Failed
        // evaluation never invalidates the active manifest, input or resources.
        let route = self
            .host
            .session()
            .and_then(|session| {
                session
                    .app_service()
                    .pages()
                    .current()
                    .map(|page| page.path.clone())
            })
            .or_else(|| self.config.route.clone())
            .or_else(|| next.manifest.routes.first().map(|entry| entry.path.clone()))
            .ok_or_else(|| SimulatorError::Config("manifest has no routes; pass --route".into()))?;
        let template_id = next.template_for_route(&route)?;
        let frame_id = self
            .host
            .session()
            .and_then(|session| {
                session
                    .accepted_page_observation()
                    .map(|observation| observation.frame)
            })
            .map(|frame| frame.frame_id.saturating_add(1))
            .unwrap_or(1);
        let render_payload = json!({
            "templateId": template_id,
            "blobs": next.render_blobs_value(),
            "styleIds": next.manifest.route_style_ids(&route)?,
            "viewport": self.config.viewport,
            "frameId": frame_id,
        });

        let rendered_state = self.current_render_state();
        let request_id = format!("sim-{}", self.next_request);
        self.next_request = self.next_request.saturating_add(1);
        let reload_request = BridgeEnvelope::request(
            self.config.session_id.clone(),
            request_id,
            "view.reload",
            json!({"integrity":next.manifest.integrity.root}),
        );
        let request_id = format!("sim-{}", self.next_request);
        self.next_request = self.next_request.saturating_add(1);
        let render_request = BridgeEnvelope::request(
            self.config.session_id.clone(),
            request_id,
            op::RENDER_COMMIT,
            render_payload,
        );
        let render_batch = self
            .host
            .replace_dev_presentation_request(&mut next.host, &render_request)?;
        self.trace
            .push(&reload_request, &BridgeBatch::new(Vec::new()));
        // Retain reload metadata separately from the actual presentation
        // transaction. Its response batch acknowledges this exact render
        // payload, so recording it against view.reload loses operation identity.
        self.trace.push(&render_request, &render_batch);
        self.dev_errors = render_batch
            .messages
            .into_iter()
            .filter(|message| message.op == op::ERROR)
            .collect();

        self.root = next.root;
        self.manifest = next.manifest;
        self.blobs = next.blobs;
        self.elapsed_ms = reload_started.elapsed().as_millis();
        // Ready hooks can invalidate state after this frame was built. Keep
        // the consumed input revision so the next pump renders their writes.
        self.last_render_attempt = rendered_state.clone();
        self.rendered_state = rendered_state;
        Ok((reload, self.report("passed")))
    }

    /// Materialize the retained normalized records. Headless runs retain all
    /// records by default. Consult [`Self::trace_summary`] before treating
    /// this list as complete evidence when using bounded retention.
    pub fn trace(&self) -> Vec<Value> {
        self.trace
            .records
            .iter()
            .map(|record| {
                serde_json::from_slice(&record.bytes)
                    .expect("retained trace records contain valid JSON")
            })
            .collect()
    }

    /// Drain error events from successful internal startup/reload dispatches.
    /// Externally returned dispatch/pump batches are never copied here, so a
    /// development surface can publish each error once without parsing trace
    /// history or duplicating timer/input failures.
    pub fn take_dev_errors(&mut self) -> BridgeBatch {
        BridgeBatch::new(std::mem::take(&mut self.dev_errors))
    }

    /// Configure retained history without changing app, timer or bridge
    /// state. Lowering the budget immediately evicts older records. Any loss
    /// remains visible after switching back to full retention.
    pub fn set_trace_retention(&mut self, retention: TraceRetention) {
        self.trace.set_retention(retention);
    }

    pub fn trace_summary(&self) -> TraceSummary {
        self.trace.summary()
    }

    pub fn blob(&self, pointer: &str) -> Option<&[u8]> {
        self.blobs.get(pointer).map(Vec::as_slice)
    }

    /// Execute the deterministic startup path used by the app embedding
    /// examples: app.init (with all declared modules), launch, page.push, then
    /// either a manifest-backed Skia commit or a browser presentation request.
    pub fn run(&mut self) -> Result<SimulatorReport, SimulatorError> {
        if self.started {
            return Ok(self.report("passed"));
        }
        let started = Instant::now();
        let route = (!self.manifest.is_game())
            .then(|| self.selected_route())
            .transpose()?;
        let launch_options = if self.config.launch_options.is_object() {
            self.config.launch_options.clone()
        } else {
            return Err(SimulatorError::Config(
                "launch_options must be a JSON object".into(),
            ));
        };
        let mut init = Map::new();
        init.insert("launchOptions".into(), launch_options);
        // Preload verified view resources in the same startup batch so the
        // runtime can attach concrete components before Page.onLoad.
        init.insert("blobs".into(), self.render_blobs_value());
        let modules = self.module_payload()?;
        if !modules.is_empty() {
            init.insert("modules".into(), Value::Array(modules));
        }
        self.dispatch_startup(op::APP_INIT, Value::Object(init))?;
        self.dispatch_startup(
            op::APP_LIFECYCLE,
            json!({"event": "launch", "options": self.config.launch_options}),
        )?;
        if let Some(route) = route {
            self.dispatch_startup(
                op::PAGE_PUSH,
                json!({"path": route, "query": self.config.launch_options.get("query").cloned().unwrap_or_else(|| json!({})), "data": self.config.initial_data}),
            )?;
            let rendered_state = self.current_render_state();
            let rendered = self.render_current_page()?;
            if self.current_renderer_profile() != RendererProfile::WebView {
                if let Some(error) = dev_render_error(&rendered) {
                    return Err(error);
                }
            }
            self.dev_errors.extend(
                rendered
                    .messages
                    .into_iter()
                    .filter(|message| message.op == op::ERROR),
            );
            if self.current_renderer_profile() != RendererProfile::WebView {
                self.last_render_attempt = rendered_state.clone();
                self.rendered_state = rendered_state;
            }
        }
        self.started = true;
        let now_ns = unix_time_ns();
        self.host_clock_ns = now_ns;
        if self.manifest.is_game() {
            // A game commonly paints its first frame from requestAnimationFrame
            // during startup. Advance the deterministic host clock once so a
            // headless run and a live host observe the same initial Canvas.
            self.host_clock_ns = now_ns.saturating_add(20_000_000);
            self.pump_with_render(self.host_clock_ns, true)?;
        }
        self.elapsed_ms = started.elapsed().as_millis();
        Ok(self.report("passed"))
    }

    /// Move the host clock forward and pump timers plus any invalidated page
    /// frame. `advance_ms` is capped so a script cannot stall the process.
    /// The base is the later of the previous pump and the wall clock, because
    /// guest `setTimeout` deadlines use `Date.now()`.
    pub fn advance_host_clock(&mut self, advance_ms: u64) -> Result<BridgeBatch, SimulatorError> {
        if !self.started {
            return Err(SimulatorError::Config(
                "host clock advance requires a started session".into(),
            ));
        }
        if advance_ms > 60_000 {
            return Err(SimulatorError::Config(
                "host clock advance must be at most 60000 ms".into(),
            ));
        }
        let base = self.host_clock_ns.max(unix_time_ns());
        self.host_clock_ns = base.saturating_add(advance_ms.saturating_mul(1_000_000));
        self.pump_with_render(self.host_clock_ns, true)
    }

    /// Execute one JSONL script. Blank lines and `#` comments are ignored.
    /// A line `{"simulatorControl":"advance","advanceMs":N}` pumps the host
    /// clock and is not delivered to the guest. Every other line is one
    /// bridge envelope or batch.
    pub fn execute_headless_script(&mut self, source: &str) -> Result<Vec<Value>, SimulatorError> {
        let mut output = Vec::new();
        for (index, line) in source.lines().enumerate() {
            let line_number = index + 1;
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let value: Value =
                serde_json::from_str(line).map_err(|error| SimulatorError::Jsonl {
                    line: line_number,
                    message: error.to_string(),
                })?;
            if value.get("simulatorControl").is_some() {
                if value.get("protocolVersion").is_some() || value.get("op").is_some() {
                    return Err(SimulatorError::Jsonl {
                        line: line_number,
                        message: "simulatorControl cannot be combined with a bridge envelope"
                            .into(),
                    });
                }
                let control = value
                    .get("simulatorControl")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                if control != "advance" {
                    return Err(SimulatorError::Jsonl {
                        line: line_number,
                        message: format!("unsupported simulatorControl {control}"),
                    });
                }
                let advance_ms =
                    value
                        .get("advanceMs")
                        .and_then(Value::as_u64)
                        .ok_or_else(|| SimulatorError::Jsonl {
                            line: line_number,
                            message: "advance requires integer advanceMs".into(),
                        })?;
                let batch = self.advance_host_clock(advance_ms).map_err(|error| {
                    SimulatorError::Jsonl {
                        line: line_number,
                        message: error.to_string(),
                    }
                })?;
                output.push(json!({
                    "simulatorControl": "advance",
                    "advanceMs": advance_ms,
                    "ok": true,
                    "hostClockMs": self.host_clock_ns / 1_000_000,
                    "messages": batch.messages.len(),
                }));
            } else {
                let batch = self
                    .dispatch_json(line)
                    .map_err(|error| SimulatorError::Jsonl {
                        line: line_number,
                        message: error.to_string(),
                    })?;
                output.push(serde_json::to_value(batch).map_err(|error| SimulatorError::Jsonl {
                    line: line_number,
                    message: error.to_string(),
                })?);
            }
        }
        Ok(output)
    }

    /// Advance the host clock once and refresh the manifest frame only when
    /// the visible page or its template inputs changed. Web and desktop call
    /// this same batch boundary; idle ticks produce no trace or frame traffic.
    /// `now_ns` is Unix time because native JS timers use `Date.now()`.
    pub fn pump(&mut self, now_ns: u64) -> Result<BridgeBatch, SimulatorError> {
        self.pump_with_render(now_ns, true)
    }

    /// Poll timers every host tick while independently capping automatic
    /// repaint. Explicit bridge/render operations retain their own semantics.
    pub fn pump_with_render(
        &mut self,
        now_ns: u64,
        allow_render: bool,
    ) -> Result<BridgeBatch, SimulatorError> {
        if !self.started
            || self.host.lifecycle_state().ok() == Some(container_core::LifecycleState::Destroyed)
        {
            return Ok(BridgeBatch::new(Vec::new()));
        }
        let mut batch = self.host.poll_timers(now_ns)?;
        if !self.config.host_fixtures.is_empty() {
            let session = self.host.session_mut().ok_or(HostSessionError::NotLoaded)?;
            for request in session.take_host_requests() {
                if let container_runtime::HostRequest::Call {
                    call_id,
                    method,
                    context: None,
                    ..
                } = request
                {
                    if let Some(result) = self.config.host_fixtures.response(&method) {
                        batch.messages.extend(
                            session
                                .complete_host_call(&call_id, result)
                                .map_err(HostSessionError::from)?
                                .messages,
                        );
                    }
                }
            }
        }
        if !batch.messages.is_empty() {
            let request_id = format!("sim-{}", self.next_request);
            self.next_request = self.next_request.saturating_add(1);
            self.trace.push(
                &BridgeEnvelope::request(
                    self.config.session_id.clone(),
                    request_id,
                    op::EVENT_BATCH,
                    json!({"source": "host-clock", "nowNs": now_ns, "events": []}),
                ),
                &batch,
            );
        }
        if self.manifest.is_game() {
            return Ok(batch);
        }
        let state = self.current_render_state();
        self.reconcile_browser_dev_pack();
        if allow_render
            && self.pending_browser_dev_pack.is_none()
            && state.is_some()
            && state != self.rendered_state
            && state != self.last_render_attempt
            && (self.current_renderer_profile() != RendererProfile::WebView
                || state != self.browser_requested_state)
        {
            if self.current_renderer_profile() != RendererProfile::WebView {
                self.last_render_attempt = state;
            }
            batch.messages.extend(self.render_current_page()?.messages);
        }
        Ok(batch)
    }

    fn render_current_page(&mut self) -> Result<BridgeBatch, SimulatorError> {
        if self.current_renderer_profile() == RendererProfile::WebView {
            self.queue_browser_render()?;
            return Ok(BridgeBatch::new(Vec::new()));
        }
        self.browser_render_request = None;
        self.browser_requested_state = None;
        self.prepared_browser_state = None;
        // A DOM page never mutates the native render target. Navigation back
        // to a Skia route must therefore import the latest presentation size
        // before drawing, even if the session originally started in a browser.
        self.host
            .stage_skia_render_target(self.config.viewport, self.config.render_scale)?;
        let state = self.current_render_state();
        let page = self
            .host
            .session()
            .and_then(|session| session.app_service().pages().current())
            .ok_or_else(|| SimulatorError::Config("no visible page to render".into()))?;
        let template_id = self.template_for_route(&page.path)?;
        let style_ids = self.manifest.route_style_ids(&page.path)?;
        // The simulator owns this root-data clone and its scheduling token.
        // Keep ordinary draws explicit; runtime input provenance is reserved
        // for payloads whose clone boundary belongs to the runtime itself.
        let data = page.data.clone();
        let rendered = self.dispatch_request(
            op::RENDER_COMMIT,
            json!({
                "templateId": template_id,
                "data": data,
                // app.init and accepted reload commits verify and retain this
                // immutable resource map; do not recopy every blob each frame.
                "useSessionResources": true,
                "styleIds": style_ids,
                "viewport": self.config.viewport,
            }),
        )?;
        if render_commit_published(&rendered) {
            self.rendered_state = state;
        }
        Ok(rendered)
    }

    fn queue_browser_render(&mut self) -> Result<(), SimulatorError> {
        if !self.config.browser_view_enabled {
            return Err(SimulatorError::Bridge(container_bridge::BridgeError::new(
                container_bridge::BridgeErrorCode::UnsupportedCapability,
                "browser renderer requires an enabled browser presentation owner",
            )));
        }
        let page = self
            .host
            .session()
            .and_then(|session| session.app_service().pages().current())
            .ok_or_else(|| SimulatorError::Config("no visible browser page to render".into()))?;
        let render = json!({
            "templateId":self.template_for_route(&page.path)?,
            "useSessionResources":true,
            "styleIds":self.manifest.route_style_ids(&page.path)?,
            "viewport":self.config.viewport,
        });
        let revision = self.next_browser_render_revision;
        let next = revision.checked_add(1).ok_or_else(|| {
            SimulatorError::Config("browser render request revision exhausted".into())
        })?;
        self.browser_render_request = Some(BrowserRenderRequest {
            version: container_ir::VIEW_PRESENTATION_VERSION.into(),
            revision: revision.to_string(),
            render,
        });
        self.browser_requested_state = self.current_render_state();
        self.next_browser_render_revision = next;
        Ok(())
    }

    /// A staged development pack becomes visible only after the runtime's
    /// exact browser ACK. The supervisor uses this owner status to defer ready.
    pub fn browser_dev_pack_pending(&self) -> bool {
        self.pending_browser_dev_pack.is_some()
    }

    fn reconcile_browser_dev_pack(&mut self) {
        let Some(pending) = self.pending_browser_dev_pack.as_ref() else {
            return;
        };
        let Some(session) = self.host.session() else {
            return;
        };
        if session.browser_dev_presentation_pending() {
            return;
        }
        let committed = session.browser_dev_presentation_generation()
            == pending.accepted_generation
            && session.manifest().integrity.root == pending.manifest.integrity.root;
        let pending = self
            .pending_browser_dev_pack
            .take()
            .expect("pending development pack");
        if committed {
            self.root = pending.root;
            self.manifest = pending.manifest;
            self.blobs = pending.blobs;
            self.elapsed_ms = pending.elapsed_ms;
            let request_id = format!("sim-{}", self.next_request);
            self.next_request = self.next_request.saturating_add(1);
            self.trace.push(
                &BridgeEnvelope::request(
                    self.config.session_id.clone(),
                    request_id,
                    "view.reload",
                    json!({"integrity":self.manifest.integrity.root}),
                ),
                &BridgeBatch::new(Vec::new()),
            );
        } else {
            self.browser_render_request = pending.previous_request;
            self.browser_requested_state = pending.previous_requested_state;
            self.rendered_state = pending.previous_rendered_state;
            self.last_render_attempt = pending.previous_attempt;
            self.prepared_browser_state = pending.previous_prepared;
        }
    }

    fn current_render_state(&self) -> Option<RenderStateIdentity> {
        let session = self.host.session()?;
        let page = session.app_service().pages().current()?;
        Some((
            page.id.0,
            page.path.clone(),
            session.view().template_revision,
        ))
    }

    /// Dispatch one bridge envelope and retain its normalized trace according
    /// to the selected policy. This is the app embedding boundary shared by
    /// every platform sample; the returned batch is never truncated.
    /// A host receipt enters the same retained trace as bridge operations.
    /// Session/generation admission remains owned by the surface adapter.
    pub fn acknowledge_presentation(
        &mut self,
        revision: u64,
    ) -> Result<BridgeBatch, SimulatorError> {
        let request = BridgeEnvelope::request(
            self.session_id(),
            format!("presented-{revision}"),
            "view.presented",
            json!({"revision":revision}),
        );
        let bytes = self.host.acknowledge_presentation_json(revision)?;
        let batch: BridgeBatch = serde_json::from_slice(&bytes)?;
        self.trace.push(&request, &batch);
        Ok(batch)
    }

    pub fn dispatch(&mut self, request: BridgeEnvelope) -> Result<BridgeBatch, SimulatorError> {
        let was_active =
            self.host.lifecycle_state().ok() == Some(container_core::LifecycleState::Active);
        let consumed = (matches!(
            request.op.as_str(),
            op::VIEW_PREPARE | op::VIEW_LIVE_PREPARE
        ) && request.session_id == self.session_id()
            && self.current_renderer_profile() == RendererProfile::WebView)
            .then(|| self.current_render_state());
        let response = self.host.dispatch(request.clone())?;
        let success = response.messages.iter().find(|message| {
            message.request_id == request.request_id
                && message.op == request.op
                && message.payload.get("ok") == Some(&Value::Bool(true))
        });
        if let Some(consumed) = consumed {
            // A failed attempt retains the pre-dispatch scheduling lower
            // bound. A successful candidate instead carries the runtime's
            // actual data snapshot: contact cancellation can re-read it, while
            // component/ready writes must still schedule the next document.
            self.last_render_attempt = consumed;
            self.prepared_browser_state = None;
            if let Some(key) = success
                .and_then(|message| message.payload.pointer("/submission/key"))
                .and_then(|key| serde_json::from_value::<PresentationKey>(key.clone()).ok())
            {
                let consumed = self
                    .host
                    .session()
                    .and_then(|session| session.browser_page_input(&key))
                    .filter(|input| input.viewport == self.config.viewport)
                    .map(|input| {
                        (
                            input.page_id.0,
                            input.route_path.clone(),
                            input.template_revision,
                        )
                    });
                self.last_render_attempt = consumed.clone();
                if consumed.is_none() {
                    // An explicit payload or a different logical viewport
                    // cannot satisfy the scheduled authoritative page render.
                    self.browser_requested_state = None;
                }
                self.prepared_browser_state = Some((key, consumed));
            }
        }
        if matches!(
            request.op.as_str(),
            op::VIEW_PRESENTED | op::VIEW_LIVE_PRESENTED
        ) && success.is_some()
        {
            if let Some((key, consumed)) = self.prepared_browser_state.as_ref() {
                let matches = request
                    .payload
                    .get("key")
                    .or_else(|| request.payload.pointer("/permit/key"))
                    .is_some_and(|request_key| {
                        serde_json::from_value::<PresentationKey>(request_key.clone())
                            .is_ok_and(|request_key| request_key == *key)
                    });
                if matches {
                    self.rendered_state = consumed.clone();
                    self.prepared_browser_state = None;
                }
            }
        }
        self.trace.push(&request, &response);
        self.reconcile_browser_dev_pack();
        if self.started
            && !was_active
            && self.host.lifecycle_state().ok() == Some(container_core::LifecycleState::Active)
            && self.current_renderer_profile() == RendererProfile::WebView
        {
            self.queue_browser_render()?;
        }
        Ok(response)
    }

    pub fn dispatch_json(
        &mut self,
        input: impl AsRef<[u8]>,
    ) -> Result<BridgeBatch, SimulatorError> {
        let value: Value = serde_json::from_slice(input.as_ref())?;
        if value.get("messages").is_some() {
            let batch: BridgeBatch = serde_json::from_value(value)?;
            let mut output = Vec::new();
            for request in batch.messages {
                output.extend(self.dispatch(request)?.messages);
            }
            Ok(BridgeBatch::new(output))
        } else {
            let request: BridgeEnvelope = serde_json::from_value(value)?;
            self.dispatch(request)
        }
    }

    /// Execute one JSONL script. Blank lines and `#` comments are ignored;
    /// each non-empty line is one envelope or `{messages:[...]}` batch.
    pub fn dispatch_jsonl(&mut self, source: &str) -> Result<Vec<BridgeBatch>, SimulatorError> {
        let mut output = Vec::new();
        for (index, line) in source.lines().enumerate() {
            let line_number = index + 1;
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            output.push(
                self.dispatch_json(line)
                    .map_err(|error| SimulatorError::Jsonl {
                        line: line_number,
                        message: error.to_string(),
                    })?,
            );
        }
        Ok(output)
    }

    pub fn write_trace(&self, path: impl AsRef<Path>) -> Result<(), SimulatorError> {
        let path = path.as_ref();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        // Stream the already encoded history instead of expanding every
        // blob byte back into a JSON Value and cloning the complete trace.
        let mut output = io::BufWriter::new(fs::File::create(path)?);
        output.write_all(b"{\"schemaVersion\":1,\"engine\":")?;
        serde_json::to_writer(&mut output, &self.config.engine)?;
        output.write_all(b",\"traceSummary\":")?;
        serde_json::to_writer(&mut output, &self.trace_summary())?;
        output.write_all(b",\"records\":[")?;
        for (index, record) in self.trace.records.iter().enumerate() {
            if index > 0 {
                output.write_all(b",")?;
            }
            output.write_all(&record.bytes)?;
        }
        output.write_all(b"]}\n")?;
        output.flush()?;
        Ok(())
    }

    pub fn write_snapshot(&self, path: impl AsRef<Path>) -> Result<(), SimulatorError> {
        let snapshot = if self.manifest.is_game() {
            self.host
                .canvas_snapshot("game")
                .map_err(SimulatorError::Host)?
        } else {
            self.host.render_snapshot().map_err(SimulatorError::Host)?
        };
        write_json(path, &snapshot)
    }

    pub fn report(&self, status: &str) -> SimulatorReport {
        let snapshot = (if self.manifest.is_game() {
            self.host.canvas_snapshot("game").ok()
        } else {
            self.host.render_snapshot_ref().ok().cloned()
        })
        .map(|snapshot| SnapshotSummary {
            frame_id: snapshot.frame_id,
            width: snapshot.width,
            height: snapshot.height,
            stride: snapshot.stride,
            format: snapshot.format.clone(),
            pixel_bytes: snapshot.pixels.len(),
        });
        SimulatorReport {
            schema_version: 1,
            session_id: self.config.session_id.clone(),
            status: status.to_owned(),
            engine: self.config.engine,
            compiler: self.manifest.compiler.clone(),
            route: if self.manifest.is_game() {
                None
            } else {
                self.host
                    .session()
                    .and_then(|session| session.app_service().pages().current())
                    .map(|page| page.path.clone())
                    .or_else(|| self.config.route.clone())
                    .or_else(|| self.manifest.routes.first().map(|route| route.path.clone()))
            },
            renderer: self.host.renderer_backend().ok().map(str::to_owned),
            lifecycle_state: self.host.lifecycle_state().ok().map(|state| format!("{state:?}")),
            trace_count: self.trace.len(),
            trace_summary: self.trace_summary(),
            elapsed_ms: self.elapsed_ms,
            snapshot,
            notes: [
                "Headless developer simulator only; this report does not certify WeChat DevTools, GPU, emulator, or device parity.".into(),
                "The same bridge batches and content-addressed blobs are consumed by native and Web hosts.".into(),
            ].into_iter().chain((self.trace.dropped_records > 0).then(|| {
                "TRACE_HISTORY_TRUNCATED: bounded development history is incomplete; use a separate full-retention run for complete conformance evidence.".into()
            })).collect(),
        }
    }

    fn dispatch_startup(&mut self, operation: &str, payload: Value) -> Result<(), SimulatorError> {
        let batch = self.dispatch_request(operation, payload)?;
        let failure = if operation == op::RENDER_COMMIT {
            dev_render_error(&batch)
        } else {
            bridge_batch_failure(&batch, operation)
        };
        if let Some(error) = failure {
            return Err(error);
        }
        self.dev_errors.extend(
            batch
                .messages
                .into_iter()
                .filter(|message| message.op == op::ERROR),
        );
        Ok(())
    }

    fn dispatch_request(
        &mut self,
        operation: &str,
        payload: Value,
    ) -> Result<BridgeBatch, SimulatorError> {
        let request_id = format!("sim-{}", self.next_request);
        self.next_request = self.next_request.saturating_add(1);
        self.dispatch(BridgeEnvelope::request(
            self.config.session_id.clone(),
            request_id,
            operation,
            payload,
        ))
    }

    fn selected_route(&self) -> Result<String, SimulatorError> {
        route_for_manifest(self.config.route.as_deref(), None, &self.manifest)
            .ok_or_else(|| SimulatorError::Config("manifest has no routes; pass --route".into()))
    }

    fn template_for_route(&self, route: &str) -> Result<String, SimulatorError> {
        let candidate = format!("template:{route}.wxml");
        if self
            .manifest
            .templates
            .iter()
            .any(|template| template.id == candidate)
        {
            return Ok(candidate);
        }
        self.manifest
            .templates
            .first()
            .map(|template| template.id.clone())
            .ok_or_else(|| SimulatorError::Config("manifest has no WXML templates".into()))
    }

    fn module_payload(&self) -> Result<Vec<Value>, SimulatorError> {
        self.manifest
            .modules
            .iter()
            .map(|module| {
                let pointer = format!("sha256:{}", module.sha256);
                let bytes =
                    self.blobs
                        .get(&pointer)
                        .ok_or_else(|| SimulatorError::MissingBlob {
                            pointer: pointer.clone(),
                        })?;
                Ok(json!({"id": module.id, "bytes": bytes}))
            })
            .collect()
    }

    fn render_blobs_value(&self) -> Value {
        Value::Object(
            self.blobs
                .iter()
                .map(|(pointer, bytes)| {
                    (
                        pointer.clone(),
                        Value::Array(bytes.iter().map(|byte| Value::from(*byte)).collect()),
                    )
                })
                .collect(),
        )
    }
}

fn dev_render_error(batch: &BridgeBatch) -> Option<SimulatorError> {
    if render_commit_published(batch) {
        None
    } else {
        bridge_batch_failure(batch, "render commit").or_else(|| {
            Some(SimulatorError::Config(
                "render commit returned no publication acknowledgement".into(),
            ))
        })
    }
}

fn render_commit_published(batch: &BridgeBatch) -> bool {
    batch.messages.iter().any(|message| {
        message.kind == container_bridge::EnvelopeKind::Response
            && message.op == op::RENDER_COMMIT
            && message.payload.get("ok") == Some(&Value::Bool(true))
            // Accept the existing success response from older runtimes too;
            // committed is an additive protocol field, never a new envelope.
            && message.payload.get("committed") != Some(&Value::Bool(false))
    })
}

fn bridge_batch_failure(batch: &BridgeBatch, phase: &str) -> Option<SimulatorError> {
    batch.messages.iter().find_map(|message| {
        (message.payload.get("ok") == Some(&Value::Bool(false))).then(|| {
            SimulatorError::Config(format!(
                "{phase} failed: {}: {}",
                message
                    .payload
                    .get("error")
                    .and_then(|error| error.get("code"))
                    .and_then(Value::as_str)
                    .unwrap_or("ERR_ENGINE"),
                message
                    .payload
                    .get("error")
                    .and_then(|error| error.get("message"))
                    .and_then(Value::as_str)
                    .unwrap_or("unknown render error")
            ))
        })
    })
}

/// Pack validation has no engine or host-session side effects. Development
/// consumers that publish packs to a browser Worker use the same integrity
/// boundary as a local simulator without running a second AppService.
struct ValidatedPack {
    manifest_bytes: Vec<u8>,
    manifest: ContainerManifestV1,
    blobs: BTreeMap<String, Vec<u8>>,
}

fn read_validated_pack(root: &Path) -> Result<ValidatedPack, SimulatorError> {
    if !root.is_dir() {
        return Err(SimulatorError::InvalidPack(root.to_owned()));
    }
    let manifest_bytes = fs::read(root.join("manifest.json"))?;
    let manifest: ContainerManifestV1 = serde_json::from_slice(&manifest_bytes)?;
    // Schema/blob hashes alone cannot authorize a changed route/module/style
    // while retaining an old integrity root. Validate all three together.
    manifest.verify_integrity()?;
    let blobs = load_blobs(root, &manifest)?;
    Ok(ValidatedPack {
        manifest_bytes,
        manifest,
        blobs,
    })
}

fn load_blobs(
    root: &Path,
    manifest: &ContainerManifestV1,
) -> Result<BTreeMap<String, Vec<u8>>, SimulatorError> {
    let dir = root.join("blobs").join("sha256");
    let mut blobs = BTreeMap::new();
    if dir.is_dir() {
        for entry in fs::read_dir(&dir)? {
            let entry = entry?;
            if !entry.file_type()?.is_file() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            if !container_ir::is_sha256(&name) {
                continue;
            }
            let bytes = fs::read(entry.path())?;
            let actual = hex_digest(&bytes);
            if actual != name {
                return Err(SimulatorError::BlobDigest {
                    pointer: format!("sha256:{name}"),
                    expected: name,
                    actual,
                });
            }
            blobs.insert(format!("sha256:{name}"), bytes);
        }
    }
    for pointer in declared_blob_pointers(manifest) {
        if !blobs.contains_key(&pointer) {
            return Err(SimulatorError::MissingBlob { pointer });
        }
    }
    Ok(blobs)
}

fn declared_blob_pointers(manifest: &ContainerManifestV1) -> Vec<String> {
    let mut pointers = Vec::new();
    if let Some(modern) = &manifest.modern_view {
        pointers.extend(modern.blob_hashes().map(|hash| format!("sha256:{hash}")));
    }
    if let Some(compiled) = &manifest.view_compilation {
        pointers.extend(
            compiled
                .modules
                .iter()
                .map(|module| format!("sha256:{}", module.executable_sha256)),
        );
        pointers.extend(
            compiled
                .documents
                .iter()
                .flat_map(|document| &document.expressions)
                .map(|expression| format!("sha256:{}", expression.executable_sha256)),
        );
    }
    pointers.extend(
        manifest
            .templates
            .iter()
            .map(|template| template.wxml_ast.clone()),
    );
    pointers.extend(manifest.styles.iter().map(|style| style.wxss_ir.clone()));
    pointers.extend(
        manifest
            .modules
            .iter()
            .map(|module| format!("sha256:{}", module.sha256)),
    );
    pointers.extend(
        manifest
            .view_scripts
            .iter()
            .map(|module| format!("sha256:{}", module.sha256)),
    );
    pointers.extend(
        manifest
            .assets
            .iter()
            .map(|asset| format!("sha256:{}", asset.sha256)),
    );
    pointers.sort();
    pointers.dedup();
    pointers
}

fn write_json(path: impl AsRef<Path>, value: &impl Serialize) -> Result<(), SimulatorError> {
    let path = path.as_ref();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, serde_json::to_vec_pretty(value)?)?;
    Ok(())
}

/// A candidate session starts its private startup sequence at `sim-1`. Once
/// that candidate becomes the active session, its trace entries are appended
/// to the existing history, so request IDs must be rebased as well. Keeping
/// this normalization local to the simulator avoids exposing a second bridge
/// protocol for development reloads.
fn rebase_trace_request_ids(record: &mut TraceRecord, offset: u64) {
    rebase_envelope_request_id(&mut record.request, offset);
    for message in &mut record.response.messages {
        rebase_envelope_request_id(message, offset);
    }
}

fn rebase_envelope_request_id(envelope: &mut BridgeEnvelope, offset: u64) {
    let Some(number) = envelope
        .request_id
        .strip_prefix("sim-")
        .and_then(|value| value.parse::<u64>().ok())
    else {
        return;
    };
    let rebased = format!("sim-{}", number.saturating_add(offset));
    let old = std::mem::replace(&mut envelope.request_id, rebased.clone());
    let error_matches = envelope
        .payload
        .get("error")
        .and_then(Value::as_object)
        .and_then(|error| error.get("requestId"))
        .and_then(|value| value.as_str())
        .is_some_and(|request_id| request_id == old);
    if error_matches {
        if let Some(request_id) = envelope
            .payload
            .get_mut("error")
            .and_then(Value::as_object_mut)
            .and_then(|error| error.get_mut("requestId"))
        {
            *request_id = Value::String(rebased);
        }
    }
}

/// Helper for embedders that need the same deterministic default host config.
pub fn default_session_config(config: &SimulatorConfig) -> SessionConfig {
    SessionConfig {
        session_id: config.session_id.clone(),
        engine: config.engine,
        page_render_mode: config.page_render_mode,
        renderer_override: config.renderer_override,
        browser_view_enabled: config.browser_view_enabled,
        view_execution: config.view_execution.clone(),
        host: HostMetadata {
            kind: HostKind::Desktop,
            platform: "simulator".to_owned(),
            ..HostMetadata::default()
        },
        ..SessionConfig::default()
    }
}

const fn engine_feature(engine: EngineKind) -> &'static str {
    match engine {
        EngineKind::Quickjs => "quickjs-native",
        EngineKind::V8 => "v8-native",
    }
}

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;
