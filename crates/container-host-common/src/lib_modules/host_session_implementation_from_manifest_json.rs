impl HostSession {
    pub const fn empty() -> Self {
        Self {
            session: None,
            _thread_affinity: PhantomData,
        }
    }

    pub fn from_manifest_json(
        bytes: impl AsRef<[u8]>,
        config: SessionConfig,
    ) -> Result<Self, HostSessionError> {
        let session = Session::from_manifest_json(bytes, config)?;
        session.ensure_view_execution_supported()?;
        Ok(Self {
            session: Some(session),
            _thread_affinity: PhantomData,
        })
    }

    pub fn load_manifest_json(
        &mut self,
        bytes: impl AsRef<[u8]>,
        config: SessionConfig,
    ) -> Result<(), HostSessionError> {
        let next = Self::from_manifest_json(bytes, config)?;
        self.session = next.session;
        Ok(())
    }

    /// Prepare host rendering resources before publishing a replacement
    /// session. Font decoding or another renderer initialization failure must
    /// preserve the currently running app, just as manifest rejection does.
    /// The callback runs after manifest/engine validation and before app JS.
    pub fn load_manifest_json_with_renderer(
        &mut self,
        bytes: impl AsRef<[u8]>,
        config: SessionConfig,
        initialize_renderer: impl FnOnce(&mut SkiaRenderer) -> Result<(), RenderError>,
    ) -> Result<(), HostSessionError> {
        // Construct before replacing the current session.  A malformed reload
        // must not tear down a running app or leave the host half initialized.
        let mut next = Session::from_manifest_json(bytes, config)?;
        next.ensure_view_execution_supported()?;
        initialize_renderer(next.renderer_mut())?;
        self.session = Some(next);
        Ok(())
    }

    /// Replace only manifest metadata on a live session. Runtime state is
    /// retained, but presentation resources and the accepted frame are
    /// invalidated. Use `replace_dev_presentation` for atomic development
    /// updates, or construct a fresh session for module/configuration changes.
    pub fn replace_manifest_json(
        &mut self,
        bytes: impl AsRef<[u8]>,
    ) -> Result<(), HostSessionError> {
        let manifest: container_ir::ContainerManifestV1 = serde_json::from_slice(bytes.as_ref())?;
        self.session
            .as_mut()
            .ok_or(HostSessionError::NotLoaded)?
            .replace_manifest(manifest)?;
        Ok(())
    }

    /// Register a trusted build-time runtime plugin before host service
    /// configuration and AppService initialization.
    pub fn register_plugin(
        &mut self,
        plugin: Box<dyn container_runtime::RuntimePlugin>,
    ) -> Result<(), HostSessionError> {
        self.session
            .as_mut()
            .ok_or(HostSessionError::NotLoaded)?
            .register_plugin(plugin)
            .map_err(HostSessionError::BridgeBatch)
    }

    /// Atomically accept an isolated Skia development candidate while keeping
    /// the live application and its JavaScript instances.
    pub fn replace_dev_presentation(
        &mut self,
        candidate: &mut HostSession,
        payload: &serde_json::Value,
    ) -> Result<BridgeBatch, HostSessionError> {
        Ok(self
            .session
            .as_mut()
            .ok_or(HostSessionError::NotLoaded)?
            .replace_dev_presentation(
                candidate
                    .session
                    .as_mut()
                    .ok_or(HostSessionError::NotLoaded)?,
                payload,
            )?)
    }

    pub fn replace_dev_presentation_request(
        &mut self,
        candidate: &mut HostSession,
        request: &BridgeEnvelope,
    ) -> Result<BridgeBatch, HostSessionError> {
        Ok(self
            .session
            .as_mut()
            .ok_or(HostSessionError::NotLoaded)?
            .replace_dev_presentation_request(
                candidate
                    .session
                    .as_mut()
                    .ok_or(HostSessionError::NotLoaded)?,
                request,
            )?)
    }

    /// Browser presentation reload with resource preflight and owner-thread
    /// contact retirement. Candidate evaluation performs no native layout.
    pub fn replace_browser_dev_presentation(
        &mut self,
        candidate: &mut HostSession,
        payload: &serde_json::Value,
    ) -> Result<BridgeBatch, HostSessionError> {
        Ok(self
            .session
            .as_mut()
            .ok_or(HostSessionError::NotLoaded)?
            .replace_browser_dev_presentation(
                candidate
                    .session
                    .as_mut()
                    .ok_or(HostSessionError::NotLoaded)?,
                payload,
            )?)
    }

    pub fn retire_browser_preview(
        &mut self,
        reason: &str,
    ) -> Result<BridgeBatch, HostSessionError> {
        Ok(self
            .session
            .as_mut()
            .ok_or(HostSessionError::NotLoaded)?
            .retire_browser_preview(reason)?)
    }

    /// Retire both native/software and browser preview input on the original
    /// runtime owner. This explicit API does not change the legacy browser API.
    pub fn retire_dev_preview(&mut self, reason: &str) -> Result<BridgeBatch, HostSessionError> {
        Ok(self
            .session
            .as_mut()
            .ok_or(HostSessionError::NotLoaded)?
            .retire_dev_preview(reason)?)
    }

    /// Retire presentation/input without replacing the original runtime owner.
    /// The returned batch includes actual contact-cancellation effects.
    pub fn retire_page_presenter(&mut self, reason: &str) -> Result<BridgeBatch, HostSessionError> {
        Ok(self
            .session
            .as_mut()
            .ok_or(HostSessionError::NotLoaded)?
            .retire_page_presenter(reason)?)
    }

    pub fn unload(&mut self) {
        self.session = None;
    }

    pub fn has_session(&self) -> bool {
        self.session.is_some()
    }

    pub fn initialized(&self) -> bool {
        self.session.as_ref().is_some_and(Session::initialized)
    }

    /// Return the runtime lifecycle state observed by the host event loop.
    /// This is separate from [`Self::initialized`], which only means that a
    /// manifest and runtime have been loaded; a loaded session remains in
    /// `Created` until the host dispatches the launch transition.
    pub fn lifecycle_state(&self) -> Result<LifecycleState, HostSessionError> {
        Ok(self
            .session
            .as_ref()
            .ok_or(HostSessionError::NotLoaded)?
            .app_service()
            .lifecycle()
            .state())
    }

    /// Monotonic lifecycle sequence useful for host diagnostics and parity
    /// traces. It increments only when the core accepts a transition.
    pub fn lifecycle_sequence(&self) -> Result<u64, HostSessionError> {
        Ok(self
            .session
            .as_ref()
            .ok_or(HostSessionError::NotLoaded)?
            .app_service()
            .lifecycle()
            .sequence())
    }

    pub fn session(&self) -> Option<&Session> {
        self.session.as_ref()
    }

    pub fn session_mut(&mut self) -> Option<&mut Session> {
        self.session.as_mut()
    }

    /// Borrow the last accepted evaluated document on the runtime owner
    /// thread. A new browser candidate is returned by `view.prepare` through
    /// [`Self::dispatch`]; it is not accepted until `view.presented` succeeds.
    /// The previous document can remain available for diagnostics after its
    /// input authority is revoked; check [`Self::is_browser_view_presented`]
    /// before treating it as an active browser presentation.
    pub fn view_document(&self) -> Result<Option<&ViewDocument>, HostSessionError> {
        Ok(self
            .session
            .as_ref()
            .ok_or(HostSessionError::NotLoaded)?
            .view_document())
    }

    /// Whether the current browser presentation owns input authority. This
    /// does not infer presentation from an older Skia frame or retained DOM
    /// document; pending, retired and suspended browser states return false.
    pub fn is_browser_view_presented(&self) -> Result<bool, HostSessionError> {
        Ok(self
            .session
            .as_ref()
            .ok_or(HostSessionError::NotLoaded)?
            .is_browser_view_presented())
    }

    /// Whether a transport's prepared document still belongs to the runtime.
    /// Publishing a newer request is independent of accepting an issued permit.
    pub fn is_browser_view_pending(&self, key: &PresentationKey) -> Result<bool, HostSessionError> {
        Ok(self
            .session
            .as_ref()
            .ok_or(HostSessionError::NotLoaded)?
            .is_browser_view_pending(key))
    }

    /// Borrow geometry reported by the active browser presentation. Geometry
    /// updates must enter through `view.geometry` in [`Self::dispatch`] so
    /// they share session, protocol, cancellation and deadline validation.
    pub fn browser_geometry(&self) -> Result<Option<&BrowserGeometryBatch>, HostSessionError> {
        Ok(self
            .session
            .as_ref()
            .ok_or(HostSessionError::NotLoaded)?
            .browser_geometry())
    }

    /// Borrow a declared asset authorized by a current browser candidate or
    /// accepted presentation. The full presentation identity and content
    /// digest are checked by the sole runtime owner before exposing bytes.
    /// This accessor is independent of any HTTP server or browser transport.
    pub fn browser_view_resource(
        &self,
        key: &PresentationKey,
        sha256: &str,
    ) -> Result<&[u8], HostSessionError> {
        Ok(self
            .session
            .as_ref()
            .ok_or(HostSessionError::NotLoaded)?
            .browser_view_resource(key, sha256)?)
    }

    pub fn browser_view_resource_at_path(
        &self,
        key: &PresentationKey,
        sha256: &str,
        path: &str,
    ) -> Result<Vec<u8>, HostSessionError> {
        Ok(self
            .session
            .as_ref()
            .ok_or(HostSessionError::NotLoaded)?
            .browser_view_resource_at_path(key, sha256, path)?)
    }

    /// Return the last committed frame as one portable RGBA snapshot.  The
    /// renderer remains owned by the session; this read-only view lets each
    /// host upload a complete frame to CanvasKit, a native window, or a mobile
    /// surface without introducing a per-node FFI call path.
    pub fn render_snapshot(&self) -> Result<RenderSnapshot, HostSessionError> {
        self.session
            .as_ref()
            .ok_or(HostSessionError::NotLoaded)?
            .render_snapshot()
            .ok_or(HostSessionError::NoRenderFrame)
    }

    /// Borrow accepted page facts without initializing a page renderer or
    /// deriving current-route, input or ready authority from a retained frame.
    pub fn accepted_page_observation(
        &self,
    ) -> Result<Option<AcceptedPageObservation<'_>>, HostSessionError> {
        Ok(self
            .session
            .as_ref()
            .ok_or(HostSessionError::NotLoaded)?
            .accepted_page_observation())
    }

    /// Passive allocation/backend state, separate from presentation receipts.
    pub fn page_render_status(&self) -> Result<PageRenderStatus, HostSessionError> {
        Ok(self
            .session
            .as_ref()
            .ok_or(HostSessionError::NotLoaded)?
            .page_render_status())
    }

    /// Target pinned to an exact accepted Skia revision, not staged density.
    pub fn render_target_for_revision(
        &self,
        revision: u64,
    ) -> Result<RenderTargetSize, HostSessionError> {
        Ok(self
            .session
            .as_ref()
            .ok_or(HostSessionError::NotLoaded)?
            .render_target_for_revision(revision)?)
    }

    /// Capture CPU diagnostics explicitly when a GPU-only page owns no raster
    /// pixels. This does not read the host drawable or confirm GPU presentation.
    pub fn capture_render_snapshot(&mut self) -> Result<RenderSnapshot, HostSessionError> {
        self.session
            .as_mut()
            .ok_or(HostSessionError::NotLoaded)?
            .capture_render_snapshot()?
            .ok_or(HostSessionError::NoRenderFrame)
    }

    /// Borrow the immutable accepted frame on the runtime thread. A Web
    /// publisher can cache it once per frame instead of cloning on every poll.
    pub fn render_snapshot_ref(&self) -> Result<&RenderSnapshot, HostSessionError> {
        self.accepted_page_observation()?
            .and_then(|observation| observation.snapshot)
            .ok_or(HostSessionError::NoRenderFrame)
    }

    /// Monotonic accepted page presentation identity, separate from app
    /// frameId (which can be retained by scrolling and density repaint).
    /// An unloaded host has no accepted presentation and reports zero.
    pub fn render_revision(&self) -> u64 {
        self.session
            .as_ref()
            .map(Session::render_revision)
            .unwrap_or(0)
    }

    /// Forward the host presentation receipt to the owning runtime thread.
    /// Any effects from ready/observer callbacks are returned as one batch.
    pub fn acknowledge_presentation_json(
        &mut self,
        revision: u64,
    ) -> Result<Vec<u8>, HostSessionError> {
        let batch = self
            .session
            .as_mut()
            .ok_or(HostSessionError::NotLoaded)?
            .acknowledge_presentation(revision)?;
        Ok(serde_json::to_vec(&batch)?)
    }

    /// Raster preparation/draw/readback duration for the accepted frame.
    pub fn render_duration_ms(&self) -> Result<f64, HostSessionError> {
        Ok(self.page_render_status()?.last_render_ms)
    }

    /// Pure backend-aware validation; never constructs a page renderer.
    pub fn validate_skia_render_target(
        &self,
        viewport: Rect,
        scale: f64,
    ) -> Result<RenderTargetSize, HostSessionError> {
        Ok(self
            .session
            .as_ref()
            .ok_or(HostSessionError::NotLoaded)?
            .validate_skia_render_target(viewport, scale)?)
    }

    /// Stage the next explicit Skia target without accepting a frame or
    /// retiring browser presentation/input authority.
    pub fn stage_skia_render_target(
        &mut self,
        viewport: Rect,
        scale: f64,
    ) -> Result<RenderTargetSize, HostSessionError> {
        Ok(self
            .session
            .as_mut()
            .ok_or(HostSessionError::NotLoaded)?
            .stage_skia_render_target(viewport, scale)?)
    }

    /// Repaint only the visible page's Session-owned Skia scene. No scene is
    /// initialized or republished when this returns `None`.
    pub fn repaint_current_skia_page(
        &mut self,
        scale: f64,
    ) -> Result<Option<u64>, HostSessionError> {
        Ok(self
            .session
            .as_mut()
            .ok_or(HostSessionError::NotLoaded)?
            .repaint_current_skia_page(scale)?)
    }

    /// Prepare retained density pixels without accepting a new runtime frame.
    /// Keep this guard alive until all transport preparation succeeds.
    pub fn prepare_dev_density(
        &mut self,
        scale: f64,
    ) -> Result<Option<container_runtime::PreparedDevDensity<'_>>, HostSessionError> {
        Ok(self
            .session
            .as_mut()
            .ok_or(HostSessionError::NotLoaded)?
            .prepare_dev_density(scale)?)
    }

    /// Change only physical page raster density; application/device geometry
    /// and the AppService/View state remain untouched.
    pub fn set_render_scale(&mut self, scale: f64) -> Result<(), HostSessionError> {
        self.session
            .as_mut()
            .ok_or(HostSessionError::NotLoaded)?
            .set_render_scale(scale)?;
        Ok(())
    }

    /// Republish retained external layout without entering a JS/View turn.
    /// Exact native identity and counter validation precede all mutation.
    pub fn recover_external_frame(
        &mut self,
        expected: &container_runtime::ExternalFrameRecoveryExpected,
    ) -> Result<container_runtime::ExternalFrameRecovery, HostSessionError> {
        Ok(self
            .session
            .as_mut()
            .ok_or(HostSessionError::NotLoaded)?
            .recover_external_frame(expected)?)
    }

    /// Return the id of the root node in the last committed frame. Native
    /// keyboard and accessibility events have no pointer coordinates to hit
    /// test, so host adapters can route them to this focused root in the same
    /// capture/target/bubble event contract as pointer input.
    pub fn render_root_id(&self) -> Result<String, HostSessionError> {
        self.accepted_page_observation()?
            .map(|observation| observation.frame.root.id.clone())
            .ok_or(HostSessionError::NoRenderFrame)
    }

    /// Name of the renderer selected by this build. Host diagnostics expose
    /// this beside the pixel snapshot so a CPU raster surface can never be
    /// mistaken for an attached GPU surface.
    pub fn renderer_backend(&self) -> Result<&'static str, HostSessionError> {
        Ok(self
            .session
            .as_ref()
            .ok_or(HostSessionError::NotLoaded)?
            .renderer_backend())
    }

    /// Whether the session has committed a frame into a Skia raster surface.
    /// This is intentionally separate from [`Self::renderer_backend`], which
    /// reports the compiled backend even before the first frame is submitted.
    pub fn has_native_surface(&self) -> Result<bool, HostSessionError> {
        Ok(self.page_render_status()?.native_surface)
    }

    /// Whether the renderer has a host-owned GPU context attached for the
    /// latest frame.  A compiled Skia raster backend intentionally returns
    /// `false`; host/device gates must check this separately from the fact
    /// that a CPU raster surface produced readable pixels.
    pub fn has_gpu_surface(&self) -> Result<bool, HostSessionError> {
        Ok(self.page_render_status()?.gpu_surface)
    }

    /// Inspect context attachment without creating page or GPU resources.
    #[cfg(all(
        feature = "skia-gpu-metal",
        any(target_os = "macos", target_os = "ios")
    ))]
    pub fn has_metal_context(&self) -> Result<bool, HostSessionError> {
        Ok(self
            .session
            .as_ref()
            .ok_or(HostSessionError::NotLoaded)?
            .has_metal_context())
    }

    /// Attach a host-owned Metal device and command queue to the runtime
    /// renderer. This API is compiled only for the explicit host Metal
    /// feature on macOS/iOS and never changes the default software/raster path.
    ///
    /// # Safety
    ///
    /// The handles must point to live retained MTLDevice and MTLCommandQueue
    /// objects from the same Metal device.
    #[cfg(all(
        feature = "skia-gpu-metal",
        any(target_os = "macos", target_os = "ios")
    ))]
    pub unsafe fn attach_metal_context(
        &mut self,
        device: *const c_void,
        queue: *const c_void,
    ) -> Result<(), HostSessionError> {
        self.session
            .as_mut()
            .ok_or(HostSessionError::NotLoaded)?
            .attach_metal_context(device, queue)
            .map_err(HostSessionError::Session)
    }

    /// Render the latest committed frame to a host-owned Metal drawable
    /// texture. The host presents/commits that drawable after this call.
    ///
    /// # Safety
    ///
    /// `texture` must point to a live MTLTexture from the current drawable and
    /// remain alive until the host commits its command buffer.
    #[cfg(all(
        feature = "skia-gpu-metal",
        any(target_os = "macos", target_os = "ios")
    ))]
    pub unsafe fn render_last_frame_to_metal_texture(
        &mut self,
        texture: *const c_void,
        width: u32,
        height: u32,
    ) -> Result<(), HostSessionError> {
        self.session
            .as_mut()
            .ok_or(HostSessionError::NotLoaded)?
            .render_last_frame_to_metal_texture(texture, width, height)
            .map_err(HostSessionError::Session)
    }

    /// Present the last frame into a Metal texture with desktop chrome bands.
    ///
    /// # Safety
    ///
    /// Same requirements as [`Self::render_last_frame_to_metal_texture`].
    #[cfg(all(
        feature = "skia-gpu-metal",
        any(target_os = "macos", target_os = "ios")
    ))]
    pub unsafe fn render_last_frame_to_metal_texture_with_chrome(
        &mut self,
        texture: *const c_void,
        width: u32,
        height: u32,
        chrome: &container_render_skia::DesktopChromePaint,
    ) -> Result<(), HostSessionError> {
        self.session
            .as_mut()
            .ok_or(HostSessionError::NotLoaded)?
            .render_last_frame_to_metal_texture_with_chrome(texture, width, height, chrome)
            .map_err(HostSessionError::Session)
    }

    /// Inspect the attachment after session replacement without allocating GPU state.
    #[cfg(feature = "skia-gpu-gles")]
    pub fn has_gles_context(&self) -> Result<bool, HostSessionError> {
        Ok(self
            .session
            .as_ref()
            .ok_or(HostSessionError::NotLoaded)?
            .has_gles_context())
    }

    /// Attach the current desktop GL or GLES context using the host's loader.
    /// The caller must keep the context current for all rendering and teardown.
    #[cfg(feature = "skia-gpu-gles")]
    pub fn attach_gl_context_with(
        &mut self,
        resolver: impl FnMut(&str) -> *const std::ffi::c_void,
    ) -> Result<(), HostSessionError> {
        self.session
            .as_mut()
            .ok_or(HostSessionError::NotLoaded)?
            .attach_gl_context_with(resolver)
            .map_err(HostSessionError::Session)
    }

    /// Attach the current OpenGL ES context to the loaded runtime session.
    /// The caller owns the EGL context and must keep this host thread-affine.
    #[cfg(feature = "skia-gpu-gles")]
    pub fn attach_gles_context(&mut self) -> Result<(), HostSessionError> {
        self.session
            .as_mut()
            .ok_or(HostSessionError::NotLoaded)?
            .attach_gles_context()
            .map_err(HostSessionError::Session)
    }

    /// Render the last committed frame to the currently bound GLES
    /// framebuffer. The caller remains responsible for `eglSwapBuffers`.
    #[cfg(feature = "skia-gpu-gles")]
    pub fn render_last_frame_to_gles_framebuffer(
        &mut self,
        framebuffer: u32,
        width: u32,
        height: u32,
    ) -> Result<(), HostSessionError> {
        self.session
            .as_mut()
            .ok_or(HostSessionError::NotLoaded)?
            .render_last_frame_to_gles_framebuffer(framebuffer, width, height)
            .map_err(HostSessionError::Session)
    }

    /// Present the last frame into a GLES framebuffer with desktop chrome bands.
    #[cfg(feature = "skia-gpu-gles")]
    pub fn render_last_frame_to_gles_framebuffer_with_chrome(
        &mut self,
        framebuffer: u32,
        width: u32,
        height: u32,
        chrome: &container_render_skia::DesktopChromePaint,
    ) -> Result<(), HostSessionError> {
        self.session
            .as_mut()
            .ok_or(HostSessionError::NotLoaded)?
            .render_last_frame_to_gles_framebuffer_with_chrome(framebuffer, width, height, chrome)
            .map_err(HostSessionError::Session)
    }

    #[cfg(feature = "skia-gpu-gles")]
    pub fn detach_gles_context(&mut self) -> Result<(), HostSessionError> {
        self.session
            .as_mut()
            .ok_or(HostSessionError::NotLoaded)?
            .detach_gles_context();
        Ok(())
    }

    /// Abandon GPU handles when the host cannot make its former GL context
    /// current. This is idempotent even before a manifest has loaded.
    #[cfg(feature = "skia-gpu-gles")]
    pub fn abandon_gles_context(&mut self) -> Result<(), HostSessionError> {
        if let Some(session) = self.session.as_mut() {
            session.abandon_gles_context();
        }
        Ok(())
    }

    #[cfg(all(
        feature = "skia-gpu-metal",
        any(target_os = "macos", target_os = "ios")
    ))]
    pub fn detach_metal_context(&mut self) -> Result<(), HostSessionError> {
        self.session
            .as_mut()
            .ok_or(HostSessionError::NotLoaded)?
            .detach_metal_context();
        Ok(())
    }

    /// Serialize one complete snapshot for C-family and WASM bindings.
    pub fn render_snapshot_json(&self) -> Result<Vec<u8>, HostSessionError> {
        let snapshot = self.render_snapshot()?;
        Ok(serde_json::to_vec(&snapshot).expect("RenderSnapshot is serializable"))
    }

    /// Return one independent Canvas 2D surface snapshot by id. Canvas draw
    /// batches do not replace the page `render_snapshot`; a host presents this
    /// buffer in the canvas layer associated with `canvas_id`.
    pub fn canvas_snapshot(&self, canvas_id: &str) -> Result<RenderSnapshot, HostSessionError> {
        self.session
            .as_ref()
            .ok_or(HostSessionError::NotLoaded)?
            .canvas_snapshot(canvas_id)
            .ok_or(HostSessionError::NoRenderFrame)
    }

    pub fn canvas_snapshot_json(&self, canvas_id: &str) -> Result<Vec<u8>, HostSessionError> {
        let snapshot = self.canvas_snapshot(canvas_id)?;
        Ok(serde_json::to_vec(&snapshot).expect("RenderSnapshot is serializable"))
    }

    /// Run one bridge operation on the session owner thread. Browser
    /// `view.*` mutations use this same path as AppService operations, so
    /// no transport can bypass session/deadline/cancellation checks, storage
    /// synchronization or failure-path effect draining.
    pub fn dispatch(&mut self, envelope: BridgeEnvelope) -> Result<BridgeBatch, HostSessionError> {
        let session = self.session.as_mut().ok_or(HostSessionError::NotLoaded)?;
        Ok(session.dispatch(envelope))
    }

    /// Dispatch a complete bridge batch after validating every envelope.
    ///
    /// Envelope validation happens before the first message enters the
    /// runtime. This matters for native callers: a cross-message violation
    /// (for example, a second session id) must not leave an app half-
    /// initialized after the first message has already mutated the page
    /// stack. Operation payload validation remains a runtime concern; the
    /// runtime still returns one response envelope per input envelope, while
    /// this host boundary owns the cross-message invariants.
    pub fn dispatch_batch(&mut self, batch: BridgeBatch) -> Result<BridgeBatch, HostSessionError> {
        batch.validate()?;
        let session = self.session.as_mut().ok_or(HostSessionError::NotLoaded)?;
        Ok(session.dispatch_batch(batch))
    }

    /// Poll all timers that are due at `now_ns` and return their bridge event
    /// batch.  Hosts own the clock and call this from their event loop; the
    /// runtime never starts a timer thread.  An unloaded host returns the same
    /// lifecycle error as [`Self::dispatch`].
    pub fn poll_timers(&mut self, now_ns: u64) -> Result<BridgeBatch, HostSessionError> {
        let session = self.session.as_mut().ok_or(HostSessionError::NotLoaded)?;
        Ok(session.poll_timers(now_ns))
    }

    /// Deliver one typed host network transition to the loaded runtime. The
    /// session updates its provider snapshot and invokes all registered
    /// `wx.onNetworkStatusChange` callbacks in one bridge batch.
    pub fn notify_network_status_change(
        &mut self,
        network_type: NetworkType,
    ) -> Result<BridgeBatch, HostSessionError> {
        self.session
            .as_mut()
            .ok_or(HostSessionError::NotLoaded)?
            .notify_network_status_change(network_type)
            .map_err(HostSessionError::BridgeBatch)
    }

    /// JSON counterpart for JNI, Swift/Objective-C, ArkTS and WASM hosts.
    pub fn notify_network_status_change_json(
        &mut self,
        network_type: NetworkType,
    ) -> Result<Vec<u8>, HostSessionError> {
        let batch = self.notify_network_status_change(network_type)?;
        Ok(serde_json::to_vec(&batch).expect("BridgeBatch is serializable"))
    }

    /// Update the live provider geometry and page/component resize callbacks
    /// in one host boundary crossing; presentation remains the host's job.
    pub fn notify_viewport_resize_json(
        &mut self,
        width: u32,
        height: u32,
    ) -> Result<Vec<u8>, HostSessionError> {
        let batch = self
            .session
            .as_mut()
            .ok_or(HostSessionError::NotLoaded)?
            .notify_viewport_resize(width, height)?;
        Ok(serde_json::to_vec(&batch).expect("BridgeBatch is serializable"))
    }

    /// One complete, validated host observation. Decode before borrowing the
    /// loaded session so malformed input cannot partially update its provider.
    pub fn notify_window_metrics_json(
        &mut self,
        input: impl AsRef<[u8]>,
    ) -> Result<Vec<u8>, HostSessionError> {
        let metrics: HostWindowMetrics = serde_json::from_slice(input.as_ref())?;
        metrics.validate()?;
        let batch = self
            .session
            .as_mut()
            .ok_or(HostSessionError::NotLoaded)?
            .notify_window_metrics(metrics)?;
        Ok(serde_json::to_vec(&batch).expect("BridgeBatch is serializable"))
    }

    /// Send the mandatory `app.init` handshake using the loaded session id.
    pub fn start(
        &mut self,
        request_id: impl Into<String>,
    ) -> Result<BridgeBatch, HostSessionError> {
        let session_id = self
            .session
            .as_ref()
            .ok_or(HostSessionError::NotLoaded)?
            .config()
            .session_id
            .clone();
        self.dispatch(BridgeEnvelope::request(
            session_id,
            request_id,
            op::APP_INIT,
            json!({}),
        ))
    }

    /// Dispatch one lifecycle transition without exposing session internals to
    /// a platform binding.  The core state machine still validates ordering.
    pub fn lifecycle(
        &mut self,
        request_id: impl Into<String>,
        event: impl Into<String>,
    ) -> Result<BridgeBatch, HostSessionError> {
        let session_id = self
            .session
            .as_ref()
            .ok_or(HostSessionError::NotLoaded)?
            .config()
            .session_id
            .clone();
        self.dispatch(BridgeEnvelope::request(
            session_id,
            request_id,
            op::APP_LIFECYCLE,
            json!({"event": event.into()}),
        ))
    }

    /// Decode one envelope and encode the complete response batch.
    pub fn dispatch_json(
        &mut self,
        envelope_json: impl AsRef<[u8]>,
    ) -> Result<Vec<u8>, HostSessionError> {
        // Keep the existing entry point source-compatible for hosts that send
        // one envelope, while accepting the canonical `{messages:[...]}` wire
        // shape as well. This lets JNI, Swift, ArkTS and WASM submit one
        // complete batch without a per-envelope FFI round trip.
        let value: serde_json::Value = serde_json::from_slice(envelope_json.as_ref())?;
        let batch = if value.get("messages").is_some() {
            let input: BridgeBatch = serde_json::from_value(value)?;
            self.dispatch_batch(input)?
        } else {
            let envelope: BridgeEnvelope = serde_json::from_value(value)?;
            self.dispatch(envelope)?
        };
        Ok(serde_json::to_vec(&batch).expect("BridgeBatch is serializable"))
    }

    /// Explicit JSON batch entry point for bindings that want to reject a
    /// single-envelope payload at their API boundary.
    pub fn dispatch_batch_json(
        &mut self,
        batch_json: impl AsRef<[u8]>,
    ) -> Result<Vec<u8>, HostSessionError> {
        let batch: BridgeBatch = serde_json::from_slice(batch_json.as_ref())?;
        let output = self.dispatch_batch(batch)?;
        Ok(serde_json::to_vec(&output).expect("BridgeBatch is serializable"))
    }

    /// JSON counterpart to [`Self::poll_timers`] for C and WASM bindings.
    /// One invocation always serializes one complete bridge batch, including
    /// an empty `messages` array when no timer is due.
    pub fn poll_timers_json(&mut self, now_ns: u64) -> Result<Vec<u8>, HostSessionError> {
        let batch = self.poll_timers(now_ns)?;
        Ok(serde_json::to_vec(&batch).expect("BridgeBatch is serializable"))
    }
}

#[cfg(test)]
#[cfg(test)]
#[path = "../host_session_tests.rs"]
mod tests;

