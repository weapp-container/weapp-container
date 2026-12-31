//! Canvas paint is specified in user coordinates. Paths capture their own
//! construction matrix; the paint uses the matrix in effect when drawing.

use super::{canvas_arg_string, parse_canvas_color, CanvasCommand, Color, RenderError};
use serde_json::Value;
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq)]
pub(super) enum CanvasPaint {
    Solid(Color),
    Gradient(Arc<Gradient>),
}

#[derive(Debug)]
pub(super) struct Gradient {
    geometry: Geometry,
    stops: Vec<(f32, Color)>,
    // Admission and software replay must not allocate native resources.
    #[cfg(feature = "skia-backend")]
    shader: std::sync::OnceLock<Option<skia_safe::Shader>>,
}

impl PartialEq for Gradient {
    fn eq(&self, other: &Self) -> bool {
        self.geometry == other.geometry && self.stops == other.stops
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Geometry {
    Linear([f32; 4]),
    Radial([f32; 6]),
}

fn invalid_gradient() -> RenderError {
    RenderError::InvalidCanvas("invalid canvas gradient coordinates or color stops".into())
}

fn coordinates<const N: usize>(values: &[Value]) -> Result<[f32; N], RenderError> {
    let mut result = [0.0; N];
    for (out, value) in result.iter_mut().zip(values) {
        *out = value
            .as_f64()
            .map(|n| n as f32)
            .filter(|n| n.is_finite())
            .ok_or_else(invalid_gradient)?;
    }
    Ok(result)
}

impl CanvasPaint {
    pub(super) fn parse(command: &CanvasCommand) -> Result<Self, RenderError> {
        // Argument zero stays a CSS color for plain paints and older consumers.
        let color = parse_canvas_color(canvas_arg_string(command, 0)?)?;
        let (coords, pairs) = match command.args.as_slice() {
            [_] => return Ok(Self::Solid(color)),
            [_, Value::Array(coords), Value::Array(stops)] if stops.len() <= 256 => (coords, stops),
            _ => return Err(invalid_gradient()),
        };
        let geometry = match coords.len() {
            4 => Geometry::Linear(coordinates(coords)?),
            6 => {
                for i in [2, 5] {
                    if coords[i].as_f64().is_none_or(|r| r < 0.0) {
                        return Err(invalid_gradient());
                    }
                }
                Geometry::Radial(coordinates(coords)?)
            }
            _ => return Err(invalid_gradient()),
        };
        let mut stops = Vec::with_capacity(pairs.len());
        for pair in pairs {
            let [offset, Value::String(color)] =
                pair.as_array().ok_or_else(invalid_gradient)?.as_slice()
            else {
                return Err(invalid_gradient());
            };
            let offset = offset
                .as_f64()
                .filter(|n| (0.0..=1.0).contains(n))
                .ok_or_else(invalid_gradient)?;
            stops.push((offset as f32, parse_canvas_color(color)?));
        }
        let degenerate = match geometry {
            Geometry::Linear([x, y, u, v]) => x == u && y == v,
            Geometry::Radial([x, y, r, u, v, s]) => {
                (x == u && y == v && r == s) || (r == 0.0 && s == 0.0)
            }
        };
        if stops.is_empty() || degenerate {
            return Ok(Self::Solid(Color::TRANSPARENT));
        }
        if stops.len() == 1 {
            if matches!(geometry, Geometry::Linear(_)) {
                return Ok(Self::Solid(stops[0].1));
            }
            // A one-color cone still has an unpainted region outside its locus.
            stops[0].0 = 0.0;
            stops.push((1.0, stops[0].1));
        } else {
            // Equal offsets form a hard edge in insertion order, including -0.
            stops.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
        }
        Ok(Self::Gradient(Arc::new(Gradient {
            geometry,
            stops,
            #[cfg(feature = "skia-backend")]
            shader: std::sync::OnceLock::new(),
        })))
    }

    #[cfg(feature = "skia-backend")]
    pub(super) fn native(
        &self,
        state: &super::CanvasRasterState,
        local: Option<super::CanvasTransform>,
    ) -> Result<skia_safe::Paint, RenderError> {
        let mut paint = skia_safe::Paint::default();
        paint.set_anti_alias(true);
        paint.set_blend_mode(state.composite.skia());
        match self {
            Self::Solid(color) => {
                let [r, g, b, a] = state.color(*color);
                paint.set_color(skia_safe::Color::from_argb(a, r, g, b));
            }
            Self::Gradient(g) => {
                let shader = g
                    .shader
                    .get_or_init(|| g.make_shader())
                    .as_ref()
                    .ok_or(RenderError::Unsupported("skia-canvas-gradient"))?;
                let shader = match local {
                    Some(matrix) if matrix != super::CanvasTransform::IDENTITY => {
                        shader.with_local_matrix(&matrix.native())
                    }
                    _ => shader.clone(),
                };
                paint.set_shader(shader);
                paint.set_alpha_f(state.global_alpha);
            }
        }
        Ok(paint)
    }
}

#[cfg(feature = "skia-backend")]
impl Gradient {
    fn make_shader(&self) -> Option<skia_safe::Shader> {
        use skia_safe::{gradient, gradient::shaders, Color, Color4f, TileMode};
        let (positions, colors): (Vec<_>, Vec<_>) = self
            .stops
            .iter()
            .map(|&(t, c)| {
                let color = Color::from_argb(c.alpha, c.red, c.green, c.blue);
                (t, Color4f::from(color))
            })
            .unzip();
        let gradient = gradient::Gradient::new(
            gradient::Colors::new(&colors, Some(&positions), TileMode::Clamp, None),
            gradient::Interpolation::default(),
        );
        match self.geometry {
            Geometry::Linear([x, y, u, v]) => {
                shaders::linear_gradient(((x, y), (u, v)), &gradient, None)
            }
            Geometry::Radial([x, y, r, u, v, s]) => {
                shaders::two_point_conical_gradient(((x, y), r), ((u, v), s), &gradient, None)
            }
        }
    }
}

#[cfg(any(not(feature = "skia-backend"), test))]
#[derive(Clone, Copy)]
pub(super) enum Sample<'a> {
    Solid([u8; 4]),
    Gradient(&'a Gradient, f32),
}

#[cfg(any(not(feature = "skia-backend"), test))]
impl CanvasPaint {
    pub(super) fn sample<'a>(&'a self, state: &super::CanvasRasterState) -> Sample<'a> {
        match self {
            Self::Solid(color) => Sample::Solid(state.color(*color)),
            Self::Gradient(g) => Sample::Gradient(g, state.global_alpha),
        }
    }
}

#[cfg(any(not(feature = "skia-backend"), test))]
impl Sample<'_> {
    pub(super) fn at(self, x: f64, y: f64) -> [u8; 4] {
        match self {
            Self::Solid(color) => color,
            Self::Gradient(g, alpha) => {
                let Some(t) = g.geometry.parameter(x, y) else {
                    return [0; 4];
                };
                let i = g.stops.partition_point(|&(offset, _)| offset <= t);
                let (a, left) = g.stops[i.saturating_sub(1)];
                let (b, right) = g.stops[i.min(g.stops.len() - 1)];
                let weight = if a == b { 0.0 } else { (t - a) / (b - a) };
                let mix = |a: u8, b: u8| f32::from(a) * (1.0 - weight) + f32::from(b) * weight;
                [
                    mix(left.red, right.red).round() as u8,
                    mix(left.green, right.green).round() as u8,
                    mix(left.blue, right.blue).round() as u8,
                    (mix(left.alpha, right.alpha) * alpha).round() as u8,
                ]
            }
        }
    }
}

#[cfg(any(not(feature = "skia-backend"), test))]
impl Geometry {
    fn parameter(self, x: f64, y: f64) -> Option<f32> {
        match self {
            Self::Linear(coords) => {
                let [x0, y0, x1, y1] = coords.map(f64::from);
                let (dx, dy) = (x1 - x0, y1 - y0);
                Some((((x - x0) * dx + (y - y0) * dy) / (dx * dx + dy * dy)) as f32)
            }
            Self::Radial(coords) => {
                // |p - c0 - t*dc|² = (r0 + t*dr)². Canvas paints the largest
                // parameter with a non-negative radius; outside the cone is clear.
                let [x0, y0, r, x1, y1, s] = coords.map(f64::from);
                let (u, v) = (x - x0, y - y0);
                let (dx, dy, dr) = (x1 - x0, y1 - y0, s - r);
                let a = dx * dx + dy * dy - dr * dr;
                let b = u * dx + v * dy + r * dr;
                let c = u * u + v * v - r * r;
                let valid = |t: f64| t.is_finite() && r + t * dr >= 0.0;
                if a == 0.0 {
                    let t = c / (2.0 * b);
                    return valid(t).then_some(t as f32);
                }
                let discriminant = b * b - a * c;
                if discriminant < 0.0 {
                    return None;
                }
                let root = discriminant.sqrt().copysign(a);
                [(b + root) / a, (b - root) / a]
                    .into_iter()
                    .find(|&t| valid(t))
                    .map(|t| t as f32)
            }
        }
    }
}
