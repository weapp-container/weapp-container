//! Only bootstrap captures these callbacks. Each pair of invoke closures owns
//! one isolated canvas; no ID supplied by JavaScript can look up another one.
pub(super) use container_core::native_webgl::Layers;
use container_core::native_webgl::{
    encode_rgba_base64, env_composite_enabled, env_trace_enabled, Canvas, Reply, MAX_UPLOADS,
};
use rquickjs::{
    function::MutFn, Array, ArrayBuffer, Ctx, Function, IntoJs, Object, TypedArray, Value,
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

impl super::QuickJsEngine {
    /// Only the host can compose a layer after validating the receiver, page and node generation.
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

enum Presentation<'a> {
    Metal(&'a super::metal_preview::Registry, &'a str),
    Layer(&'a Layers, u64),
    Bitmap,
}

enum Command<'js> {
    Binary(ArrayBuffer<'js>, usize),
    Control(String),
}

fn invoke<'js>(
    ctx: Ctx<'js>,
    canvas: &RefCell<Canvas>,
    trace: bool,
    command: Command<'js>,
    args: Array<'js>,
) -> rquickjs::Result<Value<'js>> {
    // Snapshot the length once. Indexed getters may resize/detach the command or
    // earlier uploads, or reenter via the other callback. Resolve ALL of them
    // before borrowing the canvas or asking QuickJS for any backing pointer.
    let count = args.as_object().get::<_, usize>("length")?;
    if count > MAX_UPLOADS {
        return Ok(Value::new_bool(ctx, false));
    }
    let mut handles = Vec::with_capacity(count);
    for i in 0..count {
        handles.push(args.get::<ArrayBuffer>(i)?);
    }
    let outcome = {
        let mut canvas = canvas.borrow_mut();
        let mut buffers = Vec::with_capacity(count);
        for handle in &handles {
            // SAFETY: rooted in handles, on the owning VM thread. No guest code,
            // property access or JS allocation until synchronous GL consumption ends.
            let Some(bytes) = (unsafe { handle.as_bytes() }) else {
                return Ok(Value::new_bool(ctx, false));
            };
            buffers.push(bytes);
        }
        match &command {
            Command::Binary(buffer, len) => {
                // SAFETY: same lifetime and no-reentry constraint as uploads above.
                let Some(bytes) = (unsafe { buffer.as_bytes() }).and_then(|b| b.get(..*len)) else {
                    return Ok(Value::new_bool(ctx, false));
                };
                canvas.execute_binary(bytes, &buffers).map(|()| Reply::Ok)
            }
            Command::Control(json) => canvas.execute(json, &buffers),
        }
    };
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
}

fn create<'js>(
    ctx: Ctx<'js>,
    live: &Rc<Cell<usize>>,
    trace: bool,
    presentation: Presentation<'_>,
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
    // Object.prototype accessors must not observe either private callback.
    let result = Object::new_proto(ctx.clone(), None)?;
    result.set("renderer", canvas.renderer())?;
    result.set(
        "maxVertexTextureImageUnits",
        canvas.max_vertex_texture_units(),
    )?;
    result.set("maxTextureSize", canvas.max_texture_size())?;
    let canvas = Rc::new(RefCell::new(canvas));
    result.set("layer", matches!(presentation, Presentation::Layer(..)))?;
    match presentation {
        Presentation::Metal(registry, id) => {
            registry.attach(&ctx, &result, id, &canvas, premultiplied, trace)?;
        }
        Presentation::Layer(layers, id) => layers.register(id, &canvas),
        Presentation::Bitmap => {}
    }
    let binary = canvas.clone();
    result.set(
        "invokeBin",
        Function::new(
            ctx.clone(),
            MutFn::new(
                move |ctx: Ctx<'js>, buf: ArrayBuffer<'js>, len: usize, args: Array<'js>| {
                    invoke(ctx, &binary, trace, Command::Binary(buf, len), args)
                },
            ),
        )?,
    )?;
    result.set(
        "invoke",
        Function::new(
            ctx,
            MutFn::new(move |ctx: Ctx<'js>, json: String, args: Array<'js>| {
                invoke(ctx, &canvas, trace, Command::Control(json), args)
            }),
        )?,
    )?;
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

pub(super) fn install<'js>(
    ctx: &Ctx<'js>,
    layers: &Layers,
    registry: Option<super::metal_preview::Registry>,
) -> rquickjs::Result<()> {
    // QuickJS preview opts out; the V8 host still requires an explicit opt-in.
    if std::env::var_os("WEAPP_CONTAINER_WEBGL_GPU").as_deref() == Some(std::ffi::OsStr::new("0")) {
        return Ok(());
    }
    let trace = env_trace_enabled();
    let live = Rc::new(Cell::new(0));
    let layers = layers.clone();
    let composite = env_composite_enabled();
    let open = Function::new(
        ctx.clone(),
        move |ctx: Ctx<'js>, id: String, layer: bool, premultiplied: bool| {
            let presentation = if let Some(registry) = &registry {
                Presentation::Metal(registry, &id)
            } else if composite && layer {
                match id.parse::<u64>() {
                    Ok(id) if id != 0 => Presentation::Layer(&layers, id),
                    _ => Presentation::Bitmap,
                }
            } else {
                Presentation::Bitmap
            };
            create(ctx, &live, trace, presentation, premultiplied)
        },
    )?;
    ctx.globals().set("__container_host_webgl", open)?;
    ctx.globals().set(
        "__container_host_encode",
        Function::new(ctx.clone(), encode)?,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use rquickjs::{Context, Runtime};

    #[test]
    fn gpu_switch_controls_whether_quickjs_can_open_a_canvas() {
        let runtime = Runtime::new().unwrap();
        let context = Context::full(&runtime).unwrap();
        context.with(|ctx| {
            install(&ctx, &Layers::default(), None).unwrap();
            let installed: bool = ctx
                .eval("typeof __container_host_webgl === 'function' && typeof __container_host_encode === 'function'")
                .unwrap();
            let opt_out = std::env::var("WEAPP_CONTAINER_WEBGL_GPU").as_deref() == Ok("0");
            assert_eq!(installed, !opt_out);
        });
    }

    #[test]
    #[ignore = "requires accelerated macOS CGL and WEAPP_CONTAINER_WEBGL_GPU=1"]
    fn native_webgl_binary_hardware_triangle_and_target_readback() {
        assert_eq!(
            std::env::var("WEAPP_CONTAINER_WEBGL_GPU").as_deref(),
            Ok("1")
        );
        let runtime = Runtime::new().unwrap();
        let context = Context::full(&runtime).unwrap();
        let result: String = context.with(|ctx| {
            install(&ctx, &Layers::default(), None).unwrap();
            ctx.globals().set("composite", env_composite_enabled()).unwrap();
            ctx.eval(
                r#"(() => {
                    const gl = __container_host_webgl("1", true, false);
                    if (!gl || !gl.renderer) return "no hardware canvas";
                    if (gl.layer !== composite || gl.present !== undefined) return "wrong presentation";
                    const control = (op, buffers = []) => gl.invoke(JSON.stringify(op), buffers);
                    if (!control({op:"resize",width:4,height:4})) return "resize";
                    const info = JSON.parse(control({
                        op:"link", bindings:{position:0},
                        vertex:"attribute vec2 position; void main(){gl_Position=vec4(position,0.,1.);}",
                        fragment:"uniform vec4 tint; void main(){gl_FragColor=tint;}"
                    }));
                    if (!info.ok) return info.log;
                    const clear = new ArrayBuffer(36);
                    const c = new DataView(clear);
                    new Uint8Array(clear).set([87,1,1,0]);
                    c.setUint32(4,0x4000,true);
                    c.setFloat32(8,1,true);
                    c.setFloat32(20,1,true);
                    c.setFloat32(24,1,true);
                    new Uint8Array(clear,28).set([1,1,1,1,1]);
                    if (!gl.invokeBin(clear,36,[])) return "clear";
                    const cmd = new ArrayBuffer(128);
                    const d = new DataView(cmd);
                    const u = (off, n) => d.setUint32(off,n,true);
                    new Uint8Array(cmd).set([87,1,2,0]);
                    u(4,info.id); u(8,4); u(16,3); u(20,1);
                    d.setFloat64(32,1,true);
                    u(48,4); u(52,4);
                    new Uint8Array(cmd,56).set([8,15,1,0,1,0]);
                    u(64,0x901);
                    new Uint8Array(cmd,72).set([1,2,0,0]);
                    u(76,0x1406); u(80,8); u(92,1); u(96,1);
                    u(108,4);
                    new Float32Array(cmd,112).set([0,1,0,1]);
                    const verts = new Float32Array([-1,-1,1,-1,-1,1]).buffer;
                    if (gl.invokeBin(cmd,129,[verts]) || gl.invokeBin(cmd,127,[verts]))
                        return "bad length accepted";
                    const args = [verts];
                    Object.defineProperty(args,0,{get(){
                        control({op:"flush"});
                        d.setUint8(0,0);
                        return verts;
                    }});
                    if (gl.invokeBin(cmd,128,args)) return "ignored reentrant getter";
                    d.setUint8(0,87);
                    const detached = cmd.slice(0);
                    let moved;
                    const detach = [verts];
                    Object.defineProperty(detach,0,{get(){
                        moved = detached.transfer();
                        return verts;
                    }});
                    if (gl.invokeBin(detached,128,detach) || moved.byteLength !== 128)
                        return "detached command accepted";
                    if (!gl.invokeBin(cmd,128,[verts])) return "draw";
                    const read = (id,x,y) => new Uint8Array(control({
                        op:"readtarget",id,rect:[x,y,1,1]
                    })).join(",");
                    if (read(0,0,0) !== "0,255,0,255" || read(0,3,3) !== "255,0,0,255")
                        return "triangle coverage";
                    const color = {id:1,unit:0,allocVersion:1,dataVersion:1,upload:0,
                        width:4,height:4,min:9728,mag:9728,wrapS:33071,wrapT:33071};
                    if (!control({op:"depth",id:1,width:4,height:4}) ||
                        !control({op:"target",id:7,color,depth:1},[new ArrayBuffer(64)]))
                        return "attach target";
                    u(104,-1); // cache hit in the same canvas, now targeting an FBO
                    const target = new Uint8Array(132);
                    target.set([87,1,2,1,7,0,0,0]);
                    target.set(new Uint8Array(cmd,4),8);
                    if (!gl.invokeBin(target.buffer,132,[]) || read(7,0,0) !== "0,255,0,255" ||
                        read(7,3,3) !== "0,0,0,0" || read(0,3,3) !== "255,0,0,255")
                        return "target isolation";
                    const patch = new ArrayBuffer(40);
                    const view = new DataView(patch);
                    [0x00030157, 1, 1, 0, 2, 0, 3, 3, 1, 1].forEach((v,i)=>view.setUint32(i*4,v,true));
                    const red = new Uint8Array([255,0,0,255]).buffer;
                    for (const [at, bad] of [[3,1],[4,2],[8,2],[16,3],[24,-1],[28,4],[32,0],[36,2]]) {
                        const old = view.getUint32(at,true);
                        view.setUint32(at,bad,true);
                        if (gl.invokeBin(patch,40,[red])) return "bad patch field " + at;
                        view.setUint32(at,old,true);
                    }
                    if (gl.invokeBin(patch,39,[red]) || gl.invokeBin(patch,40,[]) ||
                        gl.invokeBin(patch,40,[red,red]) || gl.invokeBin(patch,40,[new ArrayBuffer(3)]) ||
                        read(7,3,3) !== "0,0,0,0") return "invalid patch changed pixels";
                    if (!gl.invokeBin(patch,40,[red]) || gl.invokeBin(patch,40,[red]) ||
                        read(7,3,3) !== "255,0,0,255" || read(7,0,0) !== "0,255,0,255")
                        return "patch version or rectangle";
                    control({op:"deletetexture",id:1});
                    if (gl.invokeBin(target.buffer,132,[])) return "stale target accepted";
                    const other = __container_host_webgl("1",false,false);
                    if (!other || other.layer !== false || other.invokeBin(cmd,128,[]))
                        return "cross-canvas handles";
                    return "renderer=" + gl.renderer;
                })()"#,
            )
            .unwrap()
        });
        assert!(result.starts_with("renderer="), "{result}");
        assert!(
            !result.to_ascii_lowercase().contains("software"),
            "{result}"
        );
        eprintln!("native-webgl: {result}");
    }
}
