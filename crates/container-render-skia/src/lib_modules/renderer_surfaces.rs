impl SkiaRenderer {
    #[cfg(all(test, feature = "skia-backend"))]
    fn draw_frame_to_target(
        canvas: &skia::Canvas,
        frame: &RenderFrame,
        width: u32,
        height: u32,
        fonts: &mut NativeFonts,
    ) -> Result<(), RenderError> {
        images::validate(frame)?;
        let images = images::prepare_native(&frame.images, &BTreeMap::new())?;
        Self::draw_frame_to_target_with_images(canvas, frame, width, height, fonts, &images)
    }

    #[cfg(feature = "skia-backend")]
    fn draw_frame(
        canvas: &skia::Canvas,
        frame: &RenderFrame,
        fonts: &mut NativeFonts,
        images: &BTreeMap<String, images::NativeImage>,
    ) {
        let plan = paint::PaintPlan::new_validated(&frame.root);
        let mut groups = Vec::new();
        for command in &plan.commands {
            let entry = &plan.nodes[command.node];
            match command.op {
                paint::Op::Begin => groups.push(
                    (entry.paint_active && entry.opacity < 1.0)
                        .then(|| compositing::save_native_layer(canvas, entry.opacity)),
                ),
                paint::Op::End => {
                    if let Some(save_count) = groups.pop().flatten() {
                        canvas.restore_to_count(save_count);
                    }
                }
                phase => {
                    if entry.paint_active && entry.transform.inverse().is_some() {
                        Self::draw_phase(
                            canvas,
                            entry,
                            entry.parent.map(|parent| plan.nodes[parent].node),
                            plan.clips(command.node),
                            fonts,
                            images,
                            phase,
                        );
                    }
                }
            }
        }
    }

    #[cfg(feature = "skia-backend")]
    fn draw_phase(
        canvas: &skia::Canvas,
        entry: &paint::PaintNode<'_>,
        parent: Option<&RenderNode>,
        clips: impl Iterator<Item = WorldOverflowClip>,
        fonts: &mut NativeFonts,
        images: &BTreeMap<String, images::NativeImage>,
        phase: paint::Op,
    ) {
        let (node, foreground, transform) = (entry.node, entry.foreground, entry.transform);
        let style = node.style.unwrap_or_default();
        let effective_opacity = 1.0;
        let matrix = |transform: Transform2D| {
            skia::Matrix::new_all(
                transform.a,
                transform.c,
                transform.e,
                transform.b,
                transform.d,
                transform.f,
                0.0,
                0.0,
                1.0,
            )
        };
        // Each node paints from the host target's unchanged canvas baseline.
        // World-space clip metadata makes overflow resettable at fixed boxes,
        // while retaining a GPU target's scale and the original paint order.
        canvas.save();
        let target_matrix = canvas.local_to_device();
        for ancestor in clips {
            canvas.set_matrix(&target_matrix);
            canvas.concat(&matrix(ancestor.transform));
            Self::clip_descendants(canvas, ancestor.clip);
        }
        canvas.set_matrix(&target_matrix);
        canvas.concat(&matrix(transform));
        if phase == paint::Op::Background {
            if let Some(color) = node.background {
                let alpha = f32::from(color.alpha) * effective_opacity;
                let paint_color = skia::Color4f::from(skia::Color::from_argb(
                    alpha.clamp(0.0, 255.0).round() as u8,
                    color.red,
                    color.green,
                    color.blue,
                ));
                let mut paint = skia::Paint::new(paint_color, None);
                paint.set_anti_alias(true);
                let rect = skia::Rect::from_xywh(
                    node.bounds.x,
                    node.bounds.y,
                    node.bounds.width,
                    node.bounds.height,
                );
                let radii = normalized_corner_radii(
                    node.bounds,
                    node.style.unwrap_or_default().border_radius,
                );
                if radii.iter().any(|radius| radius.x > 0.0 && radius.y > 0.0) {
                    let skia_radii = radii.map(|radius| skia::Vector::new(radius.x, radius.y));
                    let rrect = skia::RRect::new_rect_radii(rect, &skia_radii);
                    canvas.draw_rrect(rrect, &paint);
                } else {
                    canvas.draw_rect(rect, &paint);
                }
            }
            Self::draw_border(canvas, node, effective_opacity);
        } else {
            paint::control(node, |bounds, radius, [r, g, b, a]| {
                let rect = skia::Rect::from_xywh(bounds.x, bounds.y, bounds.width, bounds.height);
                let color = skia::Color4f::from(skia::Color::from_argb(a, r, g, b));
                let mut paint = skia::Paint::new(color, None);
                paint.set_anti_alias(true);
                canvas.draw_round_rect(rect, radius, radius, &paint);
            });
            if let Some(resource) = node
                .image
                .as_ref()
                .and_then(|image| images.get(&image.resource))
            {
                images::draw_native(canvas, node, resource, effective_opacity);
            }
            // Text layout and painting consume the same accepted glyph positions.
            // New WXML text may overflow its line box (including line-height:0);
            // ancestor overflow clips, rather than the glyph's own box, constrain
            // its ink. Legacy absolute frames retain their previous own-box clip.
            if let Some(text) = node.text.as_deref() {
                let color = foreground;
                let content = style.content_box(node.bounds);
                let text_style = node.text_style.unwrap_or_default();
                let legacy = node.text_style.is_none() && node.text_layout.is_none();
                if !text.is_empty()
                    && text_style.font_size > 0.0
                    && (!legacy || (content.width > 0.0 && content.height > 0.0))
                {
                    let alpha = (f32::from(color.alpha) * effective_opacity).clamp(0.0, 255.0);
                    let paint_color = skia::Color::from_argb(
                        alpha.round() as u8,
                        color.red,
                        color.green,
                        color.blue,
                    );
                    let paint = skia::Paint::new(skia::Color4f::from(paint_color), None);
                    canvas.save();
                    if legacy {
                        let clip = skia::Rect::from_xywh(
                            content.x,
                            content.y,
                            content.width,
                            content.height,
                        );
                        canvas.clip_rect(clip, skia::ClipOp::Intersect, false);
                        native_raster::draw_native_text(
                            canvas,
                            text,
                            (content.x, content.y + 16.0),
                            16.0,
                            fonts,
                            &paint,
                        );
                    } else {
                        let face = node.page_font();
                        let measured;
                        let plan = if let Some(plan) = &node.text_layout {
                            plan
                        } else {
                            measured = layout_text(
                                text,
                                text_style,
                                Some(content.width),
                                &mut NativeTextMeasurer(&mut *fonts, face),
                            );
                            &measured
                        };
                        let y = if node.tag.as_deref() == Some("input") {
                            canvas.clip_rect(
                                skia::Rect::from_xywh(
                                    content.x,
                                    content.y,
                                    content.width,
                                    content.height,
                                ),
                                skia::ClipOp::Intersect,
                                false,
                            );
                            content.y + (content.height - plan.metrics.height) * 0.5
                        } else {
                            content.y
                        };
                        // Anonymous WXML text is clipped by its immediate
                        // formatting box. text-overflow itself is not inherited.
                        let owner = if node.tag.is_none() {
                            parent.unwrap_or(node)
                        } else {
                            node
                        };
                        let ellipsis = Self::ellipsis_edge(owner, content.x)
                            .filter(|&edge| {
                                plan.flow.as_ref().is_some_and(|flow| {
                                    flow.lines
                                        .iter()
                                        .any(|line| line.x + line.advance_width > edge)
                                })
                            })
                            .map(|edge| {
                                if let Some(clip) = canvas.local_clip_bounds() {
                                    canvas.clip_rect(
                                        skia::Rect::new(
                                            clip.left,
                                            clip.top,
                                            content.x + edge,
                                            clip.bottom,
                                        ),
                                        skia::ClipOp::Intersect,
                                        false,
                                    );
                                }
                                let advance = NativeTextMeasurer(&mut *fonts, face)
                                    .glyph('…', text_style.font_size)
                                    .advance;
                                (edge, advance)
                            });
                        Self::draw_positioned_text(
                            canvas,
                            plan,
                            text,
                            ellipsis,
                            (content.x, y),
                            text_style.font_size,
                            face,
                            fonts,
                            &paint,
                        );
                    }
                    canvas.restore();
                }
            }
        }
        canvas.restore();
    }

    #[cfg(feature = "skia-backend")]
    fn draw_border(canvas: &skia::Canvas, node: &RenderNode, opacity: f32) {
        let (style, button_outline) = node.border_paint_style();
        let geometry = BorderGeometry::new(node.bounds, style);
        if !geometry.has_border() || node.bounds.width <= 0.0 || node.bounds.height <= 0.0 {
            return;
        }
        let rounded = |bounds: Rect, radii: [CornerRadius; 4]| {
            skia::RRect::new_rect_radii(
                skia::Rect::from_xywh(bounds.x, bounds.y, bounds.width, bounds.height),
                &radii.map(|radius| skia::Vector::new(radius.x, radius.y)),
            )
        };
        let border_paint = |color: Color| {
            let alpha = (f32::from(color.alpha) * opacity).clamp(0.0, 255.0).round() as u8;
            skia::Paint::new(
                skia::Color4f::from(skia::Color::from_argb(
                    alpha,
                    color.red,
                    color.green,
                    color.blue,
                )),
                None,
            )
        };
        canvas.save();
        let outer = rounded(geometry.outer, geometry.outer_radii);
        if geometry.inner.width > 0.0 && geometry.inner.height > 0.0 {
            canvas.clip_rrect(
                rounded(geometry.inner, geometry.inner_radii),
                skia::ClipOp::Difference,
                button_outline,
            );
        }
        if button_outline {
            // Paint the uniform hairline once, with coverage on both curves.
            let mut paint = border_paint(style.border[0].color);
            paint.set_anti_alias(true);
            canvas.draw_rrect(outer, &paint);
            canvas.restore();
            return;
        }
        canvas.clip_rrect(outer, skia::ClipOp::Intersect, false);
        for (index, side) in style.border.into_iter().enumerate() {
            if side.used_width() <= 0.0 || side.color.alpha == 0 {
                continue;
            }
            let points = geometry.side_polygon(index);
            if points.len() < 3 {
                continue;
            }
            let mut path = skia::PathBuilder::new();
            path.move_to(points[0]);
            for point in &points[1..] {
                path.line_to(*point);
            }
            path.close();
            let mut paint = border_paint(side.color);
            // Each diagonal belongs to a single side. Antialiasing every
            // side polygon separately would blend different translucent colors
            // twice at their join. Curved outer/inner geometry is clipped.
            paint.set_anti_alias(false);
            canvas.draw_path(&path.detach(), &paint);
        }
        canvas.restore();
    }

    #[cfg(feature = "skia-backend")]
    fn clip_descendants(canvas: &skia::Canvas, clip: OverflowClip) {
        let bounds = clip.bounds;
        if clip.clip_x && clip.clip_y {
            let rect = skia::Rect::from_xywh(bounds.x, bounds.y, bounds.width, bounds.height);
            let radii = normalized_corner_radii(bounds, clip.radii);
            if radii.iter().any(|radius| radius.x > 0.0 && radius.y > 0.0) {
                let radii = radii.map(|radius| skia::Vector::new(radius.x, radius.y));
                canvas.clip_rrect(
                    skia::RRect::new_rect_radii(rect, &radii),
                    skia::ClipOp::Intersect,
                    false,
                );
            } else {
                canvas.clip_rect(rect, skia::ClipOp::Intersect, false);
            }
        } else if let Some(current) = canvas.local_clip_bounds() {
            // A one-axis overflow clip is an unbounded local-space stripe.
            // The current canvas clip gives conservative finite limits on
            // the other axis, including ancestor rotations and nested clips.
            let left = if clip.clip_x { bounds.x } else { current.left };
            let right = if clip.clip_x {
                bounds.x + bounds.width
            } else {
                current.right
            };
            let top = if clip.clip_y { bounds.y } else { current.top };
            let bottom = if clip.clip_y {
                bounds.y + bounds.height
            } else {
                current.bottom
            };
            canvas.clip_rect(
                skia::Rect::new(left, top, right, bottom),
                skia::ClipOp::Intersect,
                false,
            );
        }
    }

    #[cfg(feature = "skia-backend")]
    fn ellipsis_edge(owner: &RenderNode, origin_x: f32) -> Option<f32> {
        let overflow = owner.computed_style.get("text-overflow")?;
        let style = owner.style.unwrap_or_default();
        if !overflow.trim().eq_ignore_ascii_case("ellipsis")
            || !owner.descendant_clip(style.border_radius)?.clip_x
        {
            return None;
        }
        let content = style.content_box(owner.bounds);
        Some(content.x + content.width - origin_x)
    }

    #[cfg(feature = "skia-backend")]
    #[allow(clippy::too_many_arguments)]
    fn draw_positioned_text(
        canvas: &skia::Canvas,
        layout: &TextLayout,
        source: &str,
        ellipsis: Option<(f32, f32)>,
        origin: (f32, f32),
        font_size: f32,
        face: text::PageFont,
        fonts: &mut NativeFonts,
        paint: &skia::Paint,
    ) {
        layout.paint_glyphs(source, ellipsis, |glyph| {
            if layout.flow.is_some() && text::zero_advance(glyph.character) {
                return;
            }
            let mut encoded = [0; 4];
            let text: &str = glyph.character.encode_utf8(&mut encoded);
            let baseline = (origin.0 + glyph.x, origin.1 + glyph.baseline_y);
            if let Some((font, cell)) = fonts.page_glyph(glyph.character, font_size, face) {
                let offset =
                    cell.map_or(0.0, |width| (width - font.measure_str(text, None).0) * 0.5);
                canvas.draw_str(text, (baseline.0 + offset, baseline.1), &font, paint);
            } else {
                canvas.save();
                canvas.translate((baseline.0, baseline.1 - font_size));
                canvas.scale((font_size / 16.0, font_size / 16.0));
                native_raster::draw_fallback_text(canvas, text, (0.0, 0.0), paint);
                canvas.restore();
            }
        });
    }

    #[cfg(feature = "skia-backend")]
    fn render_native(
        frame: &RenderFrame,
        fonts: &mut NativeFonts,
        images: &BTreeMap<String, images::NativeImage>,
        target: RenderTargetSize,
    ) -> Result<skia::Surface, RenderError> {
        let (_, bytes) = rgba_buffer_layout(target.width, target.height)?;
        compositing::layer_depth(&frame.root, bytes)?;
        let size = (target.width.max(1) as i32, target.height.max(1) as i32);
        let mut surface = skia::surfaces::raster_n32_premul(size)
            .ok_or(RenderError::Unsupported("skia-raster-surface"))?;
        Self::draw_frame_to_target_with_images(
            surface.canvas(),
            frame,
            target.width.max(1),
            target.height.max(1),
            fonts,
            images,
        )?;
        Ok(surface)
    }

    #[cfg(feature = "skia-backend")]
    fn invalidate_gpu_presentation(&mut self) {
        #[cfg(all(
            feature = "skia-gpu-metal",
            any(target_os = "macos", target_os = "ios")
        ))]
        {
            // The new frame needs its own drawable submission before the
            // host may report an attached Metal surface again.
            self.metal_surface_attached = false;
        }
        #[cfg(feature = "skia-gpu-gles")]
        {
            // EGL attachment evidence also belongs to the accepted frame.
            self.gl_surface_attached = false;
        }
    }
}
