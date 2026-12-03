/// Where accepted page frames are presented. This is independent of the JS
/// engine and of whether an actual GPU surface has received a frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PageRenderMode {
    #[default]
    Raster,
    ExternalFrame,
    NativeGpu,
}

/// A presentation mode validated without constructing a renderer or acquiring
/// drawing resources. Lazy owners retain this token until an explicit Skia use.
#[derive(Clone, Copy, Debug)]
pub struct ValidatedPageRenderMode(PageRenderMode);

impl ValidatedPageRenderMode {
    pub fn new(mode: PageRenderMode) -> Result<Self, RenderError> {
        if mode == PageRenderMode::NativeGpu
            && !cfg!(any(
                feature = "skia-gpu-gles",
                all(
                    feature = "skia-gpu-metal",
                    any(target_os = "macos", target_os = "ios")
                )
            ))
        {
            return Err(RenderError::Unsupported("native-gpu-backend-not-compiled"));
        }
        Ok(Self(mode))
    }

    pub fn mode(self) -> PageRenderMode {
        self.0
    }
}

/// Pure, backend-aware proof for a future page target. Validation allocates no
/// page, Canvas, font provider, pixels or GPU context. This is configuration,
/// not an accepted frame or a presentation receipt.
#[derive(Clone, Copy, Debug)]
pub struct ValidatedPageRenderTarget {
    mode: ValidatedPageRenderMode,
    scale: f64,
    size: RenderTargetSize,
}

impl ValidatedPageRenderTarget {
    pub fn new(mode: PageRenderMode, viewport: Rect, scale: f64) -> Result<Self, RenderError> {
        let mode = ValidatedPageRenderMode::new(mode)?;
        let size = RenderTargetSize::for_viewport(viewport, scale)?;
        Ok(Self { mode, scale, size })
    }

    pub fn size(self) -> RenderTargetSize {
        self.size
    }

    pub fn scale(self) -> f64 {
        self.scale
    }
}

/// Stable renderer type used by host adapters. Native Skia can replace the inner
/// implementation behind the `skia-backend` feature without changing host APIs.
pub struct SkiaRenderer {
    software_fallback: SoftwareRenderer,
    component_frames: BTreeMap<String, Arc<ImageResource>>,
    canvas_bindings: Vec<CanvasOwnerKey>,
    #[cfg(feature = "skia-backend")]
    native_images: BTreeMap<String, images::NativeImage>,
    /// Export validated layout/paint IR to a host-owned presenter without
    /// allocating or rasterizing a second page surface on each commit.
    page_render_mode: PageRenderMode,
    /// Raster density only; never changes layout or simulated device metrics.
    render_scale: f64,
    /// Target of the accepted frame, independent of staged density settings.
    accepted_render_target: Option<RenderTargetSize>,
    /// Numeric density accepted with that page, never a pending target setting.
    accepted_render_scale: Option<f64>,
    last_render_ms: f64,
    /// Independent Canvas state and drawing resources move here on page use.
    canvas: CanvasService,
    #[cfg(feature = "skia-backend")]
    native_surface: Option<skia::Surface>,
    /// Readback from the last Skia raster surface. Keeping this beside the
    /// surface makes the host boundary explicit: a committed frame has been
    /// rasterized by Skia and the bytes returned by [`Self::snapshot`] are
    /// from that surface, rather than from the deterministic software path.
    #[cfg(feature = "skia-backend")]
    native_snapshot: Option<RenderSnapshot>,
    /// Optional host-owned Ganesh Metal context.  The context is only
    /// created after a platform adapter supplies valid MTLDevice and
    /// MTLCommandQueue handles.  Drawable textures are short lived and are
    /// wrapped per frame by [`Self::render_last_frame_to_metal_texture`].
    #[cfg(all(
        feature = "skia-gpu-metal",
        any(target_os = "macos", target_os = "ios")
    ))]
    metal_backend: Option<skia::gpu::mtl::BackendContext>,
    #[cfg(all(
        feature = "skia-gpu-metal",
        any(target_os = "macos", target_os = "ios")
    ))]
    metal_context: Option<skia::gpu::DirectContext>,
    #[cfg(all(
        feature = "skia-gpu-metal",
        any(target_os = "macos", target_os = "ios")
    ))]
    metal_surface_attached: bool,
    #[cfg(all(
        feature = "skia-gpu-metal",
        any(target_os = "macos", target_os = "ios")
    ))]
    metal_device_id: Option<usize>,
    /// Optional host-owned Ganesh OpenGL ES context. The host must make the
    /// EGL context current before attaching it and before rendering a frame.
    /// A context alone is not a surface; `gl_surface_attached` is set only
    /// after a real framebuffer receives the committed frame.
    #[cfg(feature = "skia-gpu-gles")]
    gl_context: Option<skia::gpu::DirectContext>,
    #[cfg(feature = "skia-gpu-gles")]
    gl_surface_attached: bool,
}

impl std::fmt::Debug for SkiaRenderer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SkiaRenderer")
            .field("software_fallback", &self.software_fallback)
            .field("backend", &self.backend_name())
            .field("native_surface", &self.has_native_surface())
            .finish()
    }
}

