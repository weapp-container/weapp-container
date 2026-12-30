//! Real WebSocket transport for development sessions.

use crate::dev_network::unix_now_ns;
use container_runtime::{ProviderError, ProviderErrorCode};
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Map, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{mpsc, Arc, Mutex},
    thread,
    time::Duration,
};
use tokio_tungstenite::{
    connect_async,
    tungstenite::{
        protocol::{frame::coding::CloseCode, CloseFrame},
        ClientRequestBuilder, Message,
    },
};

const MAX_SOCKETS: usize = 8;
const MAX_MESSAGE: usize = 1024 * 1024;

pub(crate) enum SocketNotice {
    Completion {
        call_id: String,
        socket_id: String,
        result: Result<Value, ProviderError>,
    },
    Event {
        socket_id: String,
        kind: &'static str,
        value: Value,
        url: String,
    },
}

enum SocketCommand {
    Connect {
        call_id: String,
        socket_id: String,
        url: String,
        protocols: Vec<String>,
        timeout: Duration,
    },
    Send {
        call_id: String,
        socket_id: String,
        data: Value,
    },
    Close {
        call_id: String,
        socket_id: String,
        code: u16,
        reason: String,
    },
}

enum SocketWrite {
    Message(Message),
    Close { code: u16, reason: String },
}

struct Shared {
    accepting: bool,
    notices: Vec<SocketNotice>,
    live: BTreeMap<String, tokio::sync::mpsc::UnboundedSender<SocketWrite>>,
}

pub(crate) struct SocketService {
    sender: Option<tokio::sync::mpsc::Sender<SocketCommand>>,
    shared: Arc<Mutex<Shared>>,
    known: BTreeSet<String>,
    next_id: u64,
    worker: Option<thread::JoinHandle<()>>,
}

impl SocketService {
    pub(crate) fn new() -> Result<Self, String> {
        let (sender, mut incoming) = tokio::sync::mpsc::channel(64);
        let shared = Arc::new(Mutex::new(Shared {
            accepting: true,
            notices: Vec::new(),
            live: BTreeMap::new(),
        }));
        let pending = shared.clone();
        let (ready, ready_result) = mpsc::sync_channel(1);
        let worker = thread::Builder::new()
            .name("weapp-simulator-socket".into())
            .spawn(move || {
                let setup = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build();
                let runtime = match setup {
                    Ok(runtime) => {
                        let _ = ready.send(Ok(()));
                        runtime
                    }
                    Err(error) => {
                        let _ = ready.send(Err(error.to_string()));
                        return;
                    }
                };
                runtime.block_on(async move {
                    let mut tasks = tokio::task::JoinSet::new();
                    loop {
                        tokio::select! {
                            command = incoming.recv() => {
                                let Some(command) = command else { break };
                                let pending = pending.clone();
                                tasks.spawn(async move { run_command(command, pending).await });
                            }
                            _ = tasks.join_next(), if !tasks.is_empty() => {}
                        }
                    }
                    tasks.abort_all();
                    while tasks.join_next().await.is_some() {}
                });
                drop(runtime);
            })
            .map_err(|error| error.to_string())?;
        ready_result.recv().map_err(|error| error.to_string())??;
        Ok(Self {
            sender: Some(sender),
            shared,
            known: BTreeSet::new(),
            next_id: 0,
            worker: Some(worker),
        })
    }

    pub(crate) fn connect(
        &mut self,
        call_id: String,
        payload: &Value,
        deadline_ns: Option<u64>,
    ) -> Result<String, ProviderError> {
        if self.known.len() >= MAX_SOCKETS {
            return Err(ProviderError::invalid("socket limit reached"));
        }
        let body = payload
            .as_object()
            .ok_or_else(|| ProviderError::invalid("socket payload must be an object"))?;
        let url = socket_url(body)?;
        let protocols = socket_protocols(body)?;
        let timeout = socket_timeout(body, deadline_ns)?;
        self.next_id = self.next_id.saturating_add(1);
        let socket_id = format!("socket-{}", self.next_id);
        self.known.insert(socket_id.clone());
        if let Err(error) = self.send(SocketCommand::Connect {
            call_id,
            socket_id: socket_id.clone(),
            url,
            protocols,
            timeout,
        }) {
            self.known.remove(&socket_id);
            return Err(error);
        }
        Ok(socket_id)
    }

    pub(crate) fn send_message(
        &mut self,
        call_id: String,
        payload: &Value,
    ) -> Result<(), ProviderError> {
        let body = payload
            .as_object()
            .ok_or_else(|| ProviderError::invalid("socket payload must be an object"))?;
        let socket_id = socket_id(body)?;
        let data = body
            .get("data")
            .cloned()
            .ok_or_else(|| ProviderError::invalid("wx.socketTask.send requires data"))?;
        if data.is_null() {
            return Err(ProviderError::invalid(
                "wx.socketTask.send data cannot be null",
            ));
        }
        if !self.known.contains(&socket_id) {
            return Err(ProviderError::invalid(format!(
                "wx.socketTask.send: socket {socket_id} does not exist"
            )));
        }
        self.send(SocketCommand::Send {
            call_id,
            socket_id,
            data,
        })
    }

    pub(crate) fn close(&mut self, call_id: String, payload: &Value) -> Result<(), ProviderError> {
        let body = payload
            .as_object()
            .ok_or_else(|| ProviderError::invalid("socket payload must be an object"))?;
        let socket_id = socket_id(body)?;
        let code = body.get("code").and_then(Value::as_u64).unwrap_or(1000);
        if !(1000..=4999).contains(&code) {
            return Err(ProviderError::invalid(
                "wx.socketTask.close code must be between 1000 and 4999",
            ));
        }
        let reason = body
            .get("reason")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        if !self.known.remove(&socket_id) {
            return Err(ProviderError::invalid(format!(
                "wx.socketTask.close: socket {socket_id} does not exist"
            )));
        }
        self.send(SocketCommand::Close {
            call_id,
            socket_id,
            code: code as u16,
            reason,
        })
    }

    pub(crate) fn take_notices(&mut self) -> Vec<SocketNotice> {
        let mut state = self.shared.lock().unwrap_or_else(|p| p.into_inner());
        let notices = std::mem::take(&mut state.notices);
        drop(state);
        for notice in &notices {
            match notice {
                SocketNotice::Completion {
                    socket_id,
                    result: Err(_),
                    ..
                } => {
                    self.known.remove(socket_id);
                }
                SocketNotice::Event {
                    socket_id, kind, ..
                } if *kind == "close" || *kind == "error" => {
                    self.known.remove(socket_id);
                }
                _ => {}
            }
        }
        notices
    }

    fn send(&self, command: SocketCommand) -> Result<(), ProviderError> {
        let state = self
            .shared
            .lock()
            .map_err(|error| ProviderError::invalid(error.to_string()))?;
        let sender = self
            .sender
            .as_ref()
            .filter(|_| state.accepting)
            .ok_or_else(|| ProviderError::invalid("socket worker closed"))?;
        sender
            .try_send(command)
            .map_err(|error| ProviderError::invalid(error.to_string()))
    }
}

impl Drop for SocketService {
    fn drop(&mut self) {
        self.shared
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .accepting = false;
        self.sender.take();
        let _ = self.worker.take();
    }
}

pub(crate) fn validate_socket(
    name: &str,
    payload: &Map<String, Value>,
) -> Result<(), ProviderError> {
    if name == "wx.connectSocket" {
        socket_url(payload)?;
        socket_protocols(payload)?;
        return Ok(());
    }
    socket_id(payload)?;
    if name == "wx.socketTask.send" {
        let data = payload
            .get("data")
            .ok_or_else(|| ProviderError::invalid("wx.socketTask.send requires data"))?;
        if data.is_null() {
            return Err(ProviderError::invalid(
                "wx.socketTask.send data cannot be null",
            ));
        }
    }
    if name == "wx.socketTask.close" {
        let code = payload.get("code").and_then(Value::as_u64).unwrap_or(1000);
        if !(1000..=4999).contains(&code) {
            return Err(ProviderError::invalid(
                "wx.socketTask.close code must be between 1000 and 4999",
            ));
        }
    }
    Ok(())
}

async fn run_command(command: SocketCommand, shared: Arc<Mutex<Shared>>) {
    match command {
        SocketCommand::Connect {
            call_id,
            socket_id,
            url,
            protocols,
            timeout,
        } => connect_socket(call_id, socket_id, url, protocols, timeout, shared).await,
        SocketCommand::Send {
            call_id,
            socket_id,
            data,
        } => {
            let result = send_socket(&shared, &socket_id, data);
            push(
                &shared,
                SocketNotice::Completion {
                    call_id,
                    socket_id,
                    result,
                },
            );
        }
        SocketCommand::Close {
            call_id,
            socket_id,
            code,
            reason,
        } => {
            let result = close_socket(&shared, &socket_id, code, &reason);
            push(
                &shared,
                SocketNotice::Completion {
                    call_id,
                    socket_id,
                    result,
                },
            );
        }
    }
}

async fn connect_socket(
    call_id: String,
    socket_id: String,
    url: String,
    protocols: Vec<String>,
    timeout: Duration,
    shared: Arc<Mutex<Shared>>,
) {
    let connected = tokio::time::timeout(timeout, open_socket(&url, &protocols)).await;
    let socket = match connected {
        Ok(Ok(socket)) => socket,
        Ok(Err(error)) => {
            push(
                &shared,
                SocketNotice::Completion {
                    call_id,
                    socket_id,
                    result: Err(socket_error(error)),
                },
            );
            return;
        }
        Err(_) => {
            push(
                &shared,
                SocketNotice::Completion {
                    call_id,
                    socket_id,
                    result: Err(ProviderError::timeout("connectSocket:fail timeout")),
                },
            );
            return;
        }
    };
    let (writes, mut inbox) = tokio::sync::mpsc::unbounded_channel();
    shared
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .live
        .insert(socket_id.clone(), writes);
    push(
        &shared,
        SocketNotice::Completion {
            call_id,
            socket_id: socket_id.clone(),
            result: Ok(json!({
                "socketId": socket_id,
                "readyState": "OPEN",
                "errMsg": "connectSocket:ok",
            })),
        },
    );
    let (mut writer, mut reader) = socket.split();
    loop {
        tokio::select! {
            incoming = reader.next() => {
                match incoming {
                    Some(Ok(Message::Text(text))) => {
                        let data = text.as_str().to_owned();
                        if data.len() > MAX_MESSAGE {
                            push_event(&shared, &socket_id, "error", json!({"errMsg": "socket message exceeds 1 MiB"}), &url);
                            break;
                        }
                        push_event(&shared, &socket_id, "message", json!({"data": data}), &url);
                    }
                    Some(Ok(Message::Binary(bytes))) => {
                        if bytes.len() > MAX_MESSAGE {
                            push_event(&shared, &socket_id, "error", json!({"errMsg": "socket message exceeds 1 MiB"}), &url);
                            break;
                        }
                        push_event(&shared, &socket_id, "message", json!({"data": bytes.to_vec()}), &url);
                    }
                    Some(Ok(Message::Close(frame))) => {
                        let (code, reason) = close_parts(frame);
                        push_event(&shared, &socket_id, "close", json!({"code": code, "reason": reason}), &url);
                        break;
                    }
                    Some(Ok(Message::Ping(_) | Message::Pong(_) | Message::Frame(_))) => {}
                    Some(Err(error)) => {
                        push_event(
                            &shared,
                            &socket_id,
                            "error",
                            json!({"errMsg": format!("connectSocket:fail {error}")}),
                            &url,
                        );
                        break;
                    }
                    None => {
                        push_event(&shared, &socket_id, "close", json!({"code": 1006, "reason": ""}), &url);
                        break;
                    }
                }
            }
            command = inbox.recv() => {
                match command {
                    Some(SocketWrite::Message(message)) => {
                        if writer.send(message).await.is_err() {
                            break;
                        }
                    }
                    Some(SocketWrite::Close { code, reason }) => {
                        let frame = CloseFrame {
                            code: CloseCode::from(code),
                            reason: reason.into(),
                        };
                        let _ = writer.send(Message::Close(Some(frame))).await;
                        break;
                    }
                    None => break,
                }
            }
        }
    }
    shared
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .live
        .remove(&socket_id);
}

async fn open_socket(
    url: &str,
    protocols: &[String],
) -> Result<
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>,
    tokio_tungstenite::tungstenite::Error,
> {
    let uri = url.parse().map_err(|error: UriParseError| {
        tokio_tungstenite::tungstenite::Error::Url(
            tokio_tungstenite::tungstenite::error::UrlError::UnableToConnect(error.to_string()),
        )
    })?;
    let mut request = ClientRequestBuilder::new(uri);
    for protocol in protocols {
        request = request.with_sub_protocol(protocol.clone());
    }
    connect_async(request).await.map(|(socket, _)| socket)
}

type UriParseError = <tokio_tungstenite::tungstenite::http::Uri as std::str::FromStr>::Err;

fn send_socket(
    shared: &Mutex<Shared>,
    socket_id: &str,
    data: Value,
) -> Result<Value, ProviderError> {
    let message = socket_message(data)?;
    let sender = shared
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .live
        .get(socket_id)
        .cloned()
        .ok_or_else(|| {
            ProviderError::invalid(format!(
                "wx.socketTask.send: socket {socket_id} is not open"
            ))
        })?;
    sender
        .send(SocketWrite::Message(message))
        .map_err(|_| ProviderError::invalid("wx.socketTask.send: socket is not open"))?;
    Ok(json!({
        "socketId": socket_id,
        "errMsg": "sendSocketMessage:ok",
    }))
}

fn close_socket(
    shared: &Mutex<Shared>,
    socket_id: &str,
    code: u16,
    reason: &str,
) -> Result<Value, ProviderError> {
    let sender = shared
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .live
        .remove(socket_id)
        .ok_or_else(|| {
            ProviderError::invalid(format!(
                "wx.socketTask.close: socket {socket_id} is not open"
            ))
        })?;
    sender
        .send(SocketWrite::Close {
            code,
            reason: reason.to_owned(),
        })
        .map_err(|_| ProviderError::invalid("wx.socketTask.close: socket is not open"))?;
    Ok(json!({
        "socketId": socket_id,
        "code": code,
        "reason": reason,
        "readyState": "CLOSED",
        "errMsg": "closeSocket:ok",
    }))
}

fn socket_message(data: Value) -> Result<Message, ProviderError> {
    if let Some(text) = data.as_str() {
        if text.len() > MAX_MESSAGE {
            return Err(ProviderError::invalid("socket message exceeds 1 MiB"));
        }
        return Ok(Message::text(text.to_owned()));
    }
    let bytes = data
        .as_array()
        .ok_or_else(|| ProviderError::invalid("socket data must be a string or byte array"))?
        .iter()
        .map(|value| {
            value
                .as_u64()
                .filter(|byte| *byte <= 255)
                .map(|byte| byte as u8)
                .ok_or_else(|| ProviderError::invalid("invalid socket byte"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    if bytes.len() > MAX_MESSAGE {
        return Err(ProviderError::invalid("socket message exceeds 1 MiB"));
    }
    Ok(Message::binary(bytes))
}

fn socket_url(payload: &Map<String, Value>) -> Result<String, ProviderError> {
    let url = payload
        .get("url")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|url| !url.is_empty())
        .ok_or_else(|| ProviderError::invalid("wx.connectSocket requires url"))?;
    let parsed =
        reqwest::Url::parse(url).map_err(|error| ProviderError::invalid(error.to_string()))?;
    if !matches!(parsed.scheme(), "ws" | "wss")
        || !parsed.username().is_empty()
        || parsed.password().is_some()
    {
        return Err(ProviderError::invalid(
            "wx.connectSocket url must use ws:// or wss:// without embedded credentials",
        ));
    }
    Ok(url.to_owned())
}

fn socket_protocols(payload: &Map<String, Value>) -> Result<Vec<String>, ProviderError> {
    match payload.get("protocols") {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(values)) => values
            .iter()
            .map(|value| {
                value.as_str().map(str::to_owned).ok_or_else(|| {
                    ProviderError::invalid("wx.connectSocket protocols must contain strings")
                })
            })
            .collect(),
        Some(_) => Err(ProviderError::invalid(
            "wx.connectSocket protocols must be an array",
        )),
    }
}

fn socket_timeout(
    payload: &Map<String, Value>,
    deadline_ns: Option<u64>,
) -> Result<Duration, ProviderError> {
    let timeout_ms = payload
        .get("timeout")
        .and_then(Value::as_u64)
        .unwrap_or(60_000);
    if timeout_ms == 0 {
        return Err(ProviderError::invalid("socket timeout must be positive"));
    }
    let mut timeout = Duration::from_millis(timeout_ms);
    if let Some(deadline) = deadline_ns {
        let remaining = deadline
            .checked_sub(unix_now_ns())
            .ok_or_else(|| ProviderError::timeout("socket deadline expired"))?;
        timeout = timeout.min(Duration::from_nanos(remaining));
    }
    Ok(timeout)
}

fn socket_id(payload: &Map<String, Value>) -> Result<String, ProviderError> {
    payload
        .get("socketId")
        .or_else(|| payload.get("socket_id"))
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .map(str::to_owned)
        .ok_or_else(|| ProviderError::invalid("socket call requires socketId"))
}

fn close_parts(frame: Option<CloseFrame>) -> (u16, String) {
    match frame {
        Some(frame) => (u16::from(frame.code), frame.reason.as_str().to_owned()),
        None => (1005, String::new()),
    }
}

fn socket_error(error: tokio_tungstenite::tungstenite::Error) -> ProviderError {
    ProviderError {
        code: ProviderErrorCode::InvalidRequest,
        message: format!("connectSocket:fail {error}"),
        retryable: true,
    }
}

fn push(shared: &Mutex<Shared>, notice: SocketNotice) {
    shared
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .notices
        .push(notice);
}

fn push_event(
    shared: &Mutex<Shared>,
    socket_id: &str,
    kind: &'static str,
    value: Value,
    url: &str,
) {
    push(
        shared,
        SocketNotice::Event {
            socket_id: socket_id.to_owned(),
            kind,
            value,
            url: url.to_owned(),
        },
    );
}
