//! Canvas command histories, pixels and native drawing resources.
//!
//! Independent surfaces use their legacy string map. Page surfaces use a
//! separate typed-owner map and publish through a prepared page transaction.
//! A service exists before a page renderer and moves into that renderer on
//! explicit page use. Both stores share one native font provider.

#[cfg(all(test, feature = "skia-backend"))]
use super::canvas_work_probes;
#[cfg(not(feature = "skia-backend"))]
use super::rasterize_prepared_canvas;
use super::{
    canvas_batch::PreparedCanvasBatch, canvas_image, CanvasCommand, CanvasFrame, RenderError,
    RenderSnapshot,
};
#[cfg(feature = "skia-backend")]
use super::{
    canvas_batch::PreparedCanvasCommand, native_raster, CanvasLineCap, CanvasLineJoin, CanvasPoint,
    CanvasRasterState, CanvasTextAlign, CanvasTextBaseline, CanvasTransform, NativeFontData,
    NativeFontInfo, NativeFonts,
};
#[cfg(feature = "skia-backend")]
use skia_safe as skia;
#[cfg(feature = "skia-backend")]
use std::cell::RefCell;
use std::collections::BTreeMap;
#[cfg(feature = "skia-backend")]
use std::rc::Rc;
use std::sync::Arc;

#[derive(PartialEq, Eq)]
enum OwnedDraw {
    Legacy,
    Node,
    WebGl,
}

/// One owned Canvas state, independent of page layout and GPU contexts.
#[cfg_attr(not(feature = "skia-backend"), derive(Default))]
pub struct CanvasService {
    pub(super) portable_font: Option<super::PortableFontData>,
    pub(super) commands: BTreeMap<String, Vec<CanvasCommand>>,
    bitmaps: BTreeMap<u32, Arc<canvas_image::DecodedBitmap>>,
    snapshots: BTreeMap<String, RenderSnapshot>,
    batch_starts: BTreeMap<String, Vec<usize>>,
    pub(super) owned: super::owned_canvas::OwnedCanvasSurfaces,
    #[cfg(feature = "skia-backend")]
    pub(super) native_fonts: NativeFonts,
    #[cfg(feature = "skia-backend")]
    offscreen_fonts: Option<Rc<RefCell<NativeFonts>>>,
}

#[cfg(feature = "skia-backend")]
impl Default for CanvasService {
    fn default() -> Self {
        Self {
            portable_font: None,
            commands: BTreeMap::new(),
            bitmaps: BTreeMap::new(),
            snapshots: BTreeMap::new(),
            batch_starts: BTreeMap::new(),
            owned: BTreeMap::new(),
            #[cfg(feature = "skia-backend")]
            native_fonts: NativeFonts::new(),
            offscreen_fonts: None,
        }
    }
}

impl CanvasService {
    pub fn install_portable_text_font(
        &mut self,
        font: super::PortableFontData,
    ) -> Result<super::PortableFontIdentity, RenderError> {
        if self.portable_font.is_some() {
            return Err(RenderError::InvalidFont(
                "external text font is immutable for this owner".into(),
            ));
        }
        let identity = font.identity();
        self.portable_font = Some(font);
        Ok(identity)
    }

    /// Validate and render one complete batch before publishing its history.
    pub fn commit(&mut self, frame: CanvasFrame) -> Result<RenderSnapshot, RenderError> {
        self.commit_with_backend(frame, Self::render_prepared_canvas)
    }

    pub fn snapshot(&self, id: &str) -> Option<RenderSnapshot> {
        self.snapshots.get(id).cloned()
    }

    pub fn snapshot_ref(&self, id: &str) -> Option<&RenderSnapshot> {
        self.snapshots.get(id)
    }

    pub fn ids(&self) -> impl Iterator<Item = &str> {
        self.snapshots.keys().map(String::as_str)
    }

    /// Bind the AppService reader before the Canvas owner moves into a page.
    /// No page, surface, or borrowed Session is retained by the callback.
    #[doc(hidden)]
    pub fn offscreen_text_provider(&mut self) -> Option<container_core::offscreen_text::Provider> {
        #[cfg(feature = "skia-backend")]
        {
            let fonts = self.offscreen_fonts.get_or_insert_with(|| {
                let mut fonts = NativeFonts::new();
                self.native_fonts.sync_offscreen(&mut fonts);
                Rc::new(RefCell::new(fonts))
            });
            Some(super::offscreen_text::provider(Rc::clone(fonts)))
        }
        #[cfg(not(feature = "skia-backend"))]
        None
    }

    #[cfg(feature = "skia-backend")]
    fn sync_offscreen_fonts(&self) {
        if let Some(fonts) = &self.offscreen_fonts {
            let mut fonts = fonts.borrow_mut();
            self.native_fonts.sync_offscreen(&mut fonts);
        }
    }

    #[cfg(feature = "skia-backend")]
    pub fn install_native_fonts(
        &mut self,
        sources: &[NativeFontData],
    ) -> Result<NativeFontInfo, RenderError> {
        let info = self.native_fonts.install(sources)?;
        self.sync_offscreen_fonts();
        Ok(info)
    }

    /// Install the complete native font set before any Canvas/page work and
    /// disable system fallback. The same provider moves into the page owner.
    #[cfg(feature = "skia-backend")]
    pub fn install_native_fonts_only(
        &mut self,
        sources: &[NativeFontData],
    ) -> Result<NativeFontInfo, RenderError> {
        let info = self.native_fonts.install_only(sources)?;
        self.sync_offscreen_fonts();
        Ok(info)
    }

    #[cfg(feature = "skia-backend")]
    pub fn native_font_info(&self) -> NativeFontInfo {
        self.native_fonts.info()
    }

    pub(super) fn commit_with_backend(
        &mut self,
        mut frame: CanvasFrame,
        render: impl FnOnce(&mut Self, &PreparedCanvasBatch) -> Result<RenderSnapshot, RenderError>,
    ) -> Result<RenderSnapshot, RenderError> {
        if frame.canvas_id.trim().is_empty() {
            return Err(RenderError::InvalidCanvas("canvasId is required".into()));
        }
        // A WebGL swap replaces the whole display. Its strip IDs are local to
        // this frame, never retained as sprite IDs or replayed by reserve.
        if !frame.reserve
            && frame.canvas_id == "game"
            && frame.commands.iter().any(|cmd| {
                cmd.op == "drawImage" && cmd.args.first().is_some_and(|kind| kind == "frameBitmap")
            })
        {
            for cmd in &mut frame.commands {
                if cmd.op == "drawImage" {
                    if !cmd.args.first().is_some_and(|kind| kind == "frameBitmap") {
                        return Err(RenderError::InvalidCanvas(
                            "mixed game bitmap sources".into(),
                        ));
                    }
                    cmd.args[0] = "bitmap".into();
                }
            }
            let prepared = PreparedCanvasBatch::prepare_batches(
                &frame,
                &[],
                &BTreeMap::new(),
                &BTreeMap::new(),
            )?;
            let snapshot = render(self, &prepared)?;
            #[cfg(feature = "skia-backend")]
            self.native_fonts.begin_render();
            self.commands.remove(&frame.canvas_id);
            self.batch_starts.remove(&frame.canvas_id);
            self.snapshots.insert(frame.canvas_id, snapshot.clone());
            return Ok(snapshot);
        }
        let previous_len = if frame.reserve {
            self.commands.get(&frame.canvas_id).map_or(0, Vec::len)
        } else {
            0
        };
        let mut batch_starts = if frame.reserve {
            self.batch_starts
                .get(&frame.canvas_id)
                .cloned()
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        // Empty draws create no replay boundary or unbounded marker history.
        if previous_len > 0 && !frame.commands.is_empty() {
            batch_starts.push(previous_len);
        }
        let mut history = if frame.reserve {
            self.commands
                .get(&frame.canvas_id)
                .cloned()
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        // Reject command-count growth before extending the retained allocation.
        if previous_len
            .checked_add(frame.commands.len())
            .and_then(|count| count.checked_add(batch_starts.len()))
            .is_none_or(|count| count > PreparedCanvasBatch::MAX_COMMANDS)
        {
            return Err(RenderError::InvalidCanvas(
                "canvas command budget exceeded".into(),
            ));
        }
        history.append(&mut frame.commands);
        frame.commands = history.clone();
        // Guest decoding, normalization and all replay budgets precede entry
        // into the backend. ResetState cannot be supplied through CanvasCommand.
        let known = bitmap_table(&self.bitmaps, &frame)?;
        let prepared =
            PreparedCanvasBatch::prepare_batches(&frame, &batch_starts, &known, &self.snapshots)?;
        let snapshot = render(self, &prepared)?;
        self.bitmaps = known;
        // Font installation becomes immutable with a published native image,
        // including successful readback. A rejected first transaction must
        // not permanently freeze the owner's previously installable fonts.
        #[cfg(feature = "skia-backend")]
        self.native_fonts.begin_render();
        self.batch_starts
            .insert(frame.canvas_id.clone(), batch_starts);
        self.commands.insert(frame.canvas_id.clone(), history);
        self.snapshots.insert(frame.canvas_id, snapshot.clone());
        Ok(snapshot)
    }

    pub(super) fn prepare_owned_update(
        &mut self,
        owner: &super::CanvasOwnerKey,
        frame: CanvasFrame,
    ) -> Result<super::owned_canvas::PreparedOwnedCanvasUpdate, RenderError> {
        self.prepare_owned_update_with(owner, frame, OwnedDraw::Legacy)
    }

    pub(super) fn prepare_owned_node_update(
        &mut self,
        owner: &super::CanvasOwnerKey,
        frame: CanvasFrame,
    ) -> Result<super::owned_canvas::PreparedOwnedCanvasUpdate, RenderError> {
        self.prepare_owned_update_with(owner, frame, OwnedDraw::Node)
    }

    pub(super) fn prepare_owned_webgl_update(
        &mut self,
        owner: &super::CanvasOwnerKey,
        frame: CanvasFrame,
    ) -> Result<super::owned_canvas::PreparedOwnedCanvasUpdate, RenderError> {
        if frame.reserve
            || frame.bitmaps.is_empty()
            || frame.commands.iter().any(|cmd| match cmd.op.as_str() {
                "setTransform" | "setImageSmoothing" => false,
                "drawImage" => {
                    cmd.args.first().and_then(serde_json::Value::as_str) != Some("bitmap")
                }
                _ => true,
            })
        {
            return Err(RenderError::InvalidCanvas(
                "expected a complete WebGL bitmap frame".into(),
            ));
        }
        self.prepare_owned_update_with(owner, frame, OwnedDraw::WebGl)
    }

    fn prepare_owned_update_with(
        &mut self,
        owner: &super::CanvasOwnerKey,
        mut frame: CanvasFrame,
        mode: OwnedDraw,
    ) -> Result<super::owned_canvas::PreparedOwnedCanvasUpdate, RenderError> {
        let preserve_state = mode == OwnedDraw::Node;
        use super::owned_canvas::{self, OwnedCanvasSurface, PreparedOwnedCanvasUpdate};
        owner.validate()?;
        if frame.canvas_id.trim().is_empty() {
            return Err(RenderError::InvalidCanvas("canvasId is required".into()));
        }
        if !self.owned.contains_key(owner) && self.owned.len() >= owned_canvas::MAX_OWNED_CANVASES {
            return Err(RenderError::InvalidCanvas(
                "owned canvas count budget exceeded".into(),
            ));
        }
        let previous = frame.reserve.then(|| self.owned.get(owner)).flatten();
        if preserve_state
            && previous.is_some_and(|surface| {
                (surface.snapshot.width, surface.snapshot.height) != (frame.width, frame.height)
            })
        {
            return Err(RenderError::InvalidCanvas(
                "owned canvas node resize requires reserve=false".into(),
            ));
        }
        let path_prefix = if preserve_state {
            previous.and_then(|surface| surface.redraw_history(&frame))
        } else {
            None
        };
        let previous = previous.filter(|_| path_prefix.is_none());
        let previous_commands = path_prefix
            .as_deref()
            .unwrap_or_else(|| previous.map_or(&[][..], |surface| surface.history.as_slice()));
        let previous_starts = previous.map_or(&[][..], |surface| surface.batch_starts.as_slice());
        let new_boundary =
            !preserve_state && !previous_commands.is_empty() && !frame.commands.is_empty();
        let Some(command_count) = previous_commands
            .len()
            .checked_add(frame.commands.len())
            .filter(|count| {
                *count + previous_starts.len() + usize::from(new_boundary)
                    <= PreparedCanvasBatch::MAX_COMMANDS
            })
        else {
            return Err(RenderError::InvalidCanvas(
                "canvas command budget exceeded".into(),
            ));
        };
        // A retained draw may only sample immutable pixels from its own node.
        // Never resolve a guest-supplied canvas ID against the service map.
        let mut node_images = BTreeMap::new();
        if preserve_state {
            if frame.commands.iter().any(|cmd| {
                cmd.op == "drawImage" && cmd.args.first().and_then(serde_json::Value::as_str) != Some("bitmap")
            }) {
                return Err(RenderError::UnsupportedCanvasCommand("drawImage".into()));
            }
            if let Some(old) = previous {
                node_images.clone_from(&old.bitmaps);
            }
            for bitmap in frame.bitmaps.drain(..) {
                if let Some(old) = node_images.get(&bitmap.id) {
                    if old.as_ref() != &bitmap {
                        return Err(RenderError::InvalidCanvas("cannot change a retained image".into()));
                    }
                } else {
                    node_images.insert(bitmap.id, Arc::new(bitmap));
                }
            }
        }
        let mut batch_starts = previous_starts.to_vec();
        if new_boundary {
            batch_starts.push(previous_commands.len());
        }
        if !preserve_state || !previous_commands.is_empty() {
            let mut history = if preserve_state {
                let mut history = Vec::with_capacity(command_count);
                history.extend_from_slice(previous_commands);
                history
            } else {
                previous_commands.to_vec()
            };
            history.append(&mut frame.commands);
            frame.commands = history;
        }
        let known = (mode == OwnedDraw::Legacy)
            .then(|| bitmap_table(&self.bitmaps, &frame))
            .transpose()?;
        let prepared = if let Some(known) = &known {
            PreparedCanvasBatch::prepare_batches(&frame, &batch_starts, known, &self.snapshots)?
        } else {
            PreparedCanvasBatch::prepare_batches(
                &frame,
                &batch_starts,
                &node_images,
                &BTreeMap::new(),
            )?
        };
        // GL frames replace the complete surface. Never replay frame-local IDs or
        // publish them into the legacy bitmap table shared by unrelated canvases.
        if mode == OwnedDraw::WebGl {
            frame.commands.clear();
        }
        let image_bytes = node_images.values().try_fold(0usize, |bytes, bitmap| {
            bytes.checked_add(bitmap.rgba.capacity() + std::mem::size_of::<canvas_image::DecodedBitmap>())
        }).filter(|bytes| *bytes <= canvas_image::MAX_BITMAP_TABLE_BYTES)
            .ok_or_else(|| RenderError::InvalidCanvas("canvas image budget exceeded".into()))?;
        let retained_bytes = owned_canvas::retained_bytes(
            owner,
            &frame.commands,
            frame.commands.capacity(),
            batch_starts.capacity(),
            prepared.byte_len,
        )?.saturating_add(image_bytes);
        let total = self
            .owned
            .iter()
            .filter(|(key, _)| *key != owner)
            .try_fold(retained_bytes, |total, (_, surface)| {
                total.checked_add(surface.retained_bytes)
            })
            .filter(|bytes| *bytes <= owned_canvas::MAX_OWNED_CANVAS_BYTES);
        if total.is_none() {
            return Err(RenderError::InvalidCanvas(
                "owned canvas total byte budget exceeded".into(),
            ));
        }
        let snapshot = self.render_prepared_canvas(&prepared)?;
        let image = owned_canvas::image_from_snapshot(&snapshot)?;
        let surface = std::sync::Arc::new(OwnedCanvasSurface {
            history: frame.commands,
            bitmaps: node_images,
            batch_starts,
            snapshot,
            image,
            retained_bytes,
        });
        let mut surfaces = self.owned.clone();
        surfaces.insert(owner.clone(), surface);
        if let Some(known) = known {
            self.bitmaps = known;
        }
        Ok(PreparedOwnedCanvasUpdate {
            owner: Some(owner.clone()),
            surfaces,
        })
    }

    fn render_prepared_canvas(
        &mut self,
        frame: &PreparedCanvasBatch,
    ) -> Result<RenderSnapshot, RenderError> {
        #[cfg(feature = "skia-backend")]
        {
            let mut surface = render_native_canvas(frame, &mut self.native_fonts)?;
            #[cfg(test)]
            canvas_work_probes::native_readback();
            let snapshot = native_raster::readback_native(
                &mut surface,
                frame.frame_id,
                frame.width,
                frame.height,
            )?;
            debug_assert_eq!(snapshot.stride, frame.stride);
            debug_assert_eq!(snapshot.pixels.len(), frame.byte_len);
            Ok(snapshot)
        }
        #[cfg(not(feature = "skia-backend"))]
        Ok(rasterize_prepared_canvas(frame))
    }
}

fn bitmap_table(
    existing: &BTreeMap<u32, Arc<canvas_image::DecodedBitmap>>,
    frame: &CanvasFrame,
) -> Result<BTreeMap<u32, Arc<canvas_image::DecodedBitmap>>, RenderError> {
    let mut known = existing.clone();
    let mut bytes = known
        .values()
        .map(|bitmap| bitmap.rgba.len())
        .sum::<usize>();
    for bitmap in &frame.bitmaps {
        bytes = bytes.saturating_add(bitmap.rgba.len());
        if bytes > canvas_image::MAX_BITMAP_TABLE_BYTES {
            return Err(RenderError::InvalidCanvas(
                "canvas bitmap table byte budget exceeded".into(),
            ));
        }
        known.insert(bitmap.id, Arc::new(bitmap.clone()));
    }
    Ok(known)
}

#[cfg(feature = "skia-backend")]
fn render_native_canvas(
    frame: &PreparedCanvasBatch,
    fonts: &mut NativeFonts,
) -> Result<skia::Surface, RenderError> {
    if frame.width > i32::MAX as u32 || frame.height > i32::MAX as u32 {
        return Err(RenderError::InvalidCanvas(
            "canvas dimensions exceed Skia limits".into(),
        ));
    }
    // Reject known compound limitations before allocating a surface or
    // looking up any earlier glyph. Save/restore affects the dash state.
    let mut dashed = false;
    let mut dash_stack = Vec::new();
    for command in &frame.commands {
        match command {
            PreparedCanvasCommand::ResetState => {
                dashed = false;
                dash_stack.clear();
            }
            PreparedCanvasCommand::SetLineDash { pattern, .. } => dashed = !pattern.is_empty(),
            PreparedCanvasCommand::Save => dash_stack.push(dashed),
            PreparedCanvasCommand::Restore => {
                if let Some(saved) = dash_stack.pop() {
                    dashed = saved;
                }
            }
            PreparedCanvasCommand::StrokeText { .. } if dashed => {
                return Err(RenderError::UnsupportedCanvasCommand(
                    "strokeText with line dash".into(),
                ));
            }
            _ => {}
        }
    }
    let size = (frame.width.max(1) as i32, frame.height.max(1) as i32);
    #[cfg(test)]
    canvas_work_probes::native_surface();
    let mut surface = skia::surfaces::raster_n32_premul(size)
        .ok_or(RenderError::Unsupported("skia-canvas-surface"))?;
    surface.canvas().clear(skia::Color::TRANSPARENT);
    execute_native_canvas(surface.canvas(), frame, fonts)?;
    Ok(surface)
}

#[cfg(feature = "skia-backend")]
fn execute_native_canvas(
    canvas: &skia::Canvas,
    frame: &PreparedCanvasBatch,
    fonts: &mut NativeFonts,
) -> Result<(), RenderError> {
    // The guard belongs to this executor. Guest restore/reset never crosses
    // the caller's save/clip/CTM boundary, even if this independent surface is
    // later reused by a page compositor.
    let initial_save_count = canvas.save_count();
    let initial_matrix = canvas.local_to_device();
    canvas.save();
    let result = (|| {
        let mut state = CanvasRasterState::default();
        let mut path = skia::PathBuilder::new();
        let mut last_image = None;
        for command in &frame.commands {
            match command {
                PreparedCanvasCommand::PendingArcTo(_) => {
                    return Err(RenderError::InvalidCanvas(
                        "unresolved canvas arcTo reached native replay".into(),
                    ));
                }
                PreparedCanvasCommand::ResetState => {
                    canvas.restore_to_count(initial_save_count);
                    canvas.save();
                    canvas.set_matrix(&initial_matrix);
                    state = CanvasRasterState::default();
                    path.reset();
                }
                PreparedCanvasCommand::SetFillStyle(paint) => state.fill = paint.clone(),
                PreparedCanvasCommand::SetStrokeStyle(paint) => state.stroke = paint.clone(),
                PreparedCanvasCommand::SetLineWidth(width) => state.line_width = *width,
                PreparedCanvasCommand::SetLineDash { pattern, offset } => {
                    state.line_dash = pattern.clone().into();
                    state.line_dash_offset = *offset;
                }
                PreparedCanvasCommand::SetLineCap(cap) => state.line_cap = *cap,
                PreparedCanvasCommand::SetLineJoin(join) => state.line_join = *join,
                PreparedCanvasCommand::SetMiterLimit(limit) => state.miter_limit = *limit,
                PreparedCanvasCommand::SetGlobalAlpha(alpha) => state.global_alpha = *alpha,
                PreparedCanvasCommand::SetGlobalComposite(mode) => state.composite = *mode,
                PreparedCanvasCommand::SetImageSmoothing(enabled) => state.smoothing = *enabled,
                PreparedCanvasCommand::SetFontSize(size) => state.font_size = *size,
                PreparedCanvasCommand::SetTextAlign(align) => state.text_align = *align,
                PreparedCanvasCommand::SetTextBaseline(baseline) => state.text_baseline = *baseline,
                PreparedCanvasCommand::Save => {
                    canvas.save();
                    state.stack.push(state.saved());
                }
                PreparedCanvasCommand::Restore => {
                    if let Some(saved) = state.stack.pop() {
                        canvas.restore();
                        state.restore_saved(saved);
                    }
                }
                PreparedCanvasCommand::Translate([x, y]) => {
                    canvas.translate((*x, *y));
                    state.transform = state.transform.multiply(CanvasTransform {
                        e: *x,
                        f: *y,
                        ..CanvasTransform::IDENTITY
                    });
                }
                PreparedCanvasCommand::Rotate(angle) => {
                    let rotation = CanvasTransform {
                        a: angle.cos(),
                        b: angle.sin(),
                        c: -angle.sin(),
                        d: angle.cos(),
                        e: 0.0,
                        f: 0.0,
                    };
                    canvas.concat(&rotation.native());
                    state.transform = state.transform.multiply(rotation);
                }
                PreparedCanvasCommand::Scale([x, y]) => {
                    canvas.scale((*x, *y));
                    state.transform = state.transform.multiply(CanvasTransform {
                        a: *x,
                        d: *y,
                        ..CanvasTransform::IDENTITY
                    });
                }
                PreparedCanvasCommand::SetTransform(values) => {
                    state.transform = CanvasTransform::from_values(*values);
                    // The public operation replaces only the guest CTM.
                    canvas.set_matrix(&initial_matrix);
                    canvas.concat(&state.transform.native());
                }
                PreparedCanvasCommand::Transform(values) => {
                    let transform = CanvasTransform::from_values(*values);
                    canvas.concat(&transform.native());
                    state.transform = state.transform.multiply(transform);
                }
                PreparedCanvasCommand::Clip => {
                    // Path vertices already captured their construction-time
                    // guest CTM. Keep the clip while restoring only the matrix;
                    // a save/restore pair here would undo the new clip.
                    let matrix = canvas.local_to_device();
                    canvas.set_matrix(&initial_matrix);
                    let clip = path.snapshot();
                    // Adjacent mesh triangles must partition a pixel, not blend
                    // two fractional masks over the previous background. Keep
                    // curved and general path masks antialiased.
                    let triangle = clip.count_points() == 3
                        && clip.segment_masks() == skia::PathSegmentMask::LINE;
                    canvas.clip_path(&clip, None, !triangle);
                    canvas.set_matrix(&matrix);
                }
                PreparedCanvasCommand::FillRect(rect)
                | PreparedCanvasCommand::StrokeRect(rect)
                | PreparedCanvasCommand::ClearRect(rect) => {
                    if matches!(command, PreparedCanvasCommand::StrokeRect(_))
                        && (state.line_width == 0.0 || state.transform.inverse().is_none())
                    {
                        continue;
                    }
                    let rect = skia::Rect::from_xywh(rect[0], rect[1], rect[2], rect[3]);
                    if matches!(command, PreparedCanvasCommand::ClearRect(_)) {
                        let mut paint = skia::Paint::default();
                        paint.set_blend_mode(skia::BlendMode::Clear);
                        canvas.draw_rect(rect, &paint);
                    } else if matches!(command, PreparedCanvasCommand::StrokeRect(_)) {
                        let mut paint = state.stroke.native(&state, None)?;
                        configure_native_stroke(&mut paint, &state)?;
                        draw_native_canvas_path(canvas, &skia::Path::rect(rect, None), &paint)?;
                    } else {
                        canvas.draw_rect(rect, &state.fill.native(&state, None)?);
                    }
                }
                PreparedCanvasCommand::BeginPath => {
                    path.reset();
                }
                PreparedCanvasCommand::MoveTo([x, y]) => {
                    let point = state.transform.apply(CanvasPoint { x: *x, y: *y });
                    path.move_to((point.x, point.y));
                }
                PreparedCanvasCommand::LineTo([x, y]) => {
                    let point = state.transform.apply(CanvasPoint { x: *x, y: *y });
                    if path.is_empty() {
                        path.move_to((point.x, point.y));
                    } else {
                        path.line_to((point.x, point.y));
                    }
                }
                PreparedCanvasCommand::ClosePath => {
                    path.close();
                }
                PreparedCanvasCommand::ConicArcTo(arc) => {
                    // These points captured the construction CTM in shared
                    // admission; the conic weight is affine-invariant.
                    path.line_to((arc.start.x, arc.start.y));
                    path.conic_to(
                        (arc.control.x, arc.control.y),
                        (arc.end.x, arc.end.y),
                        arc.weight,
                    );
                }
                PreparedCanvasCommand::QuadraticCurveTo([cx, cy, x, y]) => {
                    let control = state.transform.apply(CanvasPoint { x: *cx, y: *cy });
                    let end = state.transform.apply(CanvasPoint { x: *x, y: *y });
                    if path.is_empty() {
                        path.move_to((control.x, control.y));
                    }
                    path.quad_to((control.x, control.y), (end.x, end.y));
                }
                PreparedCanvasCommand::BezierCurveTo([cx1, cy1, cx2, cy2, x, y]) => {
                    let c1 = state.transform.apply(CanvasPoint { x: *cx1, y: *cy1 });
                    let c2 = state.transform.apply(CanvasPoint { x: *cx2, y: *cy2 });
                    let end = state.transform.apply(CanvasPoint { x: *x, y: *y });
                    if path.is_empty() {
                        path.move_to((c1.x, c1.y));
                    }
                    path.cubic_to((c1.x, c1.y), (c2.x, c2.y), (end.x, end.y));
                }
                PreparedCanvasCommand::Arc {
                    center,
                    radius,
                    start,
                    sweep,
                } => {
                    let [cx, cy] = *center;
                    let radius = *radius;
                    // Unit geometry avoids overflowing 2*radius before CTM.
                    let oval = skia::Rect::from_xywh(-1.0, -1.0, 2.0, 2.0);
                    let mut arc = skia::PathBuilder::new();
                    arc.move_to((start.cos(), start.sin()));
                    if *sweep != 0.0 {
                        let half = sweep.to_degrees() * 0.5;
                        arc.arc_to(oval, start.to_degrees(), half, false);
                        arc.arc_to(oval, start.to_degrees() + half, half, false);
                    }
                    let circle = CanvasTransform {
                        a: radius,
                        b: 0.0,
                        c: 0.0,
                        d: radius,
                        e: cx,
                        f: cy,
                    };
                    path.add_path_with_transform(
                        &arc.detach(),
                        &state.transform.multiply(circle).native(),
                        skia::path::AddPathMode::Extend,
                    );
                }
                PreparedCanvasCommand::Rect(rect) => {
                    let [x, y, width, height] = *rect;
                    let points = [
                        (x, y),
                        (x + width, y),
                        (x + width, y + height),
                        (x, y + height),
                    ]
                    .map(|(x, y)| state.transform.apply(CanvasPoint { x, y }));
                    path.move_to((points[0].x, points[0].y));
                    for point in &points[1..] {
                        path.line_to((point.x, point.y));
                    }
                    path.close();
                }

                PreparedCanvasCommand::Fill | PreparedCanvasCommand::Stroke => {
                    let path_snapshot = path.clone().detach();
                    if matches!(command, PreparedCanvasCommand::Stroke) {
                        if state.line_width == 0.0 {
                            continue;
                        }
                        let Some(inverse) = state.transform.inverse() else {
                            continue;
                        };
                        let Some(user_path) = path_snapshot.try_make_transform(&inverse.native())
                        else {
                            return Err(RenderError::InvalidCanvas(
                                "canvas stroke transform overflow".into(),
                            ));
                        };
                        let mut paint = state.stroke.native(&state, None)?;
                        configure_native_stroke(&mut paint, &state)?;
                        draw_native_canvas_path(canvas, &user_path, &paint)?;
                    } else {
                        // Path points already contain their construction CTMs.
                        // With only the host baseline on the canvas, apply the
                        // current guest CTM to the shader, not the geometry.
                        if matches!(state.fill, super::canvas_paint::CanvasPaint::Gradient(_))
                            && state.transform.inverse().is_none()
                        {
                            continue;
                        }
                        let paint = state.fill.native(&state, Some(state.transform))?;
                        canvas.save();
                        canvas.set_matrix(&initial_matrix);
                        let drawn = draw_native_canvas_path(canvas, &path_snapshot, &paint);
                        canvas.restore();
                        drawn?;
                    }
                }
                PreparedCanvasCommand::FillText { text, position }
                | PreparedCanvasCommand::StrokeText { text, position } => {
                    let mut paint = if matches!(command, PreparedCanvasCommand::FillText { .. }) {
                        state.fill.native(&state, None)?
                    } else {
                        state.stroke.native(&state, None)?
                    };
                    if matches!(command, PreparedCanvasCommand::StrokeText { .. }) {
                        if state.line_width == 0.0 || state.transform.inverse().is_none() {
                            continue;
                        }
                        if !state.line_dash.is_empty() {
                            // Skia's glyph drawing API cannot report a rejected
                            // dash filter. Keep this compound operation explicit
                            // until glyph outlines use the checked path route.
                            return Err(RenderError::UnsupportedCanvasCommand(
                                "strokeText with line dash".into(),
                            ));
                        }
                        configure_native_stroke(&mut paint, &state)?;
                    }
                    draw_native_canvas_text(
                        canvas,
                        text,
                        (position[0], position[1]),
                        &state,
                        fonts,
                        &paint,
                    )?;
                }
                PreparedCanvasCommand::DrawImage { bitmap, src, dest } => {
                    if let Some(bitmap) = bitmap {
                        canvas_image::draw_native(
                            canvas, &mut last_image, bitmap, *src, *dest, &state,
                        )?;
                    }
                }
            }
        }
        Ok(())
    })();
    canvas.restore_to_count(initial_save_count);
    canvas.set_matrix(&initial_matrix);
    result
}

#[cfg(feature = "skia-backend")]
fn configure_native_stroke(
    paint: &mut skia::Paint,
    state: &CanvasRasterState,
) -> Result<(), RenderError> {
    paint.set_style(skia::PaintStyle::Stroke);
    paint.set_stroke_width(state.line_width);
    paint.set_stroke_cap(match state.line_cap {
        CanvasLineCap::Butt => skia::PaintCap::Butt,
        CanvasLineCap::Round => skia::PaintCap::Round,
        CanvasLineCap::Square => skia::PaintCap::Square,
    });
    paint.set_stroke_join(match state.line_join {
        CanvasLineJoin::Miter => skia::PaintJoin::Miter,
        CanvasLineJoin::Round => skia::PaintJoin::Round,
        CanvasLineJoin::Bevel => skia::PaintJoin::Bevel,
    });
    paint.set_stroke_miter(state.miter_limit);
    if !state.line_dash.is_empty() {
        // Preparation has already rejected invalid intervals and overflowing
        // cycles. A native allocation failure must reject this transaction,
        // rather than silently publishing a solid stroke.
        let effect = skia::PathEffect::dash(&state.line_dash, state.line_dash_offset)
            .ok_or(RenderError::Unsupported("skia-canvas-line-dash"))?;
        paint.set_path_effect(effect);
    }
    Ok(())
}

#[cfg(feature = "skia-backend")]
fn draw_native_canvas_path(
    canvas: &skia::Canvas,
    path: &skia::Path,
    paint: &skia::Paint,
) -> Result<(), RenderError> {
    if let Some(effect) = paint.path_effect() {
        let Some(cull) = canvas.local_clip_bounds() else {
            return Ok(());
        };
        let stroke = skia::StrokeRec::from_paint(paint, None, None);
        // Skia limits dash expansion to a million segments. Its Canvas draw
        // method has no result channel for that rejection, so run the effect
        // once explicitly and publish no bitmap/history when it fails.
        let (mut filtered, stroke) = effect
            .filter_path(path, &stroke, cull)
            .ok_or(RenderError::Unsupported("skia-canvas-dash-complexity"))?;
        let mut filtered_paint = paint.clone();
        filtered_paint.set_path_effect(None);
        stroke.apply_to_paint(&mut filtered_paint);
        canvas.draw_path(&filtered.detach(), &filtered_paint);
    } else {
        canvas.draw_path(path, paint);
    }
    Ok(())
}

#[cfg(feature = "skia-backend")]
fn draw_native_canvas_text(
    canvas: &skia::Canvas,
    text: &str,
    origin: (f32, f32),
    state: &CanvasRasterState,
    fonts: &mut NativeFonts,
    paint: &skia::Paint,
) -> Result<(), RenderError> {
    for (line_index, line) in text.split('\n').enumerate() {
        let mut width = 0.0_f64;
        let mut ascent = 0.0_f32;
        let mut descent = 0.0_f32;
        for character in line.chars() {
            if character == '\r' {
                continue;
            }
            if character == '\t' {
                width += f64::from(state.font_size) * 2.0;
                continue;
            }
            if let Some(font) = fonts.for_character(character, state.font_size) {
                let mut encoded = [0; 4];
                let advance = font
                    .measure_str(character.encode_utf8(&mut encoded), Some(paint))
                    .0;
                let metrics = font.metrics().1;
                if !advance.is_finite()
                    || !metrics.ascent.is_finite()
                    || !metrics.descent.is_finite()
                {
                    return Err(RenderError::InvalidCanvas(
                        "native canvas text metrics exceed finite scalar limits".into(),
                    ));
                }
                width += f64::from(advance);
                ascent = ascent.max(-metrics.ascent);
                descent = descent.max(metrics.descent);
            } else {
                // Match the existing per-character missing-glyph renderer.
                width += f64::from(state.font_size) * 0.75;
                ascent = ascent.max(state.font_size);
            }
        }
        let x = match state.text_align {
            CanvasTextAlign::Start | CanvasTextAlign::Left => f64::from(origin.0),
            CanvasTextAlign::Center => f64::from(origin.0) - width * 0.5,
            CanvasTextAlign::End | CanvasTextAlign::Right => f64::from(origin.0) - width,
        };
        // FontMetrics uses an alphabetic origin. Hanging and ideographic use
        // the conventional ascent/descent fallback because Skia's metrics
        // do not expose script-specific BASE table baselines.
        let baseline_offset = match state.text_baseline {
            CanvasTextBaseline::Alphabetic => 0.0,
            CanvasTextBaseline::Top => ascent,
            CanvasTextBaseline::Hanging => ascent * 0.8,
            CanvasTextBaseline::Middle => (ascent - descent) * 0.5,
            CanvasTextBaseline::Ideographic | CanvasTextBaseline::Bottom => -descent,
        };
        let y = f64::from(origin.1)
            + f64::from(baseline_offset)
            + line_index as f64 * f64::from(state.font_size) * 1.2;
        if [
            width,
            x,
            y,
            x + width,
            y - f64::from(state.font_size),
            y + f64::from(descent),
        ]
        .iter()
        .any(|value| !value.is_finite() || value.abs() > f64::from(f32::MAX))
        {
            return Err(RenderError::InvalidCanvas(
                "native canvas text layout exceeds finite scalar limits".into(),
            ));
        }
        native_raster::draw_native_text(
            canvas,
            line,
            (x as f32, y as f32),
            state.font_size,
            fonts,
            paint,
        );
    }
    Ok(())
}

#[cfg(test)]
#[path = "canvas_service_tests.rs"]
mod tests;

#[cfg(all(test, feature = "skia-backend"))]
#[path = "canvas_affine_native_tests.rs"]
mod affine_native_tests;

#[cfg(all(test, feature = "skia-backend"))]
#[path = "canvas_arcto_native_tests.rs"]
mod arcto_native_tests;
