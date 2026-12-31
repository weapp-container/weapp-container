//! Replay complete, validated packets on the surface's current context, VAO and FBO.

#[path = "targets.rs"]
mod targets;

use super::{Clear, Draw};
use glow::{Context, HasContext};
use std::cell::Cell;
use std::collections::hash_map::{Entry, HashMap};

use super::binary::{ProgramLayout, ProgramSchema};
use super::packet::{desktop, name, slice_max_index, BufferRef, ResourceLookup, Texture};
use serde_json::{json, Value};
use std::collections::BTreeMap;

const MAX_PROGRAMS: usize = 32;
const MAX_BUFFERS: usize = 1024;
const MAX_TEXTURES: usize = 256;

struct Program {
    handle: glow::Program,
    bindings: Vec<(String, u32)>,
    uniforms: Vec<(String, u32, usize, glow::UniformLocation)>,
}

fn shader(gl: &Context, vertex: bool, source: &str) -> Result<glow::Shader, String> {
    let extended = std::env::var_os("WEAPP_CONTAINER_WEBGL_HIGH_BUDGET").as_deref()
        == Some(std::ffi::OsStr::new("1"));
    let translated = desktop(source, vertex, extended)?;
    unsafe {
        let shader = gl.create_shader(if vertex {
            glow::VERTEX_SHADER
        } else {
            glow::FRAGMENT_SHADER
        })?;
        gl.shader_source(shader, &translated);
        gl.compile_shader(shader);
        if !gl.get_shader_compile_status(shader) {
            let log = gl.get_shader_info_log(shader);
            gl.delete_shader(shader);
            return Err(log);
        }
        Ok(shader)
    }
}

pub(super) fn compile(gl: &Context, vertex: bool, source: &str) -> Result<Value, String> {
    let handle = shader(gl, vertex, source)?;
    unsafe { gl.delete_shader(handle) };
    Ok(json!({"ok":true}))
}

fn glsl(kind: u32) -> Result<&'static str, String> {
    Ok(match kind {
        glow::FLOAT => "float",
        glow::FLOAT_VEC2 => "vec2",
        glow::FLOAT_VEC3 => "vec3",
        glow::FLOAT_VEC4 => "vec4",
        glow::FLOAT_MAT2 => "mat2",
        glow::FLOAT_MAT3 => "mat3",
        glow::FLOAT_MAT4 => "mat4",
        glow::INT => "int",
        glow::BOOL => "bool",
        glow::SAMPLER_2D => "sampler2D",
        _ => return Err("unsupported native shader type".into()),
    })
}

impl Program {
    fn build(
        gl: &Context,
        handle: glow::Program,
        vertex: &str,
        fragment: &str,
        bindings: BTreeMap<String, u32>,
    ) -> Result<(Self, Value), String> {
        unsafe {
            for (is_vertex, source) in [(true, vertex), (false, fragment)] {
                let sh = shader(gl, is_vertex, source)?;
                gl.attach_shader(handle, sh);
                gl.delete_shader(sh);
            }
            for (key, slot) in bindings {
                if slot >= 16 || !name(&key) {
                    return Err("invalid attribute binding".into());
                }
                gl.bind_attrib_location(handle, slot, &key);
            }
            gl.link_program(handle);
            if !gl.get_program_link_status(handle) {
                return Err(gl.get_program_info_log(handle));
            }
            let mut attributes = Vec::new();
            let mut slots = Vec::new();
            for i in 0..gl.get_active_attributes(handle) {
                let a = gl
                    .get_active_attribute(handle, i)
                    .ok_or("missing attribute")?;
                // Some drivers include the read-only instance built-in in reflection.
                if a.name == "gl_InstanceID" {
                    continue;
                }
                let loc = gl
                    .get_attrib_location(handle, &a.name)
                    .ok_or("inactive attribute")?;
                if loc >= 16
                    || a.size != 1
                    || !name(&a.name)
                    || !matches!(
                        a.atype,
                        glow::FLOAT | glow::FLOAT_VEC2 | glow::FLOAT_VEC3 | glow::FLOAT_VEC4
                    )
                {
                    return Err("invalid vertex input".into());
                }
                attributes.push(json!({"name":a.name,"type":glsl(a.atype)?,"location":loc}));
                slots.push((a.name, loc));
            }
            let mut uniforms = Vec::new();
            let mut metadata = Vec::new();
            for i in 0..gl.get_active_uniforms(handle) {
                let u = gl.get_active_uniform(handle, i).ok_or("missing uniform")?;
                let key = u.name.strip_suffix("[0]").unwrap_or(&u.name);
                if !name(key)
                    || !(1..=128).contains(&u.size)
                    || u.size > 1 && matches!(u.utype, glow::INT | glow::BOOL)
                    || u.utype == glow::SAMPLER_2D && u.size as u32 > super::MAX_TEXTURE_UNITS
                {
                    return Err("unsupported uniform layout".into());
                }
                let loc = gl
                    .get_uniform_location(handle, &u.name)
                    .ok_or("uniform location")?;
                metadata.push(json!({"name":key,"type":glsl(u.utype)?,"size":u.size}));
                uniforms.push((key.to_owned(), u.utype, u.size as usize, loc));
            }
            check(gl, "link")?;
            Ok((
                Self {
                    handle,
                    bindings: slots,
                    uniforms,
                },
                json!({"ok":true,"attributes":attributes,"uniforms":metadata}),
            ))
        }
    }

    fn bind(&self, gl: &Context, draw: &Draw) -> Result<(), String> {
        if !self
            .bindings
            .iter()
            .map(|(s, i)| (s, *i))
            .eq(draw.attributes.iter().map(|a| (&a.name, a.location)))
        {
            return Err("attribute binding mismatch".into());
        }
        unsafe {
            gl.use_program(Some(self.handle));
            for (key, kind, count, loc) in &self.uniforms {
                let u = draw
                    .uniforms
                    .iter()
                    .find(|u| &u.name == key)
                    .ok_or("missing uniform")?;
                if glsl(*kind)? != u.kind {
                    return Err("uniform type mismatch".into());
                }
                let l = Some(loc);
                let v = &u.data;
                match *kind {
                    glow::FLOAT if v.len() == *count => gl.uniform_1_f32_slice(l, v),
                    glow::FLOAT_VEC2 if v.len() == 2 * count => gl.uniform_2_f32_slice(l, v),
                    glow::FLOAT_VEC3 if v.len() == 3 * count => gl.uniform_3_f32_slice(l, v),
                    glow::FLOAT_VEC4 if v.len() == 4 * count => gl.uniform_4_f32_slice(l, v),
                    glow::FLOAT_MAT2 if v.len() == 4 * count => {
                        gl.uniform_matrix_2_f32_slice(l, false, v)
                    }
                    glow::FLOAT_MAT3 if v.len() == 9 * count => {
                        gl.uniform_matrix_3_f32_slice(l, false, v)
                    }
                    glow::FLOAT_MAT4 if v.len() == 16 * count => {
                        gl.uniform_matrix_4_f32_slice(l, false, v)
                    }
                    glow::INT | glow::BOOL if v.len() == 1 => gl.uniform_1_i32(l, v[0] as i32),
                    glow::SAMPLER_2D if v.len() == 1 && *count == 1 => {
                        gl.uniform_1_i32(l, u.unit as i32)
                    }
                    glow::SAMPLER_2D if v.len() == *count => {
                        let mut units = [0; super::MAX_TEXTURE_UNITS as usize];
                        for (unit, value) in units.iter_mut().zip(v) {
                            *unit = *value as i32;
                        }
                        gl.uniform_1_i32_slice(l, &units[..*count]);
                    }
                    _ => return Err("uniform length mismatch".into()),
                }
            }
        }
        Ok(())
    }
}

struct NativeBuffer {
    handle: glow::Buffer,
    version: u64,
    byte_len: usize,
    index_bytes: Option<Vec<u8>>,
    // Cache only the most recent validated (type, offset, count) for these bytes.
    max_index: Cell<Option<(u32, usize, usize, usize)>>,
}

struct NativeTexture {
    handle: glow::Texture,
    alloc_version: u64,
    data_version: u64,
    width: i32,
    height: i32,
    is_float: bool,
}

#[derive(Default)]
struct SeenBuffers {
    ids: [u32; 18],
    len: usize,
}

impl SeenBuffers {
    fn insert(&mut self, id: u32) -> bool {
        if self.ids[..self.len].contains(&id) {
            return false;
        }
        if self.len < self.ids.len() {
            self.ids[self.len] = id;
            self.len += 1;
        }
        true
    }
}

#[derive(Default)]
pub(super) struct PipelineStats {
    pub vbo_uploads: u64,
    pub vbo_reuses: u64,
    pub tex_uploads: u64,
    pub tex_sub_uploads: u64,
    pub tex_reuses: u64,
}

#[derive(Default)]
pub(super) struct Pipeline {
    programs: HashMap<u32, Program>,
    next: u32,
    buffers: HashMap<u32, NativeBuffer>,
    textures: HashMap<u32, NativeTexture>,
    targets: targets::Targets,
    enabled: Vec<u32>,
    pub(super) stats: PipelineStats,
}

impl ProgramSchema for Pipeline {
    fn schema(&self, program: u32) -> Option<ProgramLayout> {
        let prog = self.programs.get(&program)?;
        let uniforms = prog
            .uniforms
            .iter()
            .map(|(name, kind, _, _)| Ok((name.clone(), glsl(*kind)?)))
            .collect::<Result<Vec<_>, String>>()
            .ok()?;
        Some((prog.bindings.clone(), uniforms))
    }
}

impl ResourceLookup for Pipeline {
    fn buffer_len(&self, id: u32, version: u64) -> Option<usize> {
        self.buffers
            .get(&id)
            .filter(|b| b.version == version)
            .map(|b| b.byte_len)
    }

    fn max_index(
        &self,
        id: u32,
        version: u64,
        kind: u32,
        offset: usize,
        count: usize,
    ) -> Option<usize> {
        let buffer = self.buffers.get(&id).filter(|b| b.version == version)?;
        if let Some((ty, start, len, max)) = buffer.max_index.get() {
            if (ty, start, len) == (kind, offset, count) {
                return Some(max);
            }
        }
        let max = slice_max_index(buffer.index_bytes.as_deref()?, kind, offset, count)?;
        buffer.max_index.set(Some((kind, offset, count, max)));
        Some(max)
    }

    fn texture_ready(&self, t: &Texture) -> bool {
        self.textures.get(&t.id).is_some_and(|tex| {
            tex.alloc_version == t.alloc_version
                && tex.data_version == t.data_version
                && tex.width == t.width
                && tex.height == t.height
                && tex.is_float == t.float
        })
    }
}

impl Pipeline {
    pub(super) fn new() -> Self {
        Self::default()
    }

    pub(super) fn link(
        &mut self,
        gl: &Context,
        vertex: &str,
        fragment: &str,
        bindings: BTreeMap<String, u32>,
    ) -> Result<Value, String> {
        if self.programs.len() >= MAX_PROGRAMS {
            return Err("too many live native programs".into());
        }
        let id = self.next.checked_add(1).ok_or("program id overflow")?;
        let handle = unsafe { gl.create_program()? };
        match Program::build(gl, handle, vertex, fragment, bindings) {
            Ok((program, mut metadata)) => {
                metadata["id"] = json!(id);
                self.programs.insert(id, program);
                self.next = id;
                Ok(metadata)
            }
            Err(e) => {
                unsafe { gl.delete_program(handle) };
                Err(e)
            }
        }
    }
    pub(super) fn delete(&mut self, gl: &Context, id: u32) {
        if let Some(program) = self.programs.remove(&id) {
            unsafe { gl.delete_program(program.handle) }
        }
    }

    pub(super) fn delete_buffer(&mut self, gl: &Context, id: u32) {
        if let Some(buffer) = self.buffers.remove(&id) {
            unsafe { gl.delete_buffer(buffer.handle) }
        }
    }

    pub(super) fn delete_texture(&mut self, gl: &Context, id: u32) {
        self.targets.detach(gl, |color, _| color == id);
        if let Some(texture) = self.textures.remove(&id) {
            unsafe { gl.delete_texture(texture.handle) }
        }
    }

    fn bind_buffer(
        &mut self,
        gl: &Context,
        target: u32,
        buf_ref: &BufferRef,
        buffers: &[&[u8]],
        seen: &mut SeenBuffers,
        is_index: bool,
    ) -> Result<(), String> {
        let first_in_draw = seen.insert(buf_ref.id);
        unsafe {
            if let Some(slot) = buf_ref.upload {
                let bytes = buffers.get(slot).ok_or("missing WebGL buffer")?;
                let count = self.buffers.len();
                let buffer = match self.buffers.entry(buf_ref.id) {
                    Entry::Occupied(e) => e.into_mut(),
                    Entry::Vacant(e) => {
                        if count >= MAX_BUFFERS {
                            return Err("too many live native buffers".into());
                        }
                        e.insert(NativeBuffer {
                            handle: gl.create_buffer()?,
                            version: 0,
                            byte_len: 0,
                            index_bytes: None,
                            max_index: Cell::new(None),
                        })
                    }
                };
                gl.bind_buffer(target, Some(buffer.handle));
                if buffer.version != buf_ref.version {
                    if buffer.version != 0 {
                        // 对逐帧更新的动态 VBO 使用 STREAM_DRAW 孤立重分配，避免驱动等待上一帧 GPU 读取完成产生尖峰停顿。
                        gl.buffer_data_u8_slice(target, bytes, glow::STREAM_DRAW);
                    } else {
                        gl.buffer_data_u8_slice(target, bytes, glow::STATIC_DRAW);
                    }
                    if let Err(err) = check(gl, "buffer upload") {
                        buffer.version = 0;
                        buffer.byte_len = 0;
                        buffer.index_bytes = None;
                        buffer.max_index.set(None);
                        return Err(err);
                    }
                    buffer.version = buf_ref.version;
                    buffer.byte_len = bytes.len();
                    buffer.index_bytes = None;
                    buffer.max_index.set(None);
                    self.stats.vbo_uploads += 1;
                } else if first_in_draw {
                    self.stats.vbo_reuses += 1;
                }
                if is_index && buffer.index_bytes.is_none() {
                    buffer.index_bytes = Some(bytes.to_vec());
                }
            } else {
                let buffer = self
                    .buffers
                    .get(&buf_ref.id)
                    .filter(|b| b.version == buf_ref.version)
                    .ok_or("missing cached WebGL buffer")?;
                gl.bind_buffer(target, Some(buffer.handle));
                if first_in_draw {
                    self.stats.vbo_reuses += 1;
                }
            }
        }
        Ok(())
    }

    fn bind_buffers(&mut self, gl: &Context, draw: &Draw, buffers: &[&[u8]]) -> Result<(), String> {
        let mut seen = SeenBuffers::default();
        unsafe {
            for location in self.enabled.drain(..) {
                gl.disable_vertex_attrib_array(location);
            }
            for attr in &draw.attributes {
                let location = attr.location;
                if let Some(buf_ref) = &attr.buffer {
                    self.bind_buffer(gl, glow::ARRAY_BUFFER, buf_ref, buffers, &mut seen, false)?;
                    gl.vertex_attrib_pointer_f32(
                        location,
                        attr.size,
                        attr.kind,
                        attr.normalized,
                        attr.stride,
                        attr.offset,
                    );
                    gl.vertex_attrib_divisor(location, attr.divisor);
                    gl.enable_vertex_attrib_array(location);
                    self.enabled.push(location);
                } else {
                    let [x, y, z, w] = attr.value;
                    gl.vertex_attrib_4_f32(location, x, y, z, w);
                }
            }
            if let Some(indices) = &draw.indices {
                self.bind_buffer(
                    gl,
                    glow::ELEMENT_ARRAY_BUFFER,
                    &indices.buffer,
                    buffers,
                    &mut seen,
                    true,
                )?;
            }
        }
        Ok(())
    }

    fn bind_textures(
        &mut self,
        gl: &Context,
        textures: &[Texture],
        buffers: &[&[u8]],
    ) -> Result<(), String> {
        unsafe {
            for t in textures {
                let count = self.textures.len();
                let tex = match self.textures.entry(t.id) {
                    Entry::Occupied(e) => e.into_mut(),
                    Entry::Vacant(e) => {
                        if count >= MAX_TEXTURES {
                            return Err("too many live native textures".into());
                        }
                        e.insert(NativeTexture {
                            handle: gl.create_texture()?,
                            alloc_version: 0,
                            data_version: 0,
                            width: 0,
                            height: 0,
                            is_float: false,
                        })
                    }
                };
                gl.active_texture(glow::TEXTURE0 + t.unit);
                gl.bind_texture(glow::TEXTURE_2D, Some(tex.handle));
                for (key, value) in [
                    (glow::TEXTURE_MIN_FILTER, t.min),
                    (glow::TEXTURE_MAG_FILTER, t.mag),
                    (glow::TEXTURE_WRAP_S, t.wrap_s),
                    (glow::TEXTURE_WRAP_T, t.wrap_t),
                ] {
                    gl.tex_parameter_i32(glow::TEXTURE_2D, key, value as i32);
                }
                if let Some(slot) = t.upload {
                    let pixels = *buffers.get(slot).ok_or("missing WebGL texture")?;
                    let bpp = if t.float { 16usize } else { 4usize };
                    if t.width <= 0
                        || t.height <= 0
                        || pixels.len() != t.width as usize * t.height as usize * bpp
                    {
                        return Err("invalid WebGL texture extent".into());
                    }
                    let (internal, pixel_type) = if t.float {
                        (glow::RGBA32F as i32, glow::FLOAT)
                    } else {
                        (glow::RGBA8 as i32, glow::UNSIGNED_BYTE)
                    };
                    if tex.alloc_version != 0
                        && tex.alloc_version == t.alloc_version
                        && tex.width == t.width
                        && tex.height == t.height
                        && tex.is_float == t.float
                    {
                        gl.tex_sub_image_2d(
                            glow::TEXTURE_2D,
                            0,
                            0,
                            0,
                            t.width,
                            t.height,
                            glow::RGBA,
                            pixel_type,
                            glow::PixelUnpackData::Slice(Some(pixels)),
                        );
                        if let Err(err) = check(gl, "texture sub-upload") {
                            tex.alloc_version = 0;
                            tex.data_version = 0;
                            tex.width = 0;
                            tex.height = 0;
                            return Err(err);
                        }
                        tex.data_version = t.data_version;
                        self.stats.tex_sub_uploads += 1;
                    } else {
                        gl.tex_image_2d(
                            glow::TEXTURE_2D,
                            0,
                            internal,
                            t.width,
                            t.height,
                            0,
                            glow::RGBA,
                            pixel_type,
                            glow::PixelUnpackData::Slice(Some(pixels)),
                        );
                        if let Err(err) = check(gl, "texture upload") {
                            tex.alloc_version = 0;
                            tex.data_version = 0;
                            tex.width = 0;
                            tex.height = 0;
                            return Err(err);
                        }
                        tex.alloc_version = t.alloc_version;
                        tex.data_version = t.data_version;
                        tex.width = t.width;
                        tex.height = t.height;
                        tex.is_float = t.float;
                        self.stats.tex_uploads += 1;
                    }
                } else {
                    self.stats.tex_reuses += 1;
                }
            }
        }
        Ok(())
    }

    pub(super) fn draw(
        &mut self,
        gl: &Context,
        draw: &Draw,
        buffers: &[&[u8]],
    ) -> Result<(), String> {
        self.programs
            .get(&draw.program)
            .ok_or("unknown native program")?
            .bind(gl, draw)?;
        self.bind_buffers(gl, draw, buffers)?;
        self.bind_textures(gl, &draw.textures, buffers)?;
        masks(gl, draw.color_mask, draw.depth_mask, draw.scissor);
        unsafe {
            let [x, y, w, h] = draw.viewport;
            gl.viewport(x, y, w, h);
            gl.depth_range_f64(draw.depth_range[0], draw.depth_range[1]);
            gl.enable(glow::PROGRAM_POINT_SIZE);
            gl.front_face(draw.front_face);
            if let Some(face) = draw.cull_face {
                gl.enable(glow::CULL_FACE);
                gl.cull_face(face);
            } else {
                gl.disable(glow::CULL_FACE);
            }
            if let Some(func) = draw.depth_func {
                gl.enable(glow::DEPTH_TEST);
                gl.depth_func(func);
            } else {
                gl.disable(glow::DEPTH_TEST);
            }
            if let Some(state) = &draw.stencil {
                gl.enable(glow::STENCIL_TEST);
                gl.stencil_mask(u32::from(state.write_mask));
                for (side, face) in [glow::FRONT, glow::BACK].into_iter().zip(&state.faces) {
                    gl.stencil_func_separate(
                        side,
                        face.func,
                        i32::from(state.reference),
                        u32::from(state.read_mask),
                    );
                    gl.stencil_op_separate(side, face.fail, face.depth_fail, face.pass);
                }
            } else {
                gl.disable(glow::STENCIL_TEST);
            }
            if let Some([src, dst, src_a, dst_a]) = draw.blend {
                gl.enable(glow::BLEND);
                gl.blend_func_separate(src, dst, src_a, dst_a);
            } else {
                gl.disable(glow::BLEND);
            }
            // In particular, never issue a draw after a failed buffer upload.
            check(gl, "draw setup")?;
            if let Some(i) = &draw.indices {
                gl.draw_elements_instanced(draw.mode, draw.count, i.kind, i.offset, draw.instances);
            } else {
                gl.draw_arrays_instanced(draw.mode, draw.first, draw.count, draw.instances);
            }
        }
        check(gl, "draw")
    }

    pub(super) fn dispose(&mut self, gl: &Context) {
        self.targets.dispose(gl);
        unsafe {
            gl.use_program(None);
            for (_, p) in self.programs.drain() {
                gl.delete_program(p.handle);
            }
            for (_, buffer) in self.buffers.drain() {
                gl.delete_buffer(buffer.handle);
            }
            for (_, texture) in self.textures.drain() {
                gl.delete_texture(texture.handle);
            }
        }
    }
}

fn masks(gl: &Context, [r, g, b, a]: [bool; 4], depth: bool, scissor: Option<[i32; 4]>) {
    unsafe {
        gl.color_mask(r, g, b, a);
        gl.depth_mask(depth);
        if let Some([x, y, w, h]) = scissor {
            gl.enable(glow::SCISSOR_TEST);
            gl.scissor(x, y, w, h);
        } else {
            gl.disable(glow::SCISSOR_TEST);
        }
    }
}

pub(super) fn clear(gl: &Context, clear: &Clear) -> Result<(), String> {
    masks(gl, clear.color_mask, clear.depth_mask, clear.scissor);
    unsafe {
        let [r, g, b, a] = clear.color;
        gl.clear_color(r, g, b, a);
        gl.clear_depth_f64(clear.depth.into());
        if clear.mask & glow::STENCIL_BUFFER_BIT != 0 {
            gl.stencil_mask(u32::from(clear.stencil_mask));
            gl.clear_stencil(i32::from(clear.stencil));
        }
        gl.clear(clear.mask);
    }
    check(gl, "clear")
}

fn check(gl: &Context, operation: &str) -> Result<(), String> {
    let error = unsafe { gl.get_error() };
    if error == glow::NO_ERROR {
        Ok(())
    } else {
        Err(format!("WebGL {operation} failed: 0x{error:04x}"))
    }
}
