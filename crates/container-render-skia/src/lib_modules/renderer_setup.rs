impl SkiaRenderer {
    pub fn layout_tree(
        &mut self,
        root: &mut RenderNode,
        viewport: Rect,
    ) -> Result<(), RenderError> {
        if let Some(font) = &self.canvas.portable_font {
            if self.page_render_mode != PageRenderMode::ExternalFrame {
                return Err(RenderError::InvalidFont(
                    "portable text metrics require the external painter owner".into(),
                ));
            }
            let mut measurer = font.measurer()?;
            measurer.validate_tree(root)?;
            return layout_tree_with_measurer(root, viewport, &mut measurer);
        }
        #[cfg(feature = "skia-backend")]
        {
            layout_tree_with_measurer(
                root,
                viewport,
                &mut NativeTextMeasurer(&mut self.canvas.native_fonts, text::PageFont::default()),
            )
        }
        #[cfg(not(feature = "skia-backend"))]
        layout_tree_with_measurer(root, viewport, &mut FallbackTextMeasurer)
    }

    /// Install immutable external-painter metrics before application layout.
    pub fn install_portable_text_font(
        &mut self,
        font: PortableFontData,
    ) -> Result<PortableFontIdentity, RenderError> {
        if self.page_render_mode != PageRenderMode::ExternalFrame
            || self.software_fallback.last_frame().is_some()
        {
            return Err(RenderError::InvalidFont(
                "external text font must precede the first frame".into(),
            ));
        }
        self.canvas.install_portable_text_font(font)
    }

    /// Validate viewport and RGBA buffer representation without allocating a
    /// surface or executing application code. Hosts can call this before
    /// updating a component graph or any other runtime state.
    pub fn validate_viewport(viewport: Rect) -> Result<(), RenderError> {
        let max_dimension = if cfg!(feature = "skia-backend") {
            i32::MAX as u32
        } else {
            u32::MAX
        };
        viewport_surface_layout(viewport, max_dimension).map(|_| ())
    }

    pub fn new() -> Self {
        Self::new_with_validated_page_render_mode(ValidatedPageRenderMode(PageRenderMode::Raster))
    }

    /// Construct only after mode negotiation succeeds. Initialization is
    /// infallible and creates neither a page surface nor an attached GPU.
    pub fn new_with_validated_page_render_mode(mode: ValidatedPageRenderMode) -> Self {
        Self::new_with_validated_mode_and_canvas(mode, CanvasService::default())
    }

    /// Move an existing Canvas/font owner into an inert page renderer. This
    /// constructor has no fallible steps, callbacks or drawing side effects.
    pub fn new_with_validated_mode_and_canvas(
        mode: ValidatedPageRenderMode,
        canvas: CanvasService,
    ) -> Self {
        Self {
            software_fallback: SoftwareRenderer::new(),
            component_frames: BTreeMap::new(),
            canvas_bindings: Vec::new(),
            #[cfg(feature = "skia-backend")]
            native_images: BTreeMap::new(),
            page_render_mode: mode.mode(),
            render_scale: 1.0,
            accepted_render_target: None,
            accepted_render_scale: None,
            last_render_ms: 0.0,
            canvas,
            #[cfg(feature = "skia-backend")]
            native_surface: None,
            #[cfg(feature = "skia-backend")]
            native_snapshot: None,
            #[cfg(all(
                feature = "skia-gpu-metal",
                any(target_os = "macos", target_os = "ios")
            ))]
            metal_backend: None,
            #[cfg(all(
                feature = "skia-gpu-metal",
                any(target_os = "macos", target_os = "ios")
            ))]
            metal_context: None,
            #[cfg(all(
                feature = "skia-gpu-metal",
                any(target_os = "macos", target_os = "ios")
            ))]
            metal_surface_attached: false,
            #[cfg(all(
                feature = "skia-gpu-metal",
                any(target_os = "macos", target_os = "ios")
            ))]
            metal_device_id: None,
            #[cfg(feature = "skia-gpu-gles")]
            gl_context: None,
            #[cfg(feature = "skia-gpu-gles")]
            gl_surface_attached: false,
        }
    }

    /// Import prevalidated configuration while moving the existing independent
    /// Canvas owner. No fallible operation or user callback runs after the move.
    pub fn new_with_validated_target_and_canvas(
        target: ValidatedPageRenderTarget,
        canvas: CanvasService,
    ) -> Self {
        let mut renderer = Self::new_with_validated_mode_and_canvas(target.mode, canvas);
        renderer.render_scale = target.scale;
        renderer
    }

    /// Commit complete frames for an external presenter (for example
    /// CanvasKit). No page raster surface/readback is created by `commit`.
    /// This is an IR export boundary, not an attached or verified GPU backend.
    pub fn new_frame_export_only() -> Self {
        Self {
            page_render_mode: PageRenderMode::ExternalFrame,
            ..Self::new()
        }
    }

    /// Prepare native drawing resources without allocating a CPU page surface.
    /// The host must attach a supported context and present a real target;
    /// selecting this mode alone never establishes GPU presentation.
    pub fn new_native_gpu() -> Result<Self, RenderError> {
        let mut renderer = Self::new();
        renderer.configure_page_render_mode(PageRenderMode::NativeGpu)?;
        Ok(renderer)
    }

    pub fn page_render_mode(&self) -> PageRenderMode {
        self.page_render_mode
    }

    /// Select a presentation owner before the first accepted page. Keeping
    /// this boundary immutable prevents stale pixels, resources or surface
    /// evidence from surviving a backend change within a live page.
    pub fn configure_page_render_mode(&mut self, mode: PageRenderMode) -> Result<(), RenderError> {
        if mode == self.page_render_mode {
            return Ok(());
        }
        if self.canvas.portable_font.is_some() {
            return Err(RenderError::InvalidFont(
                "portable text metrics require the external painter owner".into(),
            ));
        }
        if self.last_frame().is_some() {
            return Err(RenderError::Unsupported("page-render-mode-after-commit"));
        }
        self.page_render_mode = ValidatedPageRenderMode::new(mode)?.mode();
        Ok(())
    }

    /// The configured backend name before any renderer object or surface
    /// exists. Actual attachment may refine this name after initialization.
    pub fn configured_backend_name(mode: PageRenderMode) -> &'static str {
        match mode {
            PageRenderMode::ExternalFrame => "external-frame-export",
            PageRenderMode::NativeGpu => "skia-gpu-pending",
            PageRenderMode::Raster if cfg!(feature = "skia-backend") => "skia-raster",
            PageRenderMode::Raster => "software-fallback",
        }
    }

    /// Install ordered host-provided font faces before the first native page,
    /// Canvas or GPU render. All faces are decoded before the active provider
    /// changes; a rejected set leaves the current provider and caches intact.
    /// Reinstalling the same bytes and collection indexes is idempotent, even
    /// after rendering. Fonts are owned and cached for this renderer's lifetime.
    #[cfg(feature = "skia-backend")]
    pub fn install_native_fonts(
        &mut self,
        fonts: &[NativeFontData],
    ) -> Result<NativeFontInfo, RenderError> {
        self.canvas.install_native_fonts(fonts)
    }

    /// Describe the injected faces without exposing font bytes or claiming
    /// coverage for characters that have not been validated by the host.
    #[cfg(feature = "skia-backend")]
    pub fn native_font_info(&self) -> NativeFontInfo {
        self.canvas.native_font_info()
    }

    /// Return the latest frame as a portable RGBA snapshot.  Native Skia
    /// still owns and presents its platform surface when enabled; this method
    /// is the explicit batch boundary used by host adapters and tests.
    /// In frame-export-only mode this explicitly requested diagnostic uses
    /// the software rasterizer on demand; it is never GPU presentation proof.
    pub fn snapshot(&self) -> Option<RenderSnapshot> {
        #[cfg(feature = "skia-backend")]
        if let Some(snapshot) = &self.native_snapshot {
            return Some(snapshot.clone());
        }
        // A GPU-only commit has no CPU pixels. Call capture_snapshot explicitly
        // to generate diagnostics; never manufacture software pixels here.
        if self.page_render_mode == PageRenderMode::NativeGpu {
            return None;
        }
        self.software_fallback.snapshot().or_else(|| {
            self.software_fallback
                .last_frame
                .as_ref()
                .and_then(|frame| SoftwareRenderer::rasterize(frame).ok())
        })
    }

    /// Explicit diagnostic capture. Native GPU mode rasterizes the accepted
    /// frame on demand with the same installed fonts and prepared images. It
    /// does not read a drawable or establish GPU/device evidence, and does not
    /// advance the accepted frame revision or change GPU attachment state.
    pub fn capture_snapshot(&mut self) -> Result<Option<RenderSnapshot>, RenderError> {
        if self.page_render_mode != PageRenderMode::NativeGpu {
            return Ok(self.snapshot());
        }
        #[cfg(feature = "skia-backend")]
        {
            if let Some(snapshot) = &self.native_snapshot {
                return Ok(Some(snapshot.clone()));
            }
            let Some(frame) = self.software_fallback.last_frame.as_ref() else {
                return Ok(None);
            };
            let target = self
                .accepted_render_target
                .ok_or(RenderError::Unsupported("accepted-render-target-missing"))?;
            let mut surface = Self::render_native(
                frame,
                &mut self.canvas.native_fonts,
                &self.native_images,
                target,
            )?;
            let snapshot = native_raster::readback_native(
                &mut surface,
                frame.frame_id,
                target.width,
                target.height,
            )?;
            self.native_snapshot = Some(snapshot.clone());
            Ok(Some(snapshot))
        }
        #[cfg(not(feature = "skia-backend"))]
        Err(RenderError::Unsupported("native-gpu-backend-not-compiled"))
    }

    /// Rasterize the accepted logical frame at a host's physical pixel size.
    /// This is used by native CPU texture presenters; it does not resize the
    /// runtime viewport, alter hit testing or advance the accepted frame.
    /// The explicit host dimensions are independent of `render_scale`.
    pub fn snapshot_at_size(
        &mut self,
        width: u32,
        height: u32,
    ) -> Result<RenderSnapshot, RenderError> {
        if width == 0 || height == 0 || width > i32::MAX as u32 || height > i32::MAX as u32 {
            return Err(RenderError::InvalidViewport);
        }
        // Validate integer and RGBA representation before passing dimensions
        // to a native allocator. The host owns its presentation memory budget.
        viewport_surface_layout(
            Rect {
                x: 0.0,
                y: 0.0,
                width: width as f32,
                height: height as f32,
            },
            i32::MAX as u32,
        )?;
        if let Some(snapshot) = self.snapshot_ref() {
            if snapshot.width == width && snapshot.height == height {
                return Ok(snapshot.clone());
            }
        }
        #[cfg(feature = "skia-backend")]
        {
            let frame = self
                .software_fallback
                .last_frame
                .as_ref()
                .ok_or(RenderError::Unsupported("snapshot-without-frame"))?;
            let mut surface = skia::surfaces::raster_n32_premul((width as i32, height as i32))
                .ok_or(RenderError::Unsupported("skia-raster-surface"))?;
            Self::draw_frame_to_target_with_images(
                surface.canvas(),
                frame,
                width,
                height,
                &mut self.canvas.native_fonts,
                &self.native_images,
            )?;
            native_raster::readback_native(&mut surface, frame.frame_id, width, height)
        }
        #[cfg(not(feature = "skia-backend"))]
        {
            let frame = self
                .software_fallback
                .last_frame
                .as_ref()
                .ok_or(RenderError::Unsupported("snapshot-without-frame"))?;
            SoftwareRenderer::rasterize_at_size(frame, width, height)
        }
    }

    /// Borrow accepted pixels without cloning an entire RGBA frame. External
    /// frame-export hosts have no raster snapshot until explicitly requested.
    pub fn snapshot_ref(&self) -> Option<&RenderSnapshot> {
        #[cfg(feature = "skia-backend")]
        if let Some(snapshot) = &self.native_snapshot {
            return Some(snapshot);
        }
        self.software_fallback.last_snapshot.as_ref()
    }

    /// Accepted page presentation identity. It advances for every successful
    /// commit, including scrolling/density changes retaining the app frameId,
    /// and remains unchanged after rejection. No pixel comparison is needed.
    pub fn snapshot_revision(&self) -> u64 {
        self.software_fallback.snapshot_revision()
    }

    /// Physical target published by the last successful page commit. Staging
    /// density, diagnostic capture and independent Canvas draws leave it alone.
    pub fn accepted_render_target(&self) -> Option<RenderTargetSize> {
        self.accepted_render_target
    }

    /// Density accepted with the page pin. `render_scale` may be staged for a
    /// later logical resize and cannot substitute for this publication fact.
    pub fn accepted_render_scale(&self) -> Option<f64> {
        self.accepted_render_scale
    }

    /// Time spent preparing/rasterizing/readback for the accepted page frame.
    /// Excludes JavaScript, WXML evaluation and network/presentation time.
    pub fn last_render_ms(&self) -> f64 {
        self.last_render_ms
    }

    pub fn render_scale(&self) -> f64 {
        self.render_scale
    }

    /// Preflight a presentation target before changing runtime state.
    pub fn validate_render_target(
        &self,
        viewport: Rect,
        scale: f64,
    ) -> Result<RenderTargetSize, RenderError> {
        ValidatedPageRenderTarget::new(self.page_render_mode, viewport, scale)
            .map(ValidatedPageRenderTarget::size)
    }

    /// Select the density for a subsequent logical resize render. Callers must
    /// preflight the complete new viewport and restore on a rejected commit.
    pub fn configure_render_target(
        &mut self,
        viewport: Rect,
        scale: f64,
    ) -> Result<RenderTargetSize, RenderError> {
        let target = self.validate_render_target(viewport, scale)?;
        self.render_scale = scale;
        Ok(target)
    }

    /// Repaint the accepted layout at a different physical density. No View
    /// expression, component hook, module or AppService callback is executed.
    /// Failed allocation/validation retains both accepted settings and pixels.
    pub fn set_render_scale(&mut self, scale: f64) -> Result<(), RenderError> {
        self.set_render_scale_with_commit(scale, Self::commit_retained_page_frame)
    }

    /// Repaint the accepted layout, including when an earlier staging request
    /// already selected this scale. The accepted physical target, rather than
    /// pending configuration, determines whether pixels need to be replaced.
    /// This strict target path leaves legacy `set_render_scale` semantics alone.
    pub fn repaint_accepted_layout(&mut self, scale: f64) -> Result<(), RenderError> {
        self.repaint_accepted_layout_with_commit(scale, Self::commit_retained_page_frame)
    }

    fn repaint_accepted_layout_with_commit(
        &mut self,
        scale: f64,
        commit: impl FnOnce(&mut Self, RenderFrame) -> Result<(), RenderError>,
    ) -> Result<(), RenderError> {
        let frame = self
            .last_frame()
            .ok_or(RenderError::Unsupported("accepted-page-frame-missing"))?;
        let target = self.validate_render_target(frame.viewport, scale)?;
        // An unchanged accepted density is settings-only, even if staging
        // temporarily selected another scale. Rounded pixel collisions still
        // accept a new numeric policy and need their own page revision.
        if self.accepted_render_target == Some(target) && self.accepted_render_scale == Some(scale)
        {
            self.render_scale = scale;
            return Ok(());
        }
        let frame = frame.clone();
        let previous = self.render_scale;
        self.render_scale = scale;
        if let Err(error) = commit(self, frame) {
            self.render_scale = previous;
            return Err(error);
        }
        Ok(())
    }

    fn set_render_scale_with_commit(
        &mut self,
        scale: f64,
        commit: impl FnOnce(&mut Self, RenderFrame) -> Result<(), RenderError>,
    ) -> Result<(), RenderError> {
        if scale == self.render_scale {
            return Ok(());
        }
        let viewport = self
            .last_frame()
            .map(|frame| frame.viewport)
            .unwrap_or(Rect {
                x: 0.0,
                y: 0.0,
                width: 0.0,
                height: 0.0,
            });
        self.validate_render_target(viewport, scale)?;
        let previous = self.render_scale;
        self.render_scale = scale;
        if let Some(frame) = self.last_frame().cloned() {
            if let Err(error) = commit(self, frame) {
                self.render_scale = previous;
                return Err(error);
            }
        }
        Ok(())
    }

    /// Submit one complete Canvas 2D batch and return the resulting surface
    /// snapshot.  The regular page frame remains the renderer's primary
    /// snapshot; canvas surfaces are addressable by id through
    /// [`Self::canvas_snapshot`].
    pub fn commit_canvas(&mut self, frame: CanvasFrame) -> Result<RenderSnapshot, RenderError> {
        self.canvas.commit(frame)
    }

    /// Read the last independent Canvas bitmap without changing the page.
    pub fn canvas_snapshot(&self, canvas_id: &str) -> Option<RenderSnapshot> {
        self.canvas.snapshot(canvas_id)
    }

    pub fn canvas_snapshot_ref(&self, canvas_id: &str) -> Option<&RenderSnapshot> {
        self.canvas.snapshot_ref(canvas_id)
    }

    pub fn canvas_ids(&self) -> impl Iterator<Item = &str> {
        self.canvas.ids()
    }

    /// Whether the last commit owns a Skia raster surface. This is useful to
    /// host probes and diagnostics because `backend_name()` describes the
    /// build, while this method describes the current renderer state.
    pub fn has_native_surface(&self) -> bool {
        if self.page_render_mode != PageRenderMode::Raster {
            return false;
        }
        #[cfg(feature = "skia-backend")]
        {
            self.native_surface.is_some()
        }
        #[cfg(not(feature = "skia-backend"))]
        {
            false
        }
    }

    /// Whether the committed frame reached a host-owned GPU context.
    ///
    /// `skia-backend` currently provides a Skia CPU raster surface for
    /// portable readback.  A real GPU context must be attached by the
    /// platform host before this can become true; deliberately returning
    /// `false` here keeps feature compilation from being mistaken for GPU
    /// validation.
    pub fn has_gpu_surface(&self) -> bool {
        if self.page_render_mode == PageRenderMode::ExternalFrame {
            return false;
        }
        #[cfg(all(
            feature = "skia-gpu-metal",
            any(target_os = "macos", target_os = "ios")
        ))]
        {
            self.metal_surface_attached
        }
        #[cfg(not(all(
            feature = "skia-gpu-metal",
            any(target_os = "macos", target_os = "ios")
        )))]
        #[cfg(feature = "skia-gpu-gles")]
        {
            self.gl_surface_attached
        }
        #[cfg(all(
            not(all(
                feature = "skia-gpu-metal",
                any(target_os = "macos", target_os = "ios")
            )),
            not(feature = "skia-gpu-gles")
        ))]
        {
            false
        }
    }

    /// Attach the current host OpenGL ES context to a Ganesh renderer.
    ///
    /// `Interface::new_native` resolves symbols from the current process and
    /// therefore works with an EGL context that is already current on the
    /// calling thread. The context is retained by the renderer and remains
    /// thread-affine, matching the Java/Android surface owner.
    #[cfg(feature = "skia-gpu-gles")]
    pub fn attach_gles_context(&mut self) -> Result<(), RenderError> {
        let interface = skia::gpu::gl::Interface::new_native()
            .ok_or(RenderError::Unsupported("skia-gpu-gles-interface"))?;
        self.attach_gl_interface(interface)
    }

    /// Attach a host-owned desktop GL or GLES context using its explicit symbol
    /// resolver. The callback is used synchronously and is never retained. GL
    /// functions and the current context remain valid through detach/abandon.
    /// This avoids implicit platform loader selection (WGL versus EGL/GLX).
    #[cfg(feature = "skia-gpu-gles")]
    pub fn attach_gl_context_with(
        &mut self,
        mut resolver: impl FnMut(&str) -> *const std::ffi::c_void,
    ) -> Result<(), RenderError> {
        let interface = skia::gpu::gl::Interface::new_load_with(|name| {
            // Skia probes optional EGL functions too. GLX/WGL loaders may
            // return non-null stubs for foreign API names, which crash when
            // called. This GL resolver is independent of the window-system
            // API; attach_gles_context retains the native EGL loader path.
            if name.starts_with("gl") {
                resolver(name)
            } else {
                std::ptr::null()
            }
        })
        .ok_or(RenderError::Unsupported("skia-gpu-gl-interface"))?;
        self.attach_gl_interface(interface)
    }

    #[cfg(feature = "skia-gpu-gles")]
    fn attach_gl_interface(
        &mut self,
        interface: skia::gpu::gl::Interface,
    ) -> Result<(), RenderError> {
        if !interface.validate() {
            return Err(RenderError::Unsupported("skia-gpu-gles-interface"));
        }
        let context = skia::gpu::direct_contexts::make_gl(interface, None)
            .ok_or(RenderError::Unsupported("skia-gpu-gles-context"))?;
        self.gl_context = Some(context);
        self.gl_surface_attached = false;
        Ok(())
    }

    /// Detach a host-owned OpenGL ES context before the EGL context is
    /// destroyed. This keeps Skia from retaining handles into a dead context.
    #[cfg(feature = "skia-gpu-gles")]
    pub fn detach_gles_context(&mut self) {
        self.gl_surface_attached = false;
        self.gl_context = None;
    }

    /// Forget a lost or unusable host context without issuing GL calls.
    /// Normal teardown must use `detach_gles_context` while that context is
    /// current; failed window acquisition may leave no bindable EGL surface.
    #[cfg(feature = "skia-gpu-gles")]
    pub fn abandon_gles_context(&mut self) {
        self.gl_surface_attached = false;
        if let Some(mut context) = self.gl_context.take() {
            context.abandon();
        }
    }

    /// Return whether a Ganesh GL context is currently attached. This is a
    /// diagnostic distinction from `has_gpu_surface`, which requires a frame
    /// to have reached a host framebuffer.
    #[cfg(feature = "skia-gpu-gles")]
    pub fn has_gles_context(&self) -> bool {
        self.gl_context.is_some()
    }

    /// Render the most recently committed frame directly into the currently
    /// bound OpenGL ES framebuffer. The host owns the EGL swap; this method
    /// only records and submits Skia commands to the current context.
    ///
    /// `framebuffer` is the name returned by `GL_FRAMEBUFFER_BINDING` and must
    /// belong to the current EGL window surface. `width` and `height` are the
    /// physical drawable dimensions.
    #[cfg(feature = "skia-gpu-gles")]
    pub fn render_last_frame_to_gles_framebuffer(
        &mut self,
        framebuffer: u32,
        width: u32,
        height: u32,
    ) -> Result<(), RenderError> {
        if self.page_render_mode == PageRenderMode::ExternalFrame {
            return Err(RenderError::Unsupported("external-frame-gpu-owner"));
        }
        if width == 0 || height == 0 {
            return Err(RenderError::InvalidViewport);
        }
        if width > i32::MAX as u32 || height > i32::MAX as u32 {
            return Err(RenderError::InvalidViewport);
        }
        let frame = self
            .software_fallback
            .last_frame
            .as_ref()
            .ok_or(RenderError::Unsupported("skia-gpu-gles-frame"))?;
        let context = self
            .gl_context
            .as_mut()
            .ok_or(RenderError::Unsupported("skia-gpu-gles-context"))?;
        let info = skia::gpu::gl::FramebufferInfo {
            fboid: framebuffer,
            format: skia::gpu::gl::Format::RGBA8.into(),
            ..Default::default()
        };
        let target =
            skia::gpu::backend_render_targets::make_gl((width as i32, height as i32), 0, 0, info);
        let mut surface = skia::gpu::surfaces::wrap_backend_render_target(
            context,
            &target,
            skia::gpu::SurfaceOrigin::BottomLeft,
            skia::ColorType::RGBA8888,
            None,
            None,
        )
        .ok_or(RenderError::Unsupported("skia-gpu-gles-surface"))?;
        Self::draw_frame_to_target_with_images(
            surface.canvas(),
            frame,
            width,
            height,
            &mut self.canvas.native_fonts,
            &self.native_images,
        )?;
        context
            .flush_and_submit()
            .map_err(|_| RenderError::Unsupported("skia-gpu-gles-submit"))?;
        drop(surface);
        self.gl_surface_attached = true;
        Ok(())
    }

    /// Attach a host-owned Metal device and command queue to this renderer.
    ///
    /// The handles are Objective-C objects supplied by the platform adapter;
    /// Skia retains them while the Ganesh context is alive.  A context alone
    /// does not make [`Self::has_gpu_surface`] true: a real drawable texture
    /// must be submitted through [`Self::render_last_frame_to_metal_texture`]
    /// first.  This split keeps device/context probes from being mistaken for
    /// runtime surface ownership.
    ///
    /// # Safety
    ///
    /// `device` and `queue` must be valid retained Objective-C MTLDevice and
    /// MTLCommandQueue objects and remain valid while this renderer uses the
    /// context. They must belong to the same Metal device.
    #[cfg(all(
        feature = "skia-gpu-metal",
        any(target_os = "macos", target_os = "ios")
    ))]
    pub unsafe fn attach_metal_context(
        &mut self,
        device: *const c_void,
        queue: *const c_void,
    ) -> Result<(), RenderError> {
        if device.is_null() || queue.is_null() {
            return Err(RenderError::Unsupported("skia-gpu-metal-context"));
        }
        let device_id = unsafe { metal_target::context_device(device, queue)? };
        let backend = skia::gpu::mtl::BackendContext::new(
            device as skia::gpu::mtl::Handle,
            queue as skia::gpu::mtl::Handle,
        );
        let context = skia::gpu::direct_contexts::make_metal(&backend, None)
            .ok_or(RenderError::Unsupported("skia-gpu-metal-context"))?;
        self.metal_device_id = Some(device_id);
        self.metal_backend = Some(backend);
        self.metal_context = Some(context);
        self.metal_surface_attached = false;
        Ok(())
    }

    /// Detach the host-owned Metal context and forget the last drawable
    /// attachment. The host must stop presenting drawables before calling
    /// this method, so Skia never retains a stale layer texture.
    #[cfg(all(
        feature = "skia-gpu-metal",
        any(target_os = "macos", target_os = "ios")
    ))]
    pub fn detach_metal_context(&mut self) {
        self.metal_surface_attached = false;
        self.metal_context = None;
        self.metal_backend = None;
        self.metal_device_id = None;
    }

    /// Return whether a Metal context is attached, independently of whether a
    /// drawable has been rendered. This is intentionally not exposed as a GPU
    /// surface capability; callers should use [`Self::has_gpu_surface`].
    #[cfg(all(
        feature = "skia-gpu-metal",
        any(target_os = "macos", target_os = "ios")
    ))]
    pub fn has_metal_context(&self) -> bool {
        self.metal_context.is_some()
    }

    /// Draw the most recently committed frame directly to one host-owned
    /// Metal texture, either a drawable or an offscreen render target.
    ///
    /// Skia records drawing and flushes its command queue before returning.
    /// The host retains the texture until GPU completion. For an offscreen
    /// consumer, submit a completion barrier on the same queue and publish
    /// the immutable texture only after it completes. Returning from this
    /// method is submission evidence, not evidence of GPU completion.
    ///
    /// # Safety
    ///
    /// `texture` must be a live, retained, non-framebuffer-only 2D BGRA8Unorm
    /// MTLTexture with render-target usage and sample count one, created on
    /// the attached device. Width and height must match its physical size.
    /// It may belong to a CAMetalDrawable or an IOSurface/CVPixelBuffer.
    /// The host must retain it through GPU completion and prevent concurrent
    /// writes or consumption while this queue is still rendering.
    #[cfg(all(
        feature = "skia-gpu-metal",
        any(target_os = "macos", target_os = "ios")
    ))]
    pub unsafe fn render_last_frame_to_metal_texture(
        &mut self,
        texture: *const c_void,
        width: u32,
        height: u32,
    ) -> Result<(), RenderError> {
        if self.page_render_mode == PageRenderMode::ExternalFrame {
            return Err(RenderError::Unsupported("external-frame-gpu-owner"));
        }
        if texture.is_null() || width == 0 || height == 0 {
            return Err(RenderError::Unsupported("skia-gpu-metal-texture"));
        }
        if width > i32::MAX as u32 || height > i32::MAX as u32 {
            return Err(RenderError::InvalidViewport);
        }
        let frame = self
            .software_fallback
            .last_frame
            .as_ref()
            .ok_or(RenderError::Unsupported("skia-gpu-metal-frame"))?;
        let context = self
            .metal_context
            .as_mut()
            .ok_or(RenderError::Unsupported("skia-gpu-metal-context"))?;
        let device_id = self
            .metal_device_id
            .ok_or(RenderError::Unsupported("skia-gpu-metal-context"))?;
        unsafe { metal_target::validate(texture, width, height, device_id)? };
        let texture_info = skia::gpu::mtl::TextureInfo::new(texture as skia::gpu::mtl::Handle);
        let target = skia::gpu::backend_render_targets::make_mtl(
            (width as i32, height as i32),
            &texture_info,
        );
        let mut surface = skia::gpu::surfaces::wrap_backend_render_target(
            context,
            &target,
            skia::gpu::SurfaceOrigin::TopLeft,
            skia::ColorType::BGRA8888,
            None,
            None,
        )
        .ok_or(RenderError::Unsupported("skia-gpu-metal-surface"))?;
        Self::draw_frame_to_target_with_images(
            surface.canvas(),
            frame,
            width,
            height,
            &mut self.canvas.native_fonts,
            &self.native_images,
        )?;
        context
            .flush_and_submit()
            .map_err(|_| RenderError::Unsupported("skia-gpu-metal-submit"))?;
        drop(surface);
        self.metal_surface_attached = true;
        Ok(())
    }

    /// Map the committed logical viewport onto the host's physical target.
    /// Both GPU adapters use this drawing path; raster tests exercise its
    /// pixel geometry without claiming that a GPU or drawable was present.
    #[cfg(feature = "skia-backend")]
    fn draw_frame_to_target_with_images(
        canvas: &skia::Canvas,
        frame: &RenderFrame,
        width: u32,
        height: u32,
        fonts: &mut NativeFonts,
        images: &BTreeMap<String, images::NativeImage>,
    ) -> Result<(), RenderError> {
        if width == 0 || height == 0 || width > i32::MAX as u32 || height > i32::MAX as u32 {
            return Err(RenderError::InvalidViewport);
        }
        viewport_surface_layout(frame.viewport, i32::MAX as u32)?;
        // A committed empty viewport has no content, even if the host keeps a
        // nonempty drawable during minimization or a resize transition.
        if frame.viewport.width == 0.0 || frame.viewport.height == 0.0 {
            canvas.clear(skia::Color::TRANSPARENT);
            return Ok(());
        }
        let (_, physical_bytes) = rgba_buffer_layout(width, height)?;
        compositing::layer_depth(&frame.root, physical_bytes)?;
        let scale_x = (f64::from(width) / f64::from(frame.viewport.width)) as f32;
        let scale_y = (f64::from(height) / f64::from(frame.viewport.height)) as f32;
        if !scale_x.is_finite() || !scale_y.is_finite() {
            return Err(RenderError::InvalidViewport);
        }
        canvas.clear(skia::Color::TRANSPARENT);
        canvas.save();
        canvas.scale((scale_x, scale_y));
        Self::draw_frame(canvas, frame, fonts, images);
        canvas.restore();
        Ok(())
    }

    /// Draw the committed page into a destination rectangle without clearing
    /// the rest of the host target. Desktop chrome occupies the remaining bands.
    #[cfg(any(
        feature = "skia-gpu-gles",
        all(
            feature = "skia-gpu-metal",
            any(target_os = "macos", target_os = "ios")
        )
    ))]
    pub(crate) fn draw_frame_into_rect(
        canvas: &skia::Canvas,
        frame: &RenderFrame,
        x: u32,
        y: u32,
        width: u32,
        height: u32,
        fonts: &mut NativeFonts,
        images: &BTreeMap<String, images::NativeImage>,
    ) -> Result<(), RenderError> {
        if width == 0 || height == 0 || width > i32::MAX as u32 || height > i32::MAX as u32 {
            return Err(RenderError::InvalidViewport);
        }
        viewport_surface_layout(frame.viewport, i32::MAX as u32)?;
        if frame.viewport.width == 0.0 || frame.viewport.height == 0.0 {
            return Ok(());
        }
        let scale_x = (f64::from(width) / f64::from(frame.viewport.width)) as f32;
        let scale_y = (f64::from(height) / f64::from(frame.viewport.height)) as f32;
        if !scale_x.is_finite() || !scale_y.is_finite() {
            return Err(RenderError::InvalidViewport);
        }
        canvas.save();
        canvas.translate((x as f32, y as f32));
        canvas.clip_rect(
            skia::Rect::from_xywh(0.0, 0.0, width as f32, height as f32),
            skia::ClipOp::Intersect,
            true,
        );
        canvas.scale((scale_x, scale_y));
        Self::draw_frame(canvas, frame, fonts, images);
        canvas.restore();
        Ok(())
    }
}
