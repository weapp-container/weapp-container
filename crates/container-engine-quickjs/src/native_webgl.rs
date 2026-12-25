//! Explicit, local-only QuickJS WebGL acceleration. Each JS canvas retains its own
//! native closure, not an application-controlled object ID or a shared context.
mod draw;
mod packet;
mod surface;

use base64::prelude::{Engine as _, BASE64_STANDARD};
use glow::HasContext;
use packet::{Clear, Command, Draw};
use rquickjs::IntoJs;
use rquickjs::{function::MutFn, Array, ArrayBuffer, Ctx, Function, Object, TypedArray, Value};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    rc::{Rc, Weak},
};

#[derive(Clone, Default)]
pub(super) struct Layers(Rc<RefCell<BTreeMap<u64, Weak<RefCell<Canvas>>>>>);

impl super::QuickJsEngine {
    /// 只由已经验证接收者、页面与结点代次的宿主调用。画布纹理不会跨运行域共享。
    pub fn compose_webgl(
        &self,
        context: u64,
        size: [u32; 2],
        background: &[u8],
        revision: u64,
        rect: [f32; 4],
        capture: bool,
    ) -> Result<Option<Vec<u8>>, String> {
        let layer = self
            .native
            .as_ref()
            .and_then(|vm| vm.webgl.0.borrow().get(&context).and_then(Weak::upgrade))
            .ok_or("retired WebGL layer")?;
        let mut c = layer.try_borrow_mut().map_err(|_| "WebGL layer busy")?;
        let _guard = c.surface.current()?;
        if !capture || c.background != Some(revision) {
            let premultiplied = c.premultiplied;
            c.surface
                .compose(size[0], size[1], background, revision, rect, premultiplied)?;
            c.background = Some(revision);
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

struct Canvas {
    surface: surface::Surface,
    pipeline: draw::Pipeline,
    live: Rc<Cell<usize>>,
    trace: bool,
    draws: u64,
    reads: u64,
    composites: u64,
    captures: u64,
    background: Option<u64>,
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
                "native-webgl: draws={} readbacks={} gpu_composites={} snapshot_reads={} vbo_uploads={} vbo_reuses={} tex_uploads={} tex_sub_uploads={} tex_reuses={}",
                self.draws,
                self.reads,
                self.composites,
                self.captures,
                s.vbo_uploads,
                s.vbo_reuses,
                s.tex_uploads,
                s.tex_sub_uploads,
                s.tex_reuses
            );
        }
    }
}

enum Reply {
    Ok,
    Pixels(Vec<u8>),
    Shader(Result<serde_json::Value, String>),
}

impl Canvas {
    fn execute(&mut self, json: &str, handles: &[ArrayBuffer<'_>]) -> Result<Reply, String> {
        if json.len() > 256 * 1024 {
            return Err("command budget exceeded".into());
        }
        let cmd: Command = serde_json::from_str(json).map_err(|e| e.to_string())?;
        let _guard = self.surface.current()?;
        match cmd {
            Command::Resize { width, height } => self.surface.resize(width, height)?,
            Command::Clear(clear) => {
                if !clear.valid() {
                    return Err("invalid clear".into());
                }
                draw::clear(&self.surface.gl, &clear)?;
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
            Command::Draw(command) => {
                let mut buffers = Vec::with_capacity(handles.len());
                let mut bytes = 0;
                for handle in handles {
                    // SAFETY: All conversions and JS property reads finished before execute.
                    // No calls into JS until the driver consumed these slices synchronously.
                    let buffer = unsafe { handle.as_bytes() }.ok_or("detached buffer")?;
                    bytes += buffer.len();
                    if bytes > 32 * 1024 * 1024 {
                        return Err("upload budget exceeded".into());
                    }
                    buffers.push(buffer);
                }
                command.validate(&buffers, &self.pipeline)?;
                self.pipeline.draw(&self.surface.gl, &command, &buffers)?;
                self.draws += 1;
                if self.trace && self.draws == 1 {
                    eprintln!("native-webgl: renderer={} first_draw={} instances={} upload_bytes={} depth={}",
                        self.surface.renderer, command.count, command.instances, bytes, command.depth_func.is_some());
                }
            }
        }
        Ok(Reply::Ok)
    }
}

fn create<'js>(
    ctx: Ctx<'js>,
    live: &Rc<Cell<usize>>,
    trace: bool,
    layers: &Layers,
    context: Option<u64>,
    premultiplied: bool,
) -> rquickjs::Result<Value<'js>> {
    if live.get() >= 4 {
        return Ok(Value::new_null(ctx));
    }
    let surface = match surface::Surface::new() {
        Ok(surface) => surface,
        Err(error) => {
            if trace {
                eprintln!("native-webgl: unavailable ({error}); using software");
            }
            return Ok(Value::new_null(ctx));
        }
    };
    // 私有句柄不能经过客体为 Object.prototype 设置的访问器。
    let result = Object::new_proto(ctx.clone(), None)?;
    result.set("renderer", surface.renderer.as_str())?;
    result.set("maxVertexTextureImageUnits", surface.max_vertex_texture_units)?;
    result.set("maxTextureSize", surface.max_texture_size)?;
    live.set(live.get() + 1);
    let canvas = Rc::new(RefCell::new(Canvas {
        surface,
        pipeline: draw::Pipeline::new(),
        live: live.clone(),
        trace,
        draws: 0,
        reads: 0,
        composites: 0,
        captures: 0,
        background: None,
        premultiplied,
    }));
    result.set("layer", context.is_some())?;
    if let Some(id) = context {
        let mut registry = layers.0.borrow_mut();
        registry.retain(|_, weak| weak.strong_count() > 0);
        registry.insert(id, Rc::downgrade(&canvas));
    }
    let invoke = Function::new(
        ctx,
        MutFn::new(
            move |ctx: Ctx<'js>, json: String, args: Array<'js>| -> rquickjs::Result<Value<'js>> {
                if args.len() > 25 {
                    return Ok(Value::new_bool(ctx, false));
                }
                let buffers = args
                    .iter::<ArrayBuffer>()
                    .collect::<rquickjs::Result<Vec<_>>>()?;
                let outcome = canvas.borrow_mut().execute(&json, &buffers);
                match outcome {
                    Ok(Reply::Ok) => Ok(Value::new_bool(ctx, true)),
                    Ok(Reply::Shader(result)) => result
                        .unwrap_or_else(|log| serde_json::json!({"ok":false,"log":log}))
                        .to_string()
                        .into_js(&ctx),
                    Ok(Reply::Pixels(pixels)) => Ok(ArrayBuffer::new(ctx, pixels)?.into_value()),
                    Err(error) => {
                        if trace {
                            eprintln!("native-webgl: rejected command: {error}");
                        }
                        Ok(Value::new_bool(ctx, false))
                    }
                }
            },
        ),
    )?;
    result.set("invoke", invoke)?;
    Ok(result.into_value())
}

fn encode(
    pixels: TypedArray<'_, u8>,
    premultiplied: bool,
    offset: usize,
    length: usize,
) -> rquickjs::Result<String> {
    let invalid =
        || rquickjs::Error::new_from_js_message("pixels", "RGBA", "invalid native bitmap range");
    if length > 4 * 1024 * 1024 || !length.is_multiple_of(4) {
        return Err(invalid());
    }
    // SAFETY: no guest code runs while the view is borrowed. Preserve raw readPixels data.
    let bytes = unsafe { pixels.as_bytes() }
        .and_then(|p| p.get(offset..offset.checked_add(length)?))
        .ok_or_else(invalid)?;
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

pub(super) fn install<'js>(ctx: &Ctx<'js>, layers: &Layers) -> rquickjs::Result<()> {
    if std::env::var_os("WEAPP_CONTAINER_WEBGL_GPU").as_deref() != Some(std::ffi::OsStr::new("1")) {
        return Ok(());
    }
    let trace = std::env::var_os("WEAPP_CONTAINER_WEBGL_TRACE").as_deref()
        == Some(std::ffi::OsStr::new("1"));
    let live = Rc::new(Cell::new(0));
    let layers = layers.clone();
    let enabled = std::env::var_os("WEAPP_CONTAINER_WEBGL_COMPOSITE").as_deref()
        == Some(std::ffi::OsStr::new("1"));
    let open = Function::new(
        ctx.clone(),
        move |ctx: Ctx<'js>, id: String, layer: bool, premultiplied: bool| {
            let context = if enabled && layer {
                id.parse::<u64>().ok()
            } else {
                None
            };
            create(ctx, &live, trace, &layers, context, premultiplied)
        },
    )?;
    ctx.globals().set("__container_host_webgl", open)?;
    ctx.globals().set(
        "__container_host_encode",
        Function::new(ctx.clone(), encode)?,
    )
}
