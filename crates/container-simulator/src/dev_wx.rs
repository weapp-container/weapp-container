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
    devices: bool,
    pub(super) location_denied: bool,
    stored_bytes: usize,
}
// A preview lease does not confer read access to unrelated virtual files.
// Only the call's own URLs may be loaded. One visible gallery can read its
// remaining items after the open callback has completed.
#[derive(Debug)]
struct MediaAccess {
    page: u64,
    paths: Vec<String>,
    write: Option<WriteKind>,
    pending: Option<Upload>,
}

#[derive(Debug, Clone, Copy)]
enum WriteKind {
    Image,
    Selection,
    Recording,
}

#[derive(Debug)]
struct Upload {
    extension: String,
    size: usize,
    bytes: Vec<u8>,
}

impl WriteKind {
    fn accepts(self, ext: &str) -> bool {
        let image = matches!(ext, "jpeg" | "jpg" | "png" | "webp" | "gif" | "bmp");
        match self {
            Self::Image => image,
            Self::Recording => ext == "wav",
            Self::Selection => {
                image
                    || matches!(
                        ext,
                        "wav"
                            | "mp3"
                            | "m4a"
                            | "mp4"
                            | "mov"
                            | "webm"
                            | "txt"
                            | "json"
                            | "pdf"
                            | "docx"
                            | "xlsx"
                            | "pptx"
                    )
            }
        }
    }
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
            "wx.getImageInfo" | "wx.compressImage" | "wx.getVideoInfo" | "wx.editImage"
            | "wx.cropImage" => grant(&options["src"]),
            "wx.showShareImageMenu" => grant(&options["path"]),
            "wx.openDocument" | "wx.saveFileToDisk" | "wx.shareFileMessage" => {
                grant(&options["filePath"])
            }
            "wx.shareVideoMessage" => grant(&options["videoPath"]),
            "wx.previewCanvasDraw" => {
                for command in options["commands"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|entry| entry["op"] == "drawImage")
                    .take(32)
                {
                    grant(&command["args"][0]);
                }
            }
            "wx.chooseMessageFile" | "wx.canvasToTempFilePath" | "wx.previewRecorder" => {}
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
        let write = match method {
            "wx.compressImage"
            | "wx.getImageInfo"
            | "wx.cropImage"
            | "wx.editImage"
            | "wx.canvasToTempFilePath" => Some(WriteKind::Image),
            "wx.chooseMessageFile" => Some(WriteKind::Selection),
            "wx.previewRecorder" if options["action"] == "stop" => Some(WriteKind::Recording),
            _ => None,
        };
        if write.is_some() || !paths.is_empty() {
            self.media.insert(
                id.to_owned(),
                MediaAccess {
                    page,
                    paths,
                    write,
                    pending: None,
                },
            );
        }
    }
}

impl MediaAccess {
    // Bind each partial upload to its originating live request. Never publish
    // a path or reserve heap from an untrusted total before receiving data.
    fn append_chunk(
        &mut self,
        value: &Value,
        remaining: usize,
    ) -> Result<Option<(Vec<u8>, String)>, BridgeError> {
        let bad = || BridgeError::invalid("invalid preview file extent or type");
        let kind = self.write.ok_or_else(bad)?;
        let ext = value["extension"]
            .as_str()
            .filter(|s| kind.accepts(s))
            .ok_or_else(bad)?;
        let offset = value["offset"]
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())
            .ok_or_else(bad)?;
        let size = value["size"]
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())
            .filter(|&n| n <= MAX_BYTES && n > offset)
            .ok_or_else(bad)?;
        let data = value["data"]
            .as_str()
            .filter(|v| !v.is_empty() && v.len() <= CHUNK * 4 / 3)
            .ok_or_else(bad)?;
        let chunk = dev_media::decode_base64(data).map_err(|e| BridgeError::invalid(e.message))?;
        if chunk.len() != (size - offset).min(CHUNK) || chunk.len() > remaining {
            return Err(bad());
        }
        let upload = match self.pending.take() {
            None if offset == 0 => Upload {
                extension: ext.into(),
                size,
                bytes: chunk,
            },
            Some(mut upload)
                if upload.size == size
                    && upload.extension == ext
                    && upload.bytes.len() == offset =>
            {
                upload.bytes.extend_from_slice(&chunk);
                upload
            }
            _ => return Err(bad()),
        };
        if upload.bytes.len() == size {
            return Ok(Some((upload.bytes, upload.extension)));
        }
        self.pending = Some(upload);
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_wx_chunk_grant_requires_the_same_owner_kind_and_exact_offset() {
        let mut calls = BrowserCalls::default();
        calls.admit_media(
            "read",
            1,
            "wx.openDocument",
            &json!({"filePath":"temp/a.pdf"}),
        );
        calls.admit_media("pick", 1, "wx.chooseMessageFile", &json!({}));
        calls.admit_media("crop", 1, "wx.cropImage", &json!({}));
        let mut part = json!({"extension":"pdf","offset":0,"size":CHUNK+1,
            "data":dev_scan::base64_encode(&vec![3;CHUNK])});
        for id in ["read", "crop"] {
            assert!(calls
                .media
                .get_mut(id)
                .unwrap()
                .append_chunk(&part, MAX_BYTES)
                .is_err());
        }
        let pick = calls.media.get_mut("pick").unwrap();
        assert!(pick.append_chunk(&part, CHUNK - 1).is_err());
        assert!(pick.append_chunk(&part, MAX_BYTES).unwrap().is_none());
        let tail = json!({"extension":"pdf","offset":CHUNK,"size":CHUNK+1,"data":"BA=="});
        let (bytes, extension) = pick.append_chunk(&tail, 1).unwrap().unwrap();
        assert_eq!(extension, "pdf");
        assert_eq!(bytes[CHUNK], 4);
        assert!(pick.append_chunk(&tail, MAX_BYTES).is_err());
        part["offset"] = json!(2);
        assert!(pick.append_chunk(&part, MAX_BYTES).is_err());
        calls.cancel("pick");
        assert!(!calls.media.contains_key("pick"));
    }

    #[test]
    fn preview_wx_fuzzy_location_does_not_publish_precise_metadata() {
        let point = dev_location::shared_location();
        point.lock().unwrap().latitude = 31.23561;
        point.lock().unwrap().longitude = -116.1008;
        let result = dev_location::fuzzy_location_result(&Map::new(), &point).unwrap();
        assert_eq!(
            result,
            json!({"errMsg":"getFuzzyLocation:ok","latitude":31.24,"longitude":-116.10})
        );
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
        if matches!(
            method.as_str(),
            "wx.previewRecorder"
                | "wx.startAccelerometer"
                | "wx.startCompass"
                | "wx.startGyroscope"
                | "wx.startDeviceMotionListening"
                | "wx.getAvailableAudioSources"
                | "wx.chooseContact"
        ) && session.permission_snapshot()["device"] != true
        {
            batch.messages.extend(
                session
                    .complete_host_call(
                        &id,
                        Err(ProviderError::invalid("device permission denied")),
                    )?
                    .messages,
            );
            return Ok(());
        }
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
                    .preview_event("audio", json!({"retired":true}))?
                    .messages,
            );
        }
        if std::mem::take(&mut self.dev_wx.devices) {
            session.set_preview_devices(&[])?;
            batch.messages.extend(
                session
                    .preview_event("device", json!({"retired":true}))?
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
            "view.wx.features" => {
                if !session
                    .browser_geometry()
                    .is_some_and(|g| g.key.page_id == page)
                {
                    return Err(stale());
                }
                let features = value
                    .get("features")
                    .and_then(Value::as_array)
                    .filter(|list| list.len() <= 16)
                    .ok_or_else(stale)?
                    .iter()
                    .map(|v| {
                        v.as_str()
                            .filter(|s| s.len() <= 24)
                            .map(str::to_owned)
                            .ok_or_else(stale)
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                session.set_preview_devices(&features)?;
                self.dev_wx.devices = !features.is_empty();
                Ok(Value::Null)
            }
            "view.wx.audio" | "view.wx.events" | "view.wx.device" => {
                let kind = &request.op["view.wx.".len()..];
                if (kind == "audio" && !self.dev_wx.audio)
                    || (kind == "device" && !self.dev_wx.devices)
                    || value["event"].get("retired").is_some()
                {
                    return Err(stale());
                }
                messages.extend(
                    session
                        .preview_event(kind, value["event"].clone())?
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
                let (bytes, mime) = if ["wxfile://", "temp/", "saved/", "user/"]
                    .iter()
                    .any(|prefix| src.starts_with(prefix))
                {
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
                let used = self.dev_wx.stored_bytes
                    + self
                        .dev_wx
                        .media
                        .values()
                        .filter_map(|access| access.pending.as_ref())
                        .map(|upload| upload.bytes.len())
                        .sum::<usize>();
                let access = self
                    .dev_wx
                    .media
                    .get_mut(call_id)
                    .filter(|access| access.page == page)
                    .ok_or_else(stale)?;
                let Some((bytes, ext)) =
                    access.append_chunk(value, MAX_BYTES.saturating_sub(used))?
                else {
                    return Ok(Value::Null);
                };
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
