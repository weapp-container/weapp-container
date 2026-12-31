//! 帧缓冲只引用当前 Pipeline 的 GPU 资源，来宾不能指定 OpenGL 句柄。
use super::super::packet::PlaneFormat;
use super::{check, Context, HashMap, Pipeline, Texture, MAX_TEXTURES};
use glow::HasContext;

#[derive(Default)]
pub(super) struct Targets {
    frames: HashMap<u32, Frame>,
    depths: HashMap<u32, Depth>,
}

struct Frame {
    handle: glow::Framebuffer,
    color: u32,
    allocation: u64,
    depth: Option<u32>,
    size: [i32; 2],
}

struct Depth {
    handle: glow::Renderbuffer,
    size: [i32; 2],
    format: PlaneFormat,
    initialized: bool,
}

fn depth_bytes([w, h]: [i32; 2], format: PlaneFormat) -> usize {
    let bytes = match format {
        PlaneFormat::Depth16 => 2,
        PlaneFormat::Stencil8 => 1,
        PlaneFormat::Packed => 4,
    };
    w as usize * h as usize * bytes
}

impl Targets {
    pub(super) fn detach(&mut self, gl: &Context, matches: impl Fn(u32, Option<u32>) -> bool) {
        self.frames.retain(|_, frame| {
            if matches(frame.color, frame.depth) {
                unsafe { gl.delete_framebuffer(frame.handle) };
                false
            } else {
                true
            }
        });
    }

    pub(super) fn dispose(&mut self, gl: &Context) {
        self.detach(gl, |_, _| true);
        for (_, depth) in self.depths.drain() {
            unsafe { gl.delete_renderbuffer(depth.handle) };
        }
    }
}

impl Pipeline {
    pub(in super::super) fn delete_target(&mut self, gl: &Context, id: u32) {
        if let Some(frame) = self.targets.frames.remove(&id) {
            unsafe { gl.delete_framebuffer(frame.handle) };
        }
    }

    pub(in super::super) fn delete_depth(&mut self, gl: &Context, id: u32) {
        self.targets.detach(gl, |_, depth| depth == Some(id));
        if let Some(depth) = self.targets.depths.remove(&id) {
            self.storage_bytes -= depth_bytes(depth.size, depth.format);
            unsafe { gl.delete_renderbuffer(depth.handle) };
        }
    }

    pub(in super::super) fn depth_storage(
        &mut self,
        gl: &Context,
        id: u32,
        size: [i32; 2],
        format: PlaneFormat,
    ) -> Result<(), String> {
        if id == 0 || !size.iter().all(|v| (0..=2048).contains(v)) {
            return Err("invalid depth buffer size".into());
        }
        if size.contains(&0) {
            self.delete_depth(gl, id);
            return Ok(());
        }
        if self.targets.depths.len() >= MAX_TEXTURES && !self.targets.depths.contains_key(&id) {
            return Err("too many native depth buffers".into());
        }
        let old = self
            .targets
            .depths
            .get(&id)
            .map_or(0, |d| depth_bytes(d.size, d.format));
        let bytes = depth_bytes(size, format);
        if self.storage_bytes - old + bytes > super::MAX_STORAGE_BYTES {
            return Err("WebGL depth storage budget exceeded".into());
        }
        unsafe {
            let handle = gl.create_renderbuffer()?;
            gl.bind_renderbuffer(glow::RENDERBUFFER, Some(handle));
            gl.renderbuffer_storage(
                glow::RENDERBUFFER,
                match format {
                    PlaneFormat::Depth16 => glow::DEPTH_COMPONENT16,
                    PlaneFormat::Stencil8 => glow::STENCIL_INDEX8,
                    PlaneFormat::Packed => glow::DEPTH24_STENCIL8,
                },
                size[0],
                size[1],
            );
            gl.bind_renderbuffer(glow::RENDERBUFFER, None);
            if let Err(error) = check(gl, "depth storage") {
                gl.delete_renderbuffer(handle);
                return Err(error);
            }
            self.delete_depth(gl, id);
            self.storage_bytes += bytes;
            self.targets.depths.insert(
                id,
                Depth {
                    handle,
                    size,
                    format,
                    initialized: false,
                },
            );
        }
        Ok(())
    }

    pub(in super::super) fn attach_target(
        &mut self,
        gl: &Context,
        id: u32,
        color: &Texture,
        depth_id: Option<u32>,
        buffers: &[&[u8]],
    ) -> Result<(), String> {
        if id == 0 {
            return Err("invalid framebuffer ID".into());
        }
        self.validate_texture_storage(color, buffers)?;
        let size = [color.width, color.height];
        if let Some(key) = depth_id {
            if self.targets.depths.get(&key).is_none_or(|d| d.size != size) {
                return Err("invalid depth attachment".into());
            }
        }
        self.delete_target(gl, id);
        if self.targets.frames.len() >= MAX_TEXTURES {
            return Err("too many native framebuffers".into());
        }
        self.bind_textures(gl, std::slice::from_ref(color), buffers)?;
        let texture = self.textures.get(&color.id).ok_or("missing attachment")?;
        unsafe {
            let fbo = gl.create_framebuffer()?;
            let result = (|| {
                gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
                check(gl, "bind target")?;
                gl.framebuffer_texture_2d(
                    glow::FRAMEBUFFER,
                    glow::COLOR_ATTACHMENT0,
                    glow::TEXTURE_2D,
                    Some(texture.handle),
                    0,
                );
                let depth = depth_id.and_then(|k| self.targets.depths.get_mut(&k));
                if let Some(d) = &depth {
                    gl.framebuffer_renderbuffer(
                        glow::FRAMEBUFFER,
                        match d.format {
                            PlaneFormat::Depth16 => glow::DEPTH_ATTACHMENT,
                            PlaneFormat::Stencil8 => glow::STENCIL_ATTACHMENT,
                            PlaneFormat::Packed => glow::DEPTH_STENCIL_ATTACHMENT,
                        },
                        glow::RENDERBUFFER,
                        Some(d.handle),
                    );
                }
                let status = gl.check_framebuffer_status(glow::FRAMEBUFFER);
                check(gl, "attach target")?;
                if status != glow::FRAMEBUFFER_COMPLETE {
                    return Err(format!("incomplete framebuffer: 0x{status:04x}"));
                }
                // 首次完整挂接才初始化；重复绑定和跨 FBO 共享不得丢失深度或模板。
                if let Some(d) = depth.filter(|d| !d.initialized) {
                    gl.disable(glow::SCISSOR_TEST);
                    gl.depth_mask(true);
                    gl.clear_depth_f64(1.0);
                    gl.stencil_mask(0xff);
                    gl.clear_stencil(0);
                    gl.clear(glow::DEPTH_BUFFER_BIT | glow::STENCIL_BUFFER_BIT);
                    check(gl, "initialize depth")?;
                    d.initialized = true;
                }
                Ok(())
            })();
            if let Err(error) = result {
                gl.delete_framebuffer(fbo);
                return Err(error);
            }
            self.targets.frames.insert(
                id,
                Frame {
                    handle: fbo,
                    size,
                    color: color.id,
                    allocation: color.alloc_version,
                    depth: depth_id,
                },
            );
        }
        Ok(())
    }

    pub(in super::super) fn target(
        &self,
        id: u32,
        sampled: &[Texture],
    ) -> Result<(glow::Framebuffer, [i32; 2]), String> {
        let frame = self.targets.frames.get(&id).ok_or("missing framebuffer")?;
        if sampled.iter().any(|t| t.id == frame.color) {
            return Err("framebuffer feedback loop".into());
        }
        let color = self
            .textures
            .get(&frame.color)
            .ok_or("missing framebuffer texture")?;
        if color.is_float
            || frame.allocation != color.alloc_version
            || frame.size != [color.width, color.height]
        {
            return Err("stale framebuffer attachment".into());
        }
        Ok((frame.handle, frame.size))
    }

    // 只在显式生成时更新 mip 链。后续写入基级不会自动修改已生成的小尺寸图像。
    pub(in super::super) fn generate_mipmap(
        &mut self,
        gl: &Context,
        color: &Texture,
        buffers: &[&[u8]],
    ) -> Result<(), String> {
        self.validate_texture_storage(color, buffers)?;
        let (mut w, mut h) = (color.width as usize, color.height as usize);
        let base = w * h * 4;
        let mut mip_bytes = 0;
        while w > 1 || h > 1 {
            w = (w / 2).max(1);
            h = (h / 2).max(1);
            mip_bytes += w * h * 4;
        }
        let old = self
            .textures
            .get(&color.id)
            .map_or(0, |t| t.byte_len + t.mip_bytes);
        if self.storage_bytes - old + base + mip_bytes > super::MAX_STORAGE_BYTES {
            return Err("WebGL mipmap storage budget exceeded".into());
        }
        self.bind_textures(gl, std::slice::from_ref(color), buffers)?;
        unsafe { gl.generate_mipmap(glow::TEXTURE_2D) };
        check(gl, "generate mipmap")?;
        let texture = self
            .textures
            .get_mut(&color.id)
            .ok_or("missing native texture")?;
        self.storage_bytes = self.storage_bytes - texture.mip_bytes + mip_bytes;
        texture.mip_bytes = mip_bytes;
        Ok(())
    }

    // The GPU can own a sampled texture or an FBO attachment. Patch only
    // the exact allocation and successor version that the caller observed.
    pub(in super::super) fn patch_texture(
        &mut self,
        gl: &Context,
        id: u32,
        allocation: u64,
        version: u64,
        rect: [i32; 4],
        buffers: &[&[u8]],
    ) -> Result<(), String> {
        let texture = self.textures.get_mut(&id).ok_or("missing native texture")?;
        let [x, y, width, height] = rect;
        if id == 0
            || allocation == 0
            || texture.alloc_version != allocation
            || texture.is_float
            || texture.data_version.checked_add(1) != Some(version)
            || x < 0
            || y < 0
            || width <= 0
            || height <= 0
            || width > texture.width - x
            || height > texture.height - y
            || buffers.len() != 1
            || buffers[0].len() != width as usize * height as usize * 4
        {
            return Err("invalid texture patch".into());
        }
        unsafe {
            gl.bind_texture(glow::TEXTURE_2D, Some(texture.handle));
            gl.tex_sub_image_2d(
                glow::TEXTURE_2D,
                0,
                x,
                y,
                width,
                height,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelUnpackData::Slice(Some(buffers[0])),
            );
        }
        check(gl, "patch texture")?;
        texture.data_version = version;
        self.stats.tex_sub_uploads += 1;
        self.stats.tex_bytes += buffers[0].len() as u64;
        self.stats.patch_bytes += buffers[0].len() as u64;
        Ok(())
    }
}
