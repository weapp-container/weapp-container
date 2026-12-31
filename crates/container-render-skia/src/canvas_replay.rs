fn apply_canvas_state_command(
    state: &mut CanvasRasterState,
    command: &canvas_batch::PreparedCanvasCommand,
) -> bool {
    use canvas_batch::PreparedCanvasCommand;
    match command {
        PreparedCanvasCommand::ResetState => *state = CanvasRasterState::default(),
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
        PreparedCanvasCommand::Save => state.stack.push(state.saved()),
        PreparedCanvasCommand::Restore => {
            if let Some(saved) = state.stack.pop() {
                state.restore_saved(saved);
            }
        }
        PreparedCanvasCommand::Translate([x, y]) => {
            state.transform = state.transform.multiply(CanvasTransform {
                a: 1.0,
                b: 0.0,
                c: 0.0,
                d: 1.0,
                e: *x,
                f: *y,
            })
        }
        PreparedCanvasCommand::Rotate(angle) => {
            state.transform = state.transform.multiply(CanvasTransform {
                a: angle.cos(),
                b: angle.sin(),
                c: -angle.sin(),
                d: angle.cos(),
                e: 0.0,
                f: 0.0,
            });
        }
        PreparedCanvasCommand::Scale([x, y]) => {
            state.transform = state.transform.multiply(CanvasTransform {
                a: *x,
                b: 0.0,
                c: 0.0,
                d: *y,
                e: 0.0,
                f: 0.0,
            })
        }
        PreparedCanvasCommand::SetTransform(values) => {
            state.transform = CanvasTransform::from_values(*values);
        }
        PreparedCanvasCommand::Transform(values) => {
            state.transform = state
                .transform
                .multiply(CanvasTransform::from_values(*values));
        }
        _ => return false,
    }
    true
}

fn apply_canvas_path_command(
    state: &mut CanvasRasterState,
    command: &canvas_batch::PreparedCanvasCommand,
) -> bool {
    use canvas_batch::PreparedCanvasCommand;
    match command {
        PreparedCanvasCommand::BeginPath => state.path = CanvasPath::default(),
        PreparedCanvasCommand::ClosePath => state.path.close(),
        PreparedCanvasCommand::MoveTo([x, y]) => {
            state
                .path
                .move_to(state.transform.apply(CanvasPoint { x: *x, y: *y }));
        }
        PreparedCanvasCommand::LineTo([x, y]) => {
            state
                .path
                .line_to(state.transform.apply(CanvasPoint { x: *x, y: *y }));
        }
        PreparedCanvasCommand::QuadraticCurveTo([cx, cy, x, y]) => {
            let control = state.transform.apply(CanvasPoint { x: *cx, y: *cy });
            let end = state.transform.apply(CanvasPoint { x: *x, y: *y });
            state.path.curve_to(&[control, end]);
        }
        PreparedCanvasCommand::BezierCurveTo([cx1, cy1, cx2, cy2, x, y]) => {
            let c1 = state.transform.apply(CanvasPoint { x: *cx1, y: *cy1 });
            let c2 = state.transform.apply(CanvasPoint { x: *cx2, y: *cy2 });
            let end = state.transform.apply(CanvasPoint { x: *x, y: *y });
            state.path.curve_to(&[c1, c2, end]);
        }
        PreparedCanvasCommand::ConicArcTo(arc) => canvas_arcto::append(&mut state.path, *arc),
        PreparedCanvasCommand::Arc {
            center,
            radius,
            start,
            sweep,
        } => {
            let [cx, cy] = *center;
            let (radius, start, sweep) = (*radius, *start, *sweep);
            // Native arcs transform unit-circle geometry with this matrix,
            // including zero sweeps. Validate it before sampling any points.
            let circle = state.transform.multiply(CanvasTransform {
                a: radius,
                b: 0.0,
                c: 0.0,
                d: radius,
                e: cx,
                f: cy,
            });
            if [circle.a, circle.b, circle.c, circle.d, circle.e, circle.f]
                .iter()
                .any(|value| !value.is_finite())
            {
                state.path.non_finite = true;
                return true;
            }
            let scale = f64::from(state.transform.a).hypot(f64::from(state.transform.b))
                + f64::from(state.transform.c).hypot(f64::from(state.transform.d));
            let device_radius = f64::from(radius) * scale;
            let angle_step = if device_radius <= 0.0625 {
                std::f64::consts::PI
            } else {
                2.0 * (1.0 - 0.0625 / device_radius).clamp(-1.0, 1.0).acos()
            };
            let required_steps = (f64::from(sweep.abs()) / angle_step).ceil();
            if sweep != 0.0 && (!required_steps.is_finite() || required_steps > 4096.0) {
                state.path.too_complex = true;
                return true;
            }
            let steps = required_steps.max(1.0) as usize;
            let first = circle.apply(CanvasPoint {
                x: start.cos(),
                y: start.sin(),
            });
            if state.path.current_mut().is_empty() {
                state.path.move_to(first);
            } else {
                state.path.line_to(first);
            }
            if sweep == 0.0 {
                return true;
            }
            for step in 1..=steps {
                let angle = start + sweep * (step as f32 / steps as f32);
                state.path.line_to(circle.apply(CanvasPoint {
                    x: angle.cos(),
                    y: angle.sin(),
                }));
            }
        }
        PreparedCanvasCommand::Rect(rect) => {
            let [x, y, width, height] = *rect;
            state
                .path
                .move_to(state.transform.apply(CanvasPoint { x, y }));
            state
                .path
                .line_to(state.transform.apply(CanvasPoint { x: x + width, y }));
            state.path.line_to(state.transform.apply(CanvasPoint {
                x: x + width,
                y: y + height,
            }));
            state
                .path
                .line_to(state.transform.apply(CanvasPoint { x, y: y + height }));
            state.path.close();
        }
        _ => return false,
    }
    true
}

/// Clip pixel work to the conservative device-space drawing bounds. Keep a
/// guard band for native antialiasing and the admission path's curve flattening.
fn canvas_covered_extent<'a>(
    points: impl Iterator<Item = &'a CanvasPoint>,
    margin: f64,
    width: u32,
    height: u32,
) -> (u64, u64) {
    let mut bounds = [
        f64::INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
    ];
    for point in points {
        let (x, y) = (f64::from(point.x), f64::from(point.y));
        // At extreme coordinates float rounding can exceed the guard band.
        if x.abs().max(y.abs()) > 1_048_576.0 || !margin.is_finite() {
            return (u64::from(width), u64::from(height));
        }
        bounds[0] = bounds[0].min(x);
        bounds[1] = bounds[1].min(y);
        bounds[2] = bounds[2].max(x);
        bounds[3] = bounds[3].max(y);
    }
    let extent = |low: f64, high: f64, limit: u32| {
        let cap = f64::from(limit);
        let lo = (low - margin).floor().clamp(0.0, cap) as u64;
        let hi = (high + margin).ceil().clamp(0.0, cap) as u64;
        hi.saturating_sub(lo)
    };
    (
        extent(bounds[0], bounds[2], width),
        extent(bounds[1], bounds[3], height),
    )
}

fn canvas_work_margin(state: &CanvasRasterState, stroke: bool) -> f64 {
    if !stroke {
        return 2.0;
    }
    let transform = state.transform;
    2.0 + f64::from(state.line_width)
        * 0.5
        * f64::from(state.miter_limit.max(1.0))
        * f64::from(transform.a.abs() + transform.b.abs() + transform.c.abs() + transform.d.abs())
}

/// Charge the complete retained replay before opening a raster target.
fn validate_canvas_geometry(
    commands: &mut [canvas_batch::PreparedCanvasCommand],
    width: u32,
    height: u32,
) -> Result<(), RenderError> {
    use canvas_batch::{PreparedCanvasBatch, PreparedCanvasCommand};
    let mut state = CanvasRasterState::default();
    let mut vertices = 0usize;
    let mut work = 0u64;
    let pixels = u64::from(width) * u64::from(height);
    let mut clips = canvas_clip::Budget::new(pixels);
    fn charge_product(work: &mut u64, left: u64, right: u64) -> Result<(), RenderError> {
        let cost = left.checked_mul(right).ok_or_else(|| {
            RenderError::InvalidCanvas("canvas geometry work budget exceeded".into())
        })?;
        charge(work, cost)
    }
    fn charge(work: &mut u64, cost: u64) -> Result<(), RenderError> {
        *work = work
            .checked_add(cost)
            .filter(|value| *value <= PreparedCanvasBatch::MAX_DRAW_WORK)
            .ok_or_else(|| {
                RenderError::InvalidCanvas("canvas geometry work budget exceeded".into())
            })?;
        Ok(())
    }
    for command in commands {
        if let PreparedCanvasCommand::PendingArcTo(values) = command {
            *command = canvas_arcto::lower(*values, state.path.current_point(), state.transform)?;
        }
        let command = &*command;
        clips.admit(command)?;
        if apply_canvas_state_command(&mut state, command) {
            if [
                state.transform.a,
                state.transform.b,
                state.transform.c,
                state.transform.d,
                state.transform.e,
                state.transform.f,
            ]
            .iter()
            .any(|value| !value.is_finite())
            {
                return Err(RenderError::InvalidCanvas(
                    "canvas transform exceeds finite scalar limits".into(),
                ));
            }
            continue;
        }
        let before = state.path.vertices;
        if apply_canvas_path_command(&mut state, command) {
            if state.path.too_complex {
                return Err(RenderError::InvalidCanvas(
                    "canvas curve flattening budget exceeded".into(),
                ));
            }
            if state.path.non_finite {
                return Err(RenderError::InvalidCanvas(
                    "canvas path exceeds finite scalar limits".into(),
                ));
            }
            vertices = vertices
                .checked_add(state.path.vertices.saturating_sub(before))
                .filter(|count| *count <= PreparedCanvasBatch::MAX_GEOMETRY_VERTICES)
                .ok_or_else(|| {
                    RenderError::InvalidCanvas("canvas geometry vertex budget exceeded".into())
                })?;
            continue;
        }
        let stroke = matches!(
            command,
            PreparedCanvasCommand::Stroke
                | PreparedCanvasCommand::StrokeRect(_)
                | PreparedCanvasCommand::StrokeText { .. }
        );
        if stroke && state.line_width == 0.0 {
            continue;
        }
        if stroke && state.transform.inverse().is_none() {
            let determinant = f64::from(state.transform.a) * f64::from(state.transform.d)
                - f64::from(state.transform.b) * f64::from(state.transform.c);
            if determinant != 0.0 {
                return Err(RenderError::InvalidCanvas(
                    "canvas stroke inverse exceeds finite scalar limits".into(),
                ));
            }
            continue;
        }
        match command {
            PreparedCanvasCommand::Clip => {
                // Include mask initialization/intersection even for an empty
                // current path. Admission never allocates the mask itself.
                charge_product(&mut work, pixels + 1, state.path.vertices as u64 + 1)?;
            }
            PreparedCanvasCommand::Fill | PreparedCanvasCommand::Stroke => {
                if state.path.vertices != 0 {
                    let (columns, rows) = canvas_covered_extent(
                        state.path.subpaths.iter().flatten(),
                        canvas_work_margin(&state, stroke),
                        width,
                        height,
                    );
                    let edges = state.path.vertices as u64;
                    let clipped = u64::from(clips.has_clip());
                    if stroke {
                        charge_product(&mut work, columns * rows + 1, edges + clipped)?;
                    } else {
                        // The rasterizer sorts edge crossings once per row.
                        // Multiple subpaths can still overlap and blend repeatedly.
                        let sort_work = edges * (8 * (u64::from(edges.ilog2()) + 1));
                        charge_product(&mut work, rows + 1, sort_work)?;
                        charge_product(
                            &mut work,
                            columns * rows + 1,
                            state.path.subpaths.len() as u64 * (1 + clipped),
                        )?;
                    }
                }
                if stroke {
                    let inverse = state
                        .transform
                        .inverse()
                        .expect("non-singular inverse validated above");
                    for point in state.path.subpaths.iter().flatten() {
                        let x = f64::from(inverse.a) * f64::from(point.x)
                            + f64::from(inverse.c) * f64::from(point.y)
                            + f64::from(inverse.e);
                        let y = f64::from(inverse.b) * f64::from(point.x)
                            + f64::from(inverse.d) * f64::from(point.y)
                            + f64::from(inverse.f);
                        let native_point = inverse.apply(*point);
                        if !native_point.x.is_finite()
                            || !native_point.y.is_finite()
                            || !x.is_finite()
                            || !y.is_finite()
                            || x.abs() > f64::from(f32::MAX)
                            || y.abs() > f64::from(f32::MAX)
                        {
                            return Err(RenderError::InvalidCanvas(
                                "canvas stroke path exceeds finite scalar limits".into(),
                            ));
                        }
                    }
                }
            }
            PreparedCanvasCommand::FillRect(rect)
            | PreparedCanvasCommand::ClearRect(rect)
            | PreparedCanvasCommand::StrokeRect(rect) => {
                let [x, y, w, h] = *rect;
                let points = [(x, y), (x + w, y), (x + w, y + h), (x, y + h)]
                    .map(|(x, y)| state.transform.apply(CanvasPoint { x, y }));
                if points
                    .iter()
                    .any(|point| !point.x.is_finite() || !point.y.is_finite())
                {
                    return Err(RenderError::InvalidCanvas(
                        "canvas rect exceeds finite scalar limits".into(),
                    ));
                }
                vertices += 5;
                if vertices > PreparedCanvasBatch::MAX_GEOMETRY_VERTICES {
                    return Err(RenderError::InvalidCanvas(
                        "canvas geometry vertex budget exceeded".into(),
                    ));
                }
                let (columns, rows) = canvas_covered_extent(
                    points.iter(),
                    canvas_work_margin(&state, stroke),
                    width,
                    height,
                );
                charge_product(&mut work, columns * rows + 1, 5)?;
            }
            PreparedCanvasCommand::FillText { text, position }
            | PreparedCanvasCommand::StrokeText { text, position } => {
                let origin = state.transform.apply(CanvasPoint {
                    x: position[0],
                    y: position[1],
                });
                if !origin.x.is_finite() || !origin.y.is_finite() {
                    return Err(RenderError::InvalidCanvas(
                        "canvas text position exceeds finite scalar limits".into(),
                    ));
                }
                // At most 35 fallback glyph cells, each a four-edge polygon.
                // A whole glyph/device-target bound deliberately overcharges
                // unusual fonts and transforms before font/native execution.
                let scale = f64::from(state.transform.a).hypot(f64::from(state.transform.b))
                    + f64::from(state.transform.c).hypot(f64::from(state.transform.d));
                let side = (f64::from(state.font_size.max(8.0))
                    + if stroke {
                        f64::from(state.line_width)
                    } else {
                        0.0
                    })
                    * scale.max(1.0);
                let glyph_pixels = ((side * side).ceil().min(pixels as f64) as u64).max(1);
                let cost = (text.chars().count() as u64)
                    .checked_mul(glyph_pixels)
                    .and_then(|value| value.checked_mul(if clips.has_clip() { 175 } else { 140 }))
                    .ok_or_else(|| {
                        RenderError::InvalidCanvas("canvas geometry work budget exceeded".into())
                    })?;
                charge(&mut work, cost)?;
            }
            PreparedCanvasCommand::DrawImage { dest, .. } => {
                let [x, y, w, h] = *dest;
                for (x, y) in [(x, y), (x + w, y), (x + w, y + h), (x, y + h)] {
                    let point = state.transform.apply(CanvasPoint { x, y });
                    if !point.x.is_finite() || !point.y.is_finite() {
                        return Err(RenderError::InvalidCanvas(
                            "canvas drawImage exceeds finite scalar limits".into(),
                        ));
                    }
                }
                charge_product(&mut work, pixels.max(1), 4)?;
            }
            _ => unreachable!("prepared command must have a state, path or drawing consumer"),
        }
    }
    Ok(())
}

#[cfg(test)]
fn rasterize_canvas(frame: &CanvasFrame) -> Result<RenderSnapshot, RenderError> {
    let prepared = PreparedCanvasBatch::prepare(frame)?;
    Ok(rasterize_prepared_canvas(&prepared))
}

#[cfg(any(not(feature = "skia-backend"), test))]
fn rasterize_prepared_canvas(frame: &PreparedCanvasBatch) -> RenderSnapshot {
    #[cfg(test)]
    canvas_work_probes::software_raster();
    let mut pixels = vec![0; frame.byte_len];
    let mut state = CanvasRasterState::default();
    for command in &frame.commands {
        if apply_canvas_state_command(&mut state, command)
            || apply_canvas_path_command(&mut state, command)
        {
            continue;
        }
        match command {
            PreparedCanvasCommand::Clip => {
                state.clip = Some(canvas_clip::intersect(
                    &state.path,
                    state.clip.as_deref(),
                    frame.width,
                    frame.height,
                ));
            }
            PreparedCanvasCommand::FillRect(rect)
            | PreparedCanvasCommand::StrokeRect(rect)
            | PreparedCanvasCommand::ClearRect(rect) => {
                let [x, y, width, height] = *rect;
                let points = [
                    state.transform.apply(CanvasPoint { x, y }),
                    state.transform.apply(CanvasPoint { x: x + width, y }),
                    state.transform.apply(CanvasPoint {
                        x: x + width,
                        y: y + height,
                    }),
                    state.transform.apply(CanvasPoint { x, y: y + height }),
                ];
                match command {
                    PreparedCanvasCommand::FillRect(_) => draw_canvas_polygon(
                        &mut pixels,
                        frame.width,
                        frame.height,
                        &points,
                        state.fill.sample(&state),
                        &state,
                    ),
                    PreparedCanvasCommand::ClearRect(_) => clear_canvas_polygon(
                        &mut pixels,
                        frame.width,
                        frame.height,
                        &points,
                        state.clip.as_deref(),
                    ),
                    _ => {
                        let path = CanvasPath {
                            subpaths: vec![points.to_vec()],
                            closed: vec![true],
                            vertices: 4,
                            non_finite: false,
                            too_complex: false,
                        };
                        path.stroke(&mut pixels, frame.width, frame.height, &state);
                    }
                }
            }
            PreparedCanvasCommand::Fill | PreparedCanvasCommand::Stroke => {
                if matches!(command, PreparedCanvasCommand::Fill) {
                    let paint = state.fill.sample(&state);
                    for subpath in &state.path.subpaths {
                        draw_canvas_polygon(
                            &mut pixels,
                            frame.width,
                            frame.height,
                            subpath,
                            paint,
                            &state,
                        );
                    }
                } else {
                    state
                        .path
                        .stroke(&mut pixels, frame.width, frame.height, &state);
                }
            }
            PreparedCanvasCommand::FillText { text, position }
            | PreparedCanvasCommand::StrokeText { text, position } => {
                if matches!(command, PreparedCanvasCommand::StrokeText { .. })
                    && (state.line_width == 0.0 || state.transform.inverse().is_none())
                {
                    continue;
                }
                let point = state.transform.apply(CanvasPoint {
                    x: position[0],
                    y: position[1],
                });
                let paint = if matches!(command, PreparedCanvasCommand::FillText { .. }) {
                    state.fill.sample(&state)
                } else {
                    state.stroke.sample(&state)
                };
                canvas_text(
                    &mut pixels,
                    frame.width,
                    frame.height,
                    &state,
                    text,
                    point,
                    paint,
                );
            }
            PreparedCanvasCommand::DrawImage { bitmap, src, dest } => {
                if let Some(bitmap) = bitmap {
                    canvas_image::draw_software(
                        &mut pixels,
                        frame.width,
                        frame.height,
                        bitmap,
                        *src,
                        *dest,
                        &state,
                    );
                }
            }

            _ => unreachable!("shared state/path replay consumed command"),
        }
    }
    RenderSnapshot {
        frame_id: frame.frame_id,
        width: frame.width,
        height: frame.height,
        stride: frame.stride,
        format: "rgba8-premultiplied".into(),
        pixels,
    }
}

impl Renderer for SoftwareRenderer {
    fn backend_name(&self) -> &'static str {
        "software-fallback"
    }

    fn commit(&mut self, frame: RenderFrame) -> Result<(), RenderError> {
        self.commit_frame(frame, true)
    }

    fn last_frame(&self) -> Option<&RenderFrame> {
        self.last_frame.as_ref()
    }

    fn has_gpu_surface(&self) -> bool {
        false
    }
}
