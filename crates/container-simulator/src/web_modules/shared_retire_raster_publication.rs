impl Shared {
    /// Drop only this surface's ownership of a retired raster publication.
    /// HTTP responses keep their immutable Arc bytes and remain charged to
    /// the weak ledger until delivery or disconnect. Transport sequences are
    /// preserved so returning to Skia cannot reuse an old frame identity.
    fn retire_raster_publication(&mut self) {
        self.advance_publication_epoch();
        self.snapshot = None;
        self.frame = None;
        self.render_frame = None;
        self.confirmed_render_presented = None;
        self.render_presented.clear();
        self.render_ms = 0.0;
    }

    fn matches_render_receipt(&self, value: &Value) -> bool {
        value.is_object()
            && value["backend"] == "canvaskit-webgl2"
            && value["gpuSurface"] == true
            && self.render_frame.as_ref().is_some_and(|frame| {
                value["sessionId"].as_str() == Some(frame.session_id.as_str())
                    && value["renderRevision"].as_u64() == Some(frame.revision)
                    && value["configGeneration"].as_u64() == Some(frame.generation)
            })
    }

    fn render_input_is_current(&self, body: &[u8]) -> bool {
        if self.render_frame.is_none() && self.renderer_assets.is_empty() {
            return true;
        }
        let Ok(value) = serde_json::from_slice::<Value>(body) else {
            return true; // Normal bridge validation retains malformed-input errors.
        };
        let messages = value["messages"]
            .as_array()
            .map_or_else(|| std::slice::from_ref(&value), Vec::as_slice);
        messages
            .iter()
            .all(|message| self.render_envelope_is_current(message))
    }

    fn render_envelope_is_current(&self, message: &Value) -> bool {
        self.render_fields_are_current(
            message["op"].as_str().unwrap_or_default(),
            message["sessionId"].as_str().unwrap_or_default(),
            &message["payload"],
        )
    }

    fn render_fields_are_current(&self, op: &str, session_id: &str, payload: &Value) -> bool {
        if op != "event.batch" || (self.render_frame.is_none() && self.renderer_assets.is_empty()) {
            return true;
        }
        let Some(frame) = &self.render_frame else {
            return false;
        };
        let Some(confirmed) = &self.confirmed_render_presented else {
            return false;
        };
        session_id == frame.session_id
            && payload["renderRevision"].as_u64() == Some(frame.revision)
            && payload["configGeneration"].as_u64() == Some(frame.generation)
            && confirmed["sessionId"] == session_id
            && confirmed["renderRevision"] == payload["renderRevision"]
            && confirmed["configGeneration"] == payload["configGeneration"]
    }

    fn track_response(&mut self, bytes: &Arc<Vec<u8>>) {
        let weak = Arc::downgrade(bytes);
        if !self
            .retained_response_bytes
            .iter()
            .any(|entry| entry.bytes.ptr_eq(&weak))
        {
            self.retained_response_bytes.push(RetainedResponseBytes {
                bytes: weak,
                length: bytes.capacity(),
            });
        }
    }
    fn checked_next_publication_epoch(&self) -> Result<u64, String> {
        self.publication_epoch
            .and_then(|epoch| epoch.checked_add(1))
            .ok_or_else(|| "ERR_RENDER: Web publication epoch exhausted".into())
    }

    fn advance_publication_epoch(&mut self) {
        // Void legacy setters may retire identity at exhaustion, but cannot
        // resurrect an old epoch. Prepared publishers reject before accepting.
        self.publication_epoch = self
            .publication_epoch
            .and_then(|epoch| epoch.checked_add(1));
    }

    fn prepare_retired_source_claim(&mut self) -> Result<Option<Arc<FrameCapacityClaim>>, String> {
        let bytes = self
            .frame
            .as_ref()
            .map_or(0, |frame| frame.snapshot.pixels.capacity());
        if bytes == 0 {
            return Ok(None);
        }
        self.frame_capacity_claims
            .retain(|claim| claim.strong_count() > 0);
        if self.live_frame_claim_count(FrameClaimKind::RetiredSource) >= MAX_FRAME_RESERVATIONS {
            return Err("ERR_RENDER: retired source accounting count exceeded".into());
        }
        self.frame_capacity_claims
            .try_reserve(1)
            .map_err(|_| "ERR_RENDER: retired source accounting allocation failed")?;
        // Not registered until install actually moves this source out. Before
        // then the current frame itself is the sole source accounting owner.
        Ok(Some(Arc::new(FrameCapacityClaim {
            bytes,
            kind: FrameClaimKind::RetiredSource,
        })))
    }

    fn live_frame_claim_count(&self, kind: FrameClaimKind) -> usize {
        self.frame_capacity_claims
            .iter()
            .filter_map(Weak::upgrade)
            .filter(|claim| claim.kind == kind)
            .count()
    }

    fn live_frame_claim_bytes(&self, excluding: Option<&Arc<FrameCapacityClaim>>) -> usize {
        self.frame_capacity_claims
            .iter()
            .filter_map(Weak::upgrade)
            .filter(|claim| !excluding.is_some_and(|excluded| Arc::ptr_eq(excluded, claim)))
            .fold(0_usize, |total, claim| total.saturating_add(claim.bytes))
    }

    fn ensure_frame_capacity(
        &mut self,
        packed: usize,
        source: usize,
        overhead: usize,
    ) -> Result<(), String> {
        self.ensure_frame_capacity_excluding(packed, source, overhead, None)
    }

    fn ensure_frame_capacity_excluding(
        &mut self,
        packed: usize,
        source: usize,
        overhead: usize,
        excluding: Option<&Arc<FrameCapacityClaim>>,
    ) -> Result<(), String> {
        self.retained_response_bytes
            .retain(|entry| entry.bytes.strong_count() > 0);
        self.frame_capacity_claims
            .retain(|claim| claim.strong_count() > 0);
        let retained = self
            .retained_response_bytes
            .iter()
            .fold(0_usize, |total, entry| total.saturating_add(entry.length));
        let old_source = self
            .frame
            .as_ref()
            .map_or(0, |frame| frame.snapshot.pixels.capacity());
        if retained
            .saturating_add(old_source)
            .saturating_add(self.live_frame_claim_bytes(excluding))
            .saturating_add(packed)
            .saturating_add(source)
            .saturating_add(overhead)
            > MAX_FRAME_CACHE_BYTES
        {
            Err("ERR_RENDER: Web frame cache budget exceeded".into())
        } else {
            Ok(())
        }
    }

    fn state_value(&self) -> Value {
        let mut value = self.state_override.clone().unwrap_or_else(|| {
            serde_json::to_value(&self.state).unwrap_or_else(|_| json!({"schemaVersion": 1}))
        });
        self.dom.extend_state(&mut value, &self.preview);
        if let Some(object) = value.as_object_mut() {
            if self.strict_raster {
                object.insert("preview".into(), self.preview.preview_value());
            }
            object.insert("diagnostics".into(), Value::Array(self.diagnostics.clone()));
            object.insert("presentation".into(), self.presentation.clone());
            if !self.dom.enabled {
                // Installed renderer assets express a capability. Auto mode
                // has no selected renderer until the runtime loads a page;
                // report that gap explicitly instead of requesting CPU pixels.
                let renderer = if self.render_frame.is_some()
                    || (self.dom.profile.is_some() && !self.renderer_assets.is_empty())
                {
                    "canvaskit"
                } else if self.dom.profile.is_some()
                    || self.frame.is_some()
                    || self.snapshot.is_some()
                {
                    "software"
                } else {
                    "pending"
                };
                object.insert("webRenderer".into(), json!(renderer));
            }
            if let Some(receipt) = self
                .confirmed_render_presented
                .as_ref()
                .filter(|_| !self.dom.enabled)
            {
                object.insert("renderPresented".into(), receipt.clone());
            }
            object.insert(
                "diagnosticHistory".into(),
                json!({
                    "schemaVersion": 1,
                    "records": self.diagnostic_history.iter().map(|record| &record.value).collect::<Vec<_>>(),
                    "totalRecords": self.diagnostic_history_total,
                    "droppedRecords": self.diagnostic_history_dropped,
                    "complete": self.diagnostic_history_dropped == 0,
                }),
            );
            // Runtime pumping can publish another successful frame while an
            // earlier error is still active. Keep its status aligned with the
            // overlay until a successful generation explicitly clears it.
            if object.get("status").and_then(Value::as_str) == Some("ready")
                && self.diagnostics.iter().any(|diagnostic| {
                    diagnostic.get("severity").and_then(Value::as_str) == Some("error")
                })
            {
                object.insert("status".into(), json!("error"));
            }
        }
        value
    }

    fn push_diagnostic(&mut self, diagnostic: Value) {
        self.diagnostic_history_total = self.diagnostic_history_total.saturating_add(1);
        let bytes = serde_json::to_vec(&diagnostic)
            .map(|bytes| bytes.len())
            .unwrap_or(usize::MAX);
        if bytes > MAX_DIAGNOSTIC_HISTORY_BYTES {
            self.diagnostic_history_dropped = self.diagnostic_history_dropped.saturating_add(1);
        } else {
            self.diagnostic_history_bytes += bytes;
            self.diagnostic_history.push_back(DiagnosticRecord {
                value: diagnostic.clone(),
                bytes,
            });
            while self.diagnostic_history.len() > MAX_DIAGNOSTIC_HISTORY_RECORDS
                || self.diagnostic_history_bytes > MAX_DIAGNOSTIC_HISTORY_BYTES
            {
                if let Some(record) = self.diagnostic_history.pop_front() {
                    self.diagnostic_history_bytes -= record.bytes;
                    self.diagnostic_history_dropped =
                        self.diagnostic_history_dropped.saturating_add(1);
                }
            }
        }
        self.diagnostics.push(diagnostic);
        // Keep enough history for a useful refreshed overlay without making
        // `/api/state` grow without bound during a long watch session.
        const MAX_DIAGNOSTICS: usize = 64;
        if self.diagnostics.len() > MAX_DIAGNOSTICS {
            let drain = self.diagnostics.len() - MAX_DIAGNOSTICS;
            self.diagnostics.drain(..drain);
        }
    }

    fn prepare_snapshot_event(&mut self, payload: &Value) -> Result<PreparedSnapshotEvent, String> {
        let id = self.next_event_id;
        let next_event_id = id
            .checked_add(1)
            .ok_or("ERR_RENDER: SSE event sequence exhausted")?;
        let data = serde_json::to_string(payload).map_err(|error| error.to_string())?;
        let wire: Arc<[u8]> = format!("id: {id}\nevent: snapshot\ndata: {data}\n\n")
            .into_bytes()
            .into();
        if wire.len() > MAX_EVENT_BYTES {
            return Err("ERR_RENDER: snapshot event byte budget exceeded".into());
        }
        self.events
            .try_reserve(1)
            .map_err(|_| "ERR_RENDER: snapshot event allocation failed")?;
        Ok(PreparedSnapshotEvent {
            event: WebEvent {
                #[cfg(test)]
                _drop_probe: None,
                id,
                kind: "snapshot".into(),
                wire,
            },
            next_event_id,
        })
    }

    fn publish(&mut self, kind: String, payload: Value) -> u64 {
        self.publish_with_retirement(kind, payload, None)
    }

    fn publish_with_retirement(
        &mut self,
        mut kind: String,
        mut payload: Value,
        mut retired: Option<&mut Vec<WebEvent>>,
    ) -> u64 {
        let id = self.next_event_id;
        self.next_event_id = self.next_event_id.saturating_add(1);
        if kind == "snapshot" {
            if payload.get("pixels").is_some() {
                self.advance_publication_epoch();
                self.snapshot = Some(Arc::new(payload));
                self.frame = None;
                payload = Value::Null;
            }
            payload = if matches!(
                payload.get("url").and_then(Value::as_str),
                Some("/api/frame" | "/api/render-frame")
            ) {
                payload
            } else {
                self.snapshot.as_deref().map_or_else(
                    || json!({"schemaVersion": 1, "url": "/api/snapshot"}),
                    snapshot_notification,
                )
            };
            // Frames are a latest-value stream. Replaying intermediate
            // notifications cannot recover their pixels after replacement.
            if let Some(retired) = retired.as_deref_mut() {
                for event in std::mem::take(&mut self.events) {
                    if event.kind == "snapshot" {
                        retired.push(event);
                    } else {
                        self.events.push_back(event);
                    }
                }
            } else {
                self.events.retain(|event| event.kind != "snapshot");
            }
            self.event_bytes = self.events.iter().map(|event| event.wire.len()).sum();
        }
        let encode = |kind: &str, payload: &Value| -> Arc<[u8]> {
            let data = serde_json::to_string(payload).unwrap_or_else(|_| "{}".into());
            format!("id: {id}\nevent: {kind}\ndata: {data}\n\n")
                .into_bytes()
                .into()
        };
        // A canvas timer can advance only trace counters. Avoid resending the
        // accepted document in that case; changed authority, input, data or
        // diagnostics always publish a complete state.
        let webview = kind == "state"
            && payload["webRenderer"] == "webview"
            && payload["viewPresented"]["key"].is_object()
            && payload["traceSummary"].is_object()
            && payload["traceCount"].is_u64();
        if webview {
            if let Some((base, previous)) = &self.webview_state {
                if self.events.front().is_some_and(|first| first.id <= *base)
                    && same_except_trace(previous, &payload)
                {
                    kind = "trace".into();
                    payload = json!({
                        "sessionId": payload["sessionId"], "revision": payload["revision"],
                        "traceCount": payload["traceCount"], "traceSummary": payload["traceSummary"],
                    });
                }
            }
        }
        if kind == "bridge" && self.dom.enabled {
            self.detach_webgl_frames(&mut payload);
        }
        let mut wire = encode(&kind, &payload);
        if kind == "state" {
            self.webview_state = None;
        }
        if wire.len() > MAX_EVENT_BYTES {
            payload = json!({
                "code": "ERR_DEV_EVENT_TOO_LARGE",
                "message": "SSE event exceeded the development replay byte budget",
                "eventKind": kind,
            });
            kind = "error".into();
            wire = encode(&kind, &payload);
        } else if webview && kind == "state" {
            self.webview_state = Some((id, payload));
        }
        self.event_bytes += wire.len();
        self.events.push_back(WebEvent {
            #[cfg(test)]
            _drop_probe: None,
            id,
            kind,
            wire,
        });
        while self.events.len() > MAX_EVENTS || self.event_bytes > MAX_EVENT_BYTES {
            if let Some(event) = self.events.pop_front() {
                self.event_bytes -= event.wire.len();
                if let Some(retired) = retired.as_deref_mut() {
                    retired.push(event);
                }
            }
        }
        id
    }
}

fn same_except_trace(previous: &Value, current: &Value) -> bool {
    let (Some(a), Some(b)) = (previous.as_object(), current.as_object()) else {
        return false;
    };
    a.len() == b.len()
        && b.iter().all(|(key, value)| {
            matches!(key.as_str(), "traceCount" | "traceSummary") || a.get(key) == Some(value)
        })
}

fn snapshot_notification(snapshot: &Value) -> Value {
    json!({
        "schemaVersion": 1,
        "frameId": snapshot.get("frame_id").or_else(|| snapshot.get("frameId")),
        "width": snapshot.get("width"),
        "height": snapshot.get("height"),
        "stride": snapshot.get("stride"),
        "format": snapshot.get("format"),
        "url": "/api/snapshot",
    })
}

/// Callback invoked for bridge requests received through the web UI.
pub type BridgeHandler = Box<dyn FnMut(&[u8]) -> Result<Vec<u8>, String> + Send>;

/// A same-thread bridge callback for embedders that keep a thread-affine
/// runtime (for example QuickJS) next to [`WebSurface`]. This variant makes
/// the single-threaded host boundary explicit instead of forcing a
/// non-thread-safe engine behind an unsafe wrapper.
pub type LocalBridgeHandler = Box<dyn FnMut(&[u8]) -> Result<Vec<u8>, String>>;

struct SseClient {
    stream: TcpStream,
    cursor: u64,
    pending: VecDeque<SsePending>,
    binding: Option<Arc<sse_preview::BoundSseConnection>>,
}

impl Drop for SseClient {
    fn drop(&mut self) {
        if let Some(connection) = self.binding.take() {
            connection.retire();
        }
    }
}

struct SsePending {
    id: u64,
    bytes: Arc<[u8]>,
    offset: usize,
}

impl SseClient {
    fn is_connected(&self) -> bool {
        match self.stream.peek(&mut [0]) {
            Ok(0) => false,
            Ok(_) => true,
            Err(error) => error.kind() == ErrorKind::WouldBlock,
        }
    }

    fn queue_events(&mut self, events: &VecDeque<WebEvent>) {
        if self.pending.is_empty() {
            self.pending
                .extend(
                    events
                        .iter()
                        .filter(|event| event.id > self.cursor)
                        .map(|event| SsePending {
                            id: event.id,
                            bytes: Arc::clone(&event.wire),
                            offset: 0,
                        }),
                );
        }
    }
}

struct PendingRequest {
    stream: TcpStream,
    buffer: Vec<u8>,
    accepted_at: Instant,
}

struct PendingResourceRequest {
    stream: TcpStream,
    target: WebResourceTarget,
    accepted_at: Instant,
}

/// Borrower ownership stays on the actual response, outside shared handle
/// queues. Dropping a completed, failed or expired write releases the original
/// artifact charge only when the store's final borrower has gone away.
enum ResponseBody {
    Shared(Arc<Vec<u8>>),
    Control(Arc<Vec<u8>>),
    Runtime(crate::dev::BrowserRuntimeResource),
    Stage(crate::dev::BrowserStageResource),
}

impl ResponseBody {
    fn bytes(&self) -> &[u8] {
        match self {
            Self::Shared(bytes) | Self::Control(bytes) => bytes.as_slice(),
            Self::Runtime(body) => body.bytes(),
            Self::Stage(body) => body.bytes(),
        }
    }
}

impl From<WebResourceBody> for ResponseBody {
    fn from(body: WebResourceBody) -> Self {
        match body {
            WebResourceBody::Runtime(body) => Self::Runtime(body),
            WebResourceBody::Stage(body) => Self::Stage(body),
        }
    }
}

struct PendingResponse {
    stream: TcpStream,
    header: Option<Arc<Vec<u8>>>,
    header_offset: usize,
    body: ResponseBody,
    offset: usize,
    queued_at: Instant,
}

/// Non-blocking local HTTP/SSE development server.
pub struct WebSurface {
    listener: TcpListener,
    addr: SocketAddr,
    // Metadata only: never shared strongly outside this exact surface. A Weak
    // identity can outlive its listener without retaining any socket or store.
    instance_identity: Arc<()>,
    shared: Arc<Mutex<Shared>>,
    clients: Vec<SseClient>,
    pending_requests: Vec<PendingRequest>,
    pending_resource_requests: VecDeque<PendingResourceRequest>,
    pending_control_requests: VecDeque<control::PendingControlRequest>,
    pending_responses: Vec<PendingResponse>,
    resource_only: bool,
    control_auth: Option<crate::web_control::ControlHttpAuth>,
    browser_dev_app: Option<dev_app::BrowserDevApp>,
    accepting: bool,
    has_accepted: bool,
    bridge_handler: Option<BridgeHandler>,
    local_bridge_handler: Option<LocalBridgeHandler>,
    #[cfg(not(windows))]
    readiness: mio::Poll,
    #[cfg(not(windows))]
    ready_events: mio::Events,
}

impl std::fmt::Debug for WebSurface {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("WebSurface")
            .field("addr", &self.addr)
            .field("clients", &self.clients.len())
            .finish_non_exhaustive()
    }
}

include!("http_admission.rs");
include!("http_responses.rs");
include!("start_sse_for_client_methods.rs");

fn is_client_disconnect(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        ErrorKind::BrokenPipe
            | ErrorKind::ConnectionReset
            | ErrorKind::ConnectionAborted
            | ErrorKind::NotConnected
            | ErrorKind::UnexpectedEof
            | ErrorKind::WriteZero
    )
}

fn parse_content_length(headers: &[u8]) -> usize {
    headers
        .split(|byte| *byte == b'\n')
        .filter_map(|line| std::str::from_utf8(line).ok())
        .find_map(|line| {
            let (name, value) = line.split_once(':')?;
            if name.trim().eq_ignore_ascii_case("content-length") {
                value.trim().parse().ok()
            } else {
                None
            }
        })
        .unwrap_or(0)
}

fn header_value<'a>(headers: &'a [u8], wanted: &str) -> Option<&'a str> {
    headers
        .split(|byte| *byte == b'\n')
        .filter_map(|line| std::str::from_utf8(line).ok())
        .find_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.trim()
                .eq_ignore_ascii_case(wanted)
                .then(|| value.trim())
        })
}

fn query_parameter<'a>(query: &'a str, wanted: &str) -> Option<&'a str> {
    query.split('&').find_map(|part| {
        let (name, value) = part.split_once('=')?;
        (name == wanted).then_some(value)
    })
}

fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

fn encode_response(status: u16, content_type: &str, body: &[u8]) -> Vec<u8> {
    let mut bytes = encode_response_header(status, content_type, body.len());
    bytes.extend_from_slice(body);
    bytes
}

/// A JSON channel is at most three digits and a comma. Reserve that complete
/// bound first, then serialize through a slice so Vec's doubling policy cannot
/// turn a nominally bounded legacy response into an oversized temporary.
fn bounded_snapshot_json(snapshot: &RenderSnapshot, retained: usize) -> Result<Vec<u8>, ()> {
    let json_bound = snapshot.pixels.len().saturating_mul(4).saturating_add(4096);
    let source = snapshot.pixels.capacity();
    let http_bound = json_bound.saturating_add(MAX_FRAME_HTTP_HEADER_BYTES);
    if retained
        .saturating_add(source)
        .saturating_add(json_bound)
        .saturating_add(http_bound)
        > MAX_FRAME_CACHE_BYTES
    {
        return Err(());
    }
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(json_bound).map_err(|_| ())?;
    // Allocators may return more capacity than requested. Check actual bytes
    // before serializing or constructing the second, HTTP response buffer.
    if retained
        .saturating_add(source)
        .saturating_add(bytes.capacity())
        .saturating_add(http_bound)
        > MAX_FRAME_CACHE_BYTES
    {
        return Err(());
    }
    bytes.resize(json_bound, 0);
    let length = {
        let mut output = io::Cursor::new(bytes.as_mut_slice());
        serde_json::to_writer(&mut output, snapshot).map_err(|_| ())?;
        output.position() as usize
    };
    bytes.truncate(length);
    Ok(bytes)
}

fn encode_response_header(status: u16, content_type: &str, body_len: usize) -> Vec<u8> {
    let reason = match status {
        200 => "OK",
        202 => "Accepted",
        204 => "No Content",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        409 => "Conflict",
        413 => "Payload Too Large",
        500 => "Internal Server Error",
        503 => "Service Unavailable",
        _ => "Response",
    };
    let header = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\nAccess-Control-Allow-Origin: *\r\n\r\n",
        body_len
    );
    header.into_bytes()
}

fn now_timestamp() -> String {
    // A monotonic-independent timestamp is sufficient for diagnostics and
    // avoids pulling a time crate into the simulator. Consumers should treat
    // it as display metadata rather than a trace clock.
    format!(
        "{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0)
    )
}

fn browser_renderer_module(path: &str) -> Option<&'static [u8]> {
    match path {
        "/dev-raster-frame.mjs" => Some(include_bytes!("../../../../examples/hosts/web-wasm/dev-raster-frame.mjs")),
        "/dev-raster-client.mjs" => Some(include_bytes!("../../../../examples/hosts/web-wasm/dev-raster-client.mjs")),
        "/dev-raster-preview.mjs" => Some(include_bytes!("../../../../examples/hosts/web-wasm/dev-raster-preview.mjs")),
        "/remote-dom.mjs" => Some(include_bytes!("../../../../examples/hosts/web-wasm/remote-dom.mjs")),
        "/preview-wx.mjs" => Some(include_bytes!("../../../../examples/hosts/web-wasm/preview-wx.mjs")),
        "/preview-canvas.mjs" => Some(include_bytes!("../../../../examples/hosts/web-wasm/preview-canvas.mjs")),
        "/preview-files.mjs" => Some(include_bytes!("../../../../examples/hosts/web-wasm/preview-files.mjs")),
        "/preview-edit.mjs" => Some(include_bytes!("../../../../examples/hosts/web-wasm/preview-edit.mjs")),
        "/preview-events.mjs" => Some(include_bytes!("../../../../examples/hosts/web-wasm/preview-events.mjs")),
        "/preview-devices.mjs" => Some(include_bytes!("../../../../examples/hosts/web-wasm/preview-devices.mjs")),
        "/browser-wav-recorder.mjs" => Some(include_bytes!("../../../../examples/hosts/web-wasm/browser-wav-recorder.mjs")),
        "/browser-wav-recorder-worklet.mjs" => Some(include_bytes!("../../../../examples/hosts/web-wasm/browser-wav-recorder-worklet.mjs")),
        "/preview-chrome.mjs" => Some(include_bytes!("../../../../examples/hosts/web-wasm/preview-chrome.mjs")),
        "/preview-commands.mjs" => Some(include_bytes!("../../../../examples/hosts/web-wasm/preview-commands.mjs")),
        "/preview-audio.mjs" => Some(include_bytes!("../../../../examples/hosts/web-wasm/preview-audio.mjs")),
        "/preview-media.mjs" => Some(include_bytes!("../../../../examples/hosts/web-wasm/preview-media.mjs")),
        "/preview-media-metadata.mjs" => Some(include_bytes!("../../../../examples/hosts/web-wasm/preview-media-metadata.mjs")),
        "/input-causal-ledger.mjs" => Some(include_bytes!("../../../../examples/hosts/web-wasm/input-causal-ledger.mjs")),
        "/dom-animation-sample.mjs" => Some(include_bytes!("../../../../examples/hosts/web-wasm/dom-animation-sample.mjs")),
        "/dom-presenter.mjs" => Some(include_bytes!("../../../../examples/hosts/web-wasm/dom-presenter.mjs")),
        "/dom-presenter-support.mjs" => Some(include_bytes!("../../../../examples/hosts/web-wasm/dom-presenter-support.mjs")),
        "/dom-view-presenter.mjs" => Some(include_bytes!("../../../../examples/hosts/web-wasm/dom-view-presenter.mjs")),
        "/dom-browser-candidate.mjs" => Some(include_bytes!("../../../../examples/hosts/web-wasm/dom-browser-candidate.mjs")),
        "/dom-session-client.mjs" => Some(include_bytes!("../../../../examples/hosts/web-wasm/dom-session-client.mjs")),
        "/surface-input.mjs" => Some(include_bytes!("../../../../examples/hosts/web-wasm/surface-input.mjs")),
        "/remote-canvaskit.mjs" => Some(include_bytes!("../../../../examples/hosts/web-wasm/remote-canvaskit.mjs")),
        "/canvaskit-presenter.mjs" => Some(include_bytes!("../../../../examples/hosts/web-wasm/canvaskit-presenter.mjs")),
        "/text-flow-plan.mjs" => Some(include_bytes!("../../../../examples/hosts/web-wasm/text-flow-plan.mjs")),
        _ => None,
    }
}

const UI_HTML: &str = include_str!("../web-ui.html");
const DEV_RASTER_UI_HTML: &str = include_str!("../web-dev-raster-ui.html");
/// App-side Web embedding example served by the local development surface.
/// Keeping this as an external file makes the example independently readable
/// and prevents the inspector page above from becoming the only documented
/// integration path.
const WEB_EMBED_HTML: &str = "<!doctype html><title>Portable runtime embed</title>";

#[cfg(test)]
#[path = "../web_surface_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "../log_manager_wire_tests.rs"]
mod log_manager_wire_tests;

