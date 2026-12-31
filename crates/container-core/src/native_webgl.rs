//! macOS WebGL for QuickJS and V8: an unshared, thread-affine CGL context per canvas.
//! Each JS canvas retains its own native closure, not an application-controlled
//! object ID or a shared context.
mod binary;
mod draw;
mod metal;
mod packet;
mod surface;

pub use metal::MetalFrame;

use base64::prelude::{Engine as _, BASE64_STANDARD};
use glow::HasContext;
use packet::{Clear, Command, Draw};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    rc::{Rc, Weak},
};

/// 最多允许同一运行域同时存活的原生 WebGL 上下文数量。
pub const MAX_LIVE_CONTEXTS: usize = 4;

// 纹理单元去重使用 u32 位图，二进制和 JSON 两条路径共享此上界。
const MAX_TEXTURE_UNITS: u32 = 16;
/// 一条绘制命令最多携带 16 个属性缓冲、1 个索引缓冲和每个纹理单元的上传数据。
pub const MAX_UPLOADS: usize = 16 + 1 + MAX_TEXTURE_UNITS as usize;

/// 绘图命令可以先于宿主接收注册到达。注册后，只有存活的页面上下文及其事务副本持有租约。
#[derive(Clone)]
pub struct CanvasLease {
    _canvas: Rc<RefCell<Canvas>>,
}

impl CanvasLease {
    /// 仅当页面需要按普通绘制次序混合多层时读取。输出为页面原点、预乘 RGBA8，
    /// 不走客体 JS、不序列化 Base64，也不改动客体的 readPixels 数据。
    pub fn read_page_bitmap(&self) -> Result<(u32, u32, Vec<u8>), String> {
        let mut canvas = self
            ._canvas
            .try_borrow_mut()
            .map_err(|_| "WebGL layer busy")?;
        let _guard = canvas.surface.current()?;
        let (width, height) = canvas.surface.size();
        let mut pixels = canvas.surface.read()?;
        canvas.reads += 1;
        let stride = width as usize * 4;
        for y in 0..height as usize / 2 {
            let top = y * stride;
            let bottom = pixels.len() - top - stride;
            let (head, tail) = pixels.split_at_mut(bottom);
            head[top..top + stride].swap_with_slice(&mut tail[..stride]);
        }
        if !canvas.premultiplied {
            for rgba in pixels.as_chunks_mut::<4>().0 {
                let alpha = u16::from(rgba[3]);
                for channel in &mut rgba[..3] {
                    *channel = ((u16::from(*channel) * alpha + 127) / 255) as u8;
                }
            }
        }
        Ok((width as u32, height as u32, pixels))
    }
}

struct Layer {
    canvas: Weak<RefCell<Canvas>>,
    pending: Option<CanvasLease>,
}

/// 未交接的画布暂存在表中；已交接的画布只保留弱引用，不等待 JS GC 释放显存。
#[derive(Clone, Default)]
pub struct Layers(Rc<RefCell<BTreeMap<u64, Layer>>>);

impl Layers {
    /// 注册一个页面级 GPU 合成画布图层。
    pub fn register(&self, id: u64, canvas: &Rc<RefCell<Canvas>>) {
        let mut registry = self.0.borrow_mut();
        registry.retain(|_, layer| layer.canvas.strong_count() > 0);
        registry.insert(
            id,
            Layer {
                canvas: Rc::downgrade(canvas),
                pending: Some(CanvasLease {
                    _canvas: canvas.clone(),
                }),
            },
        );
    }

    /// 每个运行域的私有上下文序号单调递增，注册租约只能领取一次。
    pub fn take_lease(&self, id: u64) -> Option<CanvasLease> {
        self.0.borrow_mut().get_mut(&id)?.pending.take()
    }

    /// 引擎的私有回调仅在调用期间临时借用画布。
    pub fn lookup(&self, id: u64) -> Option<Rc<RefCell<Canvas>>> {
        self.0.borrow().get(&id)?.canvas.upgrade()
    }

    /// 合成指定上下文的 WebGL 图层到页面背景上，按需返回 RGBA 像素快照。
    pub fn compose_webgl(
        &self,
        context: u64,
        size: [u32; 2],
        background: &[u8],
        revision: u64,
        rect: [f32; 6],
        capture: bool,
    ) -> Result<Option<Vec<u8>>, String> {
        let layer = self.lookup(context).ok_or("retired WebGL layer")?;
        let mut c = layer.try_borrow_mut().map_err(|_| "WebGL layer busy")?;
        // IOSurface uses TEXTURE_RECTANGLE, not the page shader's sampler2D.
        if c.has_metal_surface() {
            return Err("Metal preview cannot be a page layer".into());
        }
        let _guard = c.surface.current()?;
        // 同一逻辑帧可被桌面和诊断接口按不同物理尺寸捕获。
        let target = (revision, size);
        if !capture || c.background != Some(target) {
            c.background = None;
            let premultiplied = c.premultiplied;
            c.surface
                .compose(size[0], size[1], background, revision, rect, premultiplied)?;
            c.background = Some(target);
            c.composites += 1;
        }
        if capture {
            let pixels = c.surface.read_composite()?;
            c.captures += 1;
            Ok(Some(pixels))
        } else {
            Ok(None)
        }
    }
}

/// 单个画布私有的原生 OpenGL 4.1 上下文与绘制管线状态。
pub struct Canvas {
    surface: surface::Surface,
    pipeline: draw::Pipeline,
    live: Rc<Cell<usize>>,
    trace: bool,
    draws: u64,
    bin_cmds: u64,
    reads: u64,
    composites: u64,
    captures: u64,
    background: Option<(u64, [u32; 2])>,
    premultiplied: bool,
}

impl Drop for Canvas {
    fn drop(&mut self) {
        self.live.set(self.live.get() - 1);
        if let Ok(_guard) = self.surface.current() {
            self.pipeline.dispose(&self.surface.gl);
        }
        if self.trace {
            let s = &self.pipeline.stats;
            eprintln!(
                "native-webgl: draws={} bin_cmds={} readbacks={} gpu_composites={} snapshot_reads={} vbo_uploads={} vbo_reuses={} tex_uploads={} tex_sub_uploads={} tex_reuses={} tex_bytes={} patch_bytes={}",
                self.draws,
                self.bin_cmds,
                self.reads,
                self.composites,
                self.captures,
                s.vbo_uploads,
                s.vbo_reuses,
                s.tex_uploads,
                s.tex_sub_uploads,
                s.tex_reuses,
                s.tex_bytes,
                s.patch_bytes
            );
        }
    }
}

/// 原生 WebGL 单条命令执行结果。
pub enum Reply {
    Ok,
    Pixels(Vec<u8>),
    Shader(Result<serde_json::Value, String>),
}

/// 归属于单个运行域的一次性后台 CGL 上下文预热句柄。
pub struct PrewarmedSurface {
    handle: Option<std::thread::JoinHandle<Result<surface::PrewarmedContext, String>>>,
}

impl PrewarmedSurface {
    /// 在后台预热 CGL 上下文、OpenGL 函数表与可选页面合成着色器。
    pub fn spawn(prewarm_composite: bool) -> Self {
        let handle = std::thread::Builder::new()
            .name("weapp-webgl-prewarm".into())
            .spawn(move || surface::PrewarmedContext::new(prewarm_composite))
            .ok();
        Self { handle }
    }

    fn take(&mut self) -> Option<Result<surface::Surface, String>> {
        let handle = self.handle.take()?;
        Some(match handle.join() {
            Ok(result) => result.and_then(surface::PrewarmedContext::into_surface),
            Err(_) => Err("WebGL prewarm thread panicked".into()),
        })
    }
}

impl Drop for PrewarmedSurface {
    fn drop(&mut self) {
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

impl Canvas {
    /// 创建一个新的原生 WebGL 画布实例，受运行域并发上下文配额约束。
    pub fn open(live: &Rc<Cell<usize>>, trace: bool, premultiplied: bool) -> Result<Self, String> {
        Self::open_with_prewarm(live, trace, premultiplied, None)
    }

    /// 创建一个新的原生 WebGL 画布实例，优先复用同运行域预热完成的未绑定 CGL 上下文。
    pub fn open_with_prewarm(
        live: &Rc<Cell<usize>>,
        trace: bool,
        premultiplied: bool,
        prewarm: Option<&mut PrewarmedSurface>,
    ) -> Result<Self, String> {
        if live.get() >= MAX_LIVE_CONTEXTS {
            return Err("live native WebGL context limit reached".into());
        }
        let surface = match prewarm.and_then(PrewarmedSurface::take) {
            Some(result) => result?,
            None => surface::Surface::new()?,
        };
        live.set(live.get() + 1);
        Ok(Self {
            surface,
            pipeline: draw::Pipeline::new(),
            live: live.clone(),
            trace,
            draws: 0,
            bin_cmds: 0,
            reads: 0,
            composites: 0,
            captures: 0,
            background: None,
            premultiplied,
        })
    }

    /// Opt in before the first guest resize. A successful switch clears the drawing
    /// buffer; failure leaves the private OpenGL target intact. Repeated calls are inert.
    pub fn enable_metal_surface(&mut self) -> Result<(), String> {
        self.surface.enable_metal_surface()
    }

    /// Check without synchronizing. A resize may fall back to private OpenGL storage.
    pub fn has_metal_surface(&self) -> bool {
        self.surface.has_metal_surface()
    }

    /// Finish outstanding GL writes before handing the default color buffer to Metal.
    /// The compositor must wait for submitted reads to finish before ending the borrow.
    pub fn metal_frame(&self) -> Result<MetalFrame<'_>, String> {
        self.surface.metal_frame()
    }

    /// 返回实际硬件渲染器名称。
    pub fn renderer(&self) -> &str {
        &self.surface.renderer
    }

    /// 返回硬件支持的顶点纹理单元数（上限钳制为 8）。
    pub fn max_vertex_texture_units(&self) -> u32 {
        self.surface.max_vertex_texture_units
    }

    /// 片元和合计纹理单元均使用当前上下文可安全绑定的公共范围。
    pub fn max_texture_units(&self) -> u32 {
        self.surface.max_texture_units
    }

    /// 返回硬件支持的最大纹理尺寸（上限钳制为 4096）。
    pub fn max_texture_size(&self) -> u32 {
        self.surface.max_texture_size
    }

    /// 校验并同步执行一条二进制热路径命令（清屏、绘制或纹理区域更新）。
    pub fn execute_binary(&mut self, cmd_bytes: &[u8], buffers: &[&[u8]]) -> Result<(), String> {
        if buffers.len() > MAX_UPLOADS {
            return Err("too many WebGL uploads".into());
        }
        let cmd = binary::decode(cmd_bytes, |program| self.pipeline.layout(program))?;
        let _guard = self.surface.current()?;
        match cmd {
            binary::BinaryCommand::Clear(clear) => {
                if !buffers.is_empty() {
                    return Err("unexpected clear uploads".into());
                }
                self.clear(&clear)?;
            }
            binary::BinaryCommand::Draw(command) => self.draw(&command, buffers)?,
            binary::BinaryCommand::Patch {
                id,
                allocation,
                version,
                rect,
            } => {
                self.pipeline.patch_texture(
                    &self.surface.gl,
                    id,
                    allocation,
                    version,
                    rect,
                    buffers,
                )?;
            }
        }
        self.bin_cmds += 1;
        Ok(())
    }

    fn clear(&self, clear: &Clear) -> Result<(), String> {
        if !clear.valid() {
            return Err("invalid clear".into());
        }
        let op = || draw::clear(&self.surface.gl, clear);
        if clear.target == 0 {
            op()?;
            self.surface.mark_written();
            return Ok(());
        }
        let (fbo, _) = self.pipeline.target(clear.target, &[])?;
        self.surface.with_target(fbo, op)
    }

    fn draw(&mut self, command: &Draw, buffers: &[&[u8]]) -> Result<(), String> {
        let bytes = buffers
            .iter()
            .fold(0usize, |sum, b| sum.saturating_add(b.len()));
        if bytes > 32 * 1024 * 1024 {
            return Err("upload budget exceeded".into());
        }
        command.validate(buffers, &self.pipeline)?;
        if command
            .textures
            .iter()
            .any(|t| t.unit >= self.surface.max_texture_units)
        {
            return Err("texture unit exceeds device limit".into());
        }
        let gl = &self.surface.gl;
        if command.target == 0 {
            self.pipeline.draw(gl, command, buffers)?;
            self.surface.mark_written();
        } else {
            let (fbo, _) = self.pipeline.target(command.target, &command.textures)?;
            self.surface
                .with_target(fbo, || self.pipeline.draw(gl, command, buffers))?;
        }
        self.draws += 1;
        if self.trace && self.draws == 1 {
            eprintln!(
                "native-webgl: renderer={} first_draw={} instances={} upload_bytes={} depth={}",
                self.surface.renderer,
                command.count,
                command.instances,
                bytes,
                command.depth_func.is_some()
            );
        }
        Ok(())
    }

    /// 校验并同步执行一条原生 WebGL JSON 命令与关联的二进制缓冲列表。
    pub fn execute(&mut self, json: &str, buffers: &[&[u8]]) -> Result<Reply, String> {
        if json.len() > 256 * 1024 || buffers.len() > 1 {
            return Err("command budget exceeded".into());
        }
        let cmd: Command = serde_json::from_str(json).map_err(|e| e.to_string())?;
        if !buffers.is_empty() && !matches!(cmd, Command::Target { .. } | Command::Mipmap { .. }) {
            return Err("unexpected WebGL upload".into());
        }
        let _guard = self.surface.current()?;
        match cmd {
            Command::Resize {
                width,
                height,
                antialias,
                stencil,
            } => self.surface.resize(width, height, antialias, stencil)?,
            Command::Target { id, color, depth } => {
                let result =
                    self.pipeline
                        .attach_target(&self.surface.gl, id, &color, depth, buffers);
                self.surface.restore_canvas();
                result?;
            }
            Command::ReadTarget { id, rect } => {
                let pixels = if id == 0 {
                    self.surface.read_canvas_region(rect)?
                } else {
                    let (fbo, size) = self.pipeline.target(id, &[])?;
                    self.surface
                        .with_target(fbo, || self.surface.read_region(size, rect))?
                };
                self.reads += 1;
                return Ok(Reply::Pixels(pixels));
            }
            Command::DeleteTarget { id } => self.pipeline.delete_target(&self.surface.gl, id),
            Command::Depth {
                id,
                width,
                height,
                format,
            } => self
                .pipeline
                .depth_storage(&self.surface.gl, id, [width, height], format)?,
            Command::DeleteDepth { id } => self.pipeline.delete_depth(&self.surface.gl, id),
            Command::Mipmap { color } => {
                self.pipeline
                    .generate_mipmap(&self.surface.gl, &color, buffers)?
            }
            Command::Compile { vertex, source } => {
                return Ok(Reply::Shader(draw::compile(
                    &self.surface.gl,
                    vertex,
                    &source,
                )))
            }
            Command::Link {
                vertex,
                fragment,
                bindings,
            } => {
                return Ok(Reply::Shader(self.pipeline.link(
                    &self.surface.gl,
                    &vertex,
                    &fragment,
                    bindings,
                )))
            }
            Command::Delete { program } => self.pipeline.delete(&self.surface.gl, program),
            Command::DeleteBuffer { id } => self.pipeline.delete_buffer(&self.surface.gl, id),
            Command::DeleteTexture { id } => self.pipeline.delete_texture(&self.surface.gl, id),
            Command::Finish => unsafe { self.surface.gl.finish() },
            Command::Flush => unsafe { self.surface.gl.flush() },
            Command::Read => {
                let bytes = self.surface.read()?;
                self.reads += 1;
                return Ok(Reply::Pixels(bytes));
            }
        }
        Ok(Reply::Ok)
    }
}

/// 将 RGBA 像素切片（按需反预乘）编码为 Base64 字符串，供位图回放路径使用。
pub fn encode_rgba_base64(
    pixels: &[u8],
    premultiplied: bool,
    offset: usize,
    length: usize,
) -> Result<String, &'static str> {
    if length > 4 * 1024 * 1024 || !length.is_multiple_of(4) {
        return Err("invalid native bitmap range");
    }
    let bytes = offset
        .checked_add(length)
        .and_then(|end| pixels.get(offset..end))
        .ok_or("invalid native bitmap range")?;
    if premultiplied
        && bytes
            .as_chunks::<4>()
            .0
            .iter()
            .any(|p| p[3] != 255 && p[3] != 0)
    {
        let mut straight = bytes.to_vec();
        for p in straight.as_chunks_mut::<4>().0 {
            let a = u32::from(p[3]);
            if a > 0 && a < 255 {
                for c in &mut p[..3] {
                    *c = ((u32::from(*c) * 255 + a / 2) / a).min(255) as u8;
                }
            }
        }
        return Ok(BASE64_STANDARD.encode(straight));
    }
    Ok(BASE64_STANDARD.encode(bytes))
}

/// 检查宿主是否显式启用原生 WebGL。
pub fn env_gpu_enabled() -> bool {
    std::env::var_os("WEAPP_CONTAINER_WEBGL_GPU").as_deref() == Some(std::ffi::OsStr::new("1"))
}

/// 检查是否启用原生 WebGL 诊断日志输出。
pub fn env_trace_enabled() -> bool {
    std::env::var_os("WEAPP_CONTAINER_WEBGL_TRACE").as_deref() == Some(std::ffi::OsStr::new("1"))
}

/// 检查是否启用原生 WebGL 页面 GPU 图层合成。
pub fn env_composite_enabled() -> bool {
    std::env::var_os("WEAPP_CONTAINER_WEBGL_COMPOSITE").as_deref()
        == Some(std::ffi::OsStr::new("1"))
}
