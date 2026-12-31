use super::metal::{MetalFrame, MetalSurface};
use glow::HasContext;
use objc2_io_surface::IOSurfaceRef;
use std::ffi::{c_char, c_void};
use std::ptr::null_mut;

#[path = "composite.rs"]
mod composite;
#[cfg(test)]
#[path = "metal_tests.rs"]
mod metal_tests;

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
    fn CGLTexImageIOSurface2D(
        context: Handle,
        target: u32,
        internal_format: u32,
        width: i32,
        height: i32,
        format: u32,
        pixel_type: u32,
        surface: *const IOSurfaceRef,
        plane: u32,
    ) -> i32;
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

const SAMPLES: i32 = 4;

// 用户 FBO 仍为单采样。只有页面默认缓冲需要一张多采样颜色附件，
// 通过同尺寸 blit 解析到原有的可采样纹理；深度不复制到解析目标。
struct Multisample {
    color: glow::Renderbuffer,
    resolve: glow::Framebuffer,
    dirty: std::cell::Cell<bool>,
}

impl Multisample {
    fn new(gl: &glow::Context) -> Result<Self, String> {
        unsafe {
            if gl.get_parameter_i32(glow::MAX_SAMPLES) < SAMPLES {
                return Err("4x canvas MSAA unavailable".into());
            }
            let resolve = gl.create_framebuffer()?;
            let color = gl.create_renderbuffer().inspect_err(|_| {
                gl.delete_framebuffer(resolve);
            })?;
            Ok(Self {
                color,
                resolve,
                dirty: std::cell::Cell::new(true),
            })
        }
    }
}

fn complete(gl: &glow::Context) -> Result<(), String> {
    check(gl)?;
    let status = unsafe { gl.check_framebuffer_status(glow::FRAMEBUFFER) };
    if status != glow::FRAMEBUFFER_COMPLETE {
        return Err(format!("Incomplete OpenGL framebuffer 0x{status:04x}"));
    }
    Ok(())
}

// Only the unattached CGL context may cross from the prewarm thread. The host
// creates the framebuffer and its attachments, including any IOSurface.
pub(super) struct PrewarmedContext {
    context: Context,
    gl: glow::Context,
    composite: Option<composite::Composite>,
}

// SAFETY: new() creates an unshared context, restores the prewarm thread's
// binding and checks detachment before returning. Only into_surface() binds it
// again, consuming the handle on the receiving thread.
unsafe impl Send for PrewarmedContext {}

impl PrewarmedContext {
    pub(super) fn new(prewarm_composite: bool) -> Result<Self, String> {
        let context = Context::new()?;
        let guard = context.current()?;
        let gl = load_gl()?;
        let composite = if prewarm_composite {
            let page = composite::Composite::new(&gl)?;
            unsafe {
                gl.use_program(None);
                gl.flush();
            }
            check(&gl)?;
            Some(page)
        } else {
            None
        };
        drop(guard);
        if unsafe { CGLGetCurrentContext() } == context.0 {
            return Err("Failed to detach prewarmed CGL context".into());
        }
        Ok(Self {
            context,
            gl,
            composite,
        })
    }

    pub(super) fn into_surface(self) -> Result<Surface, String> {
        let _guard = self.context.current()?;
        Surface::from_current(self.context, self.gl, self.composite)
    }
}

pub(super) struct Surface {
    pub(super) gl: glow::Context,
    pub(super) renderer: String,
    pub(super) max_vertex_texture_units: u32,
    pub(super) max_texture_units: u32,
    pub(super) max_texture_size: u32,
    context: Context,
    vao: glow::VertexArray,
    framebuffer: glow::Framebuffer,
    attachments: Attachments,
    composite: Option<composite::Composite>,
}

// Keep the complete old pair until the replacement is attached, validated and cleared.
struct Attachments {
    color: glow::Texture,
    depth: glow::Renderbuffer,
    size: (i32, i32),
    stencil: bool,
    multisample: Option<Multisample>,
    metal: Option<MetalSurface>,
}

impl Surface {
    pub(super) fn new() -> Result<Self, String> {
        let context = Context::new()?;
        let _guard = context.current()?;
        Self::from_current(context, load_gl()?, None)
    }

    fn from_current(
        context: Context,
        gl: glow::Context,
        composite: Option<composite::Composite>,
    ) -> Result<Self, String> {
        unsafe {
            let renderer = gl.get_parameter_string(glow::RENDERER);
            if renderer.is_empty() || renderer.to_ascii_lowercase().contains("software") {
                return Err("hardware OpenGL renderer not available".into());
            }
            let max_texture_units = gl
                .get_parameter_i32(glow::MAX_TEXTURE_IMAGE_UNITS)
                .min(gl.get_parameter_i32(glow::MAX_COMBINED_TEXTURE_IMAGE_UNITS))
                .min(super::MAX_TEXTURE_UNITS as i32);
            if max_texture_units < 8 {
                return Err("insufficient texture image units".into());
            }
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
            check(&gl)?;
            let attachments =
                Attachments::new(&gl, &context, framebuffer, (1, 1), false, false, None)?;
            Ok(Self {
                gl,
                renderer,
                max_vertex_texture_units,
                max_texture_units: max_texture_units as u32,
                max_texture_size,
                context,
                vao,
                framebuffer,
                attachments,
                composite,
            })
        }
    }

    pub(super) fn current(&self) -> Result<Guard, String> {
        self.context.current()
    }

    pub(super) fn size(&self) -> (i32, i32) {
        self.attachments.size
    }

    pub(super) fn enable_metal_surface(&mut self) -> Result<(), String> {
        if self.has_metal_surface() {
            return Ok(());
        }
        let _guard = self.current()?;
        self.install_shared(
            self.size(),
            self.attachments.multisample.is_some(),
            self.attachments.stencil,
        )
    }

    pub(super) fn has_metal_surface(&self) -> bool {
        self.attachments.metal.is_some()
    }

    pub(super) fn metal_frame(&self) -> Result<MetalFrame<'_>, String> {
        let metal = self
            .attachments
            .metal
            .as_ref()
            .ok_or("No shared Metal surface")?;
        let _guard = self.current()?;
        self.resolve_canvas()?;
        // GL and Metal do not share a command queue. Flush alone is not a fence.
        unsafe { self.gl.finish() };
        check(&self.gl)?;
        Ok(MetalFrame(metal))
    }

    pub(super) fn resize(
        &mut self,
        width: i32,
        height: i32,
        antialias: bool,
        stencil: bool,
    ) -> Result<(), String> {
        if !(1..=2048).contains(&width) || !(1..=2048).contains(&height) {
            return Err("Invalid OpenGL surface dimensions".into());
        }
        self.context.require_current()?;
        let size = (width, height);
        if self.size() == size
            && self.attachments.multisample.is_some() == antialias
            && self.attachments.stencil == stencil
        {
            self.attachments.clear(&self.gl)?;
            self.mark_written();
            return Ok(());
        }
        if self.has_metal_surface() && self.install_shared(size, antialias, stencil).is_ok() {
            return Ok(());
        }
        // A surface unavailable at the new extent must not disable explicit GL reads.
        self.replace_attachments(size, antialias, stencil, None)
    }

    pub(super) fn mark_written(&self) {
        if let Some(ms) = &self.attachments.multisample {
            ms.dirty.set(true);
        }
    }

    // 解析只在默认目标被写入后发生一次，readPixels 和页面合成共享结果。
    fn resolve_canvas(&self) -> Result<(), String> {
        let Some(ms) = self
            .attachments
            .multisample
            .as_ref()
            .filter(|ms| ms.dirty.get())
        else {
            return Ok(());
        };
        let (w, h) = self.size();
        let gl = &self.gl;
        unsafe {
            let clipped = gl.is_enabled(glow::SCISSOR_TEST);
            if clipped {
                gl.disable(glow::SCISSOR_TEST);
            }
            gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, Some(ms.resolve));
            gl.blit_framebuffer(
                0,
                0,
                w,
                h,
                0,
                0,
                w,
                h,
                glow::COLOR_BUFFER_BIT,
                glow::NEAREST,
            );
            gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, Some(self.framebuffer));
            if clipped {
                gl.enable(glow::SCISSOR_TEST);
            }
            check(gl)?;
        }
        ms.dirty.set(false);
        Ok(())
    }

    fn install_shared(
        &mut self,
        size: (i32, i32),
        antialias: bool,
        stencil: bool,
    ) -> Result<(), String> {
        self.replace_attachments(size, antialias, stencil, Some(MetalSurface::new(size)?))
    }

    fn replace_attachments(
        &mut self,
        size: (i32, i32),
        antialias: bool,
        stencil: bool,
        metal: Option<MetalSurface>,
    ) -> Result<(), String> {
        match Attachments::new(
            &self.gl,
            &self.context,
            self.framebuffer,
            size,
            antialias,
            stencil,
            metal,
        ) {
            Ok(new) => {
                std::mem::replace(&mut self.attachments, new).dispose(&self.gl);
                Ok(())
            }
            Err(error) => {
                self.attachments.attach(&self.gl);
                Err(error)
            }
        }
    }

    pub(super) fn read(&self) -> Result<Vec<u8>, String> {
        self.context.require_current()?;
        let (width, height) = self.size();
        self.read_canvas_region([0, 0, width, height])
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
        let size = self.size().into();
        if let Some(ms) = &self.attachments.multisample {
            self.resolve_canvas()?;
            self.with_target(ms.resolve, || self.read_region(size, rect))
        } else {
            self.read_region(size, rect)
        }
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

fn texture_parameters(gl: &glow::Context, target: u32) {
    unsafe {
        for (key, value) in [
            (glow::TEXTURE_MIN_FILTER, glow::LINEAR),
            (glow::TEXTURE_MAG_FILTER, glow::LINEAR),
            (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE),
            (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE),
        ] {
            gl.tex_parameter_i32(target, key, value as i32);
        }
    }
}

// The private context uses default UNPACK state and tightly packed RGBA8 rows.
fn rgba_texture(gl: &glow::Context, width: i32, height: i32, pixels: Option<&[u8]>) {
    texture_parameters(gl, glow::TEXTURE_2D);
    unsafe {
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

impl Attachments {
    fn new(
        gl: &glow::Context,
        context: &Context,
        framebuffer: glow::Framebuffer,
        size: (i32, i32),
        antialias: bool,
        stencil: bool,
        metal: Option<MetalSurface>,
    ) -> Result<Self, String> {
        unsafe {
            let color = gl.create_texture()?;
            let depth = gl
                .create_renderbuffer()
                .inspect_err(|_| gl.delete_texture(color))?;
            let mut pair = Self {
                color,
                depth,
                size,
                stencil,
                multisample: None,
                metal,
            };
            if let Err(error) = pair.initialize(gl, context, framebuffer, antialias) {
                pair.dispose(gl);
                return Err(error);
            }
            Ok(pair)
        }
    }

    fn dispose(self, gl: &glow::Context) {
        unsafe {
            if let Some(ms) = self.multisample {
                gl.delete_framebuffer(ms.resolve);
                gl.delete_renderbuffer(ms.color);
            }
            gl.delete_texture(self.color);
            gl.delete_renderbuffer(self.depth);
        }
    }

    fn color_target(&self) -> u32 {
        if self.metal.is_some() {
            glow::TEXTURE_RECTANGLE
        } else {
            glow::TEXTURE_2D
        }
    }

    fn initialize(
        &mut self,
        gl: &glow::Context,
        context: &Context,
        framebuffer: glow::Framebuffer,
        antialias: bool,
    ) -> Result<(), String> {
        let (width, height) = self.size;
        let target = self.color_target();
        unsafe {
            // Only guest TEXTURE_2D bindings may need restoring on this private context.
            let previous = if self.metal.is_some() {
                None
            } else {
                gl.get_parameter_texture(glow::TEXTURE_BINDING_2D)
            };
            gl.bind_texture(target, Some(self.color));
            let result = check(gl).and_then(|_| self.allocate_color(gl, context));
            gl.bind_texture(target, previous);
            result?;
            let samples = if antialias {
                let ms = self.multisample.insert(Multisample::new(gl)?);
                gl.bind_renderbuffer(glow::RENDERBUFFER, Some(ms.color));
                gl.renderbuffer_storage_multisample(
                    glow::RENDERBUFFER,
                    SAMPLES,
                    glow::RGBA8,
                    width,
                    height,
                );
                gl.bind_framebuffer(glow::FRAMEBUFFER, Some(ms.resolve));
                self.attach_color_texture(gl);
                let result = complete(gl);
                gl.bind_framebuffer(glow::FRAMEBUFFER, Some(framebuffer));
                result?;
                SAMPLES
            } else {
                0
            };
            gl.bind_renderbuffer(glow::RENDERBUFFER, Some(self.depth));
            let format = if self.stencil {
                glow::DEPTH24_STENCIL8
            } else {
                glow::DEPTH_COMPONENT24
            };
            gl.renderbuffer_storage_multisample(glow::RENDERBUFFER, samples, format, width, height);
            gl.bind_renderbuffer(glow::RENDERBUFFER, None);
            self.attach(gl);
            complete(gl)?;
        }
        self.clear(gl)
    }

    fn allocate_color(&self, gl: &glow::Context, context: &Context) -> Result<(), String> {
        let (width, height) = self.size;
        let target = self.color_target();
        unsafe {
            if let Some(metal) = &self.metal {
                texture_parameters(gl, target);
                // CGLIOSurface.h: rectangle plane 0, four bytes per pixel, no conversion.
                let code = CGLTexImageIOSurface2D(
                    context.0,
                    target,
                    glow::RGBA8,
                    width,
                    height,
                    glow::BGRA,
                    glow::UNSIGNED_INT_8_8_8_8_REV,
                    &*metal.storage,
                    0,
                );
                check(gl)?;
                if code != 0 {
                    return Err(format!("CGLTexImageIOSurface2D failed ({code})"));
                }
            } else {
                rgba_texture(gl, width, height, None);
                check(gl)?;
            }
        }
        Ok(())
    }

    fn attach_color_texture(&self, gl: &glow::Context) {
        unsafe {
            gl.framebuffer_texture_2d(
                glow::FRAMEBUFFER,
                glow::COLOR_ATTACHMENT0,
                self.color_target(),
                Some(self.color),
                0,
            );
        }
    }

    fn attach(&self, gl: &glow::Context) {
        unsafe {
            if let Some(ms) = &self.multisample {
                gl.framebuffer_renderbuffer(
                    glow::FRAMEBUFFER,
                    glow::COLOR_ATTACHMENT0,
                    glow::RENDERBUFFER,
                    Some(ms.color),
                );
            } else {
                self.attach_color_texture(gl);
            }
            gl.framebuffer_renderbuffer(
                glow::FRAMEBUFFER,
                glow::DEPTH_ATTACHMENT,
                glow::RENDERBUFFER,
                Some(self.depth),
            );
            gl.framebuffer_renderbuffer(
                glow::FRAMEBUFFER,
                glow::STENCIL_ATTACHMENT,
                glow::RENDERBUFFER,
                self.stencil.then_some(self.depth),
            );
        }
    }

    fn clear(&self, gl: &glow::Context) -> Result<(), String> {
        let (width, height) = self.size;
        unsafe {
            gl.viewport(0, 0, width, height);
            gl.disable(glow::SCISSOR_TEST);
            gl.color_mask(true, true, true, true);
            gl.depth_mask(true);
            gl.clear_color(0.0, 0.0, 0.0, 0.0);
            gl.clear_depth_f64(1.0);
            let mut mask = glow::COLOR_BUFFER_BIT | glow::DEPTH_BUFFER_BIT;
            if self.stencil {
                gl.stencil_mask(0xff);
                gl.clear_stencil(0);
                mask |= glow::STENCIL_BUFFER_BIT;
            }
            gl.clear(mask);
        }
        check(gl)
    }
}
