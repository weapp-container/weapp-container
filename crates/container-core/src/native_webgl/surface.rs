use glow::HasContext;
use std::ffi::{c_char, c_void};
use std::ptr::null_mut;

#[path = "composite.rs"]
mod composite;

type Handle = *mut c_void;

// OpenGL.framework/Headers/CGLTypes.h
const ACCELERATED: u32 = 73;
const OPENGL_PROFILE: u32 = 99;
const GL4_CORE: u32 = 0x4100;

#[link(name = "OpenGL", kind = "framework")]
unsafe extern "C" {
    fn CGLChoosePixelFormat(attrs: *const u32, format: *mut Handle, count: *mut i32) -> i32;
    fn CGLReleasePixelFormat(format: Handle);
    fn CGLCreateContext(format: Handle, share: Handle, context: *mut Handle) -> i32;
    fn CGLRetainContext(context: Handle) -> Handle;
    fn CGLReleaseContext(context: Handle);
    fn CGLGetCurrentContext() -> Handle;
    fn CGLSetCurrentContext(context: Handle) -> i32;
    fn dlopen(path: *const c_char, mode: i32) -> Handle;
    fn dlsym(handle: Handle, symbol: *const c_char) -> Handle;
    fn dlclose(handle: Handle) -> i32;
}

// 不共享对象；最后一个引用释放时，CGL 一并回收 VAO、FBO 和附件，覆盖初始化失败路径。
struct Context(Handle);

impl Drop for Context {
    fn drop(&mut self) {
        unsafe { CGLReleaseContext(self.0) }
    }
}

#[must_use]
pub(super) struct Guard {
    previous: Option<Context>,
    _active: Context,
}

impl Drop for Guard {
    fn drop(&mut self) {
        let previous = self.previous.as_ref().map_or(null_mut(), |ctx| ctx.0);
        unsafe {
            CGLSetCurrentContext(previous);
        }
    }
}

impl Context {
    fn new() -> Result<Self, String> {
        let attrs = [OPENGL_PROFILE, GL4_CORE, ACCELERATED, 0];
        let mut format = null_mut();
        let mut count = 0;
        let mut context = null_mut();
        unsafe {
            let code = CGLChoosePixelFormat(attrs.as_ptr(), &mut format, &mut count);
            if code != 0 || format.is_null() {
                return Err(format!("No accelerated CGL 4.1 pixel format ({code})"));
            }
            let code = CGLCreateContext(format, null_mut(), &mut context);
            CGLReleasePixelFormat(format);
            if code != 0 || context.is_null() {
                return Err(format!("CGLCreateContext failed ({code})"));
            }
        }
        Ok(Self(context))
    }

    fn require_current(&self) -> Result<(), String> {
        if unsafe { CGLGetCurrentContext() } != self.0 {
            return Err("OpenGL surface is not current on this thread".into());
        }
        Ok(())
    }

    fn current(&self) -> Result<Guard, String> {
        // 两端各自持有引用，允许调用方在作用域内可变借用或释放 Surface。
        unsafe {
            let old = CGLGetCurrentContext();
            let previous = (!old.is_null()).then(|| Context(CGLRetainContext(old)));
            let code = CGLSetCurrentContext(self.0);
            if code != 0 {
                return Err(format!("CGLSetCurrentContext failed ({code})"));
            }
            Ok(Guard {
                previous,
                _active: Context(CGLRetainContext(self.0)),
            })
        }
    }
}

struct Framework(Handle);

impl Drop for Framework {
    fn drop(&mut self) {
        unsafe {
            dlclose(self.0);
        }
    }
}

fn load_gl() -> Result<glow::Context, String> {
    // 只在系统框架内查找，避免和宿主的 GLES 符号混用。静态链接声明保证框架常驻。
    const RTLD_LAZY_LOCAL: i32 = 0x1 | 0x4;
    let path = c"/System/Library/Frameworks/OpenGL.framework/OpenGL";
    unsafe {
        let handle = dlopen(path.as_ptr(), RTLD_LAZY_LOCAL);
        if handle.is_null() {
            return Err("Cannot open OpenGL.framework".into());
        }
        let framework = Framework(handle);
        Ok(glow::Context::from_loader_function_cstr(|name| {
            dlsym(framework.0, name.as_ptr())
        }))
    }
}

fn check(gl: &glow::Context) -> Result<(), String> {
    let error = unsafe { gl.get_error() };
    if error == glow::NO_ERROR {
        Ok(())
    } else {
        Err(format!("OpenGL error 0x{error:04x}"))
    }
}

pub(super) struct Surface {
    pub(super) gl: glow::Context,
    pub(super) renderer: String,
    pub(super) max_vertex_texture_units: u32,
    pub(super) max_texture_size: u32,
    context: Context,
    vao: glow::VertexArray,
    framebuffer: glow::Framebuffer,
    color: glow::Texture,
    composite: Option<composite::Composite>,
    depth: glow::Renderbuffer,
    size: (i32, i32),
}

impl Surface {
    pub(super) fn new() -> Result<Self, String> {
        Self::new_with_options(false)
    }

    pub(super) fn new_with_options(prewarm_composite: bool) -> Result<Self, String> {
        let context = Context::new()?;
        let _guard = context.current()?;
        let gl = load_gl()?;
        unsafe {
            let renderer = gl.get_parameter_string(glow::RENDERER);
            let max_vertex_texture_units = gl
                .get_parameter_i32(glow::MAX_VERTEX_TEXTURE_IMAGE_UNITS)
                .clamp(0, 8) as u32;
            let max_texture_size = gl
                .get_parameter_i32(glow::MAX_TEXTURE_SIZE)
                .clamp(2048, 4096) as u32;
            check(&gl)?;
            let vao = gl.create_vertex_array()?;
            let framebuffer = gl.create_framebuffer()?;
            gl.bind_vertex_array(Some(vao));
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(framebuffer));
            let color = gl.create_texture()?;
            let depth = gl.create_renderbuffer()?;
            gl.bind_renderbuffer(glow::RENDERBUFFER, Some(depth));
            gl.framebuffer_renderbuffer(
                glow::FRAMEBUFFER,
                glow::DEPTH_ATTACHMENT,
                glow::RENDERBUFFER,
                Some(depth),
            );
            check(&gl)?;
            let composite = if prewarm_composite {
                let comp = composite::Composite::new(&gl)?;
                gl.use_program(None);
                gl.bind_vertex_array(Some(vao));
                gl.bind_framebuffer(glow::FRAMEBUFFER, Some(framebuffer));
                Some(comp)
            } else {
                None
            };
            let mut surface = Self {
                gl,
                renderer,
                max_vertex_texture_units,
                max_texture_size,
                context,
                vao,
                framebuffer,
                color,
                composite,
                depth,
                size: (0, 0),
            };
            surface.resize(1, 1)?;
            Ok(surface)
        }
    }

    pub(super) fn current(&self) -> Result<Guard, String> {
        self.context.current()
    }

    pub(super) fn resize(&mut self, width: i32, height: i32) -> Result<(), String> {
        if !(1..=2048).contains(&width) || !(1..=2048).contains(&height) {
            return Err("Invalid OpenGL surface dimensions".into());
        }
        self.context.require_current()?;
        let gl = &self.gl;
        unsafe {
            if self.size != (width, height) {
                self.size = (0, 0);
                let previous = gl.get_parameter_texture(glow::TEXTURE_BINDING_2D);
                rgba_texture(gl, self.color, width, height, None);
                gl.bind_texture(glow::TEXTURE_2D, previous);
                gl.framebuffer_texture_2d(
                    glow::FRAMEBUFFER,
                    glow::COLOR_ATTACHMENT0,
                    glow::TEXTURE_2D,
                    Some(self.color),
                    0,
                );
                gl.bind_renderbuffer(glow::RENDERBUFFER, Some(self.depth));
                gl.renderbuffer_storage(glow::RENDERBUFFER, glow::DEPTH_COMPONENT24, width, height);
                check(gl)?;
                let status = gl.check_framebuffer_status(glow::FRAMEBUFFER);
                if status != glow::FRAMEBUFFER_COMPLETE {
                    return Err(format!("Incomplete OpenGL framebuffer 0x{status:04x}"));
                }
            }
            gl.viewport(0, 0, width, height);
            gl.disable(glow::SCISSOR_TEST);
            gl.color_mask(true, true, true, true);
            gl.depth_mask(true);
            gl.clear_color(0.0, 0.0, 0.0, 0.0);
            gl.clear_depth_f64(1.0);
            gl.clear(glow::COLOR_BUFFER_BIT | glow::DEPTH_BUFFER_BIT);
            check(gl)?;
        }
        self.size = (width, height);
        Ok(())
    }

    pub(super) fn read(&self) -> Result<Vec<u8>, String> {
        self.context.require_current()?;
        let (width, height) = self.size;
        if width == 0 {
            return Err("OpenGL framebuffer not initialized".into());
        }
        self.read_rgba(width, height)
    }

    // 用户 FBO 的绑定只在单条命令内生效。任何错误均须恢复呈现画布，而非系统的 FBO 0。
    pub(super) fn with_target<T>(
        &self,
        fbo: glow::Framebuffer,
        op: impl FnOnce() -> Result<T, String>,
    ) -> Result<T, String> {
        unsafe { self.gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo)) };
        let result = check(&self.gl).and_then(|_| op());
        self.restore_canvas();
        result
    }

    pub(super) fn restore_canvas(&self) {
        unsafe {
            self.gl
                .bind_framebuffer(glow::FRAMEBUFFER, Some(self.framebuffer))
        };
    }

    fn read_rgba(&self, width: i32, height: i32) -> Result<Vec<u8>, String> {
        self.read_region([width, height], [0, 0, width, height])
    }

    pub(super) fn read_canvas_region(&self, rect: [i32; 4]) -> Result<Vec<u8>, String> {
        self.read_region(self.size.into(), rect)
    }

    pub(super) fn read_region(
        &self,
        [w, h]: [i32; 2],
        [x, y, width, height]: [i32; 4],
    ) -> Result<Vec<u8>, String> {
        if x < 0 || y < 0 || width < 1 || height < 1 || width > w - x || height > h - y {
            return Err("invalid framebuffer read rectangle".into());
        }
        let mut pixels = vec![0; rgba_len(width, height)?];
        unsafe {
            // glow 直接传递裸指针；读回前固定紧密行布局，防止行距或偏移超出切片。
            self.gl.bind_buffer(glow::PIXEL_PACK_BUFFER, None);
            self.gl.pixel_store_i32(glow::PACK_ALIGNMENT, 4);
            self.gl.pixel_store_i32(glow::PACK_ROW_LENGTH, 0);
            self.gl.pixel_store_i32(glow::PACK_SKIP_ROWS, 0);
            self.gl.pixel_store_i32(glow::PACK_SKIP_PIXELS, 0);
            check(&self.gl)?;
            self.gl.read_pixels(
                x,
                y,
                width,
                height,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelPackData::Slice(Some(&mut pixels)),
            );
        }
        check(&self.gl)?;
        Ok(pixels)
    }
}

fn rgba_len(width: i32, height: i32) -> Result<usize, String> {
    (width as usize)
        .checked_mul(height as usize)
        .and_then(|n| n.checked_mul(4))
        .filter(|&bytes| bytes > 0 && bytes <= isize::MAX as usize)
        .ok_or_else(|| "Invalid RGBA extent".into())
}

// 私有上下文使用默认 UNPACK 状态，RGBA8 行宽总是四字节对齐。
fn rgba_texture(
    gl: &glow::Context,
    texture: glow::Texture,
    width: i32,
    height: i32,
    pixels: Option<&[u8]>,
) {
    unsafe {
        gl.bind_texture(glow::TEXTURE_2D, Some(texture));
        for (key, value) in [
            (glow::TEXTURE_MIN_FILTER, glow::LINEAR),
            (glow::TEXTURE_MAG_FILTER, glow::LINEAR),
            (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE),
            (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE),
        ] {
            gl.tex_parameter_i32(glow::TEXTURE_2D, key, value as i32);
        }
        gl.tex_image_2d(
            glow::TEXTURE_2D,
            0,
            glow::RGBA8 as i32,
            width,
            height,
            0,
            glow::RGBA,
            glow::UNSIGNED_BYTE,
            glow::PixelUnpackData::Slice(pixels),
        );
    }
}
