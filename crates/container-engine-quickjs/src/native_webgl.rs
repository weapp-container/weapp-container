//! Bootstrap binds each callback pair to a single canvas. Page callbacks
//! expire with the host lease; the game screen is owned by its callbacks.
pub(super) use container_core::native_webgl::Layers;
use container_core::native_webgl::{
    encode_rgba_base64, env_composite_enabled, env_trace_enabled, Canvas, Reply, MAX_UPLOADS,
};
use rquickjs::{
    function::MutFn, Array, ArrayBuffer, Ctx, Function, IntoJs, Object, TypedArray, Value,
};
use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
};

impl super::QuickJsEngine {
    /// Transfer the pending native canvas to its validated page owner exactly once.
    pub fn take_webgl_lease(&self, id: u64) -> Option<container_core::native_webgl::CanvasLease> {
        self.native.as_ref()?.webgl.take_lease(id)
    }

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

struct Presentation<'a> {
    name: &'a str,
    layers: &'a Layers,
    composite: bool,
    metal: Option<&'a super::metal_preview::Registry>,
}

#[derive(Clone)]
enum Binding {
    Page(Weak<RefCell<Canvas>>),
    Game(Rc<RefCell<Canvas>>),
}

enum Command<'js> {
    Binary(ArrayBuffer<'js>, usize),
    Control(String),
}

// Indexed getters may resize/detach earlier buffers or reenter another callback.
// Finish all JS reads before taking backing pointers or borrowing a canvas.
fn with_uploads<'js, T>(
    args: Array<'js>,
    limit: usize,
    consume: impl FnOnce(&[&[u8]]) -> Option<T>,
) -> rquickjs::Result<Option<T>> {
    let count = args.as_object().get::<_, usize>("length")?;
    if count > limit {
        return Ok(None);
    }
    let mut handles = Vec::with_capacity(count);
    for i in 0..count {
        handles.push(args.get::<ArrayBuffer>(i)?);
    }
    let mut buffers = [&[][..]; MAX_UPLOADS];
    for (slot, handle) in buffers.iter_mut().zip(&handles) {
        // SAFETY: handles are rooted on the VM thread and both consumers run
        // synchronously without JS calls or allocations until they return.
        let Some(bytes) = (unsafe { handle.as_bytes() }) else {
            return Ok(None);
        };
        *slot = bytes;
    }
    Ok(consume(&buffers[..count]))
}

fn invoke<'js>(
    ctx: Ctx<'js>,
    binding: &Binding,
    trace: bool,
    command: Command<'js>,
    args: Array<'js>,
) -> rquickjs::Result<Value<'js>> {
    let limit = match command {
        Command::Binary(..) => MAX_UPLOADS,
        Command::Control(_) => 1,
    };
    let Some(outcome) = with_uploads(args, limit, |buffers| {
        let page;
        let canvas = match binding {
            Binding::Page(weak) => {
                page = weak.upgrade()?;
                &page
            }
            Binding::Game(game) => game,
        };
        let mut canvas = canvas.try_borrow_mut().ok()?;
        Some(match &command {
            Command::Binary(buffer, len) => {
                // SAFETY: all guest accessors have completed; no reentry until execution ends.
                let bytes = unsafe { buffer.as_bytes() }?.get(..*len)?;
                canvas.execute_binary(bytes, buffers).map(|()| Reply::Ok)
            }
            Command::Control(json) => canvas.execute(json, buffers),
        })
    })?
    else {
        return Ok(Value::new_bool(ctx, false));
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
    let id = match presentation.name {
        "game" => None,
        name => match name.parse::<u64>() {
            Ok(id) if id != 0 => Some(id),
            _ => return Ok(Value::new_null(ctx)),
        },
    };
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
    result.set("maxTextureImageUnits", canvas.max_texture_units())?;
    result.set("maxTextureSize", canvas.max_texture_size())?;
    let canvas = Rc::new(RefCell::new(canvas));
    result.set(
        "layer",
        id.is_some() && presentation.metal.is_none() && presentation.composite,
    )?;
    if let Some(registry) = presentation.metal {
        registry.attach(
            &ctx,
            &result,
            presentation.name,
            &canvas,
            premultiplied,
            trace,
        )?;
    }
    let binding = if id.is_some() {
        Binding::Page(Rc::downgrade(&canvas))
    } else {
        Binding::Game(canvas.clone())
    };
    let binary = binding.clone();
    result.set(
        "invokeBin",
        Function::new(
            ctx.clone(),
            MutFn::new(
                move |ctx: Ctx<'js>, buf: ArrayBuffer<'js>, len: f64, args: Array<'js>| {
                    if len != f64::from(len as u32) {
                        return Ok(Value::new_bool(ctx, false));
                    }
                    invoke(
                        ctx,
                        &binary,
                        trace,
                        Command::Binary(buf, len as usize),
                        args,
                    )
                },
            ),
        )?,
    )?;
    result.set(
        "invoke",
        Function::new(
            ctx,
            MutFn::new(move |ctx: Ctx<'js>, json: String, args: Array<'js>| {
                invoke(ctx, &binding, trace, Command::Control(json), args)
            }),
        )?,
    )?;
    if let Some(id) = id {
        // Lease ownership is independent of bitmap, composite or Metal presentation.
        presentation.layers.register(id, &canvas);
    }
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
    let pixels = with_uploads(images, 9, |inputs| {
        // SAFETY: all image getters have finished; the filter owns its output.
        let packet = unsafe { command.as_bytes() }?;
        container_core::software_filter::execute(packet, inputs)
    })?;
    match pixels {
        Some(output) => Ok(ArrayBuffer::new(ctx, output)?.into_value()),
        None => Ok(Value::new_null(ctx)),
    }
}

pub(super) fn install<'js>(
    ctx: &Ctx<'js>,
    layers: &Layers,
    registry: Option<super::metal_preview::Registry>,
) -> rquickjs::Result<()> {
    // QuickJS preview opts out; CPU filters are an independent explicit opt-in.
    let gpu =
        std::env::var_os("WEAPP_CONTAINER_WEBGL_GPU").as_deref() != Some(std::ffi::OsStr::new("0"));
    let cpu = container_core::software_filter::enabled();
    if cpu {
        ctx.globals().set(
            "__container_host_cpu_filter",
            Function::new(ctx.clone(), cpu_filter)?,
        )?;
    }
    if gpu || cpu {
        ctx.globals().set(
            "__container_host_encode",
            Function::new(ctx.clone(), encode)?,
        )?;
    }
    if !gpu {
        return Ok(());
    }
    let trace = env_trace_enabled();
    let live = Rc::new(Cell::new(0));
    let layers = layers.clone();
    let composite = env_composite_enabled();
    let open = Function::new(
        ctx.clone(),
        move |ctx: Ctx<'js>, id: String, layer: bool, premultiplied: bool| {
            let presentation = Presentation {
                name: &id,
                layers: &layers,
                composite: composite && layer,
                metal: registry.as_ref(),
            };
            create(ctx, &live, trace, presentation, premultiplied)
        },
    )?;
    ctx.globals().set("__container_host_webgl", open)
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
            let gpu = std::env::var("WEAPP_CONTAINER_WEBGL_GPU").as_deref() != Ok("0");
            let cpu = container_core::software_filter::enabled();
            let installed = |name: &str| {
                ctx.eval::<bool, _>(format!("typeof {name} === 'function'"))
                    .unwrap()
            };
            assert_eq!(installed("__container_host_webgl"), gpu);
            assert_eq!(installed("__container_host_cpu_filter"), cpu);
            assert_eq!(installed("__container_host_encode"), gpu || cpu);
        });
    }

    #[test]
    fn filter_rechecks_command_and_earlier_uploads_after_indexed_getters() {
        let runtime = Runtime::new().unwrap();
        let context = Context::full(&runtime).unwrap();
        context.with(|ctx| {
            ctx.globals().set("filter", Function::new(ctx.clone(), cpu_filter).unwrap()).unwrap();
            let result: String = ctx.eval(r#"(() => {
                const tape = new Float64Array([
                    2,1,1,0,0,1,1,15,0,0, 1,1,33071,33071,0,
                    1,0,4,1,0,0,1,0, 3,0,0,1,2,0,1,0,2,1
                ]).buffer;
                const target = new ArrayBuffer(4), texture = new ArrayBuffer(4);
                const pixels = filter(tape,[target,texture]);
                if (new Uint8Array(pixels).join() !== "255,0,0,255" ||
                    new Uint8Array(target).join() !== "0,0,0,0") return "invalid filter output";
                for (const index of [0,1]) {
                    const buffers = [tape.slice(0),target.slice(0)];
                    const args = [buffers[1],texture];
                    Object.defineProperty(args,1,{get(){buffers[index].transfer();return texture;}});
                    if (filter(buffers[0],args) !== null || buffers[index].byteLength) return "accepted detached input";
                }
                const excess = new Array(10);
                Object.defineProperty(excess,0,{get(){throw Error("read over-budget image")}});
                return filter(tape,excess) === null ? "ok" : "over-budget filter";
            })()"#).unwrap();
            assert_eq!(result, "ok");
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
            let layers = Layers::default();
            install(&ctx, &layers, None).unwrap();
            ctx.globals().set("composite", env_composite_enabled()).unwrap();
            let result: String = ctx.eval(
                r#"(() => {
                    const gl = __container_host_webgl("1", true, false);
                    if (!gl || !gl.renderer) return "no hardware canvas";
                    if (gl.layer !== composite || gl.present !== undefined) return "wrong presentation";
                    if (!(gl.maxTextureImageUnits >= 1 && gl.maxTextureImageUnits <= 16)) return "sampler cap";
                    globalThis.page = gl;
                    const control = (op, buffers = []) => gl.invoke(JSON.stringify(op), buffers);
                    if (!control({op:"resize",width:4,height:4,stencil:true,antialias:false})) return "resize";
                    const info = JSON.parse(control({
                        op:"link", bindings:{position:0},
                        vertex:"attribute vec2 position; void main(){gl_Position=vec4(position,0.,1.);}",
                        fragment:"uniform vec4 tint; void main(){gl_FragColor=tint;}"
                    }));
                    if (!info.ok) return info.log;
                    const clear = new ArrayBuffer(36);
                    const c = new DataView(clear);
                    new Uint8Array(clear).set([87,1,1,0]);
                    c.setUint32(4,0x4400,true);
                    c.setFloat32(8,1,true);
                    c.setFloat32(20,1,true);
                    c.setFloat32(24,1,true);
                    new Uint8Array(clear,28).set([1,1,1,1,1,0,7,255]);
                    c.setUint8(30,2);
                    if (gl.invokeBin(clear,36,[])) return "invalid clear mask";
                    c.setUint8(30,1);
                    if (gl.invokeBin(clear,35,[]) || gl.invokeBin(clear,36,[clear])) return "invalid clear inputs";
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
                    for (const length of [129,127,128.5,2**32+128]) {
                        if (gl.invokeBin(cmd,length,[verts])) return "bad length accepted";
                    }
                    for (const [offset, bad] of [[56,128],[57,16],[58,2],[59,17],[60,2],[62,1],[72,2],[75,1],[111,1]]) {
                        const old = d.getUint8(offset);
                        d.setUint8(offset,bad);
                        if (gl.invokeBin(cmd,128,[verts])) return "bad draw field " + offset;
                        d.setUint8(offset,old);
                    }
                    const excess = new Array(34);
                    Object.defineProperty(excess,0,{get(){throw Error("read over-budget upload")}});
                    if (gl.invokeBin(cmd,128,excess)) return "too many binary uploads";
                    excess.length = 2;
                    if (control({op:"flush"},excess)) return "too many control uploads";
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
                    const masked = new Uint8Array(147);
                    masked.set(new Uint8Array(cmd,0,68));
                    masked[56] |= 0x40;
                    masked.set([7,255,255],68);
                    const state = new DataView(masked.buffer);
                    [0x202,0x1e00,0x1e00,0x1e00,0x202,0x1e00,0x1e00,0x1e00].forEach(
                        (v,i)=>state.setUint16(71+i*2,v,true));
                    masked.set(new Uint8Array(cmd,68),87);
                    state.setInt32(123,-1,true);
                    state.setFloat32(135,0,true);
                    state.setFloat32(139,1,true);
                    masked[68] = 6;
                    if (gl.invokeBin(masked.buffer,146,[]) || !gl.invokeBin(masked.buffer,147,[]) ||
                        read(0,0,0) !== "0,255,0,255") return "stencil mismatch";
                    masked[68] = 7;
                    if (!gl.invokeBin(masked.buffer,147,[]) || read(0,0,0) !== "0,0,255,255")
                        return "stencil match";
                    const color = {id:1,unit:0,allocVersion:1,dataVersion:1,upload:0,
                        width:4,height:4,min:9728,mag:9728,wrapS:33071,wrapT:33071};
                    if (!control({op:"depth",id:1,width:4,height:4,format:"depth16"}) ||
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
                    const other = __container_host_webgl("2",false,false);
                    if (!other || other.layer !== false || other.invokeBin(cmd,128,[]))
                        return "cross-canvas handles";
                    return "renderer=" + gl.renderer;
                })()"#,
            )
            .unwrap();
            if result.starts_with("renderer=") {
                let lease = layers.take_lease(1).unwrap();
                assert!(layers.take_lease(1).is_none());
                assert!(ctx.eval::<bool, _>(r#"page.invoke('{"op":"flush"}',[])"#).unwrap());
                drop(lease);
                assert!(!ctx.eval::<bool, _>(r#"page.invoke('{"op":"flush"}',[])"#).unwrap());
            }
            result
        });
        assert!(result.starts_with("renderer="), "{result}");
        assert!(
            !result.to_ascii_lowercase().contains("software"),
            "{result}"
        );
        eprintln!("native-webgl: {result}");
    }
}
