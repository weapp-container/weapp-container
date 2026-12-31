#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RenderError {
    InvalidViewport,
    InvalidRenderTarget,
    RenderTargetBudgetExceeded,
    InvalidTransform,
    InvalidOpacity,
    InvalidBorder,
    InvalidScrollOffset,
    InvalidTextStyle,
    InvalidTextLayout,
    InvalidFlowStyle,
    FlowLayout(String),
    TextBudgetExceeded,
    PaintBudgetExceeded,
    CompositingBudgetExceeded,
    PixelBufferOverflow,
    PixelBufferAllocationFailed,
    InvalidFont(String),
    InvalidCanvas(String),
    InvalidImage(String),
    UnsupportedCanvasCommand(String),
    Unsupported(&'static str),
}

impl std::fmt::Display for RenderError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidViewport => {
                f.write_str("viewport coordinates must be finite and dimensions must be non-negative and within renderer limits")
            }
            Self::InvalidRenderTarget => f.write_str("render scale must be finite and positive"),
            Self::RenderTargetBudgetExceeded => f.write_str("render target exceeds 4096 pixels per side or 16 MiB RGBA budget"),
            Self::InvalidTransform => f.write_str("transform, origin, accumulated matrix and transformed geometry must remain finite"),
            Self::InvalidOpacity => f.write_str("node opacity must be finite and between 0 and 1"),
            Self::InvalidBorder => f.write_str("border widths must be finite and non-negative"),
            Self::InvalidScrollOffset => {
                f.write_str("scroll offsets must be finite and non-negative")
            }
            Self::InvalidTextStyle => f.write_str("text size and line height must be finite and non-negative"),
            Self::InvalidTextLayout => f.write_str("text layout must contain finite positions matching the source text"),
            Self::InvalidFlowStyle => f.write_str("flow lengths and flex factors must be finite and valid for their properties"),
            Self::FlowLayout(message) => write!(f, "flow layout failed: {message}"),
            Self::TextBudgetExceeded => f.write_str("frame text source and glyph plan budgets must not exceed 1000000 characters"),
            Self::PaintBudgetExceeded => f.write_str("frame paint tree exceeds 100000 nodes, depth 256 or 1000000 path entries"),
            Self::CompositingBudgetExceeded => f.write_str("opacity groups exceed the 64 MiB additional RGBA layer budget or 32 nested layers"),
            Self::PixelBufferOverflow => {
                f.write_str("render surface is too large for an RGBA8 buffer")
            }
            Self::PixelBufferAllocationFailed => {
                f.write_str("failed to allocate an RGBA8 pixel buffer")
            }
            Self::InvalidFont(message) => write!(f, "invalid native font: {message}"),
            Self::InvalidCanvas(message) => write!(f, "invalid canvas submission: {message}"),
            Self::InvalidImage(message) => write!(f, "invalid image resource: {message}"),
            Self::UnsupportedCanvasCommand(op) => {
                write!(
                    f,
                    "canvas command is not implemented by this renderer: {op}"
                )
            }
            Self::Unsupported(name) => write!(f, "renderer capability is not available: {name}"),
        }
    }
}

impl std::error::Error for RenderError {}

#[derive(Clone, Copy)]
struct SurfaceLayout {
    width: u32,
    height: u32,
    bytes: usize,
}

/// Check the representation required by both RGBA snapshots and their Vec.
/// This is an integer capacity check, not a host memory budget.
fn rgba_buffer_layout(width: u32, height: u32) -> Result<(u32, usize), RenderError> {
    let stride = width
        .checked_mul(4)
        .ok_or(RenderError::PixelBufferOverflow)?;
    let bytes = usize::try_from(stride)
        .ok()
        .and_then(|row| usize::try_from(height).ok()?.checked_mul(row))
        .filter(|bytes| *bytes <= isize::MAX as usize)
        .ok_or(RenderError::PixelBufferOverflow)?;
    Ok((stride, bytes))
}

fn viewport_surface_layout(
    viewport: Rect,
    max_dimension: u32,
) -> Result<SurfaceLayout, RenderError> {
    if !viewport.x.is_finite()
        || !viewport.y.is_finite()
        || !viewport.width.is_finite()
        || !viewport.height.is_finite()
        || viewport.width < 0.0
        || viewport.height < 0.0
    {
        return Err(RenderError::InvalidViewport);
    }
    // i32::MAX/u32::MAX round upward when converted to f32. Compare in f64
    // before any integer cast so that boundary cannot silently saturate.
    let width = f64::from(viewport.width).ceil();
    let height = f64::from(viewport.height).ceil();
    if width > f64::from(max_dimension) || height > f64::from(max_dimension) {
        return Err(RenderError::InvalidViewport);
    }
    let width = width as u32;
    let height = height as u32;
    let (_, bytes) = rgba_buffer_layout(width, height)?;
    Ok(SurfaceLayout {
        width,
        height,
        bytes,
    })
}

/// Batch renderer contract. Hosts submit one frame tree per commit.
pub trait Renderer {
    fn backend_name(&self) -> &'static str;
    fn commit(&mut self, frame: RenderFrame) -> Result<(), RenderError>;
    fn last_frame(&self) -> Option<&RenderFrame>;

    /// Return whether the renderer is backed by a host-owned GPU surface.
    ///
    /// A Skia raster surface is still useful for deterministic offscreen
    /// tests, but it executes on the CPU.  Keeping this bit separate from
    /// [`Self::backend_name`] prevents a raster readback from being reported
    /// as a GPU/device pass by host smoke tests.
    fn has_gpu_surface(&self) -> bool {
        false
    }
}

/// Deterministic renderer used by headless tests and as the fallback path.
#[derive(Debug, Default)]
pub struct SoftwareRenderer {
    last_frame: Option<RenderFrame>,
    last_snapshot: Option<RenderSnapshot>,
    /// Presentation identity, independent from application render frameId.
    snapshot_revision: u64,
}

#[derive(Clone, Copy)]
struct RasterClipBounds {
    left: u32,
    top: u32,
    right: u32,
    bottom: u32,
}

impl RasterClipBounds {
    fn intersect_x(&mut self, left: f32, right: f32) {
        // Clips sample pixel centres, matching the point used by curved and
        // transformed geometry. No intermediate alpha mask is allocated.
        self.left = self.left.max((left - 0.5).ceil().max(0.0) as u32);
        self.right = self.right.min((right - 0.5).ceil().max(0.0) as u32);
    }

    fn intersect_y(&mut self, top: f32, bottom: f32) {
        self.top = self.top.max((top - 0.5).ceil().max(0.0) as u32);
        self.bottom = self.bottom.min((bottom - 0.5).ceil().max(0.0) as u32);
    }

    fn intersect_conservative_x(&mut self, left: f32, right: f32) {
        self.left = self.left.max((left - 0.5).ceil().max(0.0) as u32);
        self.right = self
            .right
            .min(((right - 0.5).floor() + 1.0).max(0.0) as u32);
    }

    fn intersect_conservative_y(&mut self, top: f32, bottom: f32) {
        self.top = self.top.max((top - 0.5).ceil().max(0.0) as u32);
        self.bottom = self
            .bottom
            .min(((bottom - 0.5).floor() + 1.0).max(0.0) as u32);
    }
}

struct RasterClipShape {
    clip: OverflowClip,
    inverse: Transform2D,
}

struct RasterClipState {
    bounds: RasterClipBounds,
    shapes: Vec<RasterClipShape>,
}

impl RasterClipState {
    fn new(width: u32, height: u32) -> Self {
        Self {
            bounds: RasterClipBounds {
                left: 0,
                top: 0,
                right: width,
                bottom: height,
            },
            shapes: Vec::new(),
        }
    }

    fn contains(&self, x: u32, y: u32) -> bool {
        self.shapes.iter().all(|shape| {
            let (x, y) = shape.inverse.apply((x as f32 + 0.5, y as f32 + 0.5));
            shape.clip.contains(x, y)
        })
    }

    fn push(&mut self, clip: OverflowClip, transform: Transform2D) {
        let Some(inverse) = transform.inverse() else {
            self.bounds.right = self.bounds.left;
            return;
        };
        let bounds = clip.bounds;
        if (clip.clip_x
            && (!bounds.x.is_finite() || !bounds.width.is_finite() || bounds.width <= 0.0))
            || (clip.clip_y
                && (!bounds.y.is_finite() || !bounds.height.is_finite() || bounds.height <= 0.0))
        {
            self.bounds.right = self.bounds.left;
            return;
        }
        let axis_aligned = transform.b == 0.0 && transform.c == 0.0;
        let reflected_axis =
            (clip.clip_x && transform.a < 0.0) || (clip.clip_y && transform.d < 0.0);
        if axis_aligned {
            if clip.clip_x {
                let left = bounds.x * transform.a + transform.e;
                let right = (bounds.x + bounds.width) * transform.a + transform.e;
                if transform.a < 0.0 {
                    // Reflection maps local [left, right) to world
                    // (left, right]. Keep both endpoints in this conservative
                    // scissor; inverse containment resolves their ownership.
                    self.bounds
                        .intersect_conservative_x(left.min(right), left.max(right));
                } else {
                    self.bounds.intersect_x(left, right);
                }
            }
            if clip.clip_y {
                let top = bounds.y * transform.d + transform.f;
                let bottom = (bounds.y + bounds.height) * transform.d + transform.f;
                if transform.d < 0.0 {
                    self.bounds
                        .intersect_conservative_y(top.min(bottom), top.max(bottom));
                } else {
                    self.bounds.intersect_y(top, bottom);
                }
            }
        } else if clip.clip_x && clip.clip_y {
            let corners = [
                transform.apply((bounds.x, bounds.y)),
                transform.apply((bounds.x + bounds.width, bounds.y)),
                transform.apply((bounds.x, bounds.y + bounds.height)),
                transform.apply((bounds.x + bounds.width, bounds.y + bounds.height)),
            ];
            let min_x = corners
                .iter()
                .map(|point| point.0)
                .fold(f32::INFINITY, f32::min);
            let max_x = corners
                .iter()
                .map(|point| point.0)
                .fold(f32::NEG_INFINITY, f32::max);
            let min_y = corners
                .iter()
                .map(|point| point.1)
                .fold(f32::INFINITY, f32::min);
            let max_y = corners
                .iter()
                .map(|point| point.1)
                .fold(f32::NEG_INFINITY, f32::max);
            // An AABB is only a conservative scan bound, not the clip's
            // half-open ownership rule. Its maximum may come from an
            // inclusive local edge (for example after a 90 degree rotation).
            // Keep both extrema until inverse containment tests the shape.
            self.bounds.intersect_conservative_x(min_x, max_x);
            self.bounds.intersect_conservative_y(min_y, max_y);
        }
        // Positive axis-aligned rectangles collapse into one scissor. Curves,
        // reflected endpoints and rotated/sheared stripes retain the same
        // inverse-space containment rule as hit testing.
        if !axis_aligned
            || reflected_axis
            || (clip.clip_x && clip.clip_y && !is_zero_corner_radii(&clip.radii))
        {
            self.shapes.push(RasterClipShape { clip, inverse });
        }
    }
}

impl SoftwareRenderer {
    pub fn new() -> Self {
        Self::default()
    }

    fn validate_node(node: &RenderNode) -> Result<(), RenderError> {
        validate_text_budget(node)?;
        validate_containing_blocks(node)?;
        Self::validate_node_contents(node)?;
        transforms::validate(node)
    }

    fn validate_node_contents(node: &RenderNode) -> Result<(), RenderError> {
        node.validate_anonymous_flex_order()?;
        if let Some(flow) = node.style.and_then(|style| style.flow) {
            flow.validate()?;
        }
        if !node.opacity.is_finite() || !(0.0..=1.0).contains(&node.opacity) {
            return Err(RenderError::InvalidOpacity);
        }
        if let Some(style) = node.text_style {
            style.validate()?;
            if style.flow.is_some() && node.text.is_some() && node.text_layout.is_none() {
                return Err(RenderError::InvalidTextLayout);
            }
        }
        if let Some(layout) = &node.text_layout {
            if node.text_style.is_none() {
                return Err(RenderError::InvalidTextLayout);
            }
            layout.validate_with_style(
                node.text.as_deref().ok_or(RenderError::InvalidTextLayout)?,
                node.text_style.ok_or(RenderError::InvalidTextLayout)?,
            )?;
            let content = node.style.unwrap_or_default().content_box(node.bounds);
            // A leaf's line formatting width is its allocated content width.
            // Text plus children uses a private solver text box and records
            // that box's finite width and origin in the flow plan instead.
            if let Some(flow) = &layout.flow {
                if node.children.is_empty()
                    && (flow.available_width != Some(content.width)
                        || flow.offset_x != 0.0
                        || flow.offset_y != 0.0)
                {
                    return Err(RenderError::InvalidTextLayout);
                }
            }
            if layout.glyphs.iter().any(|glyph| {
                !(content.x + glyph.x).is_finite() || !(content.y + glyph.baseline_y).is_finite()
            }) {
                return Err(RenderError::InvalidTextLayout);
            }
        }
        if let Some(offset) = node.scroll_offset {
            if ![offset.scroll_left, offset.scroll_top]
                .into_iter()
                .all(|value| value.is_finite() && value >= 0.0)
            {
                return Err(RenderError::InvalidScrollOffset);
            }
        }
        for border in node.style.unwrap_or_default().border {
            border.validate()?;
        }
        let insets = node.style.unwrap_or_default().border_insets();
        if !insets.horizontal().is_finite() || !insets.vertical().is_finite() {
            return Err(RenderError::InvalidBorder);
        }
        for child in &node.children {
            Self::validate_node_contents(child)?;
        }
        Ok(())
    }

    /// Rasterize the frame using the same deterministic source-over semantics
    /// used by the software fallback.  This output is also the portable
    /// handoff format for hosts that own the actual window/surface.
    fn rasterize(frame: &RenderFrame) -> Result<RenderSnapshot, RenderError> {
        let SurfaceLayout { width, height, .. } =
            viewport_surface_layout(frame.viewport, u32::MAX)?;
        Self::rasterize_at_size(frame, width, height)
    }

    fn rasterize_at_size(
        frame: &RenderFrame,
        width: u32,
        height: u32,
    ) -> Result<RenderSnapshot, RenderError> {
        if width == 0 || height == 0 {
            return Err(RenderError::InvalidRenderTarget);
        }
        let (stride, bytes) = rgba_buffer_layout(width, height)?;
        let scale_x = width as f32 / frame.viewport.width;
        let scale_y = height as f32 / frame.viewport.height;
        if !scale_x.is_finite() || !scale_y.is_finite() || scale_x <= 0.0 || scale_y <= 0.0 {
            return Err(RenderError::InvalidRenderTarget);
        }
        let device_transform = Transform2D {
            a: scale_x,
            b: 0.0,
            c: 0.0,
            d: scale_y,
            e: 0.0,
            f: 0.0,
        };
        let depth = compositing::layer_depth(&frame.root, bytes)?;
        let mut layers = compositing::LayerPool::new(depth, bytes)?;
        let mut pixels = vec![0; bytes];
        let plan = paint::PaintPlan::new_validated(&frame.root);
        let mut groups = Vec::new();
        for command in &plan.commands {
            let entry = &plan.nodes[command.node];
            match command.op {
                paint::Op::Begin => {
                    let alpha = (entry.paint_active && entry.opacity < 1.0)
                        .then(|| compositing::alpha(entry.opacity));
                    groups.push(alpha.map(|alpha| {
                        let parent = std::mem::replace(&mut pixels, layers.take());
                        (parent, alpha)
                    }));
                }
                paint::Op::End => {
                    if let Some((mut parent, alpha)) = groups.pop().flatten() {
                        compositing::composite(&mut parent, &pixels, alpha);
                        layers.recycle(std::mem::replace(&mut pixels, parent));
                    }
                }
                phase => {
                    if !entry.paint_active || entry.transform.inverse().is_none() {
                        continue;
                    }
                    let mut clips = RasterClipState::new(width, height);
                    for ancestor in plan.clips(command.node) {
                        clips.push(ancestor.clip, device_transform.multiply(ancestor.transform));
                    }
                    Self::draw_phase(
                        &mut pixels,
                        (width, height),
                        entry.node,
                        &frame.images,
                        device_transform.multiply(entry.transform),
                        &clips,
                        phase,
                    );
                }
            }
        }
        Ok(RenderSnapshot {
            frame_id: frame.frame_id,
            width,
            height,
            stride,
            format: "rgba8-premultiplied".into(),
            pixels,
        })
    }

    fn draw_phase(
        pixels: &mut [u8],
        surface: (u32, u32),
        node: &RenderNode,
        images: &BTreeMap<String, Arc<ImageResource>>,
        transform: Transform2D,
        clips: &RasterClipState,
        phase: paint::Op,
    ) {
        if phase == paint::Op::Background {
            if let Some(color) = node.background {
                Self::draw_transformed_rect(
                    pixels,
                    surface,
                    node.bounds,
                    transform,
                    node.style.unwrap_or_default().border_radius,
                    [color.red, color.green, color.blue, color.alpha],
                    clips,
                );
            }
            Self::draw_border(pixels, surface, node, transform, 1.0, clips);
        } else {
            paint::control(node, |bounds, radius, color| {
                let corner = CornerRadius {
                    x: radius,
                    y: radius,
                };
                Self::draw_transformed_rect(
                    pixels,
                    surface,
                    bounds,
                    transform,
                    [corner; 4],
                    color,
                    clips,
                );
            });
            if let Some(resource) = node
                .image
                .as_ref()
                .and_then(|image| images.get(&image.resource))
            {
                images::draw_software(pixels, surface, node, resource, transform, 1.0, clips);
            }
        }
    }

    fn draw_border(
        pixels: &mut [u8],
        surface: (u32, u32),
        node: &RenderNode,
        transform: Transform2D,
        opacity: f32,
        clips: &RasterClipState,
    ) {
        let (mut style, button_outline) = node.border_paint_style();
        if button_outline {
            // Center sampling would drop half-pixel edges at 1x. Preserve
            // coverage in one device pixel until the edge spans a full pixel.
            let x = transform.a.hypot(transform.b);
            let y = transform.c.hypot(transform.d);
            for (side, scale) in style.border.iter_mut().zip([y, x, y, x]) {
                let coverage = side.width * scale;
                if coverage > 0.0 && coverage < 1.0 {
                    side.color.alpha = (f32::from(side.color.alpha) * coverage).round() as u8;
                    side.width = scale.recip();
                }
            }
        }
        let geometry = BorderGeometry::new(node.bounds, style);
        if !geometry.has_border() || node.bounds.width <= 0.0 || node.bounds.height <= 0.0 {
            return;
        }
        let Some(inverse) = transform.inverse() else {
            return;
        };
        let corners = [
            transform.apply((node.bounds.x, node.bounds.y)),
            transform.apply((node.bounds.x + node.bounds.width, node.bounds.y)),
            transform.apply((
                node.bounds.x + node.bounds.width,
                node.bounds.y + node.bounds.height,
            )),
            transform.apply((node.bounds.x, node.bounds.y + node.bounds.height)),
        ];
        if corners
            .iter()
            .any(|point| !point.0.is_finite() || !point.1.is_finite())
        {
            return;
        }
        let (width, height) = surface;
        let mut bounds = clips.bounds;
        bounds.intersect_conservative_x(
            corners
                .iter()
                .map(|point| point.0)
                .fold(f32::INFINITY, f32::min),
            corners
                .iter()
                .map(|point| point.0)
                .fold(f32::NEG_INFINITY, f32::max),
        );
        bounds.intersect_conservative_y(
            corners
                .iter()
                .map(|point| point.1)
                .fold(f32::INFINITY, f32::min),
            corners
                .iter()
                .map(|point| point.1)
                .fold(f32::NEG_INFINITY, f32::max),
        );
        for y in bounds.top..bounds.bottom.min(height) {
            for x in bounds.left..bounds.right.min(width) {
                if !clips.contains(x, y) {
                    continue;
                }
                let local = inverse.apply((x as f32 + 0.5, y as f32 + 0.5));
                let Some(side) = geometry.side_at(local.0, local.1) else {
                    continue;
                };
                let color = style.border[side].color;
                let alpha = (f32::from(color.alpha) * opacity).clamp(0.0, 255.0).round() as u8;
                let offset = (y as usize * width as usize + x as usize) * 4;
                blend_pixel(
                    &mut pixels[offset..offset + 4],
                    [color.red, color.green, color.blue, alpha],
                );
            }
        }
    }

    fn draw_transformed_rect(
        pixels: &mut [u8],
        surface: (u32, u32),
        bounds: Rect,
        transform: Transform2D,
        radii: [CornerRadius; 4],
        source: [u8; 4],
        clips: &RasterClipState,
    ) {
        let (width, height) = surface;
        if bounds.width <= 0.0 || bounds.height <= 0.0 || source[3] == 0 {
            return;
        }
        if transform == Transform2D::IDENTITY && is_zero_corner_radii(&radii) {
            // Preserve the inexpensive axis-aligned path used by the common
            // case (most WXML boxes have no transform).
            let left = bounds.x.floor().max(0.0).min(width as f32) as u32;
            let top = bounds.y.floor().max(0.0).min(height as f32) as u32;
            let right = (bounds.x + bounds.width).ceil().max(0.0).min(width as f32) as u32;
            let bottom = (bounds.y + bounds.height)
                .ceil()
                .max(0.0)
                .min(height as f32) as u32;
            for y in top.max(clips.bounds.top)..bottom.min(clips.bounds.bottom) {
                for x in left.max(clips.bounds.left)..right.min(clips.bounds.right) {
                    if !clips.contains(x, y) {
                        continue;
                    }
                    let offset = (y as usize * width as usize + x as usize) * 4;
                    blend_pixel(&mut pixels[offset..offset + 4], source);
                }
            }
            return;
        }
        let corners = [
            transform.apply((bounds.x, bounds.y)),
            transform.apply((bounds.x + bounds.width, bounds.y)),
            transform.apply((bounds.x + bounds.width, bounds.y + bounds.height)),
            transform.apply((bounds.x, bounds.y + bounds.height)),
        ];
        if corners
            .iter()
            .any(|(x, y)| !x.is_finite() || !y.is_finite())
        {
            return;
        }
        let min_x = corners
            .iter()
            .map(|(x, _)| *x)
            .fold(f32::INFINITY, f32::min);
        let max_x = corners
            .iter()
            .map(|(x, _)| *x)
            .fold(f32::NEG_INFINITY, f32::max);
        let min_y = corners
            .iter()
            .map(|(_, y)| *y)
            .fold(f32::INFINITY, f32::min);
        let max_y = corners
            .iter()
            .map(|(_, y)| *y)
            .fold(f32::NEG_INFINITY, f32::max);
        let left = min_x.floor().max(0.0).min(width as f32) as u32;
        let top = min_y.floor().max(0.0).min(height as f32) as u32;
        let right = max_x.ceil().max(0.0).min(width as f32) as u32;
        let bottom = max_y.ceil().max(0.0).min(height as f32) as u32;
        let Some(inverse) = transform.inverse() else {
            return;
        };
        for y in top.max(clips.bounds.top)..bottom.min(clips.bounds.bottom) {
            for x in left.max(clips.bounds.left)..right.min(clips.bounds.right) {
                if !clips.contains(x, y) {
                    continue;
                }
                let local = inverse.apply((x as f32 + 0.5, y as f32 + 0.5));
                if !rounded_rect_contains(bounds, local.0, local.1, radii) {
                    continue;
                }
                let offset = (y as usize * width as usize + x as usize) * 4;
                blend_pixel(&mut pixels[offset..offset + 4], source);
            }
        }
    }

    /// Monotonic identity for accepted page presentations. Scroll replay and
    /// density repaint can retain frameId while changing all visible pixels.
    pub fn snapshot_revision(&self) -> u64 {
        self.snapshot_revision
    }

    pub fn snapshot(&self) -> Option<RenderSnapshot> {
        self.last_snapshot.clone()
    }

    fn commit_frame(
        &mut self,
        frame: RenderFrame,
        capture_snapshot: bool,
    ) -> Result<(), RenderError> {
        let candidate = page_frame::PreparedSoftwarePage::prepare(self, frame, capture_snapshot)?;
        drop(candidate.accept(self));
        Ok(())
    }
}

