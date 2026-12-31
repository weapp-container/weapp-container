//! QuickJS 侧原生 WebGL 绑定适配器，复用 `container_core::native_webgl` 共享后端。

use container_core::native_webgl::{
    encode_rgba_base64, env_composite_enabled, env_gpu_enabled, env_trace_enabled, Canvas, Reply,
    MAX_DRAW_INPUTS,
};
use rquickjs::{
    function::MutFn, Array, ArrayBuffer, Ctx, Function, IntoJs, Object, TypedArray, Value,
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

pub(super) use container_core::native_webgl::Layers;

impl super::QuickJsEngine {
    /// 把原生上下文的所有权从待绑定表转交给页面的接收器。
    pub fn take_webgl_lease(&self, id: u64) -> Option<container_core::native_webgl::CanvasLease> {
        self.native.as_ref()?.webgl.take_lease(id)
    }

    /// 只由已经验证接收者、页面与结点代次的宿主调用。画布纹理不会跨运行域共享。
    pub fn compose_webgl(
        &self,
        context: u64,
        size: [u32; 2],
        background: &[u8],
        revision: u64,
        rect: [f32; 6],
        capture: bool,
    ) -> Result<Option<Vec<u8>>, String> {
        let layers = &self.native.as_ref().ok_or("retired WebGL layer")?.webgl;
        layers.compose_webgl(context, size, background, revision, rect, capture)
    }
}

fn create<'js>(
    ctx: Ctx<'js>,
    live: &Rc<Cell<usize>>,
    trace: bool,
    layers: &Layers,
    context: u64,
    composite: bool,
    premultiplied: bool,
) -> rquickjs::Result<Value<'js>> {
    let canvas = match Canvas::open(live, trace, premultiplied) {
        Ok(canvas) => canvas,
        Err(error) => {
            if trace {
                eprintln!("native-webgl: unavailable ({error}); using software");
            }
            return Ok(Value::new_null(ctx));
        }
    };
    // 私有句柄不能经过客体为 Object.prototype 设置的访问器。
    let result = Object::new_proto(ctx.clone(), None)?;
    result.set("renderer", canvas.renderer())?;
    result.set(
        "maxVertexTextureImageUnits",
        canvas.max_vertex_texture_units(),
    )?;
    result.set("maxTextureImageUnits", canvas.max_texture_units())?;
    result.set("maxTextureSize", canvas.max_texture_size())?;
    let canvas = Rc::new(RefCell::new(canvas));
    result.set("layer", composite)?;
    layers.register(context, &canvas);
    let canvas = Rc::downgrade(&canvas);
    let canvas_bin = canvas.clone();
    let invoke_bin = Function::new(
        ctx.clone(),
        MutFn::new(
            move |ctx: Ctx<'js>,
                  cmd_buf: ArrayBuffer<'js>,
                  cmd_len: usize,
                  args: Array<'js>|
                  -> rquickjs::Result<Value<'js>> {
                if args.len() > MAX_DRAW_INPUTS {
                    return Ok(Value::new_bool(ctx, false));
                }
                let Some(cmd_all) = (unsafe { cmd_buf.as_bytes() }) else {
                    return Ok(Value::new_bool(ctx, false));
                };
                let Some(cmd_bytes) = cmd_all.get(..cmd_len) else {
                    return Ok(Value::new_bool(ctx, false));
                };
                let handles = args
                    .iter::<ArrayBuffer>()
                    .collect::<rquickjs::Result<Vec<_>>>()?;
                let mut buffers = Vec::with_capacity(handles.len());
                for handle in &handles {
                    // SAFETY: All conversions finished before execute_binary; no guest JS runs during execution.
                    let Some(bytes) = (unsafe { handle.as_bytes() }) else {
                        return Ok(Value::new_bool(ctx, false));
                    };
                    buffers.push(bytes);
                }
                let Some(canvas) = canvas_bin.upgrade() else {
                    return Ok(Value::new_bool(ctx, false));
                };
                let outcome = canvas.borrow_mut().execute_binary(cmd_bytes, &buffers);
                match outcome {
                    Ok(()) => Ok(Value::new_bool(ctx, true)),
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
    let invoke = Function::new(
        ctx,
        MutFn::new(
            move |ctx: Ctx<'js>, json: String, args: Array<'js>| -> rquickjs::Result<Value<'js>> {
                if args.len() > MAX_DRAW_INPUTS {
                    return Ok(Value::new_bool(ctx, false));
                }
                let handles = args
                    .iter::<ArrayBuffer>()
                    .collect::<rquickjs::Result<Vec<_>>>()?;
                let mut buffers = Vec::with_capacity(handles.len());
                for handle in &handles {
                    // SAFETY: All conversions and JS property reads finished before execute.
                    // No calls into JS until the driver consumed these slices synchronously.
                    let Some(bytes) = (unsafe { handle.as_bytes() }) else {
                        return Ok(Value::new_bool(ctx, false));
                    };
                    buffers.push(bytes);
                }
                let Some(canvas) = canvas.upgrade() else {
                    return Ok(Value::new_bool(ctx, false));
                };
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
    result.set("invokeBin", invoke_bin)?;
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
    // SAFETY: no guest code runs while the view is borrowed. Preserve raw readPixels data.
    let bytes = unsafe { pixels.as_bytes() }.ok_or_else(invalid)?;
    encode_rgba_base64(bytes, premultiplied, offset, length).map_err(|_| invalid())
}

fn cpu_filter<'js>(
    ctx: Ctx<'js>,
    command: ArrayBuffer<'js>,
    images: Array<'js>,
) -> rquickjs::Result<Value<'js>> {
    if !(1..=9).contains(&images.len()) {
        return Ok(Value::new_null(ctx));
    }
    // 所有参数先完成转换。进入只读借用后不能再触发 JS 访问器或内存分离。
    let handles = images
        .iter::<ArrayBuffer>()
        .collect::<rquickjs::Result<Vec<_>>>()?;
    let pixels = {
        let mut inputs = Vec::with_capacity(handles.len());
        for image in &handles {
            // SAFETY: handles remain rooted and the synchronous executor does not re-enter JS.
            let Some(bytes) = (unsafe { image.as_bytes() }) else {
                return Ok(Value::new_null(ctx));
            };
            inputs.push(bytes);
        }
        // SAFETY: all guest conversions have finished and the result owns independent bytes.
        let Some(packet) = (unsafe { command.as_bytes() }) else {
            return Ok(Value::new_null(ctx));
        };
        container_core::software_filter::execute(packet, &inputs)
    };
    match pixels {
        Some(output) => Ok(ArrayBuffer::new(ctx, output)?.into_value()),
        None => Ok(Value::new_null(ctx)),
    }
}

pub(super) fn install<'js>(ctx: &Ctx<'js>, layers: &Layers) -> rquickjs::Result<()> {
    let cpu = container_core::software_filter::enabled();
    let gpu = env_gpu_enabled();
    if cpu {
        ctx.globals().set("__container_host_cpu_filter", Function::new(ctx.clone(), cpu_filter)?)?;
    }
    if !gpu && !cpu {
        return Ok(());
    }
    ctx.globals().set(
        "__container_host_encode",
        Function::new(ctx.clone(), encode)?,
    )?;
    if !gpu {
        return Ok(());
    }
    let trace = env_trace_enabled();
    let live = Rc::new(Cell::new(0));
    let layers = layers.clone();
    let enabled = env_composite_enabled();
    let open = Function::new(
        ctx.clone(),
        move |ctx: Ctx<'js>, id: String, layer: bool, premultiplied: bool| {
            let Ok(context) = id.parse::<u64>() else {
                return Ok(Value::new_null(ctx));
            };
            create(ctx, &live, trace, &layers, context, enabled && layer, premultiplied)
        },
    )?;
    ctx.globals().set("__container_host_webgl", open)
}
