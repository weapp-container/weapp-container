//! Browser-backed developer wx calls. Input uses the same authenticated
//! preview/session fence as view geometry. No OS paths enter this protocol.
use super::*;
use container_bridge::EnvelopeKind;
use container_runtime::ProviderError;

const MAX_BYTES: usize = 16 * 1024 * 1024;
const CHUNK: usize = 192 * 1024;

#[derive(Debug, Default)]
pub(super) struct BrowserCalls {
    queued: VecDeque<(String, String, Value)>,
    live: BTreeMap<String, u64>,
    media: BTreeMap<String, MediaAccess>,
    viewer: Option<String>,
    audio: bool,
    stored_bytes: usize,
}
// A preview lease does not confer read access to unrelated virtual files.
// Only the call's own URLs may be loaded. One visible gallery can read its
// remaining items after the open callback has completed.
#[derive(Debug)]
struct MediaAccess {
    page: u64,
    paths: Vec<String>,
    write: bool,
}

impl BrowserCalls {
    pub(super) fn cancel(&mut self, id: &str) {
        self.live.remove(id);
        self.media.remove(id);
        self.queued.retain(|(call, _, _)| call != id);
    }

    fn admit_media(&mut self, id: &str, page: u64, method: &str, options: &Value) {
        let mut paths = Vec::new();
        let mut grant = |value: &Value| {
            if let Some(src) = value.as_str().filter(|s| s.len() <= 4112) {
                let raw = src.trim();
                let path = raw
                    .strip_prefix("url(")
                    .and_then(|s| s.strip_suffix(')'))
                    .map_or(raw, |s| s.trim().trim_matches(['\'', '"']));
                paths.push(path.to_owned());
            }
        };
        match method {
            "wx.innerAudioContext" => grant(&options["value"]),
            "wx.loadFontFace" => grant(&options["source"]),
            "wx.getImageInfo" | "wx.compressImage" | "wx.getVideoInfo" => grant(&options["src"]),
            "wx.preloadAssets" | "wx.previewImage" | "wx.previewMedia" => {
                let items = match method {
                    "wx.preloadAssets" => &options["data"],
                    "wx.previewImage" => &options["urls"],
                    _ => &options["sources"],
                };
                for item in items.as_array().into_iter().flatten().take(32) {
                    if item.is_string() {
                        grant(item);
                    } else {
                        grant(&item["src"]);
                        grant(&item["url"]);
                        grant(&item["poster"]);
                    }
                }
                if method != "wx.preloadAssets" {
                    if let Some(old) = self.viewer.replace(id.to_owned()) {
                        self.media.remove(&old);
                    }
                }
            }
            _ => return,
        }
        let write = matches!(method, "wx.compressImage" | "wx.getImageInfo");
        if write || !paths.is_empty() {
            self.media
                .insert(id.to_owned(), MediaAccess { page, paths, write });
        }
    }
}

impl Simulator {
    pub(super) fn queue_preview_wx(
        &mut self,
        id: String,
        method: String,
        options: Value,
        batch: &mut BridgeBatch,
    ) -> Result<(), SimulatorError> {
        let session = self.host.session_mut().ok_or(HostSessionError::NotLoaded)?;
        let page = session.app_service().pages().current().map(|p| p.id.0);
        if self.dev_wx.live.len() >= 64 || page.is_none() {
            let error = ProviderError::invalid(
                "browser call requires a live page and available queue capacity",
            );
            batch
                .messages
                .extend(session.complete_host_call(&id, Err(error))?.messages);
            return Ok(());
        }
        self.dev_wx
            .live
            .insert(id.clone(), page.expect("checked page"));
        self.dev_wx.queued.push_back((id, method, options));
        Ok(())
    }

    pub(super) fn flush_preview_wx(
        &mut self,
        batch: &mut BridgeBatch,
    ) -> Result<(), SimulatorError> {
        if self.dev_wx.live.is_empty() && self.dev_wx.media.is_empty() {
            return Ok(());
        }
        let session = self.host.session_mut().ok_or(HostSessionError::NotLoaded)?;
        let page = session.app_service().pages().current().map(|p| p.id.0);
        self.dev_wx
            .media
            .retain(|_, access| Some(access.page) == page);
        let retired: Vec<_> = self
            .dev_wx
            .live
            .iter()
            .filter(|(_, owner)| Some(**owner) != page)
            .map(|(id, _)| id.clone())
            .collect();
        for id in retired {
            self.dev_wx.cancel(&id);
            batch.messages.extend(
                session
                    .complete_host_call(&id, Err(ProviderError::cancelled("page retired")))?
                    .messages,
            );
        }
        let Some(geometry) = session.browser_geometry() else {
            return Ok(());
        };
        while let Some((id, name, options)) = self.dev_wx.queued.pop_front() {
            self.dev_wx
                .admit_media(&id, geometry.key.page_id, &name, &options);
            self.dev_wx.audio |= name == "wx.innerAudioContext";
            batch.messages.push(BridgeEnvelope::event(
                self.config.session_id.clone(),
                "view.wx.request",
                json!({
                    "callId":id,"key":geometry.key,"name":name,"options":options
                }),
            ));
        }
        Ok(())
    }

    pub(super) fn retire_preview_wx(
        &mut self,
        batch: &mut BridgeBatch,
    ) -> Result<(), SimulatorError> {
        let session = self.host.session_mut().ok_or(HostSessionError::NotLoaded)?;
        self.dev_wx.queued.clear();
        self.dev_wx.media.clear();
        self.dev_wx.viewer = None;
        for (id, _) in std::mem::take(&mut self.dev_wx.live) {
            batch.messages.extend(
                session
                    .complete_host_call(
                        &id,
                        Err(ProviderError::cancelled("preview owner retired")),
                    )?
                    .messages,
            );
        }
        if std::mem::take(&mut self.dev_wx.audio) {
            batch.messages.extend(
                session
                    .preview_audio_event(json!({"retired":true}))?
                    .messages,
            );
        }
        Ok(())
    }

    /// Owner-thread companion to the browser transport. The Web surface
    /// validates the preview epoch on admission and again before dispatch.
    pub fn dispatch_preview_wx(&mut self, mut request: BridgeEnvelope) -> BridgeBatch {
        let mut messages = Vec::new();
        let result = self.preview_wx_result(&request, &mut messages);
        request.kind = EnvelopeKind::Response;
        request.payload = match result {
            Ok(value) => json!({"ok":true,"value":value}),
            Err(error) => json!({"ok":false,"error":{"code":error.code,"message":error.message}}),
        };
        messages.push(request);
        BridgeBatch::new(messages)
    }

    fn preview_wx_result(
        &mut self,
        request: &BridgeEnvelope,
        messages: &mut Vec<BridgeEnvelope>,
    ) -> Result<Value, BridgeError> {
        request.validate()?;
        let stale = || {
            BridgeError::new(
                container_bridge::BridgeErrorCode::Cancelled,
                "retired browser wx call",
            )
        };
        if request.kind != EnvelopeKind::Request
            || request.session_id != self.config.session_id
            || !self.config.browser_view_enabled
            || !self.config.dev_network
        {
            return Err(stale());
        }
        let session = self.host.session_mut().ok_or_else(stale)?;
        let value = &request.payload;
        let page = session
            .app_service()
            .pages()
            .current()
            .ok_or_else(stale)?
            .id
            .0;
        if value["pageId"].as_str() != Some(page.to_string().as_str()) {
            return Err(stale());
        }
        let call_id = value["callId"].as_str().unwrap_or_default();
        match request.op.as_str() {
            "view.wx.result" => {
                let id = value["callId"].as_str().ok_or_else(stale)?;
                if self.dev_wx.live.get(id) != Some(&page) {
                    return Err(stale());
                }
                let result = match (value.get("result"), value.get("error")) {
                    (Some(result), None) => Ok(result.clone()),
                    (None, Some(error)) => {
                        let message = error["message"]
                            .as_str()
                            .filter(|s| s.len() <= 4096)
                            .ok_or_else(|| BridgeError::invalid("invalid wx failure"))?;
                        Err(match error["code"].as_str() {
                            Some("ERR_CANCELLED") => ProviderError::cancelled(message),
                            Some("ERR_TIMEOUT") => ProviderError::timeout(message),
                            Some("ERR_UNSUPPORTED_CAPABILITY") => ProviderError {
                                code: container_runtime::provider::ProviderErrorCode::Unsupported,
                                message: message.into(),
                                retryable: false,
                            },
                            _ => ProviderError::invalid(message),
                        })
                    }
                    _ => return Err(BridgeError::invalid("one wx outcome required")),
                };
                self.dev_wx.live.remove(id);
                if result.is_err() || self.dev_wx.viewer.as_deref() != Some(id) {
                    self.dev_wx.media.remove(id);
                }
                messages.extend(session.complete_host_call(id, result)?.messages);
                Ok(Value::Null)
            }
            "view.wx.audio" if self.dev_wx.audio => {
                messages.extend(
                    session
                        .preview_audio_event(value["event"].clone())?
                        .messages,
                );
                Ok(Value::Null)
            }
            "view.wx.asset" => {
                let src = value["src"]
                    .as_str()
                    .filter(|s| !s.is_empty() && s.len() <= 4096)
                    .ok_or_else(|| BridgeError::invalid("missing media path"))?;
                if !self.dev_wx.media.get(call_id).is_some_and(|access| {
                    access.page == page && access.paths.iter().any(|p| p == src)
                }) {
                    return Err(stale());
                }
                let offset = value["offset"]
                    .as_u64()
                    .and_then(|n| usize::try_from(n).ok())
                    .ok_or_else(|| BridgeError::invalid("missing media offset"))?;
                let missing = || {
                    BridgeError::invalid("preview media is not in the pack or virtual file store")
                };
                let owned;
                let (bytes, mime) = if src.starts_with("wxfile://") {
                    owned = session.provider_file(src).ok_or_else(missing)?;
                    (owned.as_slice(), "application/octet-stream")
                } else {
                    let asset = self
                        .manifest
                        .assets
                        .iter()
                        .find(|a| a.path.trim_start_matches('/') == src.trim_start_matches('/'))
                        .ok_or_else(missing)?;
                    let content = self
                        .blobs
                        .get(&format!("sha256:{}", asset.sha256))
                        .ok_or_else(missing)?;
                    (content.as_slice(), asset.mime.as_str())
                };
                if bytes.len() > MAX_BYTES || offset > bytes.len() {
                    return Err(BridgeError::invalid("invalid preview media extent"));
                }
                let data = dev_scan::base64_encode(&bytes[offset..bytes.len().min(offset + CHUNK)]);
                Ok(json!({"data":data,"size":bytes.len(),"mime":mime}))
            }
            "view.wx.store" => {
                if !self
                    .dev_wx
                    .media
                    .get(call_id)
                    .is_some_and(|access| access.page == page && access.write)
                {
                    return Err(stale());
                }
                let ext = value["extension"]
                    .as_str()
                    .filter(|s| matches!(*s, "jpeg" | "jpg" | "png" | "webp" | "gif" | "bmp"))
                    .ok_or_else(|| BridgeError::invalid("unsupported image extension"))?;
                let data = value["data"]
                    .as_str()
                    .filter(|v| !v.is_empty() && v.len() <= 3 * 1024 * 1024)
                    .ok_or_else(|| BridgeError::invalid("invalid image data size"))?;
                let bytes =
                    dev_media::decode_base64(data).map_err(|e| BridgeError::invalid(e.message))?;
                if self.dev_wx.stored_bytes + bytes.len() > MAX_BYTES {
                    return Err(BridgeError::invalid("preview media quota exceeded"));
                }
                let path = format!("wxfile://tmp/preview-{}.{}", hex_digest(&bytes), ext);
                let len = bytes.len();
                if session.provider_file(&path).is_none() {
                    session
                        .store_provider_file(&path, bytes)
                        .map_err(|e| BridgeError::invalid(e.message))?;
                    self.dev_wx.stored_bytes += len;
                }
                Ok(json!(path))
            }
            _ => Err(BridgeError::invalid("unknown development wx operation")),
        }
    }
}
