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
pub mod development_toolchain;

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
#[cfg(target_os = "macos")]
mod display_clock;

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
        let candidate = candidate
            .split_once('#')
            .map(|(path, _)| path)
            .unwrap_or(candidate);
        let candidate = candidate
            .split_once('?')
            .map(|(path, _)| path)
            .unwrap_or(candidate);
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

/// Split a development route into the manifest path and its query object.
/// Query values stay strings, matching `Page.onLoad` and `wx.navigateTo`.
pub fn split_launch_route(route: &str) -> Result<(String, Map<String, Value>), SimulatorError> {
    let route = route.trim().trim_start_matches('/');
    let route = route.split_once('#').map(|(path, _)| path).unwrap_or(route);
    let (path, query_text) = route.split_once('?').unwrap_or((route, ""));
    let path = path.trim();
    if path.is_empty() {
        return Err(SimulatorError::Config(
            "launch route path cannot be empty".into(),
        ));
    }
    let mut query = Map::new();
    for pair in query_text.split('&').filter(|pair| !pair.is_empty()) {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        let key = decode_launch_query(key)?;
        if key.is_empty() {
            return Err(SimulatorError::Config(
                "launch route query key cannot be empty".into(),
            ));
        }
        query.insert(key, Value::String(decode_launch_query(value)?));
    }
    Ok((path.to_owned(), query))
}

/// Move a `--route` query into `launch_options.query` and keep the canonical path.
pub fn apply_launch_route_query(config: &mut SimulatorConfig) -> Result<(), SimulatorError> {
    let Some(route) = config.route.clone() else {
        return Ok(());
    };
    let (path, query) = split_launch_route(&route)?;
    config.route = Some(path);
    if query.is_empty() {
        return Ok(());
    }
    if !config.launch_options.is_object() {
        return Err(SimulatorError::Config(
            "launch_options must be a JSON object".into(),
        ));
    }
    let options = config
        .launch_options
        .as_object_mut()
        .expect("launch_options object");
    let existing = options.entry("query").or_insert_with(|| json!({}));
    let Some(existing) = existing.as_object_mut() else {
        return Err(SimulatorError::Config(
            "launch_options.query must be a JSON object".into(),
        ));
    };
    for (key, value) in query {
        existing.entry(key).or_insert(value);
    }
    Ok(())
}

fn decode_launch_query(value: &str) -> Result<String, SimulatorError> {
    let bytes = value.as_bytes();
    let mut output = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'+' => {
                output.push(b' ');
                index += 1;
            }
            b'%' => {
                if index + 2 >= bytes.len() {
                    return Err(SimulatorError::Config(
                        "launch route query has incomplete percent escape".into(),
                    ));
                }
                let high = hex_query_nibble(bytes[index + 1]).ok_or_else(|| {
                    SimulatorError::Config("launch route query has invalid percent escape".into())
                })?;
                let low = hex_query_nibble(bytes[index + 2]).ok_or_else(|| {
                    SimulatorError::Config("launch route query has invalid percent escape".into())
                })?;
                output.push((high << 4) | low);
                index += 3;
            }
            byte => {
                output.push(byte);
                index += 1;
            }
        }
    }
    String::from_utf8(output)
        .map_err(|_| SimulatorError::Config("launch route query must be valid UTF-8".into()))
}

fn hex_query_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

mod host_fixtures;
pub use host_fixtures::HostFixtures;
mod memory_pressure;
pub use memory_pressure::{
    MemoryWarningProviderMode, MEMORY_WARNING_LEVEL_CRITICAL, MEMORY_WARNING_LEVEL_LOW,
    MEMORY_WARNING_LEVEL_MODERATE,
};
use memory_pressure::{
    PlatformMemoryPressureSource, SimulatorMemoryWarningHost, SimulatorSandboxProvider,
    SIMULATOR_MEMORY_WARNING_ACCOUNT_EPOCH,
};
mod dev_choose_location;
mod dev_clipboard;
mod dev_share;
mod dev_device;
mod dev_location;
mod dev_media;
mod dev_network;
mod dev_network_socket;
mod dev_network_status;
mod dev_network_transfer;
mod dev_permission;
mod dev_scan;
#[cfg(feature = "quickjs-native")]
mod dev_worker;
mod dev_wx;
use dev_network::{DevNetworkProvider, DevNetworkRuntime};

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
    /// Capture AppService `console` output for development surfaces. Off by
    /// default so headless runs keep their historical trace.
    pub dev_console: bool,
    /// Issue real HTTP for `wx.request` during interactive development.
    /// Headless `run` and `dispatch` keep the deterministic sandbox response.
    pub dev_network: bool,
    /// Control whether ordinary mini-programs attach the real host
    /// memory-pressure producer (`wx.onMemoryWarning`).
    pub memory_warning_provider: MemoryWarningProviderMode,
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
            dev_console: false,
            dev_network: false,
            memory_warning_provider: MemoryWarningProviderMode::Auto,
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
    /// Bounded AppService console history for development surfaces.
    dev_console: Vec<Value>,
    /// Live HTTP owner and request history for interactive development.
    dev_network: Option<DevNetworkRuntime>,
    dev_wx: dev_wx::BrowserCalls,
    #[cfg(feature = "quickjs-native")]
    dev_workers: dev_worker::DevWorkers,
    /// Development media picker waiting for a local file selection.
    pending_media: Option<dev_media::PendingMediaPick>,
    /// Development scan waiting for a submitted result.
    pending_scan: Option<dev_scan::PendingScan>,
    /// Simulated coordinates returned by development `wx.getLocation`.
    dev_location: Option<dev_location::SharedLocation>,
    /// Development place choice waiting for a submitted result.
    pending_choose_location: Option<dev_choose_location::PendingChooseLocation>,
    /// Last place opened by development `wx.openLocation`.
    dev_opened_location: Option<dev_choose_location::SharedOpenedLocation>,
    /// Last share request recorded by development `wx.shareAppMessage` / `wx.shareTimeline`.
    dev_last_share: Option<dev_share::SharedShare>,
    /// Last location sample delivered while updates are active.
    last_location_update: Option<Value>,
    /// Real host memory-pressure producer and active `wx.onMemoryWarning` subscriptions.
    memory_warning: Option<SimulatorMemoryWarningHost>,
    /// Non-memory-warning host requests preserved when servicing subscriptions.
    pending_host_requests: Vec<container_runtime::HostRequest>,
    started: bool,
    elapsed_ms: u128,
    /// Unix time of the last host-clock pump. Headless scripts advance this
    /// explicitly; live surfaces keep their own event-loop clock.
    host_clock_ns: u64,
    #[cfg(target_os = "macos")]
    display_clock: Option<display_clock::DisplayClock>,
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

include!("lib_modules/simulator_setup.rs");
include!("lib_modules/simulator_page_chrome.rs");
include!("lib_modules/simulator_dispatch.rs");
include!("lib_modules/simulator_media.rs");
include!("lib_modules/simulator_scan.rs");
include!("lib_modules/simulator_location.rs");
include!("lib_modules/simulator_clipboard.rs");
include!("lib_modules/simulator_network_status.rs");
include!("lib_modules/simulator_device.rs");
include!("lib_modules/simulator_permission.rs");
include!("lib_modules/simulator_location_updates.rs");
include!("lib_modules/simulator_choose_location.rs");
include!("lib_modules/simulator_memory_warning.rs");

/// Read AppService console entries out of a runtime bridge batch.
pub fn console_entries_from_batch(batch: &BridgeBatch) -> Vec<Value> {
    let mut entries = Vec::new();
    for message in &batch.messages {
        if message.op != op::EVENT_BATCH {
            continue;
        }
        let Some(effects) = message.payload.get("effects").and_then(Value::as_array) else {
            continue;
        };
        for effect in effects {
            let Some(items) = effect
                .get("console")
                .and_then(|console| console.get("entries"))
                .and_then(Value::as_array)
            else {
                continue;
            };
            for entry in items {
                entries.push(json!({
                    "level": entry.get("level").and_then(Value::as_str).unwrap_or("log"),
                    "message": entry.get("message").and_then(Value::as_str).unwrap_or(""),
                }));
            }
        }
    }
    entries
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
#[path = "dev_choose_location_tests.rs"]
mod dev_choose_location_tests;
#[cfg(test)]
#[path = "dev_clipboard_tests.rs"]
mod dev_clipboard_tests;

#[cfg(test)]
#[path = "dev_share_tests.rs"]
mod dev_share_tests;
#[cfg(test)]
#[path = "dev_device_tests.rs"]
mod dev_device_tests;
#[cfg(test)]
#[path = "dev_location_tests.rs"]
mod dev_location_tests;
#[cfg(test)]
#[path = "dev_location_update_tests.rs"]
mod dev_location_update_tests;
#[cfg(test)]
#[path = "dev_network_status_tests.rs"]
mod dev_network_status_tests;
#[cfg(test)]
#[path = "dev_network_tests.rs"]
mod dev_network_tests;
#[cfg(test)]
#[path = "dev_permission_tests.rs"]
mod dev_permission_tests;
#[cfg(test)]
#[path = "dev_scan_tests.rs"]
mod dev_scan_tests;
#[cfg(test)]
#[path = "page_chrome_state_tests.rs"]
mod page_chrome_state_tests;
#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;
