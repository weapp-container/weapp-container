const MAX_REQUEST_BYTES: usize = 4 * 1024 * 1024;
const MAX_EVENTS: usize = 256;
const MAX_EVENT_BYTES: usize = 2 * 1024 * 1024;
const MAX_DIAGNOSTIC_HISTORY_RECORDS: usize = 256;
const MAX_DIAGNOSTIC_HISTORY_BYTES: usize = 512 * 1024;
const MAX_SSE_CLIENTS: usize = 16;
const MAX_HTTP_CONNECTIONS: usize = 64;
const MAX_RESPONSE_BYTES: usize = 64 * 1024 * 1024;
const RESPONSE_WRITE_BUDGET: usize = 256 * 1024;
const RESPONSE_DRAIN_TIME: Duration = Duration::from_millis(2);
const MAX_FRAME_BYTES: usize = 16 * 1024 * 1024;
const MAX_FRAME_CACHE_BYTES: usize = 64 * 1024 * 1024;
const MAX_FRAME_METADATA_BYTES: usize = 4096;
const MAX_FRAME_HTTP_HEADER_BYTES: usize = 512;
const MAX_FRAME_SESSION_BYTES: usize = 256;
// Fixed JSON keys and their map nodes coexist with encoded metadata. This
// conservative allowance is separate from the real response/source capacities.
const FRAME_RESERVATION_METADATA_BYTES: usize = MAX_FRAME_METADATA_BYTES * 4;
const MAX_FRAME_RESERVATIONS: usize = 16;
const MAX_PRESENTATION_REQUESTS: usize = 16;
const MAX_BRIDGE_REQUESTS: usize = 64;
const MAX_BRIDGE_QUEUE_BYTES: usize = 8 * 1024 * 1024;
const HTTP_DEADLINE: Duration = Duration::from_secs(5);
const MAX_RENDERER_ASSET_BYTES: usize = 32 * 1024 * 1024;
const RENDERER_PINS: &str = include_str!("../../../../scripts/devtools-renderer-pins.json");

#[derive(Debug)]
struct CachedRenderFrame {
    session_id: String,
    generation: u64,
    revision: u64,
    response: Arc<Vec<u8>>,
    resources: BTreeMap<String, Arc<Vec<u8>>>,
}

/// One structured development diagnostic shown by the browser overlay.
#[derive(Clone, Debug, Serialize)]
pub struct DevDiagnostic {
    #[serde(rename = "schemaVersion")]
    pub schema_version: u32,
    pub revision: u64,
    pub phase: String,
    pub severity: String,
    pub code: String,
    pub file: Option<String>,
    pub message: String,
    pub stack: Option<String>,
    pub timestamp: String,
}

impl DevDiagnostic {
    pub fn error(revision: u64, code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            schema_version: 1,
            revision,
            phase: "runtime".into(),
            severity: "error".into(),
            code: code.into(),
            file: None,
            message: message.into(),
            stack: None,
            timestamp: now_timestamp(),
        }
    }
}

/// Metadata rendered in the simulator header and returned by `/api/state`.
#[derive(Clone, Debug, Serialize)]
pub struct WebSurfaceState {
    #[serde(rename = "schemaVersion")]
    pub schema_version: u32,
    pub revision: u64,
    pub status: String,
    pub route: Option<String>,
    pub engine: String,
    pub renderer: Option<String>,
    #[serde(rename = "lifecycleState")]
    pub lifecycle_state: Option<String>,
    #[serde(rename = "traceCount")]
    pub trace_count: usize,
    pub diagnostics: Vec<DevDiagnostic>,
}

impl Default for WebSurfaceState {
    fn default() -> Self {
        Self {
            schema_version: 1,
            revision: 0,
            status: "starting".into(),
            route: None,
            engine: "quickjs".into(),
            renderer: None,
            lifecycle_state: None,
            trace_count: 0,
            diagnostics: Vec::new(),
        }
    }
}

#[derive(Clone, Debug)]
struct WebEvent {
    #[cfg(test)]
    _drop_probe: Option<Arc<sse_preview::EventDropProbe>>,
    id: u64,
    kind: String,
    wire: Arc<[u8]>,
}

#[derive(Debug)]
struct DiagnosticRecord {
    value: Value,
    bytes: usize,
}

/// A versioned binary frame: little-endian u32 JSON header length, UTF-8
/// metadata, then tightly packed straight-alpha RGBA8. This is a whole-frame
/// handoff; no render-node calls cross the browser/runtime boundary.
#[derive(Debug)]
struct CachedFrame {
    render_revision: u64,
    snapshot: RenderSnapshot,
    metadata: Value,
    response: Arc<Vec<u8>>,
}

/// Read-only facts captured by one actual Web frame reservation. Private
/// fields and no wire/clone constructor keep this tied to its real allocation;
/// these facts do not replace live preview-owner or runtime-page validation.
#[derive(Debug)]
pub struct CapturedWebFrameIdentity {
    owner: Weak<Mutex<Shared>>,
    session_id: String,
    frame_id: u64,
    config_generation: u64,
    logical_width: f32,
    logical_height: f32,
    width: u32,
    height: u32,
    preview_epoch: u64,
}

impl CapturedWebFrameIdentity {
    /// Allocation identity only, without acquiring the Web mutex. A match is
    /// not a live lease, publication or presentation acknowledgment.
    pub fn belongs_to(&self, handle: &WebSurfaceHandle) -> bool {
        Weak::ptr_eq(&self.owner, &Arc::downgrade(&handle.shared))
    }

    pub fn session_id(&self) -> &str {
        &self.session_id
    }
    pub fn frame_id(&self) -> u64 {
        self.frame_id
    }
    pub fn config_generation(&self) -> u64 {
        self.config_generation
    }
    pub fn logical_width(&self) -> f32 {
        self.logical_width
    }
    pub fn logical_height(&self) -> f32 {
        self.logical_height
    }
    pub fn width(&self) -> u32 {
        self.width
    }
    pub fn height(&self) -> u32 {
        self.height
    }
    pub fn preview_epoch(&self) -> u64 {
        self.preview_epoch
    }
}

/// Preallocated capacity and captured transport identity for one candidate.
/// No Web mutex is held while this value crosses application hooks or paint.
/// Another publisher may proceed; its publication invalidates this candidate.
#[derive(Debug)]
pub struct WebFrameReservation<'a> {
    handle: &'a WebSurfaceHandle,
    publication_epoch: u64,
    captured_transport_session: String,
    captured_next_transport_frame: u64,
    identity: CapturedWebFrameIdentity,
    metadata: Value,
    response: Vec<u8>,
    source_pixels: Vec<u8>,
    ledger: Vec<RetainedResponseBytes>,
    source_bytes: usize,
    next_transport_frame: u64,
    #[cfg(test)]
    cancellation_probe: Option<FrameReservationDropProbe>,
    // Rust drops fields in declaration order. Keep the charge alive until
    // every candidate allocation has actually been released on cancellation.
    claim: Arc<FrameCapacityClaim>,
}

/// Admission facts for one owner presentation change. No store lock crosses
/// runtime hooks or renderer preparation; the final prepared store checks them
/// again while holding its existing publication guard.
#[derive(Clone, Debug)]
pub struct PresentationControlFence {
    owner: Weak<Mutex<Shared>>,
    publication_epoch: Option<u64>,
    transport_session: String,
    next_transport_frame: u64,
    presentation: Value,
    renderer_profile: Option<container_ir::RendererProfile>,
    preview_enabled: bool,
    preview_session: String,
    preview_generation: u64,
    preview_authority_epoch: u64,
    preview_request: Option<Value>,
    preview: Option<PreviewFence>,
}

impl WebSurfaceHandle {
    /// Compare allocation identity before any runtime hook can execute. A
    /// reservation carries its own publication handle, so equal session and
    /// generation values cannot establish that it belongs to this surface.
    pub(crate) fn validate_logical_resize_owner(
        &self,
        control: &PresentationControlFence,
        reservation: Option<&WebFrameReservation<'_>>,
    ) -> Result<(), String> {
        if !Weak::ptr_eq(&control.owner, &Arc::downgrade(&self.shared))
            || reservation
                .is_some_and(|reservation| !Arc::ptr_eq(&reservation.handle.shared, &self.shared))
        {
            return Err("ERR_CANCELLED: logical resize belongs to another Web surface".into());
        }
        Ok(())
    }
}

#[cfg(test)]
struct FrameReservationDropProbe(Option<Box<dyn FnOnce()>>);

#[cfg(test)]
impl std::fmt::Debug for FrameReservationDropProbe {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("FrameReservationDropProbe")
    }
}

#[cfg(test)]
impl Drop for FrameReservationDropProbe {
    fn drop(&mut self) {
        if let Some(probe) = self.0.take() {
            probe();
        }
    }
}

/// The weak store entry charges live candidate allocations even when no Web
/// guard is held. Dropping a candidate never locks a poisoned/reentrant store.
#[derive(Debug)]
struct FrameCapacityClaim {
    bytes: usize,
    kind: FrameClaimKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FrameClaimKind {
    Candidate,
    RetiredSource,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FrameAllocation {
    Response,
    Source,
    Ledger,
    Claim,
}

impl<'a> WebFrameReservation<'a> {
    /// Borrow this reservation's typed capture without JSON decoding, a new
    /// lock, sequence consumption or another owner ledger. Publication remains
    /// subject to final reservation validation; owner/page proofs are separate.
    pub fn identity(&self) -> &CapturedWebFrameIdentity {
        &self.identity
    }

    /// Compatibility publisher. Preparation can reject a superseded lease;
    /// joint owners must accept runtime state only after `prepare` succeeds.
    pub fn publish(
        self,
        snapshot: &RenderSnapshot,
        render_revision: u64,
        render_ms: f64,
    ) -> Result<(), String> {
        self.prepare(snapshot, render_revision, render_ms)?
            .install();
        Ok(())
    }

    /// Validate and encode the real pixels without a store lock. Only after
    /// VM/paint and conversion finish do we lock the final publication owner,
    /// reject stale identity and prepare its bounded notification/ledger.
    pub fn prepare(
        self,
        snapshot: &RenderSnapshot,
        render_revision: u64,
        render_ms: f64,
    ) -> Result<PreparedWebPresentation<'a>, String> {
        self.prepare_encoded(snapshot, render_revision, render_ms, false)
    }

    fn prepare_encoded(
        mut self,
        snapshot: &RenderSnapshot,
        render_revision: u64,
        render_ms: f64,
        ticketed: bool,
    ) -> Result<PreparedWebPresentation<'a>, String> {
        if snapshot.width != self.identity.width
            || snapshot.height != self.identity.height
            || snapshot.stride < snapshot.width.saturating_mul(4)
            || snapshot.pixels.len() != self.source_bytes
            || snapshot.pixels.len() != snapshot.stride as usize * snapshot.height as usize
            || !matches!(snapshot.format.as_str(), "rgba8-premultiplied" | "rgba8")
        {
            return Err("ERR_RENDER: renderer violated the reserved frame contract".into());
        }
        if ticketed {
            self.metadata["sourceFrameId"] = snapshot.frame_id.to_string().into();
            self.metadata["renderRevision"] = render_revision.to_string().into();
        } else {
            self.metadata["sourceFrameId"] = snapshot.frame_id.into();
            self.metadata["renderRevision"] = render_revision.into();
        }
        self.metadata["renderMs"] = if render_ms.is_finite() && render_ms >= 0.0 {
            render_ms.into()
        } else {
            0.into()
        };
        // Session escaping and every other field have a fixed, prevalidated
        // upper bound. Slice writers cannot grow either allocation here.
        let mut header = io::Cursor::new([0_u8; MAX_FRAME_METADATA_BYTES]);
        serde_json::to_writer(&mut header, &self.metadata)
            .map_err(|_| "ERR_RENDER: frame metadata exceeds its reserved bound")?;
        let header_len = header.position() as usize;
        let packed_len = self.identity.width as usize * self.identity.height as usize * 4;
        let mut http = io::Cursor::new([0_u8; MAX_FRAME_HTTP_HEADER_BYTES]);
        let content_type = if ticketed {
            "application/vnd.weapp.frame.v2"
        } else {
            "application/vnd.weapp.frame.v1"
        };
        write!(http,"HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\nAccess-Control-Allow-Origin: *\r\n\r\n",4+header_len+packed_len)
            .expect("fixed frame HTTP header fits its reserved upper bound");
        let http_len = http.position() as usize;
        self.response.extend_from_slice(&http.get_ref()[..http_len]);
        self.response
            .extend_from_slice(&(header_len as u32).to_le_bytes());
        self.response
            .extend_from_slice(&header.get_ref()[..header_len]);
        self.source_pixels.extend_from_slice(&snapshot.pixels);
        let premultiplied = snapshot.format == "rgba8-premultiplied";
        for row in snapshot.pixels.chunks_exact(snapshot.stride as usize) {
            for pixel in row[..self.identity.width as usize * 4].as_chunks::<4>().0 {
                let alpha = pixel[3];
                if premultiplied && alpha < 255 {
                    for channel in &pixel[..3] {
                        self.response.push(if alpha == 0 {
                            0
                        } else {
                            ((u32::from(*channel) * 255 + u32::from(alpha) / 2) / u32::from(alpha))
                                .min(255) as u8
                        });
                    }
                    self.response.push(alpha);
                } else {
                    self.response.extend_from_slice(pixel);
                }
            }
        }
        let response = Arc::new(self.response);
        self.ledger.push(RetainedResponseBytes {
            bytes: Arc::downgrade(&response),
            length: response.capacity(),
        });
        let transport_session = self.identity.session_id.clone();
        let measured_ms = self.metadata["renderMs"].as_f64().unwrap_or(0.0);
        let cached = CachedFrame {
            render_revision,
            snapshot: RenderSnapshot {
                frame_id: snapshot.frame_id,
                width: snapshot.width,
                height: snapshot.height,
                stride: snapshot.stride,
                format: snapshot.format.clone(),
                pixels: self.source_pixels,
            },
            metadata: self.metadata,
            response,
        };
        let mut shared = self
            .handle
            .shared
            .lock()
            .map_err(|_| "frame store unavailable")?;
        if shared.publication_epoch != Some(self.publication_epoch)
            || shared.transport_session != self.captured_transport_session
            || shared.next_transport_frame != self.captured_next_transport_frame
        {
            return Err("ERR_CANCELLED: Web frame capacity lease was superseded".into());
        }
        let next_publication_epoch = shared.checked_next_publication_epoch()?;
        shared.ensure_frame_capacity_excluding(self.claim.bytes, 0, 0, Some(&self.claim))?;
        shared
            .retained_response_bytes
            .try_reserve(self.ledger.len())
            .map_err(|_| "ERR_RENDER: frame cache ledger allocation failed")?;
        let event = shared.prepare_snapshot_event(&cached.metadata)?;
        let retired_source_claim = shared.prepare_retired_source_claim()?;
        Ok(PreparedWebPresentation {
            shared,
            owner: Arc::downgrade(&self.handle.shared),
            publication: Some(PreparedFramePublication {
                frame: PreparedFrame::Raster(cached),
                transport_session,
                next_transport_frame: self.next_transport_frame,
                render_ms: measured_ms,
            }),
            ledger: self.ledger,
            event: Some(event),
            presentation: None,
            next_publication_epoch,
            claim: Some(self.claim),
            retired_source_claim,
        })
    }
}

enum PreparedFrame {
    Raster(CachedFrame),
    Render(CachedRenderFrame),
}

struct PreparedFramePublication {
    frame: PreparedFrame,
    transport_session: String,
    next_transport_frame: u64,
    render_ms: f64,
}

struct PreparedSnapshotEvent {
    event: WebEvent,
    next_event_id: u64,
}

/// Exclusive transport candidate. All recoverable encoding/allocation/budget
/// failures precede construction. `install` moves only prepared owned fields;
/// it obtains no new lock and cannot invoke runtime/application code.
#[must_use = "drop keeps the accepted Web picture; install publishes the prepared one"]
pub struct PreparedWebPresentation<'a> {
    shared: MutexGuard<'a, Shared>,
    owner: Weak<Mutex<Shared>>,
    publication: Option<PreparedFramePublication>,
    ledger: Vec<RetainedResponseBytes>,
    event: Option<PreparedSnapshotEvent>,
    presentation: Option<Value>,
    next_publication_epoch: u64,
    claim: Option<Arc<FrameCapacityClaim>>,
    retired_source_claim: Option<Arc<FrameCapacityClaim>>,
}

impl PreparedWebPresentation<'_> {
    /// Final control validation shares the publication lock. A hook may have
    /// changed configuration, renderer, transport or a preview lease after
    /// HTTP admission. Reject before accepting either runtime or Web fields.
    pub fn validate_control(self, fence: &PresentationControlFence) -> Result<Self, String> {
        if !Weak::ptr_eq(&self.owner, &fence.owner) {
            return Err(
                "ERR_CANCELLED: presentation control belongs to another Web surface".into(),
            );
        }
        if self.shared.publication_epoch != fence.publication_epoch
            || self.shared.transport_session != fence.transport_session
            || self.shared.next_transport_frame != fence.next_transport_frame
            || self.shared.presentation != fence.presentation
            || self.shared.dom.profile != fence.renderer_profile
            || self.shared.dom.enabled != fence.preview_enabled
        {
            return Err("ERR_CANCELLED: presentation control lease was superseded".into());
        }
        self.shared
            .dom
            .validate_presentation_control(&self.shared.preview, fence)?;
        Ok(self)
    }

    pub fn with_presentation(mut self, presentation: Value) -> Self {
        self.presentation = Some(presentation);
        self
    }

    /// Irreversible acceptance. Queue/ledger capacity and the next epoch are
    /// prepared already. Retired large page owners move into locals, and are
    /// released only after the Web guard has explicitly been dropped.
    pub fn install(mut self) {
        let changed = self.publication.is_some() || self.presentation.is_some();
        let mut retired_picture = None;
        let mut retired_render = None;
        let mut retired_snapshot = None;
        let mut retired_session = None;
        let mut retired_settings = None;
        if let Some(publication) = self.publication {
            retired_session = Some(std::mem::replace(
                &mut self.shared.transport_session,
                publication.transport_session,
            ));
            self.shared.next_transport_frame = publication.next_transport_frame;
            self.shared.render_ms = publication.render_ms;
            retired_snapshot = self.shared.snapshot.take();
            let (raster, render) = match publication.frame {
                PreparedFrame::Raster(frame) => (Some(frame), None),
                PreparedFrame::Render(frame) => (None, Some(frame)),
            };
            retired_picture = std::mem::replace(&mut self.shared.frame, raster);
            retired_render = std::mem::replace(&mut self.shared.render_frame, render);
            self.shared.retained_response_bytes.extend(self.ledger);
        }
        if let Some(presentation) = self.presentation {
            retired_settings = Some(std::mem::replace(
                &mut self.shared.presentation,
                presentation,
            ));
        }
        if let Some(prepared) = self.event {
            self.shared.events.retain(|event| event.kind != "snapshot");
            self.shared.event_bytes = self
                .shared
                .events
                .iter()
                .map(|event| event.wire.len())
                .sum();
            self.shared.next_event_id = prepared.next_event_id;
            self.shared.event_bytes += prepared.event.wire.len();
            self.shared.events.push_back(prepared.event);
            while self.shared.events.len() > MAX_EVENTS || self.shared.event_bytes > MAX_EVENT_BYTES
            {
                if let Some(event) = self.shared.events.pop_front() {
                    self.shared.event_bytes -= event.wire.len();
                }
            }
        }
        if changed {
            self.shared.publication_epoch = Some(self.next_publication_epoch);
        }
        if let Some(claim) = &self.claim {
            let weak = Arc::downgrade(claim);
            self.shared
                .frame_capacity_claims
                .retain(|entry| !entry.ptr_eq(&weak) && entry.strong_count() > 0);
        }
        if let Some(charge) = &self.retired_source_claim {
            self.shared
                .frame_capacity_claims
                .push(Arc::downgrade(charge));
        }
        release_after_web_unlock(
            self.shared,
            (
                retired_picture,
                retired_render,
                retired_snapshot,
                retired_session,
                retired_settings,
                self.retired_source_claim,
            ),
        );
    }
}

/// Keep the unlock-before-resource-release order explicit and testable without
/// adding application callbacks to the publication critical section.
fn release_after_web_unlock<T>(shared: MutexGuard<'_, Shared>, retired: T) {
    drop(shared);
    #[cfg(test)]
    WEB_RETIREMENT_OBSERVER.with(|observer| {
        let next = observer.borrow_mut().take();
        if let Some(next) = next {
            next();
        }
    });
    drop(retired);
}

#[cfg(test)]
thread_local! {
    // Observe the actual unlocked-before-release interval without exposing a
    // production callback or requiring a custom allocator in ownership tests.
    static WEB_RETIREMENT_OBSERVER: std::cell::RefCell<Option<Box<dyn FnOnce()>>> =
        const { std::cell::RefCell::new(None) };
}

#[derive(Debug)]
struct RetainedResponseBytes {
    bytes: Weak<Vec<u8>>,
    length: usize,
}

// Private admission belongs in the ORIGINAL transport queue entry, while the
// public QueuedBridgeRequest body/preview literal remains source compatible.
struct QueuedWebBridgeRequest {
    request: QueuedBridgeRequest,
    strict: Option<strict_raster::BoundRasterAdmission>,
}

impl std::fmt::Debug for QueuedWebBridgeRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("QueuedWebBridgeRequest")
            .field("request", &self.request)
            .field("strict", &self.strict.is_some())
            .finish()
    }
}

#[derive(Debug)]
struct Shared {
    dom: dom::DomState,
    preview: preview::PreviewState,
    strict_raster: bool,
    state: WebSurfaceState,
    state_override: Option<Value>,
    /// Diagnostics are retained independently from the current typed or
    /// supervisor-provided state.  A browser can connect after a build error
    /// (or refresh while the watcher is still running) and still obtain the
    /// same overlay through `/api/state` instead of relying on an SSE event
    /// that was emitted before the connection existed.
    diagnostics: Vec<Value>,
    // Active diagnostics drive the overlay; this separate bounded journal
    // survives recovery so fixing an error does not erase the debugging log.
    diagnostic_history: VecDeque<DiagnosticRecord>,
    diagnostic_history_bytes: usize,
    diagnostic_history_total: u64,
    diagnostic_history_dropped: u64,
    snapshot: Option<Arc<Value>>,
    frame: Option<CachedFrame>,
    render_frame: Option<CachedRenderFrame>,
    renderer_assets: BTreeMap<String, Arc<Vec<u8>>>,
    transport_session: String,
    next_transport_frame: u64,
    retained_response_bytes: Vec<RetainedResponseBytes>,
    frame_capacity_claims: Vec<Weak<FrameCapacityClaim>>,
    publication_epoch: Option<u64>,
    presentation: Value,
    render_ms: f64,
    presentation_requests: VecDeque<Value>,
    render_presented: VecDeque<Value>,
    confirmed_render_presented: Option<Value>,
    events: VecDeque<WebEvent>,
    // At most one replayable WebView state. Its id must remain in the SSE
    // window for a trace-only update to have a base.
    webview_state: Option<(u64, Value)>,
    event_bytes: usize,
    next_event_id: u64,
    bridge_requests: VecDeque<QueuedWebBridgeRequest>,
    media_requests: VecDeque<Vec<u8>>,
    scan_requests: VecDeque<Vec<u8>>,
    location_requests: VecDeque<Vec<u8>>,
    choose_location_requests: VecDeque<Vec<u8>>,
    clipboard_requests: VecDeque<Vec<u8>>,
    network_status_requests: VecDeque<Vec<u8>>,
    device_requests: VecDeque<Vec<u8>>,
    permission_requests: VecDeque<Vec<u8>>,
}

impl Default for Shared {
    fn default() -> Self {
        Self {
            dom: dom::DomState::default(),
            preview: preview::PreviewState::default(),
            strict_raster: false,
            state: WebSurfaceState::default(),
            state_override: None,
            diagnostics: Vec::new(),
            diagnostic_history: VecDeque::new(),
            diagnostic_history_bytes: 0,
            diagnostic_history_total: 0,
            diagnostic_history_dropped: 0,
            snapshot: None,
            frame: None,
            render_frame: None,
            renderer_assets: BTreeMap::new(),
            transport_session: String::new(),
            next_transport_frame: 1,
            retained_response_bytes: Vec::new(),
            frame_capacity_claims: Vec::new(),
            publication_epoch: Some(1),
            presentation: json!({"schemaVersion":1,"revision":0,"generation":0,
                "logicalWidth":375,"logicalHeight":667,"renderScale":"auto",
                "effectiveScale":1,"fps":60}),
            render_ms: 0.0,
            presentation_requests: VecDeque::new(),
            render_presented: VecDeque::new(),
            confirmed_render_presented: None,
            events: VecDeque::new(),
            webview_state: None,
            event_bytes: 0,
            next_event_id: 1,
            bridge_requests: VecDeque::new(),
            media_requests: VecDeque::new(),
            scan_requests: VecDeque::new(),
            location_requests: VecDeque::new(),
            choose_location_requests: VecDeque::new(),
            clipboard_requests: VecDeque::new(),
            network_status_requests: VecDeque::new(),
            device_requests: VecDeque::new(),
            permission_requests: VecDeque::new(),
        }
    }
}

/// Cloneable publisher used by a development supervisor.
#[derive(Clone, Debug)]
pub struct WebSurfaceHandle {
    shared: Arc<Mutex<Shared>>,
}

