//! Bitmap `drawImage` and canvas composite modes.
//!
//! Source pixels are straight RGBA8. The canvas stores premultiplied RGBA8.
//! `source-over` uses the same integer blend as filled geometry so an opaque
//! sprite and a fill of the same color cover a pixel identically. Other modes
//! follow the W3C compositing formulas and are covered by exact solid-color
//! cases; they are not a claim of browser-identical filtering.

#[cfg(any(not(feature = "skia-backend"), test))]
use super::{CanvasPoint, CanvasTransform};
use super::{CanvasRasterState, RenderError, RenderSnapshot};
use serde_json::Value;
use std::sync::Arc;

pub(super) const MAX_BITMAP_DIMENSION: u32 = 2048;
pub(super) const MAX_BITMAP_BYTES: usize = 1024 * 1024 * 4;
pub(super) const MAX_BITMAP_TABLE_BYTES: usize = 32 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Composite {
    SourceOver,
    SourceIn,
    SourceOut,
    SourceAtop,
    DestinationOver,
    DestinationIn,
    DestinationOut,
    DestinationAtop,
    Lighter,
    Copy,
    Xor,
    Multiply,
    Screen,
    Overlay,
    Darken,
    Lighten,
    ColorDodge,
    ColorBurn,
    HardLight,
    SoftLight,
    Difference,
    Exclusion,
    Hue,
    Saturation,
    Color,
    Luminosity,
}

impl Composite {
    pub(super) fn parse(value: &str) -> Option<Self> {
        Some(match value.trim() {
            "source-over" => Self::SourceOver,
            "source-in" => Self::SourceIn,
            "source-out" => Self::SourceOut,
            "source-atop" => Self::SourceAtop,
            "destination-over" => Self::DestinationOver,
            "destination-in" => Self::DestinationIn,
            "destination-out" => Self::DestinationOut,
            "destination-atop" => Self::DestinationAtop,
            "lighter" => Self::Lighter,
            "copy" => Self::Copy,
            "xor" => Self::Xor,
            "multiply" => Self::Multiply,
            "screen" => Self::Screen,
            "overlay" => Self::Overlay,
            "darken" => Self::Darken,
            "lighten" => Self::Lighten,
            "color-dodge" => Self::ColorDodge,
            "color-burn" => Self::ColorBurn,
            "hard-light" => Self::HardLight,
            "soft-light" => Self::SoftLight,
            "difference" => Self::Difference,
            "exclusion" => Self::Exclusion,
            "hue" => Self::Hue,
            "saturation" => Self::Saturation,
            "color" => Self::Color,
            "luminosity" => Self::Luminosity,
            _ => return None,
        })
    }

    #[cfg(feature = "skia-backend")]
    pub(super) fn skia(self) -> skia_safe::BlendMode {
        use skia_safe::BlendMode;
        match self {
            Self::SourceOver => BlendMode::SrcOver,
            Self::SourceIn => BlendMode::SrcIn,
            Self::SourceOut => BlendMode::SrcOut,
            Self::SourceAtop => BlendMode::SrcATop,
            Self::DestinationOver => BlendMode::DstOver,
            Self::DestinationIn => BlendMode::DstIn,
            Self::DestinationOut => BlendMode::DstOut,
            Self::DestinationAtop => BlendMode::DstATop,
            Self::Lighter => BlendMode::Plus,
            Self::Copy => BlendMode::Src,
            Self::Xor => BlendMode::Xor,
            Self::Multiply => BlendMode::Multiply,
            Self::Screen => BlendMode::Screen,
            Self::Overlay => BlendMode::Overlay,
            Self::Darken => BlendMode::Darken,
            Self::Lighten => BlendMode::Lighten,
            Self::ColorDodge => BlendMode::ColorDodge,
            Self::ColorBurn => BlendMode::ColorBurn,
            Self::HardLight => BlendMode::HardLight,
            Self::SoftLight => BlendMode::SoftLight,
            Self::Difference => BlendMode::Difference,
            Self::Exclusion => BlendMode::Exclusion,
            Self::Hue => BlendMode::Hue,
            Self::Saturation => BlendMode::Saturation,
            Self::Color => BlendMode::Color,
            Self::Luminosity => BlendMode::Luminosity,
        }
    }
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub(super) struct DecodedBitmap {
    pub(super) id: u32,
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) rgba: Vec<u8>,
}

pub(super) fn parse_bitmap_list(value: Option<&Value>) -> Result<Vec<DecodedBitmap>, RenderError> {
    let Some(value) = value else {
        return Ok(Vec::new());
    };
    let entries = value
        .as_array()
        .ok_or_else(|| RenderError::InvalidCanvas("canvas bitmaps must be an array".into()))?;
    let mut bitmaps = Vec::with_capacity(entries.len());
    let mut bytes = 0usize;
    for entry in entries {
        let object = entry
            .as_object()
            .ok_or_else(|| RenderError::InvalidCanvas("canvas bitmap must be an object".into()))?;
        let id = object
            .get("id")
            .and_then(Value::as_u64)
            .filter(|id| *id > 0 && *id <= u64::from(u32::MAX))
            .ok_or_else(|| RenderError::InvalidCanvas("canvas bitmap id is invalid".into()))?
            as u32;
        let width = dimension(object.get("width"))?;
        let height = dimension(object.get("height"))?;
        let encoded = object.get("rgba").and_then(Value::as_str).ok_or_else(|| {
            RenderError::InvalidCanvas("canvas bitmap rgba must be base64".into())
        })?;
        let rgba = decode_base64(encoded)?;
        let expected = (width as usize)
            .checked_mul(height as usize)
            .and_then(|pixels| pixels.checked_mul(4))
            .ok_or_else(|| RenderError::InvalidCanvas("canvas bitmap is too large".into()))?;
        if rgba.len() != expected || expected > MAX_BITMAP_BYTES {
            return Err(RenderError::InvalidCanvas(
                "canvas bitmap byte length does not match its dimensions".into(),
            ));
        }
        bytes = bytes.saturating_add(expected);
        if bytes > MAX_BITMAP_TABLE_BYTES {
            return Err(RenderError::InvalidCanvas(
                "canvas bitmap table byte budget exceeded".into(),
            ));
        }
        bitmaps.push(DecodedBitmap {
            id,
            width,
            height,
            rgba,
        });
    }
    Ok(bitmaps)
}

fn dimension(value: Option<&Value>) -> Result<u32, RenderError> {
    let value = value.and_then(Value::as_u64).ok_or_else(|| {
        RenderError::InvalidCanvas("canvas bitmap dimension must be a positive integer".into())
    })?;
    if value == 0 || value > u64::from(MAX_BITMAP_DIMENSION) {
        return Err(RenderError::InvalidCanvas(
            "canvas bitmap dimension is outside 1..=2048".into(),
        ));
    }
    Ok(value as u32)
}

pub(super) fn decode_base64(input: &str) -> Result<Vec<u8>, RenderError> {
    fn value(byte: u8) -> Result<u8, RenderError> {
        Ok(match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => {
                return Err(RenderError::InvalidCanvas(
                    "canvas bitmap base64 is invalid".into(),
                ))
            }
        })
    }
    let bytes = input.as_bytes();
    if !bytes.len().is_multiple_of(4) {
        return Err(RenderError::InvalidCanvas(
            "canvas bitmap base64 is invalid".into(),
        ));
    }
    let mut output = Vec::with_capacity(bytes.len() / 4 * 3);
    let (chunks, _) = bytes.as_chunks::<4>();
    for chunk in chunks {
        let padding = usize::from(chunk[2] == b'=') + usize::from(chunk[3] == b'=');
        if padding == 2 && chunk[2] != b'=' {
            return Err(RenderError::InvalidCanvas(
                "canvas bitmap base64 is invalid".into(),
            ));
        }
        let a = value(chunk[0])?;
        let b = value(chunk[1])?;
        let c = if chunk[2] == b'=' {
            0
        } else {
            value(chunk[2])?
        };
        let d = if chunk[3] == b'=' {
            0
        } else {
            value(chunk[3])?
        };
        let packed =
            (u32::from(a) << 18) | (u32::from(b) << 12) | (u32::from(c) << 6) | u32::from(d);
        output.push((packed >> 16) as u8);
        if padding < 2 {
            output.push((packed >> 8) as u8);
        }
        if padding < 1 {
            output.push(packed as u8);
        }
    }
    Ok(output)
}

pub(super) fn straight_from_premultiplied(pixels: &[u8]) -> Vec<u8> {
    let mut straight = Vec::with_capacity(pixels.len());
    let (pixels, _) = pixels.as_chunks::<4>();
    for pixel in pixels {
        let alpha = u32::from(pixel[3]);
        if alpha == 0 || alpha == 255 {
            straight.extend_from_slice(pixel);
            continue;
        }
        for channel in &pixel[..3] {
            straight.push(((u32::from(*channel) * 255 + alpha / 2) / alpha).min(255) as u8);
        }
        straight.push(pixel[3]);
    }
    straight
}

/// Integer source-over. Destination channels are already premultiplied and
/// source channels are straight. This is the fill-pixel blend.
#[cfg(any(not(feature = "skia-backend"), test))]
pub(super) fn blend_source_over(destination: &mut [u8], source: [u8; 4]) {
    let source_alpha = u32::from(source[3]);
    let inverse = 255 - source_alpha;
    let destination_alpha = u32::from(destination[3]);
    let output_alpha = source_alpha + (destination_alpha * inverse + 127) / 255;
    if output_alpha == 0 {
        destination.fill(0);
        return;
    }
    for channel in 0..3 {
        let source_channel = u32::from(source[channel]) * source_alpha;
        let destination_channel = u32::from(destination[channel]) * inverse;
        let value = (source_channel + destination_channel + 127) / 255;
        destination[channel] = value.min(255) as u8;
    }
    destination[3] = output_alpha.min(255) as u8;
}

#[cfg(any(not(feature = "skia-backend"), test))]
pub(super) fn blend_pixel(destination: &mut [u8], source: [u8; 4], mode: Composite) {
    if mode == Composite::SourceOver {
        blend_source_over(destination, source);
        return;
    }
    let sa = f32::from(source[3]) / 255.0;
    let sb = [
        f32::from(source[0]) / 255.0,
        f32::from(source[1]) / 255.0,
        f32::from(source[2]) / 255.0,
    ];
    let da = f32::from(destination[3]) / 255.0;
    let db = if da == 0.0 {
        [0.0; 3]
    } else {
        [
            f32::from(destination[0]) / 255.0 / da,
            f32::from(destination[1]) / 255.0 / da,
            f32::from(destination[2]) / 255.0 / da,
        ]
    };
    let (premul, alpha) = if let Some(blend) = separable(mode) {
        let mut color = [0.0; 3];
        for channel in 0..3 {
            let mixed = blend(db[channel], sb[channel]);
            color[channel] =
                sa * (1.0 - da) * sb[channel] + da * (1.0 - sa) * db[channel] + da * sa * mixed;
        }
        (color, sa + da * (1.0 - sa))
    } else if matches!(
        mode,
        Composite::Hue | Composite::Saturation | Composite::Color | Composite::Luminosity
    ) {
        let mixed = non_separable(mode, db, sb);
        let mut color = [0.0; 3];
        for channel in 0..3 {
            color[channel] = sa * (1.0 - da) * sb[channel]
                + da * (1.0 - sa) * db[channel]
                + da * sa * mixed[channel];
        }
        (color, sa + da * (1.0 - sa))
    } else {
        let (source_factor, dest_factor) = porter_duff(mode, sa, da);
        let mut color = [0.0; 3];
        for channel in 0..3 {
            color[channel] = sb[channel] * sa * source_factor + db[channel] * da * dest_factor;
        }
        (color, sa * source_factor + da * dest_factor)
    };
    if alpha <= 0.0 {
        destination.fill(0);
        return;
    }
    for channel in 0..3 {
        destination[channel] = (premul[channel].clamp(0.0, 1.0) * 255.0).round() as u8;
    }
    destination[3] = (alpha.clamp(0.0, 1.0) * 255.0).round() as u8;
}

#[cfg(any(not(feature = "skia-backend"), test))]
fn porter_duff(mode: Composite, source_alpha: f32, dest_alpha: f32) -> (f32, f32) {
    match mode {
        Composite::SourceIn => (dest_alpha, 0.0),
        Composite::SourceOut => (1.0 - dest_alpha, 0.0),
        Composite::SourceAtop => (dest_alpha, 1.0 - source_alpha),
        Composite::DestinationOver => (1.0 - dest_alpha, 1.0),
        Composite::DestinationIn => (0.0, source_alpha),
        Composite::DestinationOut => (0.0, 1.0 - source_alpha),
        Composite::DestinationAtop => (1.0 - dest_alpha, source_alpha),
        Composite::Lighter => (1.0, 1.0),
        Composite::Copy => (1.0, 0.0),
        Composite::Xor => (1.0 - dest_alpha, 1.0 - source_alpha),
        Composite::SourceOver => (1.0, 1.0 - source_alpha),
        _ => (1.0, 1.0 - source_alpha),
    }
}

#[cfg(any(not(feature = "skia-backend"), test))]
fn separable(mode: Composite) -> Option<fn(f32, f32) -> f32> {
    Some(match mode {
        Composite::Multiply => |cb, cs| cb * cs,
        Composite::Screen => |cb, cs| cb + cs - cb * cs,
        Composite::Overlay => |cb, cs| {
            if cb <= 0.5 {
                2.0 * cb * cs
            } else {
                1.0 - 2.0 * (1.0 - cb) * (1.0 - cs)
            }
        },
        Composite::Darken => |cb, cs| cb.min(cs),
        Composite::Lighten => |cb, cs| cb.max(cs),
        Composite::ColorDodge => |cb, cs| {
            if cb == 0.0 {
                0.0
            } else if cs == 1.0 {
                1.0
            } else {
                (cb / (1.0 - cs)).min(1.0)
            }
        },
        Composite::ColorBurn => |cb, cs| {
            if cb == 1.0 {
                1.0
            } else if cs == 0.0 {
                0.0
            } else {
                1.0 - ((1.0 - cb) / cs).min(1.0)
            }
        },
        Composite::HardLight => |cb, cs| {
            if cs <= 0.5 {
                2.0 * cb * cs
            } else {
                1.0 - 2.0 * (1.0 - cb) * (1.0 - cs)
            }
        },
        Composite::SoftLight => |cb, cs| {
            let d = if cb <= 0.25 {
                ((16.0 * cb - 12.0) * cb + 4.0) * cb
            } else {
                cb.sqrt()
            };
            if cs <= 0.5 {
                cb - (1.0 - 2.0 * cs) * cb * (1.0 - cb)
            } else {
                cb + (2.0 * cs - 1.0) * (d - cb)
            }
        },
        Composite::Difference => |cb, cs| (cb - cs).abs(),
        Composite::Exclusion => |cb, cs| cb + cs - 2.0 * cb * cs,
        _ => return None,
    })
}

#[cfg(any(not(feature = "skia-backend"), test))]
fn non_separable(mode: Composite, backdrop: [f32; 3], source: [f32; 3]) -> [f32; 3] {
    match mode {
        Composite::Hue => set_sat(set_lum(source, lum(backdrop)), sat(backdrop)),
        Composite::Saturation => set_sat(set_lum(backdrop, lum(backdrop)), sat(source)),
        Composite::Color => set_lum(source, lum(backdrop)),
        Composite::Luminosity => set_lum(backdrop, lum(source)),
        _ => backdrop,
    }
}

#[cfg(any(not(feature = "skia-backend"), test))]
fn lum([r, g, b]: [f32; 3]) -> f32 {
    0.3 * r + 0.59 * g + 0.11 * b
}

#[cfg(any(not(feature = "skia-backend"), test))]
fn sat(color: [f32; 3]) -> f32 {
    color.into_iter().fold(f32::MIN, f32::max) - color.into_iter().fold(f32::MAX, f32::min)
}

#[cfg(any(not(feature = "skia-backend"), test))]
fn clip_color(mut color: [f32; 3]) -> [f32; 3] {
    let luminosity = lum(color);
    let min = color.into_iter().fold(f32::MAX, f32::min);
    let max = color.into_iter().fold(f32::MIN, f32::max);
    if min < 0.0 {
        let scale = if luminosity == min {
            0.0
        } else {
            luminosity / (luminosity - min)
        };
        for channel in &mut color {
            *channel = luminosity + (*channel - luminosity) * scale;
        }
    }
    if max > 1.0 {
        let scale = if max == luminosity {
            0.0
        } else {
            (1.0 - luminosity) / (max - luminosity)
        };
        for channel in &mut color {
            *channel = luminosity + (*channel - luminosity) * scale;
        }
    }
    color
}

#[cfg(any(not(feature = "skia-backend"), test))]
fn set_lum(color: [f32; 3], luminosity: f32) -> [f32; 3] {
    let delta = luminosity - lum(color);
    clip_color(color.map(|channel| channel + delta))
}

#[cfg(any(not(feature = "skia-backend"), test))]
fn set_sat(color: [f32; 3], saturation: f32) -> [f32; 3] {
    let mut indexed = [0, 1, 2];
    indexed.sort_by(|&left, &right| {
        color[left]
            .partial_cmp(&color[right])
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let [min_index, mid_index, max_index] = indexed;
    let mut result = color;
    if color[max_index] > color[min_index] {
        result[mid_index] = (color[mid_index] - color[min_index]) * saturation
            / (color[max_index] - color[min_index]);
        result[max_index] = saturation;
    } else {
        result[mid_index] = 0.0;
        result[max_index] = 0.0;
    }
    result[min_index] = 0.0;
    result
}

#[cfg(any(not(feature = "skia-backend"), test))]
pub(super) fn draw_software(
    pixels: &mut [u8],
    width: u32,
    height: u32,
    bitmap: &DecodedBitmap,
    src: [f32; 4],
    dest: [f32; 4],
    state: &CanvasRasterState,
) {
    let Some(inverse) = state.transform.inverse() else {
        return;
    };
    if src[2] == 0.0 || src[3] == 0.0 || dest[2] == 0.0 || dest[3] == 0.0 {
        return;
    }
    // Match Skia's strict source rectangle: reject clipped-away sample
    // centres, but extend the edge texels for bilinear taps inside the tile.
    let limits = state.smoothing.then(|| {
        let axis = |start: f32, size: f32, bound: u32| {
            let end = start + size;
            let first = start.min(end).floor().max(0.0) as i32;
            let last = start.max(end).ceil().min(bound as f32) as i32;
            (first, last.saturating_sub(1).max(first))
        };
        (axis(src[0], src[2], bitmap.width), axis(src[1], src[3], bitmap.height))
    });
    let corners = dest_corners(dest, state.transform);
    let mut min_x = corners
        .iter()
        .map(|point| point.x)
        .fold(f32::INFINITY, f32::min);
    let mut max_x = corners
        .iter()
        .map(|point| point.x)
        .fold(f32::NEG_INFINITY, f32::max);
    let mut min_y = corners
        .iter()
        .map(|point| point.y)
        .fold(f32::INFINITY, f32::min);
    let mut max_y = corners
        .iter()
        .map(|point| point.y)
        .fold(f32::NEG_INFINITY, f32::max);
    if ![min_x, max_x, min_y, max_y]
        .iter()
        .all(|value| value.is_finite())
    {
        return;
    }
    min_x = min_x.floor().max(0.0);
    min_y = min_y.floor().max(0.0);
    max_x = max_x.ceil().min(width as f32);
    max_y = max_y.ceil().min(height as f32);
    let left = min_x as u32;
    let top = min_y as u32;
    let right = max_x as u32;
    let bottom = max_y as u32;
    for y in top..bottom {
        for x in left..right {
            let index = y as usize * width as usize + x as usize;
            if !super::canvas_clip::allows(state.clip.as_deref(), index) {
                continue;
            }
            let user = inverse.apply(CanvasPoint {
                x: x as f32 + 0.5,
                y: y as f32 + 0.5,
            });
            let Some(color) = sample(bitmap, src, dest, user.x, user.y, limits) else {
                continue;
            };
            let color = scale_alpha(color, state.global_alpha);
            let offset = index * 4;
            blend_pixel(&mut pixels[offset..offset + 4], color, state.composite);
        }
    }
}

#[cfg(any(not(feature = "skia-backend"), test))]
fn dest_corners(dest: [f32; 4], transform: CanvasTransform) -> [CanvasPoint; 4] {
    let [x, y, w, h] = dest;
    [
        transform.apply(CanvasPoint { x, y }),
        transform.apply(CanvasPoint { x: x + w, y }),
        transform.apply(CanvasPoint { x: x + w, y: y + h }),
        transform.apply(CanvasPoint { x, y: y + h }),
    ]
}

#[cfg(any(not(feature = "skia-backend"), test))]
fn scale_alpha(mut color: [u8; 4], alpha: f32) -> [u8; 4] {
    color[3] = (f32::from(color[3]) * alpha.clamp(0.0, 1.0)).round() as u8;
    color
}

#[cfg(any(not(feature = "skia-backend"), test))]
fn sample(
    bitmap: &DecodedBitmap,
    src: [f32; 4],
    dest: [f32; 4],
    x: f32,
    y: f32,
    limits: Option<((i32, i32), (i32, i32))>,
) -> Option<[u8; 4]> {
    let [sx, sy, sw, sh] = src;
    let [dx, dy, dw, dh] = dest;
    let nx = (x - dx) / dw;
    let ny = (y - dy) / dh;
    if !(0.0..1.0).contains(&nx) || !(0.0..1.0).contains(&ny) {
        return None;
    }
    let sample_x = sx + nx * sw;
    let sample_y = sy + ny * sh;
    if !(0.0..bitmap.width as f32).contains(&sample_x)
        || !(0.0..bitmap.height as f32).contains(&sample_y)
    {
        return None;
    }
    let Some(((left, right), (top, bottom))) = limits else {
        return Some(texel(bitmap, sample_x as i32, sample_y as i32));
    };
    Some(bilinear(sample_x, sample_y, |x, y| {
        texel(bitmap, x.clamp(left, right), y.clamp(top, bottom))
    }))
}

pub(super) fn bilinear(x: f32, y: f32, read: impl Fn(i32, i32) -> [u8; 4]) -> [u8; 4] {
    let x = x - 0.5;
    let y = y - 0.5;
    let x0 = x.floor() as i32;
    let y0 = y.floor() as i32;
    let tx = x - x0 as f32;
    let ty = y - y0 as f32;
    let mut accum = [0.0; 4];
    for (oy, wy) in [(0, 1.0 - ty), (1, ty)] {
        for (ox, wx) in [(0, 1.0 - tx), (1, tx)] {
            let weight = wx * wy;
            let pixel = read(x0 + ox, y0 + oy);
            let alpha = f32::from(pixel[3]) / 255.0;
            for channel in 0..3 {
                accum[channel] += f32::from(pixel[channel]) / 255.0 * alpha * weight;
            }
            accum[3] += alpha * weight;
        }
    }
    if accum[3] == 0.0 {
        return [0, 0, 0, 0];
    }
    let mut color = [0; 4];
    for channel in 0..3 {
        color[channel] = ((accum[channel] / accum[3]) * 255.0)
            .round()
            .clamp(0.0, 255.0) as u8;
    }
    color[3] = (accum[3] * 255.0).round().clamp(0.0, 255.0) as u8;
    color
}

#[cfg(any(not(feature = "skia-backend"), test))]
fn texel(bitmap: &DecodedBitmap, x: i32, y: i32) -> [u8; 4] {
    let offset = (y as usize * bitmap.width as usize + x as usize) * 4;
    let pixel = &bitmap.rgba[offset..offset + 4];
    [pixel[0], pixel[1], pixel[2], pixel[3]]
}

pub(super) fn bitmap_from_snapshot(snapshot: &RenderSnapshot) -> DecodedBitmap {
    DecodedBitmap {
        id: 0,
        width: snapshot.width,
        height: snapshot.height,
        rgba: straight_from_premultiplied(&snapshot.pixels),
    }
}

#[cfg(feature = "skia-backend")]
fn native_image(bitmap: &DecodedBitmap) -> Result<skia_safe::Image, RenderError> {
    if bitmap.width > i32::MAX as u32 || bitmap.height > i32::MAX as u32 {
        return Err(RenderError::InvalidCanvas(
            "canvas bitmap exceeds Skia limits".into(),
        ));
    }
    let info = skia_safe::ImageInfo::new(
        (bitmap.width as i32, bitmap.height as i32),
        skia_safe::ColorType::RGBA8888,
        skia_safe::AlphaType::Unpremul,
        None,
    );
    skia_safe::images::raster_from_data(
        &info,
        skia_safe::Data::new_copy(&bitmap.rgba),
        bitmap.width as usize * 4,
    )
    .ok_or(RenderError::Unsupported("skia-canvas-image"))
}

#[cfg(feature = "skia-backend")]
pub(super) fn draw_native<'a>(
    canvas: &skia_safe::Canvas,
    last: &mut Option<(&'a DecodedBitmap, skia_safe::Image)>,
    bitmap: &'a DecodedBitmap,
    src: [f32; 4],
    dest: [f32; 4],
    state: &CanvasRasterState,
) -> Result<(), RenderError> {
    if src[2] == 0.0 || src[3] == 0.0 || dest[2] == 0.0 || dest[3] == 0.0 {
        return Ok(());
    }
    // Each tile uses a different CTM and source rect, but may share an atlas.
    // Borrow the batch-owned bitmap, never a numeric ID from another surface.
    let image = match last {
        Some((source, image)) if std::ptr::eq(*source, bitmap) => &*image,
        _ => &last.insert((bitmap, native_image(bitmap)?)).1,
    };
    let mut paint = skia_safe::Paint::default();
    paint.set_anti_alias(false);
    paint.set_alpha_f(state.global_alpha.clamp(0.0, 1.0));
    paint.set_blend_mode(state.composite.skia());
    let sampling = if state.smoothing {
        skia_safe::SamplingOptions::new(skia_safe::FilterMode::Linear, skia_safe::MipmapMode::None)
    } else {
        skia_safe::SamplingOptions::new(skia_safe::FilterMode::Nearest, skia_safe::MipmapMode::None)
    };
    let [sx, sy, sw, sh] = src;
    let [dx, dy, dw, dh] = dest;
    canvas.draw_image_rect_with_sampling_options(
        image,
        Some((
            &skia_safe::Rect::from_xywh(sx, sy, sw, sh),
            skia_safe::canvas::SrcRectConstraint::Strict,
        )),
        skia_safe::Rect::from_xywh(dx, dy, dw, dh),
        sampling,
        &paint,
    );
    Ok(())
}

pub(super) fn shared_bitmap<'a>(
    id: u32,
    fresh: &'a [DecodedBitmap],
    known: &'a std::collections::BTreeMap<u32, Arc<DecodedBitmap>>,
) -> Option<Arc<DecodedBitmap>> {
    if let Some(bitmap) = fresh.iter().find(|bitmap| bitmap.id == id) {
        return Some(Arc::new(bitmap.clone()));
    }
    known.get(&id).cloned()
}
