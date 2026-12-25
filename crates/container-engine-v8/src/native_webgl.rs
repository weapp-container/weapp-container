//! V8 侧原生 WebGL 绑定适配器，复用 `container_core::native_webgl` 共享后端。

use container_core::native_webgl::{
    encode_rgba_base64, env_composite_enabled, env_gpu_enabled, env_trace_enabled, Canvas, Layers,
    PrewarmedSurface, Reply,
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

struct CanvasEntry {
    canvas: Rc<RefCell<Canvas>>,
    trace: bool,
}

/// 归属于单个 `NativeV8` 实例的原生 WebGL 宿主状态；声明在 `isolate` 之后以保证回调指针有效。
pub(crate) struct Host {
    pub(crate) layers: Layers,
    live: Rc<Cell<usize>>,
    trace: bool,
    composite: bool,
    // Box keeps each CanvasEntry at a stable address for V8 External callbacks even if Vec grows.
    #[allow(clippy::vec_box)]
    canvases: RefCell<Vec<Box<CanvasEntry>>>,
    prewarm: RefCell<Option<PrewarmedSurface>>,
}

impl Default for Host {
    fn default() -> Self {
        Self {
            layers: Layers::default(),
            live: Rc::new(Cell::new(0)),
            trace: env_trace_enabled(),
            composite: env_composite_enabled(),
            canvases: RefCell::new(Vec::new()),
            prewarm: RefCell::new(None),
        }
    }
}

impl Host {
    /// 在 V8 上下文全局对象上安装私有原生 WebGL 工厂与像素编码回调（仅在显式开启时生效）。
    pub(crate) fn install(
        &self,
        scope: &mut v8::PinScope,
        context: v8::Local<v8::Context>,
    ) -> Option<()> {
        if !env_gpu_enabled() {
            return Some(());
        }
        *self.prewarm.borrow_mut() = Some(PrewarmedSurface::spawn(self.composite));
        let external = v8::External::new(scope, (self as *const Host).cast_mut().cast());
        let open = v8::Function::builder(Self::open_callback)
            .data(external.into())
            .build(scope)?;
        let encode = v8::Function::builder(Self::encode_callback).build(scope)?;
        let global = context.global(scope);
        let open_key = v8::String::new(scope, "__container_host_webgl")?;
        let encode_key = v8::String::new(scope, "__container_host_encode")?;
        global.define_own_property(
            scope,
            open_key.into(),
            open.into(),
            v8::PropertyAttribute::NONE,
        )?;
        global.define_own_property(
            scope,
            encode_key.into(),
            encode.into(),
            v8::PropertyAttribute::NONE,
        )?;
        Some(())
    }

    fn open_callback(
        scope: &mut v8::PinScope,
        args: v8::FunctionCallbackArguments,
        mut rv: v8::ReturnValue,
    ) {
        let Ok(external) = v8::Local::<v8::External>::try_from(args.data()) else {
            rv.set(v8::null(scope).into());
            return;
        };
        // SAFETY: Host is boxed in NativeV8 after isolate and outlives all V8 callbacks.
        let host = unsafe { &*external.value().cast::<Host>() };
        let id = args
            .get(0)
            .to_string(scope)
            .map(|s| s.to_rust_string_lossy(scope))
            .unwrap_or_default();
        let layer = args.get(1).boolean_value(scope);
        let premultiplied = args.get(2).boolean_value(scope);
        let context = if host.composite && layer {
            id.parse::<u64>().ok()
        } else {
            None
        };
        let mut prewarm = host.prewarm.borrow_mut().take();
        let canvas = match Canvas::open_with_prewarm(
            &host.live,
            host.trace,
            premultiplied,
            prewarm.as_mut(),
        ) {
            Ok(canvas) => canvas,
            Err(error) => {
                if host.trace {
                    eprintln!("native-webgl: unavailable ({error}); using software");
                }
                rv.set(v8::null(scope).into());
                return;
            }
        };
        let renderer_str = canvas.renderer().to_owned();
        let max_vtf = canvas.max_vertex_texture_units();
        let max_tex = canvas.max_texture_size();
        let canvas = Rc::new(RefCell::new(canvas));
        if let Some(ctx_id) = context {
            host.layers.register(ctx_id, &canvas);
        }
        let mut entry = Box::new(CanvasEntry {
            canvas,
            trace: host.trace,
        });
        let entry_ptr = (&mut *entry as *mut CanvasEntry).cast();
        host.canvases.borrow_mut().push(entry);

        let result = v8::Object::with_prototype_and_properties(
            scope,
            v8::null(scope).into(),
            &[],
            &[],
        );
        let Some(renderer_key) = v8::String::new(scope, "renderer") else {
            return;
        };
        let Some(renderer_val) = v8::String::new(scope, &renderer_str) else {
            return;
        };
        let Some(vtf_key) = v8::String::new(scope, "maxVertexTextureImageUnits") else {
            return;
        };
        let Some(max_tex_key) = v8::String::new(scope, "maxTextureSize") else {
            return;
        };
        let Some(layer_key) = v8::String::new(scope, "layer") else {
            return;
        };
        let Some(invoke_key) = v8::String::new(scope, "invoke") else {
            return;
        };
        let Some(invoke_bin_key) = v8::String::new(scope, "invokeBin") else {
            return;
        };
        let entry_ext = v8::External::new(scope, entry_ptr);
        let Some(invoke_fn) = v8::Function::builder(Self::invoke_callback)
            .data(entry_ext.into())
            .build(scope)
        else {
            return;
        };
        let Some(invoke_bin_fn) = v8::Function::builder(Self::invoke_bin_callback)
            .data(entry_ext.into())
            .build(scope)
        else {
            return;
        };
        let _ = result.set(scope, renderer_key.into(), renderer_val.into());
        let _ = result.set(
            scope,
            vtf_key.into(),
            v8::Integer::new_from_unsigned(scope, max_vtf).into(),
        );
        let _ = result.set(
            scope,
            max_tex_key.into(),
            v8::Integer::new_from_unsigned(scope, max_tex).into(),
        );
        let _ = result.set(
            scope,
            layer_key.into(),
            v8::Boolean::new(scope, context.is_some()).into(),
        );
        let _ = result.set(scope, invoke_key.into(), invoke_fn.into());
        let _ = result.set(scope, invoke_bin_key.into(), invoke_bin_fn.into());
        rv.set(result.into());
    }

    fn invoke_bin_callback(
        scope: &mut v8::PinScope,
        args: v8::FunctionCallbackArguments,
        mut rv: v8::ReturnValue,
    ) {
        let Ok(external) = v8::Local::<v8::External>::try_from(args.data()) else {
            rv.set(v8::Boolean::new(scope, false).into());
            return;
        };
        // SAFETY: CanvasEntry is boxed inside Host.canvases and lives until Host drops after isolate.
        let entry = unsafe { &*external.value().cast::<CanvasEntry>() };
        let Ok(cmd_ab) = v8::Local::<v8::ArrayBuffer>::try_from(args.get(0)) else {
            rv.set(v8::Boolean::new(scope, false).into());
            return;
        };
        if cmd_ab.was_detached() {
            rv.set(v8::Boolean::new(scope, false).into());
            return;
        }
        let Some(cmd_len) = args.get(1).uint32_value(scope) else {
            rv.set(v8::Boolean::new(scope, false).into());
            return;
        };
        let Ok(array) = v8::Local::<v8::Array>::try_from(args.get(2)) else {
            rv.set(v8::Boolean::new(scope, false).into());
            return;
        };
        let len = array.length();
        if len > 25 {
            rv.set(v8::Boolean::new(scope, false).into());
            return;
        }
        let cmd_store = cmd_ab.get_backing_store();
        let Some(cmd_bytes) = backing_store_bytes(&cmd_store).get(..cmd_len as usize) else {
            rv.set(v8::Boolean::new(scope, false).into());
            return;
        };
        let mut stores = Vec::with_capacity(len as usize);
        for i in 0..len {
            let Some(item) = array.get_index(scope, i) else {
                rv.set(v8::Boolean::new(scope, false).into());
                return;
            };
            let Ok(ab) = v8::Local::<v8::ArrayBuffer>::try_from(item) else {
                rv.set(v8::Boolean::new(scope, false).into());
                return;
            };
            if ab.was_detached() {
                rv.set(v8::Boolean::new(scope, false).into());
                return;
            }
            stores.push(ab.get_backing_store());
        }
        let mut buffers = Vec::with_capacity(stores.len());
        for store in &stores {
            buffers.push(backing_store_bytes(store));
        }
        match entry.canvas.borrow_mut().execute_binary(cmd_bytes, &buffers) {
            Ok(()) => rv.set(v8::Boolean::new(scope, true).into()),
            Err(error) => {
                if entry.trace {
                    eprintln!("native-webgl: rejected command: {error}");
                }
                rv.set(v8::Boolean::new(scope, false).into());
            }
        }
    }

    fn invoke_callback(
        scope: &mut v8::PinScope,
        args: v8::FunctionCallbackArguments,
        mut rv: v8::ReturnValue,
    ) {
        let Ok(external) = v8::Local::<v8::External>::try_from(args.data()) else {
            rv.set(v8::Boolean::new(scope, false).into());
            return;
        };
        // SAFETY: CanvasEntry is boxed inside Host.canvases and lives until Host drops after isolate.
        let entry = unsafe { &*external.value().cast::<CanvasEntry>() };
        let Some(json_val) = args.get(0).to_string(scope) else {
            rv.set(v8::Boolean::new(scope, false).into());
            return;
        };
        let json = json_val.to_rust_string_lossy(scope);
        let Ok(array) = v8::Local::<v8::Array>::try_from(args.get(1)) else {
            rv.set(v8::Boolean::new(scope, false).into());
            return;
        };
        let len = array.length();
        if len > 25 {
            rv.set(v8::Boolean::new(scope, false).into());
            return;
        }
        let mut stores = Vec::with_capacity(len as usize);
        for i in 0..len {
            let Some(item) = array.get_index(scope, i) else {
                rv.set(v8::Boolean::new(scope, false).into());
                return;
            };
            let Ok(ab) = v8::Local::<v8::ArrayBuffer>::try_from(item) else {
                rv.set(v8::Boolean::new(scope, false).into());
                return;
            };
            if ab.was_detached() {
                rv.set(v8::Boolean::new(scope, false).into());
                return;
            }
            stores.push(ab.get_backing_store());
        }
        let mut buffers = Vec::with_capacity(stores.len());
        for store in &stores {
            let slice = backing_store_bytes(store);
            buffers.push(slice);
        }
        let outcome = entry.canvas.borrow_mut().execute(&json, &buffers);
        match outcome {
            Ok(Reply::Ok) => rv.set(v8::Boolean::new(scope, true).into()),
            Ok(Reply::Shader(res)) => {
                let text = res
                    .unwrap_or_else(|log| serde_json::json!({"ok":false,"log":log}))
                    .to_string();
                if let Some(s) = v8::String::new(scope, &text) {
                    rv.set(s.into());
                }
            }
            Ok(Reply::Pixels(pixels)) => {
                let store = v8::ArrayBuffer::new_backing_store_from_vec(pixels).make_shared();
                let ab = v8::ArrayBuffer::with_backing_store(scope, &store);
                rv.set(ab.into());
            }
            Err(error) => {
                if entry.trace {
                    eprintln!("native-webgl: rejected command: {error}");
                }
                rv.set(v8::Boolean::new(scope, false).into());
            }
        }
    }

    fn encode_callback(
        scope: &mut v8::PinScope,
        args: v8::FunctionCallbackArguments,
        mut rv: v8::ReturnValue,
    ) {
        let Ok(view) = v8::Local::<v8::ArrayBufferView>::try_from(args.get(0)) else {
            return;
        };
        let Some(ab) = view.buffer(scope) else {
            return;
        };
        if ab.was_detached() {
            return;
        }
        let premultiplied = args.get(1).boolean_value(scope);
        let Some(offset) = args.get(2).uint32_value(scope) else {
            return;
        };
        let Some(length) = args.get(3).uint32_value(scope) else {
            return;
        };
        let store = ab.get_backing_store();
        let full = backing_store_bytes(&store);
        let view_start = view.byte_offset();
        let Some(view_end) = view_start.checked_add(view.byte_length()) else {
            return;
        };
        let Some(view_bytes) = full.get(view_start..view_end) else {
            return;
        };
        if let Ok(encoded) =
            encode_rgba_base64(view_bytes, premultiplied, offset as usize, length as usize)
        {
            if let Some(s) = v8::String::new(scope, &encoded) {
                rv.set(s.into());
            }
        }
    }
}

fn backing_store_bytes(store: &v8::SharedRef<v8::BackingStore>) -> &[u8] {
    let len = store.byte_length();
    if len == 0 {
        return &[];
    }
    match store.data() {
        // SAFETY: BackingStore is pinned via SharedRef for the duration of this synchronous call
        // and no guest JS executes while the slice is borrowed.
        Some(ptr) => unsafe { std::slice::from_raw_parts(ptr.as_ptr().cast::<u8>(), len) },
        None => &[],
    }
}
