//! V8 侧原生 WebGL 绑定适配器，复用 `container_core::native_webgl` 共享后端。

use container_core::native_webgl::{
    encode_rgba_base64, env_composite_enabled, env_gpu_enabled, env_trace_enabled, Canvas, Layers,
    PrewarmedSurface, Reply, MAX_DRAW_INPUTS,
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

// 只保存不可由应用替换的回调数据。旧函数即使由 JS 长期持有，
// 也不能访问新画布或把已经离开的页面留在 GPU 上。
struct Callbacks {
    layers: Layers,
    trace: bool,
}

impl Callbacks {
    fn canvas(scope: &v8::PinScope, data: v8::Local<v8::Value>) -> Option<(Rc<RefCell<Canvas>>, bool)> {
        let (id, exact) = v8::Local::<v8::BigInt>::try_from(data).ok()?.u64_value();
        let callbacks = scope.get_slot::<Self>()?;
        exact.then_some(())?;
        Some((callbacks.layers.lookup(id)?, callbacks.trace))
    }
}

/// 归属于单个 `NativeV8` 实例的原生 WebGL 宿主状态；声明在 `isolate` 之后以保证回调指针有效。
pub(crate) struct Host {
    pub(crate) layers: Layers,
    live: Rc<Cell<usize>>,
    trace: bool,
    composite: bool,
    prewarm: RefCell<Option<PrewarmedSurface>>,
}

impl Default for Host {
    fn default() -> Self {
        Self {
            layers: Layers::default(),
            live: Rc::new(Cell::new(0)),
            trace: env_trace_enabled(),
            composite: env_composite_enabled(),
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
        let cpu = container_core::software_filter::enabled();
        let gpu = env_gpu_enabled();
        if !gpu && !cpu {
            return Some(());
        }
        let global = context.global(scope);
        let encode = v8::Function::builder(Self::encode_callback).build(scope)?;
        let encode_key = v8::String::new(scope, "__container_host_encode")?;
        global.define_own_property(
            scope,
            encode_key.into(),
            encode.into(),
            v8::PropertyAttribute::NONE,
        )?;
        if cpu {
            let key = v8::String::new(scope, "__container_host_cpu_filter")?;
            let callback = v8::Function::builder(Self::cpu_filter_callback).build(scope)?;
            global.define_own_property(
                scope, key.into(), callback.into(), v8::PropertyAttribute::NONE,
            )?;
        }
        if !gpu {
            return Some(());
        }
        *self.prewarm.borrow_mut() = Some(PrewarmedSurface::spawn(self.composite));
        scope.set_slot(Callbacks { layers: self.layers.clone(), trace: self.trace });
        let external = v8::External::new(scope, (self as *const Host).cast_mut().cast());
        let open = v8::Function::builder(Self::open_callback)
            .data(external.into())
            .build(scope)?;
        let open_key = v8::String::new(scope, "__container_host_webgl")?;
        global.define_own_property(
            scope,
            open_key.into(),
            open.into(),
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
        let Ok(context) = id.parse::<u64>() else {
            rv.set(v8::null(scope).into());
            return;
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
        let max_units = canvas.max_texture_units();
        let max_tex = canvas.max_texture_size();
        let canvas = Rc::new(RefCell::new(canvas));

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
        let Some(units_key) = v8::String::new(scope, "maxTextureImageUnits") else {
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
        let identity = v8::BigInt::new_from_u64(scope, context);
        let Some(invoke_fn) = v8::Function::builder(Self::invoke_callback)
            .data(identity.into())
            .build(scope)
        else {
            return;
        };
        let Some(invoke_bin_fn) = v8::Function::builder(Self::invoke_bin_callback)
            .data(identity.into())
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
            units_key.into(),
            v8::Integer::new_from_unsigned(scope, max_units).into(),
        );
        let _ = result.set(
            scope,
            max_tex_key.into(),
            v8::Integer::new_from_unsigned(scope, max_tex).into(),
        );
        let _ = result.set(
            scope,
            layer_key.into(),
            v8::Boolean::new(scope, host.composite && layer).into(),
        );
        let _ = result.set(scope, invoke_key.into(), invoke_fn.into());
        let _ = result.set(scope, invoke_bin_key.into(), invoke_bin_fn.into());
        host.layers.register(context, &canvas);
        rv.set(result.into());
    }

    fn cpu_filter_callback(
        scope: &mut v8::PinScope,
        args: v8::FunctionCallbackArguments,
        mut rv: v8::ReturnValue,
    ) {
        let Ok(packet) = v8::Local::<v8::ArrayBuffer>::try_from(args.get(0)) else {
            return;
        };
        let Ok(array) = v8::Local::<v8::Array>::try_from(args.get(1)) else {
            return;
        };
        let count = array.length();
        if !(1..=9).contains(&count) {
            return;
        }
        // 完成所有可能触发 JS 的索引读取，再获取 backing store，拒绝已分离的缓冲。
        let mut handles = Vec::with_capacity(count as usize);
        for i in 0..count {
            let Some(value) = array.get_index(scope, i) else {
                return;
            };
            let Ok(image) = v8::Local::<v8::ArrayBuffer>::try_from(value) else {
                return;
            };
            handles.push(image);
        }
        if packet.was_detached() || handles.iter().any(|h| h.was_detached()) {
            return;
        }
        let command = packet.get_backing_store();
        let stores = handles
            .iter()
            .map(|h| h.get_backing_store())
            .collect::<Vec<_>>();
        let inputs = stores.iter().map(backing_store_bytes).collect::<Vec<_>>();
        if let Some(pixels) =
            container_core::software_filter::execute(backing_store_bytes(&command), &inputs)
        {
            let store = v8::ArrayBuffer::new_backing_store_from_vec(pixels).make_shared();
            let buffer = v8::ArrayBuffer::with_backing_store(scope, &store);
            rv.set(buffer.into());
        }
    }

    fn invoke_bin_callback(
        scope: &mut v8::PinScope,
        args: v8::FunctionCallbackArguments,
        mut rv: v8::ReturnValue,
    ) {
        let Some((canvas, trace)) = Callbacks::canvas(scope, args.data()) else {
            rv.set(v8::Boolean::new(scope, false).into());
            return;
        };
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
        if len as usize > MAX_DRAW_INPUTS {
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
        let outcome = canvas.borrow_mut().execute_binary(cmd_bytes, &buffers);
        match outcome {
            Ok(()) => rv.set(v8::Boolean::new(scope, true).into()),
            Err(error) => {
                if trace {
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
        let Some((canvas, trace)) = Callbacks::canvas(scope, args.data()) else {
            rv.set(v8::Boolean::new(scope, false).into());
            return;
        };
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
        if len as usize > MAX_DRAW_INPUTS {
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
        let outcome = canvas.borrow_mut().execute(&json, &buffers);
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
                if trace {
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
