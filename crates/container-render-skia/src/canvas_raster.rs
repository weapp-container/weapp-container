fn blend_pixel(destination: &mut [u8], source: [u8; 4]) {
    let source_alpha = u32::from(source[3]);
    let inverse = 255 - source_alpha;
    let destination_alpha = u32::from(destination[3]);
    let output_alpha = source_alpha + (destination_alpha * inverse + 127) / 255;
    if output_alpha == 0 {
        destination.fill(0);
        return;
    }
    // Store premultiplied channels.  This avoids a second alpha conversion in
    // CanvasKit/Metal/Vulkan upload paths and keeps blending deterministic.
    for channel in 0..3 {
        let source_channel = u32::from(source[channel]) * source_alpha;
        let destination_channel = u32::from(destination[channel]) * inverse;
        let value = (source_channel + destination_channel + 127) / 255;
        destination[channel] = value.min(255) as u8;
    }
    destination[3] = output_alpha.min(255) as u8;
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct CanvasPoint {
    x: f32,
    y: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct CanvasTransform {
    a: f32,
    b: f32,
    c: f32,
    d: f32,
    e: f32,
    f: f32,
}

impl CanvasTransform {
    const IDENTITY: Self = Self {
        a: 1.0,
        b: 0.0,
        c: 0.0,
        d: 1.0,
        e: 0.0,
        f: 0.0,
    };

    fn from_values([a, b, c, d, e, f]: [f32; 6]) -> Self {
        Self { a, b, c, d, e, f }
    }

    fn apply(self, point: CanvasPoint) -> CanvasPoint {
        CanvasPoint {
            x: self.a * point.x + self.c * point.y + self.e,
            y: self.b * point.x + self.d * point.y + self.f,
        }
    }

    fn inverse(self) -> Option<Self> {
        let determinant =
            f64::from(self.a) * f64::from(self.d) - f64::from(self.b) * f64::from(self.c);
        if determinant == 0.0 || !determinant.is_finite() {
            return None;
        }
        let inverse = Self {
            a: (f64::from(self.d) / determinant) as f32,
            b: (-f64::from(self.b) / determinant) as f32,
            c: (-f64::from(self.c) / determinant) as f32,
            d: (f64::from(self.a) / determinant) as f32,
            e: ((f64::from(self.c) * f64::from(self.f) - f64::from(self.d) * f64::from(self.e))
                / determinant) as f32,
            f: ((f64::from(self.b) * f64::from(self.e) - f64::from(self.a) * f64::from(self.f))
                / determinant) as f32,
        };
        [
            inverse.a, inverse.b, inverse.c, inverse.d, inverse.e, inverse.f,
        ]
        .iter()
        .all(|value| value.is_finite())
        .then_some(inverse)
    }

    #[cfg(feature = "skia-backend")]
    fn native(self) -> skia_safe::Matrix {
        skia_safe::Matrix::new_all(
            self.a, self.c, self.e, self.b, self.d, self.f, 0.0, 0.0, 1.0,
        )
    }

    fn multiply(self, other: Self) -> Self {
        Self {
            a: self.a * other.a + self.c * other.b,
            b: self.b * other.a + self.d * other.b,
            c: self.a * other.c + self.c * other.d,
            d: self.b * other.c + self.d * other.d,
            e: self.a * other.e + self.c * other.f + self.e,
            f: self.b * other.e + self.d * other.f + self.f,
        }
    }
}

#[derive(Debug, Clone)]
struct CanvasSavedState {
    fill: canvas_paint::CanvasPaint,
    stroke: canvas_paint::CanvasPaint,
    composite: canvas_image::Composite,
    smoothing: bool,
    global_alpha: f32,
    line_width: f32,
    line_dash: Arc<[f32]>,
    line_dash_offset: f32,
    line_cap: CanvasLineCap,
    line_join: CanvasLineJoin,
    miter_limit: f32,
    font_size: f32,
    text_align: CanvasTextAlign,
    text_baseline: CanvasTextBaseline,
    transform: CanvasTransform,
    clip: Option<Arc<[u64]>>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum CanvasTextAlign {
    #[default]
    Start,
    End,
    Left,
    Right,
    Center,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum CanvasTextBaseline {
    #[default]
    Alphabetic,
    Top,
    Hanging,
    Middle,
    Ideographic,
    Bottom,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum CanvasLineCap {
    #[default]
    Butt,
    Round,
    Square,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum CanvasLineJoin {
    #[default]
    Miter,
    Round,
    Bevel,
}

#[derive(Debug, Clone, Default)]
struct CanvasPath {
    subpaths: Vec<Vec<CanvasPoint>>,
    closed: Vec<bool>,
    vertices: usize,
    non_finite: bool,
    too_complex: bool,
}

impl CanvasPath {
    fn current_point(&self) -> Option<CanvasPoint> {
        self.subpaths
            .last()
            .and_then(|points| points.last())
            .copied()
    }

    fn current_mut(&mut self) -> &mut Vec<CanvasPoint> {
        if self.subpaths.is_empty() {
            self.subpaths.push(Vec::new());
            self.closed.push(false);
        }
        self.subpaths.last_mut().expect("subpath was inserted")
    }

    fn move_to(&mut self, point: CanvasPoint) {
        self.vertices += 1;
        self.non_finite |= !point.x.is_finite() || !point.y.is_finite();
        self.subpaths.push(vec![point]);
        self.closed.push(false);
    }

    fn line_to(&mut self, point: CanvasPoint) {
        if self.closed.last() == Some(&true) {
            let start = self
                .subpaths
                .last()
                .and_then(|points| points.first())
                .copied();
            if let Some(start) = start {
                self.move_to(start);
            }
        }
        self.vertices += 1;
        self.non_finite |= !point.x.is_finite() || !point.y.is_finite();
        self.current_mut().push(point);
    }

    fn close(&mut self) {
        if let Some(subpath) = self.subpaths.last_mut() {
            if !subpath.is_empty() {
                if subpath.len() > 1 && subpath.first() != subpath.last() {
                    subpath.push(subpath[0]);
                    self.vertices += 1;
                }
                *self.closed.last_mut().expect("subpath has closed marker") = true;
            }
        }
    }

    fn curve_to(&mut self, controls: &[CanvasPoint]) {
        if controls
            .iter()
            .any(|point| !point.x.is_finite() || !point.y.is_finite())
        {
            self.non_finite = true;
            return;
        }
        fn midpoint(a: CanvasPoint, b: CanvasPoint) -> CanvasPoint {
            CanvasPoint {
                x: (f64::from(a.x) * 0.5 + f64::from(b.x) * 0.5) as f32,
                y: (f64::from(a.y) * 0.5 + f64::from(b.y) * 0.5) as f32,
            }
        }
        fn distance(point: CanvasPoint, start: CanvasPoint, end: CanvasPoint) -> f64 {
            let (dx, dy) = (
                f64::from(end.x) - f64::from(start.x),
                f64::from(end.y) - f64::from(start.y),
            );
            let (px, py) = (
                f64::from(point.x) - f64::from(start.x),
                f64::from(point.y) - f64::from(start.y),
            );
            let length = dx * dx + dy * dy;
            let t = if length == 0.0 {
                0.0
            } else {
                ((px * dx + py * dy) / length).clamp(0.0, 1.0)
            };
            (px - t * dx).hypot(py - t * dy)
        }
        fn flatten(path: &mut CanvasPath, points: &[CanvasPoint], depth: u8) {
            let end = *points.last().expect("curve endpoint");
            if path.too_complex {
                return;
            }
            if points[1..points.len() - 1]
                .iter()
                .all(|point| distance(*point, points[0], end) <= 0.0625)
            {
                path.line_to(end);
                return;
            }
            if depth == 12 {
                path.too_complex = true;
                return;
            }
            let mut work = points.to_vec();
            let mut left = vec![work[0]];
            let mut right = vec![end];
            for size in (1..points.len()).rev() {
                for index in 0..size {
                    work[index] = midpoint(work[index], work[index + 1]);
                }
                left.push(work[0]);
                right.push(work[size - 1]);
            }
            right.reverse();
            flatten(path, &left, depth + 1);
            flatten(path, &right, depth + 1);
        }
        let Some(first) = controls.first().copied() else {
            return;
        };
        if self.current_mut().is_empty() {
            self.move_to(first);
        }
        let start = *self.current_mut().last().expect("curve starts a contour");
        let mut points = vec![start];
        points.extend_from_slice(controls);
        flatten(self, &points, 0);
    }

    #[cfg(any(not(feature = "skia-backend"), test))]
    fn stroke(&self, pixels: &mut [u8], width: u32, height: u32, state: &CanvasRasterState) {
        canvas_stroke::draw(
            pixels,
            width,
            height,
            self,
            state.transform,
            state.clip.as_deref(),
            canvas_stroke::StrokeStyle {
                paint: state.stroke.sample(state),
                composite: state.composite,
                width: state.line_width,
                cap: state.line_cap,
                join: state.line_join,
                miter_limit: state.miter_limit,
                dash: &state.line_dash,
                dash_offset: state.line_dash_offset,
            },
        );
    }
}

#[derive(Debug, Clone)]
struct CanvasRasterState {
    fill: canvas_paint::CanvasPaint,
    stroke: canvas_paint::CanvasPaint,
    composite: canvas_image::Composite,
    smoothing: bool,
    global_alpha: f32,
    line_width: f32,
    line_dash: Arc<[f32]>,
    line_dash_offset: f32,
    line_cap: CanvasLineCap,
    line_join: CanvasLineJoin,
    miter_limit: f32,
    font_size: f32,
    text_align: CanvasTextAlign,
    text_baseline: CanvasTextBaseline,
    transform: CanvasTransform,
    clip: Option<Arc<[u64]>>,
    stack: Vec<CanvasSavedState>,
    path: CanvasPath,
}

impl Default for CanvasRasterState {
    fn default() -> Self {
        Self {
            fill: canvas_paint::CanvasPaint::Solid(Color::BLACK),
            stroke: canvas_paint::CanvasPaint::Solid(Color::BLACK),
            composite: canvas_image::Composite::SourceOver,
            smoothing: true,
            global_alpha: 1.0,
            line_width: 1.0,
            line_dash: Arc::from([]),
            line_dash_offset: 0.0,
            line_cap: CanvasLineCap::default(),
            line_join: CanvasLineJoin::default(),
            miter_limit: 10.0,
            font_size: 10.0,
            text_align: CanvasTextAlign::default(),
            text_baseline: CanvasTextBaseline::default(),
            transform: CanvasTransform::IDENTITY,
            clip: None,
            stack: Vec::new(),
            path: CanvasPath::default(),
        }
    }
}

impl CanvasRasterState {
    fn color(&self, color: Color) -> [u8; 4] {
        [
            color.red,
            color.green,
            color.blue,
            (f32::from(color.alpha) * self.global_alpha.clamp(0.0, 1.0)).round() as u8,
        ]
    }

    fn saved(&self) -> CanvasSavedState {
        CanvasSavedState {
            fill: self.fill.clone(),
            stroke: self.stroke.clone(),
            composite: self.composite,
            smoothing: self.smoothing,
            global_alpha: self.global_alpha,
            line_width: self.line_width,
            line_dash: self.line_dash.clone(),
            line_dash_offset: self.line_dash_offset,
            line_cap: self.line_cap,
            line_join: self.line_join,
            miter_limit: self.miter_limit,
            font_size: self.font_size,
            text_align: self.text_align,
            text_baseline: self.text_baseline,
            transform: self.transform,
            clip: self.clip.clone(),
        }
    }

    fn restore_saved(&mut self, saved: CanvasSavedState) {
        self.fill = saved.fill;
        self.stroke = saved.stroke;
        self.composite = saved.composite;
        self.smoothing = saved.smoothing;
        self.global_alpha = saved.global_alpha;
        self.line_width = saved.line_width;
        self.line_dash = saved.line_dash;
        self.line_dash_offset = saved.line_dash_offset;
        self.line_cap = saved.line_cap;
        self.line_join = saved.line_join;
        self.miter_limit = saved.miter_limit;
        self.font_size = saved.font_size;
        self.text_align = saved.text_align;
        self.text_baseline = saved.text_baseline;
        self.transform = saved.transform;
        self.clip = saved.clip;
    }
}

fn canvas_arg_f32(command: &CanvasCommand, index: usize) -> Result<f32, RenderError> {
    command
        .args
        .get(index)
        .and_then(Value::as_f64)
        .filter(|value| value.is_finite())
        .map(|value| value as f32)
        .filter(|value| value.is_finite())
        .ok_or_else(|| {
            RenderError::InvalidCanvas(format!(
                "canvas command {} argument {index} must be finite",
                command.op
            ))
        })
}

fn canvas_arg_string(command: &CanvasCommand, index: usize) -> Result<&str, RenderError> {
    command
        .args
        .get(index)
        .and_then(Value::as_str)
        .ok_or_else(|| {
            RenderError::InvalidCanvas(format!(
                "canvas command {} argument {index} must be a string",
                command.op
            ))
        })
}

fn parse_canvas_text_align(value: &str) -> Result<CanvasTextAlign, RenderError> {
    match value.trim() {
        "start" => Ok(CanvasTextAlign::Start),
        "end" => Ok(CanvasTextAlign::End),
        "left" => Ok(CanvasTextAlign::Left),
        "right" => Ok(CanvasTextAlign::Right),
        "center" => Ok(CanvasTextAlign::Center),
        _ => Err(RenderError::InvalidCanvas(format!(
            "unsupported textAlign value {value}"
        ))),
    }
}

fn parse_canvas_text_baseline(value: &str) -> Result<CanvasTextBaseline, RenderError> {
    match value.trim() {
        "alphabetic" => Ok(CanvasTextBaseline::Alphabetic),
        "top" => Ok(CanvasTextBaseline::Top),
        "hanging" => Ok(CanvasTextBaseline::Hanging),
        "middle" => Ok(CanvasTextBaseline::Middle),
        "ideographic" => Ok(CanvasTextBaseline::Ideographic),
        "bottom" => Ok(CanvasTextBaseline::Bottom),
        _ => Err(RenderError::InvalidCanvas(format!(
            "unsupported textBaseline value {value}"
        ))),
    }
}

fn parse_canvas_line_cap(value: &str) -> Result<CanvasLineCap, RenderError> {
    match value.trim() {
        "butt" => Ok(CanvasLineCap::Butt),
        "round" => Ok(CanvasLineCap::Round),
        "square" => Ok(CanvasLineCap::Square),
        _ => Err(RenderError::InvalidCanvas(format!(
            "unsupported lineCap value {value}"
        ))),
    }
}

fn parse_canvas_line_join(value: &str) -> Result<CanvasLineJoin, RenderError> {
    match value.trim() {
        "miter" => Ok(CanvasLineJoin::Miter),
        "round" => Ok(CanvasLineJoin::Round),
        "bevel" => Ok(CanvasLineJoin::Bevel),
        _ => Err(RenderError::InvalidCanvas(format!(
            "unsupported lineJoin value {value}"
        ))),
    }
}

fn parse_canvas_color(value: &str) -> Result<Color, RenderError> {
    let value = value.trim();
    let hex = value.strip_prefix('#');
    if let Some(hex) = hex {
        let expand = |digit: u8| digit * 17;
        let bytes = hex.as_bytes();
        let nibble = |byte: u8| -> Option<u8> {
            match byte {
                b'0'..=b'9' => Some(byte - b'0'),
                b'a'..=b'f' => Some(byte - b'a' + 10),
                b'A'..=b'F' => Some(byte - b'A' + 10),
                _ => None,
            }
        };
        let channels = match bytes.len() {
            3 => [
                expand(nibble(bytes[0]).ok_or_else(|| invalid_color(value))?),
                expand(nibble(bytes[1]).ok_or_else(|| invalid_color(value))?),
                expand(nibble(bytes[2]).ok_or_else(|| invalid_color(value))?),
                255,
            ],
            4 => [
                expand(nibble(bytes[0]).ok_or_else(|| invalid_color(value))?),
                expand(nibble(bytes[1]).ok_or_else(|| invalid_color(value))?),
                expand(nibble(bytes[2]).ok_or_else(|| invalid_color(value))?),
                expand(nibble(bytes[3]).ok_or_else(|| invalid_color(value))?),
            ],
            6 | 8 => {
                let mut parsed = [0u8; 4];
                for channel in 0..3 {
                    let hi = nibble(bytes[channel * 2]).ok_or_else(|| invalid_color(value))?;
                    let lo = nibble(bytes[channel * 2 + 1]).ok_or_else(|| invalid_color(value))?;
                    parsed[channel] = hi * 16 + lo;
                }
                parsed[3] = if bytes.len() == 8 {
                    nibble(bytes[6]).ok_or_else(|| invalid_color(value))? * 16
                        + nibble(bytes[7]).ok_or_else(|| invalid_color(value))?
                } else {
                    255
                };
                parsed
            }
            _ => return Err(invalid_color(value)),
        };
        return Ok(Color {
            red: channels[0],
            green: channels[1],
            blue: channels[2],
            alpha: channels[3],
        });
    }
    let lower = value.to_ascii_lowercase();
    let named = match lower.as_str() {
        "transparent" => Color::TRANSPARENT,
        "black" => Color {
            red: 0,
            green: 0,
            blue: 0,
            alpha: 255,
        },
        "white" => Color::WHITE,
        "red" => Color {
            red: 255,
            green: 0,
            blue: 0,
            alpha: 255,
        },
        "green" => Color {
            red: 0,
            green: 128,
            blue: 0,
            alpha: 255,
        },
        "blue" => Color {
            red: 0,
            green: 0,
            blue: 255,
            alpha: 255,
        },
        _ => return parse_canvas_function_color(value),
    };
    Ok(named)
}

fn invalid_color(value: &str) -> RenderError {
    RenderError::InvalidCanvas(format!("invalid canvas color {value}"))
}

fn parse_canvas_function_color(value: &str) -> Result<Color, RenderError> {
    let lower = value.to_ascii_lowercase();
    let (name, body) = lower
        .split_once('(')
        .and_then(|(name, body)| body.strip_suffix(')').map(|body| (name, body)))
        .ok_or_else(|| invalid_color(value))?;
    let values = body.split(',').map(str::trim).collect::<Vec<_>>();
    if name == "hsl" || name == "hsla" {
        if (name == "hsl" && values.len() != 3) || (name == "hsla" && values.len() != 4) {
            return Err(invalid_color(value));
        }
        let hue = values[0]
            .parse::<f32>()
            .ok()
            .filter(|value| value.is_finite())
            .ok_or_else(|| invalid_color(value))?
            .rem_euclid(360.0)
            / 360.0;
        let percentage = |raw: &str| {
            raw.strip_suffix('%')
                .and_then(|raw| raw.trim().parse::<f32>().ok())
                .filter(|value| value.is_finite())
                .map(|value| (value / 100.0).clamp(0.0, 1.0))
                .ok_or_else(|| invalid_color(value))
        };
        let saturation = percentage(values[1])?;
        let lightness = percentage(values[2])?;
        let chroma = (1.0 - (2.0 * lightness - 1.0).abs()) * saturation;
        let sector = hue * 6.0;
        let secondary = chroma * (1.0 - ((sector.rem_euclid(2.0)) - 1.0).abs());
        let (red, green, blue) = match sector.floor() as u32 {
            0 => (chroma, secondary, 0.0),
            1 => (secondary, chroma, 0.0),
            2 => (0.0, chroma, secondary),
            3 => (0.0, secondary, chroma),
            4 => (secondary, 0.0, chroma),
            _ => (chroma, 0.0, secondary),
        };
        let match_value = lightness - chroma / 2.0;
        let alpha = if name == "hsla" {
            values[3]
                .parse::<f32>()
                .ok()
                .filter(|value| value.is_finite())
                .map(|value| (value.clamp(0.0, 1.0) * 255.0).round() as u8)
                .ok_or_else(|| invalid_color(value))?
        } else {
            255
        };
        return Ok(Color {
            red: ((red + match_value) * 255.0).round() as u8,
            green: ((green + match_value) * 255.0).round() as u8,
            blue: ((blue + match_value) * 255.0).round() as u8,
            alpha,
        });
    }
    if name != "rgb" && name != "rgba" {
        return Err(invalid_color(value));
    }
    if values.len() != 3 && values.len() != 4 {
        return Err(invalid_color(value));
    }
    let parse_channel = |raw: &str| {
        raw.parse::<f32>()
            .ok()
            .filter(|value| value.is_finite())
            .map(|value| value.clamp(0.0, 255.0).round() as u8)
            .ok_or_else(|| invalid_color(value))
    };
    let alpha = if values.len() == 4 {
        values[3]
            .parse::<f32>()
            .ok()
            .filter(|value| value.is_finite())
            .map(|value| (value.clamp(0.0, 1.0) * 255.0).round() as u8)
            .ok_or_else(|| invalid_color(value))?
    } else {
        255
    };
    Ok(Color {
        red: parse_channel(values[0])?,
        green: parse_channel(values[1])?,
        blue: parse_channel(values[2])?,
        alpha,
    })
}

fn canvas_bounds(width: u32, height: u32) -> Result<(usize, usize), RenderError> {
    let (stride, bytes) = rgba_buffer_layout(width, height)?;
    let stride = usize::try_from(stride).map_err(|_| RenderError::PixelBufferOverflow)?;
    Ok((stride, bytes))
}

#[cfg(any(not(feature = "skia-backend"), test))]
fn draw_canvas_polygon(
    pixels: &mut [u8],
    width: u32,
    height: u32,
    points: &[CanvasPoint],
    paint: canvas_paint::Sample<'_>,
    state: &CanvasRasterState,
) {
    let inverse = match paint {
        canvas_paint::Sample::Solid(_) => CanvasTransform::IDENTITY,
        canvas_paint::Sample::Gradient(..) => {
            let Some(inverse) = state.transform.inverse() else {
                return;
            };
            inverse
        }
    };
    canvas_polygon_spans(width, height, points, |row, start, end| {
        let y = row / width as usize;
        for x in start..end {
            let index = row + x;
            if canvas_clip::allows(state.clip.as_deref(), index) {
                let color = match paint {
                    canvas_paint::Sample::Solid(color) => color,
                    canvas_paint::Sample::Gradient(..) => {
                        let p = inverse.apply(CanvasPoint {
                            x: x as f32 + 0.5,
                            y: y as f32 + 0.5,
                        });
                        paint.at(f64::from(p.x), f64::from(p.y))
                    }
                };
                canvas_image::blend_pixel(
                    &mut pixels[index * 4..index * 4 + 4],
                    color,
                    state.composite,
                );
            }
        }
    });
}

#[cfg(any(not(feature = "skia-backend"), test))]
fn clear_canvas_polygon(
    pixels: &mut [u8],
    width: u32,
    height: u32,
    points: &[CanvasPoint],
    clip: Option<&[u64]>,
) {
    canvas_polygon_spans(width, height, points, |row, start, end| {
        if clip.is_none() {
            pixels[(row + start) * 4..(row + end) * 4].fill(0);
            return;
        }
        for x in start..end {
            let index = row + x;
            if canvas_clip::allows(clip, index) {
                pixels[index * 4..index * 4 + 4].fill(0);
            }
        }
    });
}

#[cfg(any(not(feature = "skia-backend"), test))]
fn canvas_polygon_spans(
    width: u32,
    height: u32,
    points: &[CanvasPoint],
    mut span: impl FnMut(usize, usize, usize),
) {
    if points.len() < 3 {
        return;
    }
    let [mut left, mut top, mut right, mut bottom] = [
        f32::INFINITY,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::NEG_INFINITY,
    ];
    for point in points {
        left = left.min(point.x);
        top = top.min(point.y);
        right = right.max(point.x);
        bottom = bottom.max(point.y);
    }
    let start_x = left.floor().clamp(0., width as f32) as usize;
    let end_x = right.ceil().clamp(0., width as f32) as usize;
    let start_y = top.floor().clamp(0., height as f32) as usize;
    let end_y = bottom.ceil().clamp(0., height as f32) as usize;
    if start_x >= end_x || start_y >= end_y {
        return;
    }

    // Even-odd fill evaluates each intersecting edge once per scanline,
    // instead of repeating the same crossing test for every pixel.
    let mut crossings = Vec::with_capacity(points.len());
    let pixel_boundary = |x: f32| ((f64::from(x) - 0.5).ceil() as usize).clamp(start_x, end_x);
    for y in start_y..end_y {
        crossings.clear();
        let py = y as f32 + 0.5;
        let mut b = points.last().unwrap();
        for a in points {
            if (a.y > py) != (b.y > py) {
                let crossing = (b.x - a.x) * (py - a.y) / (b.y - a.y) + a.x;
                if !crossing.is_nan() {
                    crossings.push(crossing);
                }
            }
            b = a;
        }
        crossings.sort_unstable_by(f32::total_cmp);
        let row = y * width as usize;
        let pairs = crossings.rchunks_exact(2);
        if let Some(&first) = pairs.remainder().first() {
            span(row, start_x, pixel_boundary(first));
        }
        for pair in pairs {
            let start = pixel_boundary(pair[0]);
            let end = pixel_boundary(pair[1]);
            if start < end {
                span(row, start, end);
            }
        }
    }
}

#[cfg(any(not(feature = "skia-backend"), test))]
fn canvas_text(
    pixels: &mut [u8],
    width: u32,
    height: u32,
    state: &CanvasRasterState,
    text: &str,
    origin: CanvasPoint,
    paint: canvas_paint::Sample<'_>,
) {
    // Keep the headless renderer deterministic when no platform font manager
    // exists. Native Skia hosts replace this with actual glyph rasterization.
    let scale = (state.font_size / 8.0).clamp(1.0, 8.0).round();
    let advance = 6.0 * scale;
    let max_columns = text
        .split('\n')
        .map(|line| line.chars().count())
        .max()
        .unwrap_or(0) as f32;
    let text_width = max_columns * advance;
    let x_origin = match state.text_align {
        CanvasTextAlign::End | CanvasTextAlign::Right => origin.x - text_width,
        CanvasTextAlign::Center => origin.x - text_width * 0.5,
        CanvasTextAlign::Start | CanvasTextAlign::Left => origin.x,
    };
    let glyph_height = 7.0 * scale;
    let line_height = 8.0 * scale;
    let y_origin = match state.text_baseline {
        CanvasTextBaseline::Top => origin.y,
        CanvasTextBaseline::Hanging => origin.y - glyph_height * 0.2,
        CanvasTextBaseline::Middle => origin.y - glyph_height * 0.5,
        CanvasTextBaseline::Ideographic => origin.y - glyph_height * 0.9,
        CanvasTextBaseline::Bottom => origin.y - glyph_height,
        CanvasTextBaseline::Alphabetic => origin.y - glyph_height,
    };
    let mut x = x_origin;
    let mut y = y_origin;
    for character in text.chars() {
        if character == '\n' {
            x = x_origin;
            y += line_height;
            continue;
        }
        let glyph = fallback_glyph(character);
        for (row, bits) in glyph.iter().enumerate() {
            for column in 0..5 {
                if bits & (1 << (4 - column)) != 0 {
                    let rect = [
                        CanvasPoint {
                            x: x + column as f32 * scale,
                            y: y + row as f32 * scale,
                        },
                        CanvasPoint {
                            x: x + (column as f32 + 1.0) * scale,
                            y: y + row as f32 * scale,
                        },
                        CanvasPoint {
                            x: x + (column as f32 + 1.0) * scale,
                            y: y + (row as f32 + 1.0) * scale,
                        },
                        CanvasPoint {
                            x: x + column as f32 * scale,
                            y: y + (row as f32 + 1.0) * scale,
                        },
                    ];
                    draw_canvas_polygon(pixels, width, height, &rect, paint, state);
                }
            }
        }
        x += advance;
    }
}

#[cfg(test)]
#[cfg(test)]
#[path = "canvas_work_probes.rs"]
mod canvas_work_probes;

// Preflight and software execution share all path/state steps.
