//! Offscreen text uses the same faces and advances as page text. Only an A8
//! mask of the clipped device-space ink leaves this short-lived surface.
use crate::canvas_batch::PreparedCanvasBatch;
use crate::text::PageFont;
use crate::{skia, CanvasTransform, NativeFonts};
use container_core::offscreen_text::{Provider, Reply};
use serde::Deserialize;
use std::cell::RefCell;
use std::rc::Rc;

pub(super) fn provider(fonts: Rc<RefCell<NativeFonts>>) -> Provider {
    Box::new(move |request| {
        if request.len() > PreparedCanvasBatch::MAX_COMMAND_BYTES {
            return None;
        }
        let request: Request = serde_json::from_str(request).ok()?;
        let mut fonts = fonts.try_borrow_mut().ok()?;
        request.render(&mut fonts)
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    text: String,
    size: f32,
    bold: bool,
    monospace: bool,
    draw: Option<Draw>,
    measure: Option<Measure>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Measure {
    align: String,
    baseline: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Draw {
    left: u32,
    top: u32,
    width: u32,
    height: u32,
    pixel_budget: u32,
    matrix: [f32; 6],
    x: f32,
    y: f32,
    align: String,
    baseline: String,
    stroke: f32,
    max_width: Option<f32>,
}

fn text_origin(
    align: &str,
    baseline: &str,
    width: f32,
    ascent: f32,
    descent: f32,
) -> Option<(f32, f32)> {
    let x = match align {
        "left" | "start" => 0.0,
        "center" => -width * 0.5,
        "right" | "end" => -width,
        _ => return None,
    };
    let y = match baseline {
        "alphabetic" => 0.0,
        "top" => ascent,
        "hanging" => ascent * 0.8,
        "middle" => (ascent - descent) * 0.5,
        "bottom" | "ideographic" => -descent,
        _ => return None,
    };
    Some((x, y))
}

impl Draw {
    fn validate(&self, size: f32, count: usize) -> Option<()> {
        let transform = CanvasTransform::from_values(self.matrix);
        let scale = transform
            .a
            .hypot(transform.b)
            .max(transform.c.hypot(transform.d));
        let em = (size + self.stroke) * scale;
        if self.width == 0
            || self.height == 0
            || self.left.checked_add(self.width)? > 2048
            || self.top.checked_add(self.height)? > 2048
            || transform.inverse().is_none()
            || !self.x.is_finite()
            || !self.y.is_finite()
            || !(0.0..=4096.0).contains(&self.stroke)
            || !em.is_finite()
            || em > 4096.0
            || em * em * count as f32 > PreparedCanvasBatch::MAX_DRAW_WORK as f32
        {
            return None;
        }
        Some(())
    }

    fn placement(&self, width: f32, ascent: f32, descent: f32) -> Option<skia::Matrix> {
        let (x, y) = text_origin(&self.align, &self.baseline, width, ascent, descent)?;
        let stretch = match self.max_width {
            Some(max) if !max.is_finite() || max <= 0.0 => return None,
            Some(max) if max < width => max / width,
            _ => 1.0,
        };
        let position = CanvasTransform {
            a: stretch,
            e: self.x + stretch * x,
            f: self.y + y,
            ..CanvasTransform::IDENTITY
        };
        let matrix = CanvasTransform::from_values(self.matrix)
            .multiply(position)
            .native();
        matrix.is_finite().then_some(matrix)
    }

    fn clipped_ink(&self, ink: skia::Rect, matrix: &skia::Matrix) -> Option<[u32; 4]> {
        if ink.is_empty() {
            return Some([0; 4]);
        }
        // The measured bounds include the stroke. Allow a device pixel for
        // antialiasing at fractional origins, then intersect the actual read.
        let (bounds, _) = matrix.map_rect(ink);
        if !bounds.is_finite() {
            return None;
        }
        let left = self.left.max((bounds.left.floor() - 1.0) as u32);
        let top = self.top.max((bounds.top.floor() - 1.0) as u32);
        let right = (self.left + self.width).min((bounds.right.ceil() + 1.0) as u32);
        let bottom = (self.top + self.height).min((bounds.bottom.ceil() + 1.0) as u32);
        if right <= left || bottom <= top {
            return Some([0; 4]);
        }
        let width = right - left;
        let height = bottom - top;
        (width * height <= self.pixel_budget).then_some([left, top, width, height])
    }
}

impl Request {
    fn render(&self, fonts: &mut NativeFonts) -> Option<Reply> {
        let count = self.text.chars().count();
        if count > PreparedCanvasBatch::MAX_GEOMETRY_VERTICES
            || !(1.0..=4096.0).contains(&self.size)
        {
            return None;
        }
        let mut paint = skia::Paint::default();
        paint.set_anti_alias(true);
        if let Some(draw) = &self.draw {
            draw.validate(self.size, count)?;
            if draw.stroke > 0.0 {
                paint.set_style(skia::PaintStyle::Stroke);
                paint.set_stroke_width(draw.stroke);
            }
        }
        let face = PageFont {
            bold: self.bold,
            monospace: self.monospace,
        };
        let chars = || {
            self.text
                .chars()
                .map(|ch| if ch.is_ascii_whitespace() { ' ' } else { ch })
        };
        let mut width = 0.0_f32;
        let mut ascent = 0.0_f32;
        let mut descent = 0.0_f32;
        let mut ink = skia::Rect::default();
        let mut resolved = false;
        for ch in chars() {
            let Some((font, cell)) = fonts.page_glyph(ch, self.size, face) else {
                continue;
            };
            resolved = true;
            let (advance, mut bounds) = font.measure_str(ch.encode_utf8(&mut [0; 4]), Some(&paint));
            if self.draw.is_some() || self.measure.is_some() {
                let metrics = font.metrics().1;
                ascent = ascent.max(-metrics.ascent);
                descent = descent.max(metrics.descent);
                bounds.offset((width, 0.0));
                ink.join(bounds);
            }
            width += cell.unwrap_or(advance);
        }
        if (!resolved && count != 0)
            || !width.is_finite()
            || !ascent.is_finite()
            || !descent.is_finite()
        {
            return None;
        }
        let Some(draw) = &self.draw else {
            if let Some(measure) = &self.measure {
                let (x, y) =
                    text_origin(&measure.align, &measure.baseline, width, ascent, descent)?;
                // Same ink and origin as the rasterizer. No mask allocation for a measurement.
                let mut metrics = Vec::with_capacity(20);
                for value in [
                    width,
                    -ink.left - x,
                    ink.right + x,
                    -ink.top - y,
                    ink.bottom + y,
                ] {
                    metrics.extend_from_slice(&value.to_ne_bytes());
                }
                return Some(Reply::Coverage(metrics));
            }
            return Some(Reply::Width(width));
        };
        let matrix = draw.placement(width, ascent, descent)?;
        let tile @ [left, top, width, height] = draw.clipped_ink(ink, &matrix)?;
        // Four little-endian u16s followed by exactly width * height A8 bytes.
        // The empty header represents a successful, fully clipped operation.
        let mut mask =
            crate::native_raster::allocate_readback_pixels(8 + (width * height) as usize).ok()?;
        if width == 0 {
            return Some(Reply::Coverage(mask));
        }
        for (out, value) in mask[..8].as_chunks_mut::<2>().0.iter_mut().zip(tile) {
            out.copy_from_slice(&(value as u16).to_le_bytes());
        }
        let info = skia::ImageInfo::new(
            (width as i32, height as i32),
            skia::ColorType::Alpha8,
            skia::AlphaType::Premul,
            None,
        );
        {
            let mut surface =
                skia::surfaces::wrap_pixels(&info, &mut mask[8..], width as usize, None)?;
            let canvas = surface.canvas();
            canvas.translate((-(left as f32), -(top as f32)));
            canvas.concat(&matrix);
            let mut x = 0.0;
            for ch in chars() {
                let Some((font, cell)) = fonts.page_glyph(ch, self.size, face) else {
                    continue;
                };
                let mut encoded = [0; 4];
                let glyph: &str = ch.encode_utf8(&mut encoded);
                canvas.draw_str(glyph, (x, 0.0), &font, &paint);
                x += cell.unwrap_or_else(|| font.measure_str(glyph, None).0);
            }
        }
        Some(Reply::Coverage(mask))
    }
}
