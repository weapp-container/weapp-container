const MAX_DOM_RESOURCES: usize = 1024;

/// Browser JSON serialization spells integral coordinates without `.0`.
/// Treat only viewport numbers by their exact finite numeric value; retain
/// strict template, stylesheet, resource and key-set identity everywhere else.
fn same_render_request(actual: &Value, expected: &Value) -> bool {
    let (Some(actual), Some(expected)) = (actual.as_object(), expected.as_object()) else {
        return false;
    };
    actual.len() == expected.len()
        && expected.iter().all(|(key, expected)| {
            let Some(actual) = actual.get(key) else {
                return false;
            };
            if key != "viewport" {
                return actual == expected;
            }
            let (Some(actual), Some(expected)) = (actual.as_object(), expected.as_object()) else {
                return false;
            };
            actual.len() == 4
                && expected.len() == 4
                && ["x", "y", "width", "height"].into_iter().all(|coordinate| {
                    match (
                        actual.get(coordinate).and_then(Value::as_f64),
                        expected.get(coordinate).and_then(Value::as_f64),
                    ) {
                        (Some(actual), Some(expected)) => {
                            actual.is_finite() && expected.is_finite() && actual == expected
                        }
                        _ => false,
                    }
                })
        })
}

#[derive(Debug)]
struct EncodedAsset {
    #[cfg(test)]
    _drop_probe: Option<DomDropProbe>,
    mime: String,
    bytes: Arc<Vec<u8>>,
}

#[cfg(test)]
struct DomDropProbe(Option<Box<dyn FnOnce() + Send>>);

#[cfg(test)]
impl std::fmt::Debug for DomDropProbe {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("DomDropProbe")
            .field(&self.0.is_some())
            .finish()
    }
}

#[cfg(test)]
impl Drop for DomDropProbe {
    fn drop(&mut self) {
        if let Some(probe) = self.0.take() {
            probe();
        }
    }
}

#[derive(Debug)]
struct CachedView {
    // A production-consumer test observes the real owner's destruction
    // before its payload and resource fields are released.
    #[cfg(test)]
    _drop_probe: Option<DomDropProbe>,
    key: PresentationKey,
    submission: Value,
    resources: BTreeMap<String, EncodedAsset>,
    frames: CanvasFrames,
}

/// Old DOM owners are moved here while Shared is locked, then released only
/// after the guard. Resource Arcs remain in the existing Weak capacity ledger
/// for the entire lifetime of this receipt, including unlocked destruction.
#[must_use = "keep DOM owners alive until the Shared guard has been released"]
#[derive(Default)]
pub(super) struct DomRetirement {
    #[cfg(test)]
    _request_drop_probe: Option<DomDropProbe>,
    _pending: Option<CachedView>,
    _accepted: Option<CachedView>,
    _request: Option<Value>,
}

impl DomRetirement {
    fn replace_request(&mut self, dom: &mut DomState, request: Option<Value>) {
        // Each consumer replaces the desired request at most once. Moving it
        // never drops the old Value inside the publication critical section.
        self._request = std::mem::replace(&mut dom.request, request);
        #[cfg(test)]
        {
            self._request_drop_probe = dom.request_drop_probe.take();
        }
    }
}

#[derive(Debug, Default)]
pub(super) struct DomState {
    pub(super) configured: bool,
    pub enabled: bool,
    pub(super) profile: Option<RendererProfile>,
    session_id: String,
    generation: u64,
    request: Option<Value>,
    #[cfg(test)]
    request_drop_probe: Option<DomDropProbe>,
    #[cfg(test)]
    resource_drop_probe: Option<DomDropProbe>,
    pending: Option<CachedView>,
    accepted: Option<CachedView>,
    input_enabled: bool,
    authority_preview_epoch: u64,
}

impl DomState {
    pub(super) fn validate_presentation_control(
        &self,
        preview: &PreviewState,
        fence: &super::PresentationControlFence,
    ) -> Result<(), String> {
        if self.session_id != fence.preview_session
            || self.generation != fence.preview_generation
            || self.authority_preview_epoch != fence.preview_authority_epoch
            || self.request != fence.preview_request
        {
            return Err("ERR_CANCELLED: presentation preview authority was superseded".into());
        }
        self.validate_fence(preview, fence.preview.as_ref())
    }

    pub(super) fn validate_envelope_value(
        &self,
        preview: &PreviewState,
        fence: Option<&PreviewFence>,
        value: &Value,
    ) -> Result<(), String> {
        if let Some(messages) = value.get("messages").and_then(Value::as_array) {
            for message in messages {
                self.validate_envelope_value(preview, fence, message)?;
            }
            return Ok(());
        }
        let operation = value["op"].as_str().unwrap_or_default();
        if !operation.starts_with("view.") {
            return Ok(());
        }
        if !self.enabled {
            return Err("ERR_UNSUPPORTED_CAPABILITY: DOM preview is not enabled".into());
        }
        self.validate_fence(preview, fence)?;
        if value["sessionId"].as_str() != Some(self.session_id.as_str()) {
            return Err("ERR_CANCELLED: DOM request belongs to another session".into());
        }
        if operation == "view.prepare" {
            let payload = &value["payload"];
            let request = self
                .request
                .as_ref()
                .ok_or("ERR_CANCELLED: DOM request unavailable")?;
            if fence.and_then(|fence| fence.request_revision.as_deref())
                != request["revision"].as_str()
                || payload["surfaceGeneration"].as_str()
                    != Some(self.generation.to_string().as_str())
                || !same_render_request(&payload["render"], &request["render"])
            {
                return Err("ERR_CANCELLED: stale DOM prepare request".into());
            }
        }
        Ok(())
    }
    pub(super) fn extend_state(&self, value: &mut Value, preview: &PreviewState) {
        let Some(object) = value.as_object_mut() else {
            return;
        };
        if let Some(profile) = self.profile {
            object.insert("rendererProfile".into(), json!(profile));
        }
        if !self.enabled {
            return;
        }
        object.insert("webRenderer".into(), json!("webview"));
        object.insert("rendererProfile".into(), json!("webview"));
        object.insert("preview".into(), preview.preview_value());
        if let Some(request) = &self.request {
            object.insert(
                "viewAuthority".into(),
                json!({"sessionId":self.session_id,
                "revision":request["revision"],"surfaceGeneration":self.generation.to_string(),
                "previewEpoch":self.authority_preview_epoch.to_string()}),
            );
            object.insert("viewRequest".into(), request.clone());
        }
        if let Some(accepted) = &self.accepted {
            object.insert("viewPresented".into(), accepted.submission.clone());
            object.insert("viewInputEnabled".into(), json!(self.input_enabled));
        }
    }
    pub(super) fn clear(&mut self) -> Result<DomRetirement, String> {
        let generation = self
            .generation
            .checked_add(1)
            .ok_or("ERR_RENDER: DOM generation exhausted")?;
        let retired = DomRetirement {
            _pending: self.pending.take(),
            _accepted: self.accepted.take(),
            ..DomRetirement::default()
        };
        self.input_enabled = false;
        self.generation = generation;
        Ok(retired)
    }
    fn validate_fence(
        &self,
        preview: &PreviewState,
        fence: Option<&PreviewFence>,
    ) -> Result<(), String> {
        if !self.enabled {
            return Ok(());
        }
        preview.validate_fence(fence)?;
        if self.request.is_none() || self.authority_preview_epoch != preview.epoch {
            return Err("ERR_CANCELLED: preview does not own the current lease".into());
        }
        Ok(())
    }
    pub(super) fn resource(
        &self,
        key: &PresentationKey,
        hash: &str,
    ) -> Option<(String, Arc<Vec<u8>>)> {
        if !self.enabled
            || key.session_id != self.session_id
            || key.surface_generation != self.generation
        {
            return None;
        }
        [self.pending.as_ref(), self.accepted.as_ref()]
            .into_iter()
            .flatten()
            .find(|entry| &entry.key == key)
            .and_then(|entry| entry.resources.get(hash))
            .map(|resource| (resource.mime.clone(), Arc::clone(&resource.bytes)))
    }
}

impl WebSurfaceHandle {
    pub fn configure_browser_view(&self) {
        if let Ok(mut shared) = self.shared.lock() {
            shared.dom.configured = true;
        }
    }
    pub fn set_renderer_profile(&self, profile: RendererProfile) -> Result<(), String> {
        let mut retired = DomRetirement::default();
        let mut shared = self.shared.lock().map_err(|_| "Web surface unavailable")?;
        let enabled = profile == RendererProfile::WebView;
        if enabled && !shared.dom.configured {
            return Err(
                "ERR_UNSUPPORTED_CAPABILITY: browser presentation is not configured".into(),
            );
        }
        let profile_changed = shared.dom.profile != Some(profile);
        let enabled_changed = shared.dom.enabled != enabled;
        if enabled_changed {
            retired = shared.dom.clear()?;
            retired.replace_request(&mut shared.dom, None);
            if enabled {
                shared.retire_raster_publication();
            } else {
                shared.advance_publication_epoch();
            }
            shared.dom.enabled = enabled;
        }
        if profile_changed && !enabled_changed {
            shared.advance_publication_epoch();
        }
        shared.dom.profile = Some(profile);
        drop(shared);
        drop(retired);
        Ok(())
    }
    pub fn set_browser_view_request(
        &self,
        session_id: &str,
        request: &crate::BrowserRenderRequest,
    ) -> Result<(), String> {
        if session_id.is_empty() || session_id.len() > 256 || request.version != "1.0" {
            return Err("ERR_PROTOCOL_VERSION: invalid DOM authority".into());
        }
        let revision = decimal(&request.revision)?;
        let incoming =
            json!({"version":request.version,"revision":request.revision,"render":request.render});
        // Keep candidate/retired allocations older than the guard so errors
        // and unwinding also release the mutex before their destruction.
        let mut retired = DomRetirement::default();
        let mut shared = self.shared.lock().map_err(|_| "Web surface unavailable")?;
        if !shared.dom.enabled {
            shared.retire_raster_publication();
        }
        shared.dom.enabled = true;
        shared.dom.configured = true;
        shared.dom.profile = Some(RendererProfile::WebView);
        let session_changed = shared.dom.session_id != session_id;
        if session_changed {
            retired = shared.dom.clear()?;
            shared.dom.session_id = session_id.into();
        }
        if !session_changed
            && shared.dom.request.as_ref().is_some_and(|previous| {
                previous["revision"]
                    .as_str()
                    .and_then(|v| decimal(v).ok())
                    .is_some_and(|old| old > revision)
            })
        {
            return Err("ERR_CANCELLED: DOM request revision regressed".into());
        }
        if !session_changed
            && shared.dom.request.as_ref().is_some_and(|previous| {
                previous["revision"] == request.revision
                    && !same_render_request(&previous["render"], &request.render)
            })
        {
            return Err("ERR_CANCELLED: DOM request revision is immutable".into());
        }
        // A new desired input does not revoke an already issued runtime
        // permit. Keep its bytes until the owner accepts, aborts or supersedes
        // that candidate; otherwise a late valid ACK fails after onReady ran.
        retired.replace_request(&mut shared.dom, Some(incoming));
        shared.dom.authority_preview_epoch = shared.preview.epoch;
        drop(shared);
        drop(retired);
        Ok(())
    }
    pub fn clear_browser_view(&self) -> Result<(), String> {
        let mut retired;
        let mut shared = self.shared.lock().map_err(|_| "Web surface unavailable")?;
        retired = shared.dom.clear()?;
        retired.replace_request(&mut shared.dom, None);
        drop(shared);
        drop(retired);
        Ok(())
    }
    pub fn take_fenced_bridge_requests(&self) -> Vec<QueuedBridgeRequest> {
        self.shared
            .lock()
            .map(|mut shared| {
                if shared.strict_raster {
                    Vec::new()
                } else {
                    shared
                        .bridge_requests
                        .drain(..)
                        .map(|entry| entry.request)
                        .collect()
                }
            })
            .unwrap_or_default()
    }
    pub fn validate_preview_request(&self, request: &QueuedBridgeRequest) -> Result<(), String> {
        let value = serde_json::from_slice(&request.body).map_err(|error| error.to_string())?;
        let shared = self.shared.lock().map_err(|_| "Web surface unavailable")?;
        shared
            .dom
            .validate_envelope_value(&shared.preview, request.preview.as_ref(), &value)
    }
    pub fn validate_presentation_owner(&self, value: &Value) -> Result<(), String> {
        let shared = self.shared.lock().map_err(|_| "Web surface unavailable")?;
        if !shared.dom.enabled {
            return Ok(());
        }
        let fence: Option<PreviewFence> = value
            .get("preview")
            .map(|value| serde_json::from_value(value.clone()))
            .transpose()
            .map_err(|error| format!("ERR_PROTOCOL_VERSION: {error}"))?;
        shared.dom.validate_fence(&shared.preview, fence.as_ref())
    }
    /// Capture the original preview fence before presentation decoding removes
    /// its transport-only fields. The final store guard revalidates this exact
    /// admission together with settings and publication identity.
    pub fn capture_presentation_control(
        &self,
        value: &Value,
    ) -> Result<super::PresentationControlFence, String> {
        let shared = self.shared.lock().map_err(|_| "Web surface unavailable")?;
        let preview: Option<PreviewFence> = value
            .get("preview")
            .map(|value| serde_json::from_value(value.clone()))
            .transpose()
            .map_err(|error| format!("ERR_PROTOCOL_VERSION: {error}"))?;
        shared
            .dom
            .validate_fence(&shared.preview, preview.as_ref())?;
        Ok(super::PresentationControlFence {
            owner: Arc::downgrade(&self.shared),
            publication_epoch: shared.publication_epoch,
            transport_session: shared.transport_session.clone(),
            next_transport_frame: shared.next_transport_frame,
            presentation: shared.presentation.clone(),
            renderer_profile: shared.dom.profile,
            preview_enabled: shared.dom.enabled,
            preview_session: shared.dom.session_id.clone(),
            preview_generation: shared.dom.generation,
            preview_authority_epoch: shared.dom.authority_preview_epoch,
            preview_request: shared.dom.request.clone(),
            preview,
        })
    }
    pub fn validate_preview_envelope(
        &self,
        request: &QueuedBridgeRequest,
        envelope: &container_bridge::BridgeEnvelope,
    ) -> Result<(), String> {
        let value = serde_json::to_value(envelope).map_err(|error| error.to_string())?;
        let shared = self.shared.lock().map_err(|_| "Web surface unavailable")?;
        shared
            .dom
            .validate_envelope_value(&shared.preview, request.preview.as_ref(), &value)?;
        // Resize can retire the document between HTTP admission and dispatch
        // without changing the owner. Reject the old observer's queued work
        // before it can reach the replacement runtime.
        if envelope.op == container_bridge::op::VIEW_GEOMETRY
            && (!shared.dom.input_enabled
                || shared
                    .dom
                    .accepted
                    .as_ref()
                    .is_none_or(|accepted| accepted.submission["key"] != envelope.payload["key"]))
        {
            return Err("ERR_CANCELLED: geometry belongs to a retired DOM presentation".into());
        }
        Ok(())
    }
    pub fn publish_view_submission<'a>(
        &self,
        submission: Value,
        mut resource: impl FnMut(&str) -> Result<&'a [u8], String>,
    ) -> Result<(), String> {
        if submission["version"] != "1.0" {
            return Err("ERR_PROTOCOL_VERSION: invalid browser submission".into());
        }
        let key: PresentationKey =
            serde_json::from_value(submission["key"].clone()).map_err(|error| error.to_string())?;
        let document: ViewDocument = serde_json::from_value(submission["document"].clone())
            .map_err(|error| error.to_string())?;
        document.validate().map_err(|error| error.to_string())?;
        if key.profile != RendererProfile::WebView
            || key.session_id != document.session_id
            || key.page_id != document.page_id
            || key.document_revision != document.revision
        {
            return Err("ERR_RENDER: submission document identity mismatch".into());
        }
        if serde_json::to_vec(&submission)
            .map_err(|error| error.to_string())?
            .len()
            > MAX_REQUEST_BYTES
            || document.resources.len() > MAX_DOM_RESOURCES
        {
            return Err("ERR_RENDER: DOM document budget exceeded".into());
        }
        let mut retired = DomRetirement::default();
        let mut resources: BTreeMap<String, EncodedAsset> = BTreeMap::new();
        let mut shared = self.shared.lock().map_err(|_| "Web surface unavailable")?;
        if !shared.dom.enabled
            || key.session_id != shared.dom.session_id
            || key.surface_generation != shared.dom.generation
        {
            return Err("ERR_CANCELLED: submission belongs to a retired DOM surface".into());
        }
        for asset in &document.resources {
            if asset.size > MAX_FRAME_BYTES as u64 || asset.mime.contains(['\r', '\n']) {
                return Err("ERR_RENDER: invalid or oversized DOM resource".into());
            }
            let bytes = resource(&asset.sha256)?;
            if bytes.len() as u64 != asset.size || container_ir::hex_digest(bytes) != asset.sha256 {
                return Err("ERR_INVALID_MANIFEST: DOM resource digest/size mismatch".into());
            }
            if let Some(existing) = resources.get(&asset.sha256) {
                if existing.mime != asset.mime {
                    return Err(
                        "ERR_INVALID_MANIFEST: one DOM resource digest has conflicting MIME types"
                            .into(),
                    );
                }
                continue;
            }
            let existing = [shared.dom.pending.as_ref(), shared.dom.accepted.as_ref()]
                .into_iter()
                .flatten()
                .find_map(|view| view.resources.get(&asset.sha256))
                .map(|entry| Arc::clone(&entry.bytes));
            let bytes = if let Some(existing) = existing {
                existing
            } else {
                // Previous candidate entries are already charged by the same
                // Weak ledger as published entries. Admit only this allocation.
                shared.ensure_frame_capacity(bytes.len(), 0, 0)?;
                let mut owned = Vec::new();
                owned
                    .try_reserve_exact(bytes.len())
                    .map_err(|_| "ERR_RENDER: DOM resource allocation failed")?;
                owned.extend_from_slice(bytes);
                Arc::new(owned)
            };
            // Register actual capacity as soon as this Arc exists. A later
            // resolver/validation error releases the partial candidate map
            // after unlocking; it must stay charged through that destruction.
            shared.track_response(&bytes);
            resources.insert(
                asset.sha256.clone(),
                EncodedAsset {
                    #[cfg(test)]
                    _drop_probe: shared.dom.resource_drop_probe.take(),
                    mime: asset.mime.clone(),
                    bytes,
                },
            );
            // Allocators may reserve more than the requested byte length.
            // Keep that actual owner in the outside-guard map on rejection.
            shared.ensure_frame_capacity(0, 0, 0)?;
        }
        retired._pending = shared.dom.pending.replace(CachedView {
            #[cfg(test)]
            _drop_probe: None,
            key,
            submission,
            resources,
            frames: CanvasFrames::default(),
        });
        drop(shared);
        drop(retired);
        Ok(())
    }
    pub fn confirm_view_presented(
        &self,
        key: &PresentationKey,
        input_enabled: bool,
    ) -> Result<(), String> {
        let mut retired = DomRetirement::default();
        let mut shared = self.shared.lock().map_err(|_| "Web surface unavailable")?;
        if shared
            .dom
            .pending
            .as_ref()
            .is_some_and(|pending| &pending.key == key)
        {
            let next = shared.dom.pending.take();
            retired._accepted = std::mem::replace(&mut shared.dom.accepted, next);
        } else if !shared
            .dom
            .accepted
            .as_ref()
            .is_some_and(|accepted| &accepted.key == key)
        {
            return Err("ERR_CANCELLED: no cached runtime submission for ACK".into());
        }
        shared.dom.input_enabled = input_enabled;
        let notification = json!({"key":key,"inputEnabled":input_enabled});
        shared.publish("view-presented".into(), notification);
        drop(shared);
        drop(retired);
        Ok(())
    }
    pub fn abort_view_submission(&self, key: &PresentationKey) {
        let mut retired = DomRetirement::default();
        if let Ok(mut shared) = self.shared.lock() {
            if shared
                .dom
                .pending
                .as_ref()
                .is_some_and(|pending| &pending.key == key)
            {
                retired._pending = shared.dom.pending.take();
            }
        }
        drop(retired);
    }
    /// Reconcile only against runtime-owned candidate identity. This is called
    /// after dispatch and before state publication, including failure paths.
    pub fn retain_browser_pending(&self, is_pending: impl FnOnce(&PresentationKey) -> bool) {
        let mut retired = DomRetirement::default();
        if let Ok(mut shared) = self.shared.lock() {
            if shared
                .dom
                .pending
                .as_ref()
                .is_some_and(|pending| !is_pending(&pending.key))
            {
                retired._pending = shared.dom.pending.take();
            }
        }
        drop(retired);
    }
    pub fn set_browser_input_enabled(&self, enabled: bool) {
        if let Ok(mut shared) = self.shared.lock() {
            shared.dom.input_enabled = enabled && shared.dom.accepted.is_some();
        }
    }
}

pub(super) fn decode_query(value: &str) -> Option<String> {
    if value.len() > 8192 {
        return None;
    }
    let mut result = Vec::new();
    let mut bytes = value.bytes();
    while let Some(byte) = bytes.next() {
        if byte == b'%' {
            let a = (bytes.next()? as char).to_digit(16)?;
            let b = (bytes.next()? as char).to_digit(16)?;
            result.push((a * 16 + b) as u8);
        } else if byte == b'+' {
            result.push(b' ');
        } else {
            result.push(byte);
        }
    }
    String::from_utf8(result).ok()
}

#[cfg(test)]
#[path = "../web_dom_tests.rs"]
mod tests;
