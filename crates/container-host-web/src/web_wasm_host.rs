use super::{WebHost, WebRendererPolicy, WebSessionOptions};
use container_host_common::HostSessionError;
use container_ir::PresentationKey;
use container_runtime::{engine_provider_compiled, SessionConfig};

/// JavaScript-facing WASM wrapper. The wrapper exposes complete JSON bridge
/// batches so a browser integration can keep the runtime on one thread.
#[wasm_bindgen::prelude::wasm_bindgen]
pub struct WebWasmHost {
    inner: WebHost,
}

#[wasm_bindgen::prelude::wasm_bindgen]
impl WebWasmHost {
    #[wasm_bindgen::prelude::wasm_bindgen(constructor)]
    pub fn new() -> Self {
        Self {
            inner: WebHost::new(),
        }
    }

    pub fn host_services_protocol_json(&self) -> String {
        serde_json::json!({"version":"1.0", "trustedContext":true,
            "ownerThreadCompletion":true,"events":true,"revocation":true,"components":true,"snapshots":true,"componentFrames":"1.0","packagedApiResources":"1.0"}).to_string()
    }

    /// Binary font ingress is host-only and precedes load/app.init. The
    /// returned identity must match every externally painted text plan.
    pub fn configure_text_font(
        &mut self,
        bytes: Vec<u8>,
        sha256: String,
    ) -> Result<String, wasm_bindgen::JsValue> {
        self.inner
            .configure_text_font(bytes.into(), &sha256)
            .and_then(|identity| serde_json::to_string(&identity).map_err(HostSessionError::from))
            .map_err(|error| wasm_bindgen::JsValue::from_str(&error.to_string()))
    }

    pub fn enable_development_sandbox(&mut self) -> Result<(), wasm_bindgen::JsValue> {
        self.inner
            .enable_development_sandbox()
            .map_err(|error| wasm_bindgen::JsValue::from_str(&error.to_string()))
    }

    pub fn storage_snapshot_json(&self) -> Result<String, wasm_bindgen::JsValue> {
        self.inner
            .storage_snapshot_json()
            .map_err(|error| wasm_bindgen::JsValue::from_str(&error.to_string()))
            .and_then(|bytes| {
                String::from_utf8(bytes)
                    .map_err(|error| wasm_bindgen::JsValue::from_str(&error.to_string()))
            })
    }

    pub fn restore_storage_snapshot_json(
        &mut self,
        snapshot: String,
    ) -> Result<(), wasm_bindgen::JsValue> {
        self.inner
            .restore_storage_snapshot_json(snapshot.as_bytes())
            .map_err(|error| wasm_bindgen::JsValue::from_str(&error.to_string()))
    }

    pub fn configure_host_services_json(
        &mut self,
        config: String,
    ) -> Result<(), wasm_bindgen::JsValue> {
        self.inner
            .configure_host_services_json(config.as_bytes())
            .map_err(|error| wasm_bindgen::JsValue::from_str(&error.to_string()))
    }

    pub fn take_host_requests_json(&mut self) -> Result<String, wasm_bindgen::JsValue> {
        self.inner
            .take_host_requests_json()
            .map_err(|error| wasm_bindgen::JsValue::from_str(&error.to_string()))
            .and_then(|bytes| {
                String::from_utf8(bytes)
                    .map_err(|error| wasm_bindgen::JsValue::from_str(&error.to_string()))
            })
    }

    pub fn complete_host_api_call_json(
        &mut self,
        call_id: String,
        result: String,
    ) -> Result<String, wasm_bindgen::JsValue> {
        self.inner
            .complete_host_api_call_json(&call_id, result.as_bytes())
            .map_err(|error| wasm_bindgen::JsValue::from_str(&error.to_string()))
            .and_then(|bytes| {
                String::from_utf8(bytes)
                    .map_err(|error| wasm_bindgen::JsValue::from_str(&error.to_string()))
            })
    }

    pub fn dispatch_host_api_event_json(
        &mut self,
        event: String,
    ) -> Result<String, wasm_bindgen::JsValue> {
        self.inner
            .dispatch_host_api_event_json(event.as_bytes())
            .map_err(|error| wasm_bindgen::JsValue::from_str(&error.to_string()))
            .and_then(|bytes| {
                String::from_utf8(bytes)
                    .map_err(|error| wasm_bindgen::JsValue::from_str(&error.to_string()))
            })
    }

    pub fn revoke_host_services_json(&mut self) -> Result<String, wasm_bindgen::JsValue> {
        self.inner
            .revoke_host_services_json()
            .map_err(|error| wasm_bindgen::JsValue::from_str(&error.to_string()))
            .and_then(|bytes| {
                String::from_utf8(bytes)
                    .map_err(|error| wasm_bindgen::JsValue::from_str(&error.to_string()))
            })
    }

    pub fn authorize_phone_button_json(
        &mut self,
        node_id: String,
    ) -> Result<String, wasm_bindgen::JsValue> {
        self.inner
            .authorize_phone_button_json(&node_id)
            .map_err(|error| wasm_bindgen::JsValue::from_str(&error.to_string()))
            .and_then(|bytes| {
                String::from_utf8(bytes)
                    .map_err(|error| wasm_bindgen::JsValue::from_str(&error.to_string()))
            })
    }

    pub fn dispatch_host_component_event_json(
        &mut self,
        event: String,
    ) -> Result<String, wasm_bindgen::JsValue> {
        self.inner
            .dispatch_host_component_event_json(event.as_bytes())
            .map_err(|error| wasm_bindgen::JsValue::from_str(&error.to_string()))
            .and_then(|bytes| {
                String::from_utf8(bytes)
                    .map_err(|error| wasm_bindgen::JsValue::from_str(&error.to_string()))
            })
    }

    pub fn update_host_service_snapshots_json(
        &mut self,
        values: String,
    ) -> Result<(), wasm_bindgen::JsValue> {
        self.inner
            .update_host_service_snapshots_json(values.as_bytes())
            .map_err(|error| wasm_bindgen::JsValue::from_str(&error.to_string()))
    }

    pub fn host_component_snapshots_json(&self) -> Result<String, wasm_bindgen::JsValue> {
        self.inner
            .host_component_snapshots_json()
            .map_err(|error| wasm_bindgen::JsValue::from_str(&error.to_string()))
            .and_then(|bytes| {
                String::from_utf8(bytes)
                    .map_err(|error| wasm_bindgen::JsValue::from_str(&error.to_string()))
            })
    }

    pub fn submit_host_component_frame(
        &mut self,
        metadata: String,
        pixels: Vec<u8>,
    ) -> Result<bool, wasm_bindgen::JsValue> {
        self.inner
            .submit_host_component_frame(metadata.as_bytes(), pixels)
            .map_err(|error| wasm_bindgen::JsValue::from_str(&error.to_string()))
    }

    pub fn host_component_resource(
        &self,
        metadata: String,
    ) -> Result<Option<Vec<u8>>, wasm_bindgen::JsValue> {
        self.inner
            .host_component_resource(metadata.as_bytes())
            .map_err(|error| wasm_bindgen::JsValue::from_str(&error.to_string()))
    }

    pub fn host_api_resource(&self, context: String) -> Result<Vec<u8>, wasm_bindgen::JsValue> {
        self.inner
            .host_api_resource(context.as_bytes())
            .map_err(|error| wasm_bindgen::JsValue::from_str(&error.to_string()))
    }

    /// Load one portable manifest JSON document. The manifest stays owned by
    /// the Rust session after this call returns.
    pub fn load_manifest_json(
        &mut self,
        manifest_json: String,
    ) -> Result<(), wasm_bindgen::JsValue> {
        let config = SessionConfig {
            require_integrity: true,
            ..SessionConfig::default()
        };
        self.load_manifest_with_config(
            manifest_json.as_bytes(),
            config,
            WebSessionOptions::default(),
            None,
        )
    }

    /// Select the engine and host/session metadata explicitly. A production
    /// WASM session cannot initialize against the protocol-only boundary.
    pub fn load_manifest_json_with_config(
        &mut self,
        manifest_json: String,
        config_json: String,
    ) -> Result<(), wasm_bindgen::JsValue> {
        let (config, options, policy) =
            WebSessionOptions::parse_config_json_with_policy(&config_json)
                .map_err(|error| wasm_bindgen::JsValue::from_str(&error))?;
        self.load_manifest_with_config(manifest_json.as_bytes(), config, options, policy)
    }

    /// Send the standard app.init handshake and return one serialized batch.
    pub fn start_session(&mut self, request_id: String) -> Result<String, wasm_bindgen::JsValue> {
        let batch = self
            .inner
            .start_session(request_id)
            .map_err(|error| wasm_bindgen::JsValue::from_str(&error.to_string()))?;
        serde_json::to_string(&batch)
            .map_err(|error| wasm_bindgen::JsValue::from_str(&error.to_string()))
    }

    /// Poll all timers due at the browser-provided clock value and return one
    /// serialized bridge batch. Browser scheduling remains owned by JS.
    pub fn poll_timers(&mut self, now_ns: u64) -> Result<String, wasm_bindgen::JsValue> {
        let batch = self
            .inner
            .poll_timers(now_ns)
            .map_err(|error| wasm_bindgen::JsValue::from_str(&error.to_string()))?;
        serde_json::to_string(&batch)
            .map_err(|error| wasm_bindgen::JsValue::from_str(&error.to_string()))
    }

    /// Dispatch one complete bridge envelope and return one complete batch.
    pub fn dispatch_json(
        &mut self,
        envelope_json: String,
    ) -> Result<String, wasm_bindgen::JsValue> {
        let bytes = self
            .inner
            .dispatch_json(envelope_json.as_bytes())
            .map_err(|error| wasm_bindgen::JsValue::from_str(&error.to_string()))?;
        String::from_utf8(bytes)
            .map_err(|error| wasm_bindgen::JsValue::from_str(&error.to_string()))
    }

    /// Dispatch one complete `{messages:[...]}` bridge batch. This is kept
    /// separate from `dispatch_json` for bindings that want a typed batch
    /// API while preserving the backwards-compatible single-envelope entry.
    pub fn dispatch_batch_json(
        &mut self,
        batch_json: String,
    ) -> Result<String, wasm_bindgen::JsValue> {
        let bytes = self
            .inner
            .dispatch_batch_json(batch_json.as_bytes())
            .map_err(|error| wasm_bindgen::JsValue::from_str(&error.to_string()))?;
        String::from_utf8(bytes)
            .map_err(|error| wasm_bindgen::JsValue::from_str(&error.to_string()))
    }

    /// Serialize the latest committed frame in one WASM boundary crossing.
    pub fn render_snapshot_json(&self) -> Result<String, wasm_bindgen::JsValue> {
        let bytes = self
            .inner
            .render_snapshot_json()
            .map_err(|error| wasm_bindgen::JsValue::from_str(&error.to_string()))?;
        String::from_utf8(bytes)
            .map_err(|error| wasm_bindgen::JsValue::from_str(&error.to_string()))
    }

    /// A single visual-tree batch for an external CanvasKit presenter.
    /// Exporting it does not claim an attached or accelerated GPU surface.
    pub fn render_frame_json(&self) -> Result<String, wasm_bindgen::JsValue> {
        let bytes = self
            .inner
            .render_frame_json()
            .map_err(|error| wasm_bindgen::JsValue::from_str(&error.to_string()))?;
        String::from_utf8(bytes)
            .map_err(|error| wasm_bindgen::JsValue::from_str(&error.to_string()))
    }

    /// Export layout and owned binary pixels without a JSON pixel roundtrip.
    pub fn render_frame_binary(&self) -> Result<Vec<u8>, wasm_bindgen::JsValue> {
        self.inner
            .render_frame_binary()
            .map_err(|error| wasm_bindgen::JsValue::from_str(&error.to_string()))
    }

    pub fn render_revision(&self) -> Result<u64, wasm_bindgen::JsValue> {
        self.inner
            .render_revision()
            .map_err(|error| wasm_bindgen::JsValue::from_str(&error.to_string()))
    }

    /// Exact-revision scheduling facts; u64 remains a WASM BigInt token.
    pub fn last_frame_input_json(&self, revision: u64) -> Result<String, wasm_bindgen::JsValue> {
        let bytes = self
            .inner
            .last_frame_input_json(revision)
            .map_err(|error| wasm_bindgen::JsValue::from_str(&error.to_string()))?;
        String::from_utf8(bytes)
            .map_err(|error| wasm_bindgen::JsValue::from_str(&error.to_string()))
    }

    pub fn render_target_json(&self, revision: u64) -> Result<String, wasm_bindgen::JsValue> {
        let bytes = self
            .inner
            .render_target_json(revision)
            .map_err(|error| wasm_bindgen::JsValue::from_str(&error.to_string()))?;
        String::from_utf8(bytes)
            .map_err(|error| wasm_bindgen::JsValue::from_str(&error.to_string()))
    }

    pub fn view_revision(&self) -> Result<u64, wasm_bindgen::JsValue> {
        self.inner
            .view_revision()
            .map_err(|error| wasm_bindgen::JsValue::from_str(&error.to_string()))
    }

    /// Read-only runtime facts, distinct from any renderer presentation receipt.
    pub fn runtime_state_json(&self) -> Result<String, wasm_bindgen::JsValue> {
        let bytes = self
            .inner
            .runtime_state_json()
            .map_err(|error| wasm_bindgen::JsValue::from_str(&error.to_string()))?;
        String::from_utf8(bytes)
            .map_err(|error| wasm_bindgen::JsValue::from_str(&error.to_string()))
    }

    pub fn acknowledge_presentation(
        &mut self,
        revision: u64,
    ) -> Result<String, wasm_bindgen::JsValue> {
        let batch = self
            .inner
            .acknowledge_presentation(revision)
            .map_err(|error| wasm_bindgen::JsValue::from_str(&error.to_string()))?;
        serde_json::to_string(&batch)
            .map_err(|error| wasm_bindgen::JsValue::from_str(&error.to_string()))
    }

    pub fn observation_contract_json(&self) -> String {
        self.inner.observation_contract_json().into()
    }

    pub fn observation_state_json(&self) -> Result<String, wasm_bindgen::JsValue> {
        let bytes = self
            .inner
            .observation_state_json()
            .map_err(|error| wasm_bindgen::JsValue::from_str(&error.to_string()))?;
        String::from_utf8(bytes)
            .map_err(|error| wasm_bindgen::JsValue::from_str(&error.to_string()))
    }

    pub fn renderer_transition_contract_json(&self) -> String {
        self.inner.renderer_transition_contract_json().into()
    }

    pub fn enable_renderer_transitions_json(
        &mut self,
        json: &str,
    ) -> Result<String, wasm_bindgen::JsValue> {
        let bytes = self
            .inner
            .enable_renderer_transitions_json(json.as_bytes())
            .map_err(|error| wasm_bindgen::JsValue::from_str(&error.to_string()))?;
        String::from_utf8(bytes)
            .map_err(|error| wasm_bindgen::JsValue::from_str(&error.to_string()))
    }

    pub fn renderer_transition_state_json(&self) -> Result<String, wasm_bindgen::JsValue> {
        let bytes = self
            .inner
            .renderer_transition_state_json()
            .map_err(|error| wasm_bindgen::JsValue::from_str(&error.to_string()))?;
        String::from_utf8(bytes)
            .map_err(|error| wasm_bindgen::JsValue::from_str(&error.to_string()))
    }

    pub fn transition_renderer_json(
        &mut self,
        json: &str,
    ) -> Result<String, wasm_bindgen::JsValue> {
        let bytes = self
            .inner
            .transition_renderer_json(json.as_bytes())
            .map_err(|error| wasm_bindgen::JsValue::from_str(&error.to_string()))?;
        String::from_utf8(bytes)
            .map_err(|error| wasm_bindgen::JsValue::from_str(&error.to_string()))
    }

    pub fn retire_page_presenter(
        &mut self,
        reason: String,
    ) -> Result<String, wasm_bindgen::JsValue> {
        let batch = self
            .inner
            .retire_page_presenter(&reason)
            .map_err(|error| wasm_bindgen::JsValue::from_str(&error.to_string()))?;
        serde_json::to_string(&batch)
            .map_err(|error| wasm_bindgen::JsValue::from_str(&error.to_string()))
    }

    /// Pure optional contract handshake; available before loading application JS.
    pub fn external_presentation_contract_json(&self) -> String {
        self.inner.external_presentation_contract_json().into()
    }

    pub fn surface_recovery_contract_json(&self) -> String {
        self.inner.surface_recovery_contract_json().into()
    }

    pub fn recover_external_frame_json(
        &mut self,
        expected_json: &str,
    ) -> Result<String, wasm_bindgen::JsValue> {
        let bytes = self
            .inner
            .recover_external_frame_json(expected_json.as_bytes())
            .map_err(|error| wasm_bindgen::JsValue::from_str(&error.to_string()))?;
        String::from_utf8(bytes)
            .map_err(|error| wasm_bindgen::JsValue::from_str(&error.to_string()))
    }

    /// Structured final ACK, separate from legacy BridgeBatch serialization.
    pub fn acknowledge_presentation_outcome_json(
        &mut self,
        revision: u64,
    ) -> Result<String, wasm_bindgen::JsValue> {
        let bytes = self
            .inner
            .acknowledge_presentation_outcome_json(revision)
            .map_err(|error| wasm_bindgen::JsValue::from_str(&error.to_string()))?;
        String::from_utf8(bytes)
            .map_err(|error| wasm_bindgen::JsValue::from_str(&error.to_string()))
    }

    /// Transfer one authorized asset buffer. A known hash alone does not grant
    /// access: the runtime checks the full presentation key before copying.
    pub fn browser_view_resource(
        &self,
        key_json: String,
        sha256: String,
    ) -> Result<Vec<u8>, wasm_bindgen::JsValue> {
        let key: PresentationKey = serde_json::from_str(&key_json)
            .map_err(|error| wasm_bindgen::JsValue::from_str(&error.to_string()))?;
        self.inner
            .browser_view_resource(&key, &sha256)
            .map(|bytes| bytes.to_vec())
            .map_err(|error| wasm_bindgen::JsValue::from_str(&error.to_string()))
    }

    pub fn browser_view_resource_at_path(
        &self,
        key_json: String,
        sha256: String,
        path: String,
    ) -> Result<Vec<u8>, wasm_bindgen::JsValue> {
        let key: PresentationKey = serde_json::from_str(&key_json)
            .map_err(|error| wasm_bindgen::JsValue::from_str(&error.to_string()))?;
        self.inner
            .browser_view_resource_at_path(&key, &sha256, &path)
            .map_err(|error| wasm_bindgen::JsValue::from_str(&error.to_string()))
    }

    /// Update logical dimensions and display metadata on the runtime owner.
    /// The returned JSON contains every resize/media-query callback effect.
    pub fn notify_window_metrics_json(
        &mut self,
        json: String,
    ) -> Result<String, wasm_bindgen::JsValue> {
        let bytes = self
            .inner
            .notify_window_metrics_json(json.as_bytes())
            .map_err(|error| wasm_bindgen::JsValue::from_str(&error.to_string()))?;
        String::from_utf8(bytes)
            .map_err(|error| wasm_bindgen::JsValue::from_str(&error.to_string()))
    }

    /// End this preview lease and return contact retirement/effects/errors.
    pub fn retire_browser_preview(
        &mut self,
        reason: String,
    ) -> Result<String, wasm_bindgen::JsValue> {
        let batch = self
            .inner
            .retire_browser_preview(&reason)
            .map_err(|error| wasm_bindgen::JsValue::from_str(&error.to_string()))?;
        serde_json::to_string(&batch)
            .map_err(|error| wasm_bindgen::JsValue::from_str(&error.to_string()))
    }

    /// Change only renderer density; this entry never invokes application JS.
    pub fn set_render_scale(&mut self, scale: f64) -> Result<(), wasm_bindgen::JsValue> {
        self.inner
            .set_render_scale(scale)
            .map_err(|error| wasm_bindgen::JsValue::from_str(&error.to_string()))
    }

    /// Return one typed pixel buffer for a CanvasKit/ImageData upload. The
    /// caller obtains width, height and stride from `render_snapshot_json`;
    /// this method keeps the hot pixel path free of JSON serialization.
    pub fn render_snapshot_rgba(&self) -> Result<Vec<u8>, wasm_bindgen::JsValue> {
        self.inner
            .render_snapshot_rgba()
            .map_err(|error| wasm_bindgen::JsValue::from_str(&error.to_string()))
    }

    pub fn capabilities_json(&self) -> String {
        serde_json::json!({
            "host": "web",
            "distributionProfile": container_runtime::distribution_identity().distribution_profile,
            "policySha256": container_runtime::distribution_identity().policy_sha256,
            "renderer": self.inner.info().capabilities.renderer,
            "browserView": self.inner.info().capabilities.browser_view,
            "gpuSurface": self.inner.info().capabilities.gpu_surface,
            "quickjs": self.inner.info().capabilities.quickjs,
            "v8": self.inner.info().capabilities.v8,
        })
        .to_string()
    }

    pub fn unload(&mut self) {
        self.inner.unload();
    }
}

#[cfg(feature = "wasm")]
impl WebWasmHost {
    fn load_manifest_with_config(
        &mut self,
        manifest_json: &[u8],
        config: SessionConfig,
        options: WebSessionOptions,
        policy: Option<WebRendererPolicy>,
    ) -> Result<(), wasm_bindgen::JsValue> {
        if !engine_provider_compiled(config.engine) {
            return Err(wasm_bindgen::JsValue::from_str(&format!(
                "ERR_ENGINE: requested {:?} provider is unavailable in this Web build",
                config.engine
            )));
        }
        let loaded = match policy {
            Some(policy) => self.inner.load_manifest_json_with_renderer_policy(
                manifest_json,
                config,
                options,
                policy,
            ),
            None => self
                .inner
                .load_manifest_json_with_options(manifest_json, config, options),
        };
        loaded.map_err(|error| wasm_bindgen::JsValue::from_str(&error.to_string()))
    }
}

#[cfg(feature = "wasm")]
impl Default for WebWasmHost {
    fn default() -> Self {
        Self::new()
    }
}
