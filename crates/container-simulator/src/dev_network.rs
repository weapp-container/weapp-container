//! Real HTTP for interactive simulator development.
//!
//! Headless runs keep the sandbox provider. Development sessions install this
//! provider so `wx.request`, `wx.uploadFile`, `wx.downloadFile`, and
//! `wx.connectSocket` leave the process, then the host pump completes the
//! pending call and records a bounded request history.

use crate::dev_network_socket::{validate_socket, SocketNotice, SocketService};
use crate::dev_network_transfer::{dispatch_http, validate_transfer};
use container_ir::CapabilitySupport;
use container_runtime::{
    HostApiProvider, NetworkType, ProviderContext, ProviderError, ProviderErrorCode, ProviderStart,
    SandboxProvider,
};
use reqwest::{
    header::{HeaderMap, HeaderName, HeaderValue, CONTENT_TYPE, SET_COOKIE},
    Client, Method, Url,
};
use serde_json::{json, Map, Value};
use std::{
    collections::BTreeMap,
    sync::{mpsc, Arc, Mutex},
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

pub(super) const MAX_BODY: usize = 8 * 1024 * 1024;
const MAX_JOBS: usize = 64;
const MAX_LOG: usize = 100;

pub struct DevNetworkProvider {
    sandbox: SandboxProvider,
    location: crate::dev_location::SharedLocation,
    opened_location: crate::dev_choose_location::SharedOpenedLocation,
    last_share: crate::dev_share::SharedShare,
}

impl DevNetworkProvider {
    pub fn new() -> Self {
        Self {
            sandbox: SandboxProvider::new()
                .grant("location")
                .grant("photos/camera"),
            location: crate::dev_location::shared_location(),
            opened_location: crate::dev_choose_location::shared_opened_location(),
            last_share: crate::dev_share::shared_share(),
        }
    }

    fn require_permission(&self, permission: &str) -> Result<(), ProviderError> {
        if self.sandbox.permission_allowed(permission) {
            Ok(())
        } else {
            Err(ProviderError::permission(permission))
        }
    }

    pub(super) fn location_handle(&self) -> crate::dev_location::SharedLocation {
        std::sync::Arc::clone(&self.location)
    }

    pub(super) fn opened_location_handle(
        &self,
    ) -> crate::dev_choose_location::SharedOpenedLocation {
        std::sync::Arc::clone(&self.opened_location)
    }

    pub(super) fn share_handle(&self) -> crate::dev_share::SharedShare {
        std::sync::Arc::clone(&self.last_share)
    }

    fn record_last_share(&self, name: &str) {
        if matches!(name, "wx.shareAppMessage" | "wx.shareTimeline") {
            if let Some(share) = self.sandbox.last_share().cloned() {
                crate::dev_share::record_share(&self.last_share, share);
            }
        }
    }
}

impl HostApiProvider for DevNetworkProvider {
    fn stable_sync_capabilities(&self) -> bool {
        self.sandbox.stable_sync_capabilities()
    }

    fn name(&self) -> &'static str {
        "devtools-network"
    }

    fn capabilities(&self) -> BTreeMap<String, CapabilitySupport> {
        let mut capabilities = self.sandbox.capabilities();
        capabilities
            .entry("wx.createCanvasContext".to_owned())
            .or_insert(CapabilitySupport::Full);
        capabilities
    }

    fn sync_file_snapshot(&self) -> BTreeMap<String, Vec<u8>> {
        self.sandbox.sync_file_snapshot()
    }

    fn supports_sync_filesystem(&self) -> bool {
        self.sandbox.supports_sync_filesystem()
    }

    fn provider_file(&self, path: &str) -> Option<Vec<u8>> {
        self.sandbox.provider_file(path)
    }

    fn store_provider_file(&mut self, path: &str, bytes: Vec<u8>) -> Result<(), ProviderError> {
        self.sandbox.store_provider_file(path, bytes)
    }

    fn cancel(&mut self, token: &str) -> bool {
        self.sandbox.cancel(token)
    }

    fn update_network_type(&mut self, network_type: NetworkType) -> Result<(), ProviderError> {
        self.sandbox.update_network_type(network_type)
    }

    fn current_network_type(&self) -> NetworkType {
        self.sandbox.current_network_type()
    }

    fn device_snapshot(&self) -> serde_json::Value {
        self.sandbox.device_snapshot()
    }

    fn set_screen_brightness(&mut self, value: f64) -> Result<(), ProviderError> {
        self.sandbox.set_screen_brightness(value)
    }

    fn set_battery(&mut self, level: u8, charging: bool) -> Result<(), ProviderError> {
        self.sandbox.set_battery(level, charging)
    }

    fn permission_snapshot(&self) -> serde_json::Value {
        self.sandbox.permission_snapshot()
    }

    fn set_permission(&mut self, permission: &str, granted: bool) -> Result<(), ProviderError> {
        self.sandbox.set_permission(permission, granted)?;
        if permission == "location" && !granted {
            self.sandbox.set_location_updates(false);
        }
        Ok(())
    }

    fn location_updates_active(&self) -> bool {
        self.sandbox.location_updates_active()
    }

    fn clipboard_text(&self) -> String {
        self.sandbox.clipboard_text()
    }

    fn replace_clipboard(&mut self, text: String) -> Result<(), ProviderError> {
        self.sandbox.replace_clipboard(text)
    }

    fn start_call(
        &mut self,
        name: &str,
        payload: &Map<String, Value>,
        context: &ProviderContext,
    ) -> ProviderStart {
        if matches!(name, "wx.request" | "wx.uploadFile" | "wx.downloadFile") {
            if let Err(error) = validate_transfer(name, payload, &self.sandbox) {
                return ProviderStart::Ready(Err(error));
            }
            ProviderStart::Pending
        } else if matches!(
            name,
            "wx.connectSocket" | "wx.socketTask.send" | "wx.socketTask.close"
        ) {
            if let Err(error) = validate_socket(name, payload) {
                return ProviderStart::Ready(Err(error));
            }
            ProviderStart::Pending
        } else if matches!(name, "wx.chooseImage" | "wx.chooseMedia") {
            if let Err(error) = self.require_permission("camera") {
                return ProviderStart::Ready(Err(error));
            }
            if let Err(error) = crate::dev_media::validate_media_picker(name, payload) {
                return ProviderStart::Ready(Err(error));
            }
            ProviderStart::Pending
        } else if name == "wx.scanCode" {
            if let Err(error) = self.require_permission("camera") {
                return ProviderStart::Ready(Err(error));
            }
            if let Err(error) = crate::dev_scan::validate_scan_code(payload) {
                return ProviderStart::Ready(Err(error));
            }
            ProviderStart::Pending
        } else if matches!(name, "wx.getLocation" | "wx.getFuzzyLocation") {
            if let Err(error) = self.require_permission("location") {
                return ProviderStart::Ready(Err(error));
            }
            if name == "wx.getFuzzyLocation" {
                return ProviderStart::Ready(crate::dev_location::fuzzy_location_result(
                    payload,
                    &self.location,
                ));
            }
            ProviderStart::Ready(crate::dev_location::location_result(
                payload,
                &self.location,
            ))
        } else if name == "wx.chooseLocation" {
            if let Err(error) = self.require_permission("location") {
                return ProviderStart::Ready(Err(error));
            }
            if let Err(error) = crate::dev_choose_location::validate_choose_location(payload) {
                return ProviderStart::Ready(Err(error));
            }
            ProviderStart::Pending
        } else if name == "wx.openLocation" {
            if let Err(error) = self.require_permission("location") {
                return ProviderStart::Ready(Err(error));
            }
            ProviderStart::Ready(crate::dev_choose_location::open_location_result(
                payload,
                &self.opened_location,
            ))
        } else if matches!(name, "wx.startLocationUpdate" | "wx.stopLocationUpdate") {
            if name == "wx.startLocationUpdate" {
                if let Err(error) = self.require_permission("location") {
                    return ProviderStart::Ready(Err(error));
                }
            }
            ProviderStart::Ready(crate::dev_location::location_update_result(
                name,
                payload,
                &mut self.sandbox,
            ))
        } else {
            let result = self.sandbox.start_call(name, payload, context);
            if matches!(result, ProviderStart::Ready(Ok(_))) {
                self.record_last_share(name);
            }
            result
        }
    }

    fn call(
        &mut self,
        name: &str,
        payload: &Map<String, Value>,
        context: &ProviderContext,
    ) -> Result<Value, ProviderError> {
        let result = self.sandbox.call(name, payload, context);
        if result.is_ok() {
            self.record_last_share(name);
        }
        result
    }
}

pub struct Completion {
    pub call_id: String,
    pub result: Result<Value, ProviderError>,
}

enum Command {
    Start {
        call_id: String,
        payload: Value,
        deadline_ns: Option<u64>,
        file: Option<Vec<u8>>,
    },
}

struct Job {
    abort: Option<tokio::task::AbortHandle>,
    cancelled: bool,
    result: Option<Result<Value, ProviderError>>,
}

struct Shared {
    accepting: bool,
    jobs: BTreeMap<String, Job>,
}

struct HttpService {
    sender: Option<tokio::sync::mpsc::Sender<Command>>,
    shared: Arc<Mutex<Shared>>,
    worker: Option<thread::JoinHandle<()>>,
}

impl HttpService {
    fn new() -> Result<Self, String> {
        let (sender, mut incoming) = tokio::sync::mpsc::channel(128);
        let shared = Arc::new(Mutex::new(Shared {
            accepting: true,
            jobs: BTreeMap::new(),
        }));
        let pending = shared.clone();
        let (ready, ready_result) = mpsc::sync_channel(1);
        let worker = thread::Builder::new()
            .name("weapp-simulator-http".into())
            .spawn(move || {
                let setup = (|| {
                    let runtime = tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .build()?;
                    let builder = Client::builder()
                        .redirect(reqwest::redirect::Policy::limited(10))
                        .connect_timeout(Duration::from_secs(15));
                    // Tests talk to a loopback server and must not inherit a
                    // development proxy that rewrites those connections.
                    #[cfg(test)]
                    let builder = builder.no_proxy();
                    let client = builder.build().map_err(std::io::Error::other)?;
                    Ok::<_, std::io::Error>((runtime, client))
                })();
                let (runtime, client) = match setup {
                    Ok(value) => {
                        let _ = ready.send(Ok(()));
                        value
                    }
                    Err(error) => {
                        let _ = ready.send(Err(error.to_string()));
                        return;
                    }
                };
                runtime.block_on(async move {
                    let mut tasks = tokio::task::JoinSet::new();
                    let mut task_calls = BTreeMap::new();
                    loop {
                        tokio::select! {
                            command = incoming.recv() => {
                                let Some(Command::Start {
                                    call_id,
                                    payload,
                                    deadline_ns,
                                    file,
                                }) = command
                                else {
                                    break;
                                };
                                let mut state = pending.lock().unwrap_or_else(|p| p.into_inner());
                                if !state.accepting || state.jobs.get(&call_id).is_none_or(|job| job.cancelled) {
                                    state.jobs.remove(&call_id);
                                    continue;
                                }
                                let client = client.clone();
                                let task = tasks.spawn(async move {
                                    dispatch_http(&client, payload, deadline_ns, file).await
                                });
                                task_calls.insert(task.id(), call_id.clone());
                                if let Some(job) = state.jobs.get_mut(&call_id) {
                                    job.abort = Some(task);
                                }
                            }
                            completed = tasks.join_next_with_id(), if !tasks.is_empty() => {
                                let Some(completed) = completed else { continue };
                                let task_id = match &completed {
                                    Ok((id, _)) => *id,
                                    Err(error) => error.id(),
                                };
                                let Some(call_id) = task_calls.remove(&task_id) else { continue };
                                let mut state = pending.lock().unwrap_or_else(|p| p.into_inner());
                                if let Some(job) = state.jobs.get_mut(&call_id) {
                                    if job.cancelled {
                                        state.jobs.remove(&call_id);
                                    } else {
                                        job.abort = None;
                                        job.result = Some(match completed {
                                            Ok((_, result)) => result,
                                            Err(error) => Err(ProviderError::invalid(format!("HTTP worker failed: {error}"))),
                                        });
                                    }
                                }
                            }
                        }
                    }
                    tasks.abort_all();
                    while tasks.join_next().await.is_some() {}
                    pending.lock().unwrap_or_else(|p| p.into_inner()).jobs.clear();
                });
                drop(runtime);
            })
            .map_err(|error| error.to_string())?;
        ready_result.recv().map_err(|error| error.to_string())??;
        Ok(Self {
            sender: Some(sender),
            shared,
            worker: Some(worker),
        })
    }

    fn start(
        &self,
        call_id: String,
        payload: Value,
        deadline_ns: Option<u64>,
        file: Option<Vec<u8>>,
    ) -> Result<(), ProviderError> {
        if serde_json::to_vec(&payload)
            .map_err(|error| ProviderError::invalid(error.to_string()))?
            .len()
            > MAX_BODY
        {
            return Err(ProviderError::invalid("HTTP request payload exceeds 8 MiB"));
        }
        if file.as_ref().is_some_and(|bytes| bytes.len() > MAX_BODY) {
            return Err(ProviderError::invalid("upload body exceeds 8 MiB"));
        }
        let mut state = self
            .shared
            .lock()
            .map_err(|error| ProviderError::invalid(error.to_string()))?;
        let sender = self
            .sender
            .as_ref()
            .filter(|_| state.accepting)
            .ok_or_else(|| ProviderError::invalid("HTTP worker closed"))?;
        if state.jobs.len() >= MAX_JOBS {
            return Err(ProviderError::invalid("HTTP queue is full"));
        }
        if state.jobs.contains_key(&call_id) {
            return Err(ProviderError::invalid("duplicate HTTP call id"));
        }
        state.jobs.insert(
            call_id.clone(),
            Job {
                abort: None,
                cancelled: false,
                result: None,
            },
        );
        if let Err(error) = sender.try_send(Command::Start {
            call_id: call_id.clone(),
            payload,
            deadline_ns,
            file,
        }) {
            state.jobs.remove(&call_id);
            return Err(ProviderError::invalid(error.to_string()));
        }
        Ok(())
    }

    fn cancel(&self, call_id: &str) {
        let mut state = self.shared.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(job) = state.jobs.get_mut(call_id) {
            job.cancelled = true;
            if let Some(task) = &job.abort {
                task.abort();
            } else if job.result.is_some() {
                state.jobs.remove(call_id);
            }
        }
    }

    fn cancel_all(&self) {
        let ids: Vec<_> = self
            .shared
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .jobs
            .keys()
            .cloned()
            .collect();
        for id in ids {
            self.cancel(&id);
        }
    }

    fn take_results(&self) -> Vec<Completion> {
        let mut state = self.shared.lock().unwrap_or_else(|p| p.into_inner());
        let ids: Vec<_> = state
            .jobs
            .iter()
            .filter(|(_, job)| !job.cancelled && job.result.is_some())
            .map(|(id, _)| id.clone())
            .collect();
        ids.into_iter()
            .map(|call_id| Completion {
                result: state.jobs.remove(&call_id).unwrap().result.unwrap(),
                call_id,
            })
            .collect()
    }
}

impl Drop for HttpService {
    fn drop(&mut self) {
        let mut state = self.shared.lock().unwrap_or_else(|p| p.into_inner());
        state.accepting = false;
        for job in state.jobs.values_mut() {
            job.cancelled = true;
            if let Some(task) = &job.abort {
                task.abort();
            }
        }
        self.sender.take();
        let _ = self.worker.take();
    }
}

pub struct DevNetworkRuntime {
    http: HttpService,
    sockets: SocketService,
    entries: Vec<Value>,
    started_at: BTreeMap<String, u64>,
}

impl std::fmt::Debug for DevNetworkRuntime {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DevNetworkRuntime")
            .field("entries", &self.entries.len())
            .finish()
    }
}

impl DevNetworkRuntime {
    pub fn new() -> Result<Self, String> {
        Ok(Self {
            http: HttpService::new()?,
            sockets: SocketService::new()?,
            entries: Vec::new(),
            started_at: BTreeMap::new(),
        })
    }

    pub fn entries(&self) -> &[Value] {
        &self.entries
    }

    pub fn start(
        &mut self,
        call_id: String,
        payload: Value,
        deadline_ns: Option<u64>,
    ) -> Result<(), ProviderError> {
        let started = unix_now_ns();
        self.record_start(&call_id, &payload, started);
        match self.http.start(call_id.clone(), payload, deadline_ns, None) {
            Ok(()) => {
                self.started_at.insert(call_id, started);
                Ok(())
            }
            Err(error) => {
                self.record_finish(&call_id, None, Some(&error));
                Err(error)
            }
        }
    }

    pub fn cancel(&mut self, call_id: &str) {
        self.http.cancel(call_id);
        self.record_finish(
            call_id,
            None,
            Some(&ProviderError::cancelled("request:fail abort")),
        );
    }

    pub fn cancel_all(&mut self) {
        let ids: Vec<_> = self.started_at.keys().cloned().collect();
        self.http.cancel_all();
        for id in ids {
            self.record_finish(
                &id,
                None,
                Some(&ProviderError::cancelled("request:fail abort")),
            );
        }
    }

    pub fn take_results(&mut self) -> Vec<Completion> {
        let results = self.http.take_results();
        for completion in &results {
            match &completion.result {
                Ok(value) => self.record_finish(&completion.call_id, Some(value), None),
                Err(error) => self.record_finish(&completion.call_id, None, Some(error)),
            }
        }
        results
    }

    pub fn start_upload(
        &mut self,
        call_id: String,
        mut payload: Value,
        deadline_ns: Option<u64>,
        file: Vec<u8>,
    ) -> Result<(), ProviderError> {
        if let Some(object) = payload.as_object_mut() {
            object.insert("api".into(), json!("wx.uploadFile"));
            object.insert("method".into(), json!("POST"));
        }
        let started = unix_now_ns();
        self.record_start(&call_id, &payload, started);
        match self
            .http
            .start(call_id.clone(), payload, deadline_ns, Some(file))
        {
            Ok(()) => {
                self.started_at.insert(call_id, started);
                Ok(())
            }
            Err(error) => {
                self.record_finish(&call_id, None, Some(&error));
                Err(error)
            }
        }
    }

    pub fn start_download(
        &mut self,
        call_id: String,
        mut payload: Value,
        deadline_ns: Option<u64>,
    ) -> Result<(), ProviderError> {
        if let Some(object) = payload.as_object_mut() {
            object.insert("api".into(), json!("wx.downloadFile"));
            object.entry("method").or_insert_with(|| json!("GET"));
        }
        self.start(call_id, payload, deadline_ns)
    }

    pub fn start_socket_connect(
        &mut self,
        call_id: String,
        mut payload: Value,
        deadline_ns: Option<u64>,
    ) -> Result<(), ProviderError> {
        if let Some(object) = payload.as_object_mut() {
            object.insert("method".into(), json!("WS"));
        }
        let started = unix_now_ns();
        self.record_start(&call_id, &payload, started);
        match self.sockets.connect(call_id.clone(), &payload, deadline_ns) {
            Ok(_) => {
                self.started_at.insert(call_id, started);
                Ok(())
            }
            Err(error) => {
                self.record_finish(&call_id, None, Some(&error));
                Err(error)
            }
        }
    }

    pub fn start_socket_send(
        &mut self,
        call_id: String,
        payload: Value,
    ) -> Result<(), ProviderError> {
        self.sockets.send_message(call_id, &payload)
    }

    pub fn start_socket_close(
        &mut self,
        call_id: String,
        payload: Value,
    ) -> Result<(), ProviderError> {
        self.sockets.close(call_id, &payload)
    }

    pub fn take_socket_notices(&mut self) -> Vec<SocketNotice> {
        let notices = self.sockets.take_notices();
        for notice in &notices {
            match notice {
                SocketNotice::Completion {
                    call_id, result, ..
                } => match result {
                    Ok(value) => self.record_socket_finish(call_id, Some(value), None),
                    Err(error) => self.record_socket_finish(call_id, None, Some(error)),
                },
                SocketNotice::Event {
                    kind, value, url, ..
                } => self.record_socket_event(kind, value, url),
            }
        }
        notices
    }

    fn record_socket_finish(
        &mut self,
        call_id: &str,
        response: Option<&Value>,
        error: Option<&ProviderError>,
    ) {
        if self
            .entries
            .iter()
            .rev()
            .any(|entry| entry.get("id").and_then(Value::as_str) == Some(call_id))
        {
            self.record_finish(call_id, response, error);
            if let Some(entry) = self
                .entries
                .iter_mut()
                .rev()
                .find(|entry| entry.get("id").and_then(Value::as_str) == Some(call_id))
            {
                if let Some(response) = response {
                    if let Some(state) = response.get("readyState").and_then(Value::as_str) {
                        entry["state"] = json!(state.to_ascii_lowercase());
                        entry["response"] = json!(state);
                    }
                }
            }
        }
    }

    fn record_socket_event(&mut self, kind: &str, value: &Value, url: &str) {
        let response = value
            .get("data")
            .or_else(|| value.get("reason"))
            .or_else(|| value.get("errMsg"))
            .cloned()
            .unwrap_or(Value::Null);
        self.entries.push(json!({
            "id": format!("socket-{kind}"),
            "method": "WS",
            "url": url,
            "state": kind,
            "response": preview_value(&response),
            "error": value.get("errMsg").cloned().unwrap_or(Value::Null),
            "startedAtNs": unix_now_ns().to_string(),
        }));
        if self.entries.len() > MAX_LOG {
            let drain = self.entries.len() - MAX_LOG;
            self.entries.drain(..drain);
        }
    }

    fn record_start(&mut self, call_id: &str, payload: &Value, started_at: u64) {
        let method = payload
            .get("method")
            .and_then(Value::as_str)
            .unwrap_or("GET")
            .trim();
        let method = if method.is_empty() {
            "GET".to_owned()
        } else {
            method.to_ascii_uppercase()
        };
        self.entries.push(json!({
            "id": call_id,
            "method": method,
            "url": payload.get("url").and_then(Value::as_str).unwrap_or(""),
            "state": "pending",
            "startedAtNs": started_at.to_string(),
            "requestHeaders": redact_headers(payload.get("header")),
            "requestBody": preview_value(payload.get("data").unwrap_or(&Value::Null)),
        }));
        if self.entries.len() > MAX_LOG {
            let drain = self.entries.len() - MAX_LOG;
            self.entries.drain(..drain);
        }
    }

    fn record_finish(
        &mut self,
        call_id: &str,
        response: Option<&Value>,
        error: Option<&ProviderError>,
    ) {
        let duration_ms = self
            .started_at
            .remove(call_id)
            .map(|started| unix_now_ns().saturating_sub(started) / 1_000_000);
        let Some(entry) = self
            .entries
            .iter_mut()
            .rev()
            .find(|entry| entry.get("id").and_then(Value::as_str) == Some(call_id))
        else {
            return;
        };
        if entry.get("state").and_then(Value::as_str) != Some("pending") {
            return;
        }
        let object = entry
            .as_object_mut()
            .expect("network log entries are objects");
        if let Some(duration_ms) = duration_ms {
            object.insert("durationMs".into(), json!(duration_ms));
        }
        if let Some(response) = response {
            let mut preview = response.clone();
            if let Some(object) = preview.as_object_mut() {
                object.remove("body");
            }
            object.insert("state".into(), json!("completed"));
            object.insert(
                "statusCode".into(),
                preview.get("statusCode").cloned().unwrap_or(Value::Null),
            );
            object.insert(
                "response".into(),
                preview_value(
                    preview
                        .get("data")
                        .or_else(|| preview.get("tempFilePath"))
                        .unwrap_or(&Value::Null),
                ),
            );
            object.insert(
                "responseHeaders".into(),
                redact_headers(preview.get("header")),
            );
        } else if let Some(error) = error {
            object.insert(
                "state".into(),
                json!(if error.code == ProviderErrorCode::Cancelled {
                    "cancelled"
                } else {
                    "failed"
                }),
            );
            object.insert("error".into(), json!(error.message));
        }
    }
}

fn preview_value(value: &Value) -> Value {
    let encoded = value.to_string();
    if encoded.len() <= 2048 {
        value.clone()
    } else {
        json!(format!("{}…", &encoded[..2048]))
    }
}

pub(super) fn response_header_map(headers: &HeaderMap) -> Map<String, Value> {
    let mut collected = Map::new();
    for (name, value) in headers {
        let text = value.to_str().unwrap_or_default();
        collected
            .entry(name.as_str())
            .and_modify(|current| {
                *current = json!(format!(
                    "{}, {}",
                    current.as_str().unwrap_or_default(),
                    text
                ))
            })
            .or_insert(json!(text));
    }
    collected
}

fn redact_headers(value: Option<&Value>) -> Value {
    let Some(object) = value.and_then(Value::as_object) else {
        return json!({});
    };
    let mut headers = Map::new();
    for (name, value) in object {
        let secret = matches!(
            name.to_ascii_lowercase().as_str(),
            "authorization" | "cookie" | "set-cookie" | "proxy-authorization" | "x-api-key"
        );
        headers.insert(
            name.clone(),
            if secret {
                json!("***")
            } else {
                preview_value(value)
            },
        );
    }
    Value::Object(headers)
}

pub(super) fn unix_now_ns() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos()
        .min(u128::from(u64::MAX)) as u64
}

pub(super) fn network_error(error: reqwest::Error) -> ProviderError {
    if error.is_timeout() {
        ProviderError::timeout(error.to_string())
    } else {
        ProviderError {
            code: ProviderErrorCode::InvalidRequest,
            message: format!("request failed: {error}"),
            retryable: error.is_connect(),
        }
    }
}

pub(super) async fn request(
    client: &Client,
    payload: Value,
    deadline_ns: Option<u64>,
) -> Result<Value, ProviderError> {
    let body = payload
        .as_object()
        .ok_or_else(|| ProviderError::invalid("request payload must be an object"))?;
    let binary = match body
        .get("responseType")
        .and_then(Value::as_str)
        .unwrap_or("text")
    {
        "arraybuffer" => true,
        "text" => false,
        _ => {
            return Err(ProviderError::invalid(
                "responseType must be text or arraybuffer",
            ))
        }
    };
    let json_response = match body
        .get("dataType")
        .and_then(Value::as_str)
        .unwrap_or("json")
    {
        "json" => true,
        "text" => false,
        _ => return Err(ProviderError::invalid("dataType must be json or text")),
    };
    let url = body
        .get("url")
        .and_then(Value::as_str)
        .ok_or_else(|| ProviderError::invalid("request requires url"))?;
    let url = Url::parse(url).map_err(|error| ProviderError::invalid(error.to_string()))?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(ProviderError::invalid(
            "request supports HTTP(S) URLs without embedded credentials",
        ));
    }
    let timeout_ms = body
        .get("timeout")
        .and_then(Value::as_u64)
        .unwrap_or(60_000);
    if timeout_ms == 0 {
        return Err(ProviderError::invalid("request timeout must be positive"));
    }
    let mut timeout = Duration::from_millis(timeout_ms);
    if let Some(deadline) = deadline_ns {
        let remaining = deadline
            .checked_sub(unix_now_ns())
            .ok_or_else(|| ProviderError::timeout("request deadline expired"))?;
        timeout = timeout.min(Duration::from_nanos(remaining));
    }
    let method = body
        .get("method")
        .and_then(Value::as_str)
        .unwrap_or("GET")
        .to_ascii_uppercase();
    let method = Method::from_bytes(method.as_bytes())
        .map_err(|error| ProviderError::invalid(error.to_string()))?;
    let mut headers = HeaderMap::new();
    if let Some(value) = body.get("header") {
        let values = value
            .as_object()
            .ok_or_else(|| ProviderError::invalid("header must be an object"))?;
        for (name, value) in values {
            let value = value
                .as_str()
                .ok_or_else(|| ProviderError::invalid("header values must be strings"))?;
            headers.insert(
                HeaderName::from_bytes(name.as_bytes())
                    .map_err(|error| ProviderError::invalid(error.to_string()))?,
                HeaderValue::from_str(value)
                    .map_err(|error| ProviderError::invalid(error.to_string()))?,
            );
        }
    }
    let form = headers
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.starts_with("application/x-www-form-urlencoded"));
    let has_content_type = headers.contains_key(CONTENT_TYPE);
    let mut request = client
        .request(method.clone(), url)
        .headers(headers)
        .timeout(timeout);
    if let Some(data) = body.get("data") {
        if body.get("dataEncoding").and_then(Value::as_str) == Some("bytes") {
            let bytes = data
                .as_array()
                .ok_or_else(|| ProviderError::invalid("binary request data must be a byte array"))?
                .iter()
                .map(|value| {
                    value
                        .as_u64()
                        .filter(|value| *value <= 255)
                        .map(|value| value as u8)
                        .ok_or_else(|| ProviderError::invalid("invalid request byte"))
                })
                .collect::<Result<Vec<_>, _>>()?;
            if bytes.len() > MAX_BODY {
                return Err(ProviderError::invalid("request body exceeds 8 MiB"));
            }
            request = request.body(bytes);
        } else if (method == Method::GET || method == Method::HEAD || form) && data.is_object() {
            let fields: BTreeMap<String, String> = data
                .as_object()
                .unwrap()
                .iter()
                .map(|(key, value)| {
                    (
                        key.clone(),
                        match value {
                            Value::String(text) => text.clone(),
                            _ => value.to_string(),
                        },
                    )
                })
                .collect();
            request = if method == Method::GET || method == Method::HEAD {
                request.query(&fields)
            } else {
                request.form(&fields)
            };
        } else if let Some(text) = data.as_str() {
            if text.len() > MAX_BODY {
                return Err(ProviderError::invalid("request body exceeds 8 MiB"));
            }
            request = request.body(text.to_owned());
        } else if !data.is_null() {
            let bytes = serde_json::to_vec(data)
                .map_err(|error| ProviderError::invalid(error.to_string()))?;
            if bytes.len() > MAX_BODY {
                return Err(ProviderError::invalid("request body exceeds 8 MiB"));
            }
            if !has_content_type {
                request = request.header(CONTENT_TYPE, "application/json");
            }
            request = request.body(bytes);
        }
    }
    let mut response = request.send().await.map_err(network_error)?;
    if response
        .content_length()
        .is_some_and(|length| length > MAX_BODY as u64)
    {
        return Err(ProviderError::invalid("response body exceeds 8 MiB"));
    }
    let status = response.status().as_u16();
    let headers = response_header_map(response.headers());
    let cookies: Vec<String> = response
        .headers()
        .get_all(SET_COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok().map(str::to_owned))
        .collect();
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(network_error)? {
        if bytes.len().saturating_add(chunk.len()) > MAX_BODY {
            return Err(ProviderError::invalid("response body exceeds 8 MiB"));
        }
        bytes.extend_from_slice(&chunk);
    }
    let data = if binary {
        json!(bytes)
    } else {
        let text = String::from_utf8_lossy(&bytes).into_owned();
        if json_response {
            serde_json::from_str(&text).unwrap_or(json!(text))
        } else {
            json!(text)
        }
    };
    let mut result = json!({
        "statusCode": status,
        "header": headers,
        "cookies": cookies,
        "data": data,
        "errMsg": "request:ok"
    });
    if binary {
        result["dataEncoding"] = json!("bytes");
    }
    Ok(result)
}
