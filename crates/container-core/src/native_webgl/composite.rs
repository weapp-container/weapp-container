use super::{check, rgba_len, rgba_texture, Surface};
use glow::{Context, HasContext};

const VERTEX: &str = r#"#version 410 core
void main() {
    vec2 p = vec2((gl_VertexID << 1) & 2, gl_VertexID & 2);
    gl_Position = vec4(p * 2.0 - 1.0, 0.0, 1.0);
}"#;

// 输出的 GL 第零行就是页面顶行；只翻转源画布，背景和诊断读回均无需倒序。
const FRAGMENT: &str = r#"#version 410 core
uniform sampler2D page;
uniform sampler2D canvas;
uniform vec4 rect;
uniform vec2 radius;
uniform bool premultiplied;
out vec4 color;

vec4 premulAt(ivec2 texel) {
    vec4 c = texelFetch(canvas, texel, 0);
    return vec4(c.rgb * c.a, c.a);
}

// Straight-alpha colours must be weighted before filtering. Otherwise the
// invisible RGB of a transparent neighbour bleeds into the scaled page.
vec4 canvasColor(vec2 uv) {
    if (premultiplied) return textureLod(canvas, uv, 0.0);
    ivec2 size = textureSize(canvas, 0);
    if (rect.zw == vec2(size) && rect.xy == floor(rect.xy)) {
        return premulAt(ivec2(uv * vec2(size)));
    }
    ivec2 last = size - 1;
    vec2 p = clamp(uv * vec2(size) - 0.5, vec2(0), vec2(last));
    ivec2 lo = ivec2(p);
    ivec2 hi = min(lo + 1, last);
    vec2 f = fract(p);
    return mix(mix(premulAt(lo), premulAt(ivec2(hi.x, lo.y)), f.x),
               mix(premulAt(ivec2(lo.x, hi.y)), premulAt(hi), f.x), f.y);
}

void main() {
    color = texelFetch(page, ivec2(gl_FragCoord.xy), 0);
    vec2 pos = gl_FragCoord.xy - rect.xy;
    vec2 uv = pos / rect.zw;
    if (all(greaterThanEqual(uv, vec2(0))) && all(lessThan(uv, vec2(1)))) {
        vec4 src = canvasColor(vec2(uv.x, 1.0 - uv.y));
        vec2 edge = min(pos, rect.zw - pos);
        if (all(lessThan(edge, radius))) {
            // Divide by the ellipse gradient to measure edge distance in pixels.
            vec2 p = (radius - edge) / radius;
            float d = (dot(p, p) - 1.0) / (2.0 * length(p / radius));
            src *= clamp(0.5 - d, 0.0, 1.0);
        }
        color = src + color * (1.0 - src.a);
    }
}"#;

// 与 Surface 同寿命，所有持久对象由不共享的 CGL 上下文统一释放。
pub(super) struct Composite {
    vao: glow::VertexArray,
    framebuffer: glow::Framebuffer,
    output: glow::Texture,
    background: glow::Texture,
    program: glow::Program,
    rect: glow::UniformLocation,
    radius: glow::UniformLocation,
    premultiplied: glow::UniformLocation,
    size: (i32, i32),
    revision: Option<u64>,
    ready: bool,
}

impl Composite {
    pub(super) fn new(gl: &Context) -> Result<Self, String> {
        unsafe {
            let program = gl.create_program()?;
            let result = (|| {
                for (kind, source) in [
                    (glow::VERTEX_SHADER, VERTEX),
                    (glow::FRAGMENT_SHADER, FRAGMENT),
                ] {
                    let shader = gl.create_shader(kind)?;
                    gl.shader_source(shader, source);
                    gl.compile_shader(shader);
                    if !gl.get_shader_compile_status(shader) {
                        let log = gl.get_shader_info_log(shader);
                        gl.delete_shader(shader);
                        return Err(format!("Page shader compilation failed: {log}"));
                    }
                    gl.attach_shader(program, shader);
                    gl.delete_shader(shader);
                }
                gl.link_program(program);
                if !gl.get_program_link_status(program) {
                    return Err(format!(
                        "Page program link failed: {}",
                        gl.get_program_info_log(program)
                    ));
                }
                let uniform = |name: &str| {
                    gl.get_uniform_location(program, name)
                        .ok_or_else(|| format!("Missing page uniform: {name}"))
                };
                let canvas = uniform("canvas")?;
                let rect = uniform("rect")?;
                let radius = uniform("radius")?;
                let premultiplied = uniform("premultiplied")?;
                gl.use_program(Some(program));
                // page 使用默认纹理单元 0。
                gl.uniform_1_i32(Some(&canvas), 1);
                check(gl)?;
                Ok(Self {
                    vao: gl.create_vertex_array()?,
                    framebuffer: gl.create_framebuffer()?,
                    output: gl.create_texture()?,
                    background: gl.create_texture()?,
                    program,
                    rect,
                    radius,
                    premultiplied,
                    size: (0, 0),
                    revision: None,
                    ready: false,
                })
            })();
            if result.is_err() {
                gl.delete_program(program);
            }
            result
        }
    }

    fn prepare(
        &mut self,
        gl: &Context,
        size: (i32, i32),
        pixels: &[u8],
        revision: u64,
    ) -> Result<(), String> {
        let (width, height) = size;
        unsafe {
            gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, Some(self.framebuffer));
            gl.active_texture(glow::TEXTURE0);
            if self.size != size {
                self.size = (0, 0);
                self.revision = None;
                rgba_texture(gl, self.output, width, height, None);
                gl.framebuffer_texture_2d(
                    glow::DRAW_FRAMEBUFFER,
                    glow::COLOR_ATTACHMENT0,
                    glow::TEXTURE_2D,
                    Some(self.output),
                    0,
                );
                check(gl)?;
                let status = gl.check_framebuffer_status(glow::DRAW_FRAMEBUFFER);
                if status != glow::FRAMEBUFFER_COMPLETE {
                    return Err(format!("Incomplete page framebuffer 0x{status:04x}"));
                }
                self.size = size;
            }
            if self.revision != Some(revision) {
                self.revision = None;
                rgba_texture(gl, self.background, width, height, Some(pixels));
                check(gl)?;
                self.revision = Some(revision);
            } else {
                gl.bind_texture(glow::TEXTURE_2D, Some(self.background));
            }
        }
        Ok(())
    }
}

impl Surface {
    pub(in super::super) fn compose(
        &mut self,
        page_width: u32,
        page_height: u32,
        background: &[u8],
        revision: u64,
        rect: [f32; 6],
        premultiplied: bool,
    ) -> Result<(), String> {
        self.context.require_current()?;
        if let Some(page) = &mut self.composite {
            page.ready = false;
        }
        let [x, y, w, h, rx, ry] = rect;
        if self.size.0 == 0
            || !rect.into_iter().all(f32::is_finite)
            || w <= 0.0
            || h <= 0.0
            || rx < 0.0
            || ry < 0.0
        {
            return Err("Invalid canvas extent for page composition".into());
        }
        self.resolve_canvas()?;
        let gl = &self.gl;
        let limit = unsafe { gl.get_parameter_i32(glow::MAX_TEXTURE_SIZE) } as u32;
        if !(1..=limit).contains(&page_width) || !(1..=limit).contains(&page_height) {
            return Err("Invalid page texture dimensions".into());
        }
        let size = (page_width as i32, page_height as i32);
        if background.len() != rgba_len(size.0, size.1)? {
            return Err("Invalid page background byte length".into());
        }
        unsafe {
            let mut viewport = [0; 4];
            let mut mask = [0; 4];
            gl.get_parameter_i32_slice(glow::VIEWPORT, &mut viewport);
            gl.get_parameter_i32_slice(glow::COLOR_WRITEMASK, &mut mask);
            let program = gl.get_parameter_program(glow::CURRENT_PROGRAM);
            let active = gl.get_parameter_i32(glow::ACTIVE_TEXTURE) as u32;
            let textures = [glow::TEXTURE0, glow::TEXTURE1].map(|unit| {
                gl.active_texture(unit);
                (unit, gl.get_parameter_texture(glow::TEXTURE_BINDING_2D))
            });
            let caps = [
                glow::SCISSOR_TEST,
                glow::BLEND,
                glow::CULL_FACE,
                glow::DEPTH_TEST,
                glow::STENCIL_TEST,
                glow::DITHER,
            ]
            .map(|cap| (cap, gl.is_enabled(cap)));
            let result = (|| {
                if self.composite.is_none() {
                    self.composite = Some(Composite::new(gl)?);
                }
                let page = self.composite.as_mut().unwrap();
                page.prepare(gl, size, background, revision)?;
                gl.active_texture(glow::TEXTURE1);
                gl.bind_texture(glow::TEXTURE_2D, Some(self.color));
                gl.bind_vertex_array(Some(page.vao));
                gl.use_program(Some(page.program));
                gl.uniform_4_f32(Some(&page.rect), x, y, w, h);
                gl.uniform_2_f32(Some(&page.radius), rx, ry);
                gl.uniform_1_i32(Some(&page.premultiplied), i32::from(premultiplied));
                for (cap, _) in caps {
                    gl.disable(cap);
                }
                gl.color_mask(true, true, true, true);
                gl.viewport(0, 0, size.0, size.1);
                check(gl)?;
                gl.draw_arrays(glow::TRIANGLES, 0, 3);
                check(gl)
            })();
            // 不能在恢复前传播错误。已被 WebGL 删除的活动程序在切换时才真正销毁。
            gl.use_program(program.filter(|&p| gl.is_program(p)));
            gl.bind_vertex_array(Some(self.vao));
            gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, Some(self.framebuffer));
            for (unit, texture) in textures {
                gl.active_texture(unit);
                gl.bind_texture(glow::TEXTURE_2D, texture);
            }
            gl.active_texture(active);
            for (cap, enabled) in caps {
                if enabled {
                    gl.enable(cap);
                }
            }
            let [r, g, b, a] = mask.map(|value| value != 0);
            gl.color_mask(r, g, b, a);
            let [x, y, w, h] = viewport;
            gl.viewport(x, y, w, h);
            result.and(check(gl))?;
            self.composite.as_mut().unwrap().ready = true;
            Ok(())
        }
    }

    pub(in super::super) fn read_composite(&self) -> Result<Vec<u8>, String> {
        self.context.require_current()?;
        let page = self
            .composite
            .as_ref()
            .filter(|page| page.ready)
            .ok_or("No composited page available")?;
        unsafe {
            self.gl
                .bind_framebuffer(glow::READ_FRAMEBUFFER, Some(page.framebuffer));
            let pixels = self.read_rgba(page.size.0, page.size.1);
            self.gl
                .bind_framebuffer(glow::READ_FRAMEBUFFER, Some(self.framebuffer));
            check(&self.gl)?;
            pixels
        }
    }
}
