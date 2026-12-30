impl WebSurfaceHandle {
    pub fn take_render_presented(&self) -> Vec<Value> {
        self.shared
            .lock()
            .map(|mut shared| shared.render_presented.drain(..).collect())
            .unwrap_or_default()
    }
    /// Called by the runtime owner after consuming an HTTP presentation receipt.
    /// HTTP queue admission alone never authorizes input against a new hit tree.
    pub fn confirm_render_presented(&self, receipt: &Value) -> Result<(), String> {
        let mut shared = self.shared.lock().map_err(|_| "Web surface unavailable")?;
        if !shared.matches_render_receipt(receipt) {
            return Err("ERR_CANCELLED: stale or invalid render presentation receipt".into());
        }
        shared.confirmed_render_presented = Some(json!({
            "sessionId":receipt["sessionId"], "renderRevision":receipt["renderRevision"],
            "configGeneration":receipt["configGeneration"]
        }));
        Ok(())
    }

    /// Recheck immediately before runtime dispatch: queue admission may have
    /// preceded another request's accepted frame or presentation settings.
    pub fn validate_render_input(
        &self,
        request: &container_bridge::BridgeEnvelope,
    ) -> Result<(), String> {
        let shared = self.shared.lock().map_err(|_| "Web surface unavailable")?;
        if shared.render_fields_are_current(&request.op, &request.session_id, &request.payload) {
            Ok(())
        } else {
            Err("ERR_CANCELLED: input requires the current confirmed render presentation".into())
        }
    }
    /// Publish a complete committed layout frame for browser-local CanvasKit.
    /// Image bytes are addressed by their decoded RGBA digest, independently
    /// of the manifest's encoded asset identities. No page raster is created.
    pub fn publish_render_frame(
        &self,
        session_id: &str,
        config_generation: u64,
        frame: &RenderFrame,
        render_revision: u64,
        render_ms: f64,
    ) -> Result<(), String> {
        let effective_scale = self.presentation()["effectiveScale"]
            .as_f64()
            .unwrap_or(1.0);
        self.publish_render_frame_at_scale(
            session_id,
            config_generation,
            frame,
            render_revision,
            render_ms,
            effective_scale,
        )
    }

    /// Compatibility publisher. No accepted runtime page is changed here.
    pub fn publish_render_frame_at_scale(
        &self,
        session_id: &str,
        config_generation: u64,
        frame: &RenderFrame,
        render_revision: u64,
        render_ms: f64,
        effective_scale: f64,
    ) -> Result<(), String> {
        self.prepare_render_frame_at_scale(
            session_id,
            config_generation,
            frame,
            render_revision,
            render_ms,
            effective_scale,
        )?
        .install();
        Ok(())
    }

    /// Prepare resource bodies, layout encoding, ledger slots and the SSE wire
    /// under one held store lock, without changing the accepted publication.
    pub fn prepare_render_frame_at_scale(
        &self,
        session_id: &str,
        config_generation: u64,
        frame: &RenderFrame,
        render_revision: u64,
        render_ms: f64,
        effective_scale: f64,
    ) -> Result<PreparedWebPresentation<'_>, String> {
        let mut shared = self.shared.lock().map_err(|_| "Web surface unavailable")?;
        let next_publication_epoch = shared.checked_next_publication_epoch()?;
        if session_id.is_empty() || session_id.len() > MAX_FRAME_SESSION_BYTES {
            return Err("ERR_RENDER: invalid render frame session".into());
        }
        if let Some(previous) = &shared.render_frame {
            if previous.session_id == session_id {
                if config_generation < previous.generation
                    || (config_generation == previous.generation
                        && render_revision < previous.revision)
                {
                    return Err("ERR_RENDER: stale render frame publication".into());
                }
                if config_generation == previous.generation && render_revision == previous.revision
                {
                    return Ok(PreparedWebPresentation {
                        shared,
                        owner: Arc::downgrade(&self.shared),
                        publication: None,
                        ledger: Vec::new(),
                        event: None,
                        presentation: None,
                        next_publication_epoch,
                        claim: None,
                        retired_source_claim: None,
                    });
                }
            }
        }
        let target = RenderTargetSize::for_viewport(frame.viewport, effective_scale)
            .map_err(|error| error.to_string())?;
        let session_key = container_ir::hex_digest(session_id.as_bytes());
        let mut descriptors = BTreeMap::new();
        let mut resources = BTreeMap::new();
        let mut image_bytes = 0_usize;
        let previous_resources: BTreeMap<&str, &Arc<Vec<u8>>> = shared
            .render_frame
            .as_ref()
            .map(|old| {
                old.resources
                    .iter()
                    .filter_map(|(path, bytes)| path.rsplit('/').next().map(|hash| (hash, bytes)))
                    .collect()
            })
            .unwrap_or_default();
        if frame.images.len() > 1024 {
            return Err("ERR_RENDER: render resource count exceeded".into());
        }
        for (id, resource) in &frame.images {
            let expected = (resource.width as usize)
                .checked_mul(resource.height as usize)
                .and_then(|size| size.checked_mul(4));
            if resource.width == 0
                || resource.height == 0
                || resource.width > 8192
                || resource.height > 8192
                || expected != Some(resource.pixels.len())
            {
                return Err("ERR_RENDER: invalid decoded render resource".into());
            }
            image_bytes = image_bytes.saturating_add(resource.pixels.len());
            if image_bytes > MAX_FRAME_CACHE_BYTES {
                return Err("ERR_RENDER: render resource byte budget exceeded".into());
            }
            let hash = container_ir::hex_digest(&resource.pixels);
            let url = format!(
                "/api/render-resources/{session_key}/{config_generation}/{render_revision}/{hash}"
            );
            let old = previous_resources
                .get(hash.as_str())
                .map(|bytes| Arc::clone(bytes));
            resources.entry(url.clone()).or_insert_with(|| {
                old.unwrap_or_else(|| {
                    Arc::new(encode_response(
                        200,
                        "application/octet-stream",
                        &resource.pixels,
                    ))
                })
            });
            descriptors.insert(
                id.clone(),
                json!({"sha256":hash,"url":url,"width":resource.width,"height":resource.height,
                "format":"rgba8","byteLength":resource.pixels.len()}),
            );
        }
        let mut exported = frame.clone();
        exported.images.clear();
        let transport_frame = if shared.transport_session == session_id {
            shared.next_transport_frame
        } else {
            1
        };
        let next_transport_frame = transport_frame
            .checked_add(1)
            .ok_or("ERR_RENDER: transport frame sequence exhausted")?;
        let envelope = json!({"schemaVersion":1,"protocolVersion":"1.0","format":"render-frame-v1",
            "sessionId":session_id,"frameId":transport_frame,"sourceFrameId":frame.frame_id,
            "configGeneration":config_generation,"renderRevision":render_revision,
            "logicalWidth":frame.viewport.width,"logicalHeight":frame.viewport.height,
            "width":target.width,"height":target.height,"renderMs":render_ms,
            "frame":exported,"resources":descriptors});
        let body = serde_json::to_vec(&envelope).map_err(|error| error.to_string())?;
        if body.len() > MAX_FRAME_BYTES {
            return Err("ERR_RENDER: render frame metadata budget exceeded".into());
        }
        let response = Arc::new(encode_response(200, "application/json", &body));
        shared
            .retained_response_bytes
            .retain(|entry| entry.bytes.strong_count() > 0);
        let retained = shared
            .retained_response_bytes
            .iter()
            .map(|entry| entry.length)
            .sum::<usize>();
        let additional = resources
            .values()
            .chain(std::iter::once(&response))
            .filter(|bytes| {
                let weak = Arc::downgrade(bytes);
                !shared
                    .retained_response_bytes
                    .iter()
                    .any(|entry| entry.bytes.ptr_eq(&weak))
            })
            .map(|bytes| bytes.capacity())
            .sum::<usize>();
        // The old raster's source pixels coexist until installation. Include
        // them and any slow-client response Arcs in the joint cache budget.
        let old_source = shared
            .frame
            .as_ref()
            .map_or(0, |frame| frame.snapshot.pixels.capacity());
        if retained
            .saturating_add(additional)
            .saturating_add(old_source)
            .saturating_add(shared.live_frame_claim_bytes(None))
            > MAX_FRAME_CACHE_BYTES
        {
            return Err("ERR_RENDER: Web render frame cache budget exceeded".into());
        }
        let mut ledger = Vec::new();
        ledger
            .try_reserve(resources.len() + 1)
            .map_err(|_| "ERR_RENDER: candidate cache ledger allocation failed")?;
        for bytes in resources.values().chain(std::iter::once(&response)) {
            let weak = Arc::downgrade(bytes);
            if !shared
                .retained_response_bytes
                .iter()
                .chain(ledger.iter())
                .any(|entry: &RetainedResponseBytes| entry.bytes.ptr_eq(&weak))
            {
                ledger.push(RetainedResponseBytes {
                    bytes: weak,
                    length: bytes.capacity(),
                });
            }
        }
        shared
            .retained_response_bytes
            .try_reserve(ledger.len())
            .map_err(|_| "ERR_RENDER: frame cache ledger allocation failed")?;
        let notice = json!({"schemaVersion":1,"format":"render-frame-v1",
            "url":"/api/render-frame","sessionId":session_id,"frameId":transport_frame,
            "configGeneration":config_generation,"renderRevision":render_revision});
        let event = shared.prepare_snapshot_event(&notice)?;
        let retired_source_claim = shared.prepare_retired_source_claim()?;
        let cached = CachedRenderFrame {
            session_id: session_id.to_owned(),
            generation: config_generation,
            revision: render_revision,
            response,
            resources,
        };
        Ok(PreparedWebPresentation {
            shared,
            owner: Arc::downgrade(&self.shared),
            publication: Some(PreparedFramePublication {
                frame: PreparedFrame::Render(cached),
                transport_session: session_id.to_owned(),
                next_transport_frame,
                render_ms,
            }),
            ledger,
            event: Some(event),
            presentation: None,
            next_publication_epoch,
            claim: None,
            retired_source_claim,
        })
    }

    /// Replace the typed simulator metadata.
    pub fn set_state(&self, state: WebSurfaceState) {
        if let Ok(mut shared) = self.shared.lock() {
            shared.diagnostics = state
                .diagnostics
                .iter()
                .filter_map(|diagnostic| serde_json::to_value(diagnostic).ok())
                .collect();
            shared.state = state;
            shared.state_override = None;
        }
    }

    /// Set an arbitrary state object while integrating a supervisor that has
    /// additional fields. `/api/state` returns this value verbatim.
    pub fn set_state_json(&self, state: Value) {
        if let Ok(mut shared) = self.shared.lock() {
            shared.state_override = Some(state);
        }
    }

    /// Clear active diagnostics after a successful generation. The journal
    /// remains available in `diagnosticHistory` for the development session.
    /// The UI
    /// clears its overlay on the corresponding `reload` event, while this
    /// persisted list keeps `/api/state` and newly connected browsers in
    /// sync with that state.
    pub fn clear_diagnostics(&self) {
        if let Ok(mut shared) = self.shared.lock() {
            shared.diagnostics.clear();
        }
    }

    pub fn state(&self) -> Value {
        self.shared
            .lock()
            .map(|shared| shared.state_value())
            .unwrap_or_else(|_| json!({"schemaVersion": 1, "status": "unavailable"}))
    }

    /// Replace the complete serialized render snapshot returned by
    /// `/api/snapshot`. The value should be the `RenderSnapshot` JSON object.
    pub fn set_snapshot(&self, snapshot: Value) {
        if let Ok(mut shared) = self.shared.lock() {
            shared.advance_publication_epoch();
            shared.snapshot = Some(Arc::new(snapshot));
            shared.frame = None;
        }
    }

    /// Budget-only compatibility query. Call [`Self::reserve_frame`] before
    /// mutating a presentation target: a capacity check alone does not reserve
    /// actual allocations or protect the claim against another publisher.
    pub fn check_frame_capacity(&self, width: u32, height: u32) -> Result<(), String> {
        let packed = (width as usize)
            .checked_mul(height as usize)
            .and_then(|size| size.checked_mul(4))
            .ok_or("frame size overflow")?;
        if width == 0 || height == 0 || width > 4096 || height > 4096 || packed > MAX_FRAME_BYTES {
            return Err("ERR_RENDER: invalid or over-budget presentation frame".into());
        }
        let mut shared = self.shared.lock().map_err(|_| "frame store unavailable")?;
        shared.ensure_frame_capacity(packed, packed, 4096)
    }

    /// Publish only a changed committed frame. Conversion to presentation RGBA
    /// happens once; all clients share the immutable HTTP body. The legacy
    /// snapshot JSON is encoded only if that endpoint is requested. This
    /// compatibility wrapper expects source frame ids to advance per pixel
    /// commit; renderer-backed publishers use `publish_frame_with_revision`
    /// so scrolling without a new source frame id is also observable.
    pub fn publish_frame(
        &self,
        session_id: &str,
        generation: u64,
        logical_width: f32,
        logical_height: f32,
        snapshot: &RenderSnapshot,
    ) -> Result<bool, String> {
        self.publish_frame_with_revision(
            session_id,
            generation,
            logical_width,
            logical_height,
            snapshot,
            snapshot.frame_id,
        )
    }

    /// Publish using the renderer's pixel revision, which advances for scroll
    /// rerasterization even when the native source frame id remains unchanged.
    /// Transport sequence ids are independent and monotonic within a session.
    pub fn publish_frame_with_revision(
        &self,
        session_id: &str,
        generation: u64,
        logical_width: f32,
        logical_height: f32,
        snapshot: &RenderSnapshot,
        render_revision: u64,
    ) -> Result<bool, String> {
        let shared = self.shared.lock().map_err(|_| "frame store unavailable")?;
        if shared.frame.as_ref().is_some_and(|frame| {
            frame.render_revision == render_revision
                && frame.metadata["sessionId"] == session_id
                && frame.metadata["configGeneration"] == generation
        }) {
            return Ok(false);
        }
        let packed_len = (snapshot.width as usize)
            .checked_mul(snapshot.height as usize)
            .and_then(|n| n.checked_mul(4))
            .ok_or("frame size overflow")?;
        if snapshot.width == 0
            || snapshot.height == 0
            || snapshot.width > 4096
            || snapshot.height > 4096
            || packed_len > MAX_FRAME_BYTES
            || snapshot.pixels.len() > MAX_FRAME_BYTES
            || snapshot.stride < snapshot.width.saturating_mul(4)
            || snapshot.pixels.len() != snapshot.stride as usize * snapshot.height as usize
            || !matches!(snapshot.format.as_str(), "rgba8-premultiplied" | "rgba8")
        {
            return Err("ERR_RENDER: invalid or over-budget presentation frame".into());
        }
        let render_ms = shared.render_ms;
        drop(shared);
        self.reserve_frame_using(
            session_id,
            generation,
            logical_width,
            logical_height,
            snapshot.width,
            snapshot.height,
            snapshot.pixels.len(),
            |_| Ok(()),
        )?
        .publish(snapshot, render_revision, render_ms)?;
        Ok(true)
    }

    /// Preallocate bounded candidate buffers and capture transport identity.
    /// The lease holds no Web lock and does not consume a transport sequence.
    /// Final `prepare` rejects intervening publications before joint runtime
    /// acceptance; dropping the lease releases capacity without locking.
    pub fn reserve_frame(
        &self,
        session_id: &str,
        generation: u64,
        logical_width: f32,
        logical_height: f32,
        width: u32,
        height: u32,
    ) -> Result<WebFrameReservation<'_>, String> {
        let source_bytes = (width as usize)
            .checked_mul(height as usize)
            .and_then(|size| size.checked_mul(4))
            .ok_or("frame size overflow")?;
        self.reserve_frame_using(
            session_id,
            generation,
            logical_width,
            logical_height,
            width,
            height,
            source_bytes,
            |_| Ok(()),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn reserve_frame_using(
        &self,
        session_id: &str,
        generation: u64,
        logical_width: f32,
        logical_height: f32,
        width: u32,
        height: u32,
        source_bytes: usize,
        mut before_allocation: impl FnMut(FrameAllocation) -> Result<(), String>,
    ) -> Result<WebFrameReservation<'_>, String> {
        let packed_len = (width as usize)
            .checked_mul(height as usize)
            .and_then(|size| size.checked_mul(4))
            .ok_or("frame size overflow")?;
        if width == 0
            || height == 0
            || width > 4096
            || height > 4096
            || packed_len > MAX_FRAME_BYTES
            || source_bytes < packed_len
            || source_bytes > MAX_FRAME_BYTES
            || session_id.len() > MAX_FRAME_SESSION_BYTES
            || !logical_width.is_finite()
            || !logical_height.is_finite()
            || logical_width <= 0.0
            || logical_height <= 0.0
        {
            return Err("ERR_RENDER: invalid or over-budget presentation frame".into());
        }
        let mut shared = self.shared.lock().map_err(|_| "frame store unavailable")?;
        let next_publication_epoch = shared.checked_next_publication_epoch()?;
        let publication_epoch = next_publication_epoch - 1;
        shared
            .frame_capacity_claims
            .retain(|claim| claim.strong_count() > 0);
        if shared.live_frame_claim_count(FrameClaimKind::Candidate) >= MAX_FRAME_RESERVATIONS {
            return Err("ERR_RENDER: Web frame capacity lease count exceeded".into());
        }
        let transport_frame = if shared.transport_session == session_id {
            shared.next_transport_frame
        } else {
            1
        };
        let next_transport_frame = transport_frame
            .checked_add(1)
            .ok_or("transport frame sequence exhausted")?;
        let overhead = 4 + MAX_FRAME_METADATA_BYTES + MAX_FRAME_HTTP_HEADER_BYTES;
        shared.ensure_frame_capacity(
            packed_len,
            source_bytes,
            overhead + FRAME_RESERVATION_METADATA_BYTES,
        )?;
        let mut response = Vec::new();
        before_allocation(FrameAllocation::Response)?;
        response
            .try_reserve_exact(packed_len + overhead)
            .map_err(|_| "ERR_RENDER: frame allocation failed")?;
        let mut source_pixels = Vec::new();
        before_allocation(FrameAllocation::Source)?;
        source_pixels
            .try_reserve_exact(source_bytes)
            .map_err(|_| "ERR_RENDER: frame source allocation failed")?;
        before_allocation(FrameAllocation::Ledger)?;
        let mut ledger = Vec::new();
        ledger
            .try_reserve_exact(1)
            .map_err(|_| "ERR_RENDER: candidate cache ledger allocation failed")?;
        shared
            .retained_response_bytes
            .try_reserve(1)
            .map_err(|_| "ERR_RENDER: frame cache ledger allocation failed")?;
        let identity = CapturedWebFrameIdentity {
            owner: Arc::downgrade(&self.shared),
            session_id: session_id.to_owned(),
            frame_id: transport_frame,
            config_generation: generation,
            logical_width,
            logical_height,
            width,
            height,
            preview_epoch: shared.preview.epoch,
        };
        let mut metadata = json!({"schemaVersion":1,"sessionId":identity.session_id,
            "frameId":identity.frame_id,"sourceFrameId":u64::MAX,
            "renderRevision":u64::MAX,"configGeneration":identity.config_generation,
            "logicalWidth":identity.logical_width,"logicalHeight":identity.logical_height,
            "width":identity.width,"height":identity.height,"stride":identity.width * 4,"format":"rgba8",
            "byteLength":packed_len,"renderMs":f64::MAX,"url":"/api/frame"});
        let mut bounded_header = io::Cursor::new([0_u8; MAX_FRAME_METADATA_BYTES]);
        serde_json::to_writer(&mut bounded_header, &metadata)
            .map_err(|_| "ERR_RENDER: frame metadata exceeds its reserved bound")?;
        metadata["renderMs"] = 0.into();
        let captured_transport_session = shared.transport_session.clone();
        let claim_bytes = response
            .capacity()
            .saturating_add(source_pixels.capacity())
            .saturating_add(FRAME_RESERVATION_METADATA_BYTES)
            .saturating_add(captured_transport_session.capacity())
            .saturating_add(identity.session_id.capacity())
            .saturating_add(std::mem::size_of::<CapturedWebFrameIdentity>())
            .saturating_add(ledger.capacity() * std::mem::size_of::<RetainedResponseBytes>())
            .saturating_add(std::mem::size_of::<FrameCapacityClaim>())
            .saturating_add(std::mem::size_of::<Weak<FrameCapacityClaim>>());
        // Account for allocator capacities and all live candidate metadata,
        // not only the packed length eventually visible to the browser.
        shared.ensure_frame_capacity(claim_bytes, 0, 0)?;
        before_allocation(FrameAllocation::Claim)?;
        shared
            .frame_capacity_claims
            .try_reserve(1)
            .map_err(|_| "ERR_RENDER: frame capacity lease allocation failed")?;
        let claim = Arc::new(FrameCapacityClaim {
            bytes: claim_bytes,
            kind: FrameClaimKind::Candidate,
        });
        shared.frame_capacity_claims.push(Arc::downgrade(&claim));
        let captured_next_transport_frame = shared.next_transport_frame;
        drop(shared);
        Ok(WebFrameReservation {
            handle: self,
            publication_epoch,
            captured_transport_session,
            captured_next_transport_frame,
            identity,
            metadata,
            response,
            source_pixels,
            ledger,
            source_bytes,
            next_transport_frame,
            #[cfg(test)]
            cancellation_probe: None,
            claim,
        })
    }

    /// Set the renderer-measured prepare/raster/readback duration for the next
    /// frame. Callers must not substitute whole runtime/bridge execution time.
    pub fn set_render_time(&self, milliseconds: f64) {
        if milliseconds.is_finite() && milliseconds >= 0.0 {
            if let Ok(mut shared) = self.shared.lock() {
                shared.render_ms = milliseconds;
            }
        }
    }

    /// Acquire the final store once for a settings-only joint acceptance.
    /// The caller has already serialized the value and retains runtime ownership.
    pub fn prepare_presentation(
        &self,
        presentation: Value,
    ) -> Result<PreparedWebPresentation<'_>, String> {
        let shared = self.shared.lock().map_err(|_| "Web surface unavailable")?;
        let next_publication_epoch = shared.checked_next_publication_epoch()?;
        Ok(PreparedWebPresentation {
            shared,
            owner: Arc::downgrade(&self.shared),
            publication: None,
            ledger: Vec::new(),
            event: None,
            presentation: Some(presentation),
            next_publication_epoch,
            claim: None,
            retired_source_claim: None,
        })
    }

    pub fn set_presentation(&self, presentation: Value) {
        if let Ok(mut shared) = self.shared.lock() {
            shared.advance_publication_epoch();
            shared.presentation = presentation;
        }
    }

    pub fn presentation(&self) -> Value {
        self.shared
            .lock()
            .map(|shared| shared.presentation.clone())
            .unwrap_or(Value::Null)
    }

    pub fn take_presentation_requests(&self) -> Vec<Value> {
        self.shared
            .lock()
            .map(|mut shared| shared.presentation_requests.drain(..).collect())
            .unwrap_or_default()
    }

    pub fn clear_snapshot(&self) {
        if let Ok(mut shared) = self.shared.lock() {
            shared.retire_raster_publication();
        }
    }

    /// Publish an SSE event. A full `snapshot` payload updates only the latest
    /// frame store; the retained event contains metadata and `/api/snapshot`.
    /// Existing browser clients receive it on their next poll.
    pub fn publish(&self, kind: impl Into<String>, payload: Value) -> u64 {
        self.shared
            .lock()
            .map(|mut shared| shared.publish(kind.into(), payload))
            .unwrap_or(0)
    }

    pub fn publish_diagnostic(&self, diagnostic: DevDiagnostic) -> u64 {
        let payload = serde_json::to_value(diagnostic).unwrap_or_else(|_| json!({}));
        self.shared
            .lock()
            .map(|mut shared| {
                shared.push_diagnostic(payload.clone());
                shared.publish("diagnostic".into(), payload)
            })
            .unwrap_or(0)
    }

    /// Drain bridge requests received by POST `/api/bridge` when no callback
    /// was installed. This is useful for a supervisor that drives the
    /// simulator from its own loop.
    pub fn take_media_requests(&self) -> Vec<Vec<u8>> {
        self.shared
            .lock()
            .map(|mut shared| shared.media_requests.drain(..).collect())
            .unwrap_or_default()
    }

    pub fn take_scan_requests(&self) -> Vec<Vec<u8>> {
        self.shared
            .lock()
            .map(|mut shared| shared.scan_requests.drain(..).collect())
            .unwrap_or_default()
    }

    pub fn take_location_requests(&self) -> Vec<Vec<u8>> {
        self.shared
            .lock()
            .map(|mut shared| shared.location_requests.drain(..).collect())
            .unwrap_or_default()
    }

    pub fn take_choose_location_requests(&self) -> Vec<Vec<u8>> {
        self.shared
            .lock()
            .map(|mut shared| shared.choose_location_requests.drain(..).collect())
            .unwrap_or_default()
    }

    pub fn take_clipboard_requests(&self) -> Vec<Vec<u8>> {
        self.shared
            .lock()
            .map(|mut shared| shared.clipboard_requests.drain(..).collect())
            .unwrap_or_default()
    }

    pub fn take_network_status_requests(&self) -> Vec<Vec<u8>> {
        self.shared
            .lock()
            .map(|mut shared| shared.network_status_requests.drain(..).collect())
            .unwrap_or_default()
    }

    pub fn take_device_requests(&self) -> Vec<Vec<u8>> {
        self.shared
            .lock()
            .map(|mut shared| shared.device_requests.drain(..).collect())
            .unwrap_or_default()
    }

    pub fn take_permission_requests(&self) -> Vec<Vec<u8>> {
        self.shared
            .lock()
            .map(|mut shared| shared.permission_requests.drain(..).collect())
            .unwrap_or_default()
    }

    pub fn take_bridge_requests(&self) -> Vec<Vec<u8>> {
        self.shared
            .lock()
            .map(|mut shared| {
                if shared.strict_raster {
                    return Vec::new();
                }
                shared
                    .bridge_requests
                    .drain(..)
                    .map(|entry| entry.request.body)
                    .collect()
            })
            .unwrap_or_default()
    }
}

