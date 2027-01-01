//! macOS 可信本地开发模式。每个实例独占一个 JSC 上下文，不共享两个 VM 的内存所有权。

use std::cell::Cell;
use std::ffi::{c_char, c_void, CStr, OsStr};
use std::ptr::null_mut;
use std::rc::Rc;

use rquickjs::{function::MutFn, Array, ArrayBuffer, Ctx, Function, Value};

#[cfg(feature = "compiled-wasm")]
#[path = "compiled_wasm.rs"]
mod compiled;
#[cfg(feature = "compiled-wasm")]
#[path = "linked_wasm.rs"]
mod linked;

const MAX_BINARY: usize = 4 << 20;
const MAX_MEMORY: usize = 8 << 20;
// Only the fixed-memory, import-free bridge uses this stack allocation.
const MAX_ARGS: usize = 32;
const MAX_INSTANCES: usize = 8;

type Handle = *mut c_void;

#[link(name = "JavaScriptCore", kind = "framework")]
unsafe extern "C" {
    fn JSGlobalContextCreate(class: Handle) -> Handle;
    fn JSGlobalContextRelease(ctx: Handle);
    fn JSContextGetGroup(ctx: Handle) -> Handle;
    // macOS SDK 的 JavaScriptCore.tbd 导出此 SPI，仅在开发构建使用。
    fn JSContextGroupSetExecutionTimeLimit(
        group: Handle,
        seconds: f64,
        callback: Option<extern "C" fn(Handle, Handle) -> bool>,
        data: Handle,
    );
    fn JSStringCreateWithUTF8CString(text: *const c_char) -> Handle;
    fn JSStringRelease(text: Handle);
    fn JSEvaluateScript(
        ctx: Handle,
        script: Handle,
        receiver: Handle,
        url: Handle,
        line: i32,
        exception: *mut Handle,
    ) -> Handle;
    fn JSObjectCallAsFunction(
        ctx: Handle,
        function: Handle,
        receiver: Handle,
        count: usize,
        args: *const Handle,
        exception: *mut Handle,
    ) -> Handle;
    fn JSValueMakeNumber(ctx: Handle, number: f64) -> Handle;
    fn JSValueIsNumber(ctx: Handle, value: Handle) -> bool;
    fn JSValueIsUndefined(ctx: Handle, value: Handle) -> bool;
    fn JSValueToNumber(ctx: Handle, value: Handle, exception: *mut Handle) -> f64;
    fn JSObjectGetArrayBufferByteLength(
        ctx: Handle,
        buffer: Handle,
        exception: *mut Handle,
    ) -> usize;
    fn JSObjectGetArrayBufferBytesPtr(
        ctx: Handle,
        buffer: Handle,
        exception: *mut Handle,
    ) -> Handle;
}

// 所有跨调用持有的 JSC 对象均由该私有上下文的全局绑定保活。二进制和导出名不拼接成脚本。
const ALLOCATE: &CStr =
    c"var binary; function allocate(n) { return binary = new ArrayBuffer(n); } allocate";
const INSTANTIATE: &CStr = c"
    const module = new WebAssembly.Module(binary);
    binary = null;
    if (WebAssembly.Module.imports(module).length) throw new TypeError('imports');
    const instance = new WebAssembly.Instance(module);
    const values = WebAssembly.Module.exports(module).map(e => instance.exports[e.name]);
    const memory = values.find(v => v instanceof WebAssembly.Memory);
    function dispatch(index, ...args) {
        if (index === -1) {
            if (!binary) binary = new ArrayBuffer(memory.buffer.byteLength);
            new Uint8Array(binary).set(new Uint8Array(memory.buffer));
            return binary;
        }
        if (index === -2) return binary;
        if (binary) new Uint8Array(memory.buffer).set(new Uint8Array(binary));
        return values[index](...args);
    }
    dispatch";

struct Instance {
    ctx: Handle,
    dispatch: Handle,
    size: usize,
    calls: u64,
    live: Rc<Cell<usize>>,
    trace: bool,
}

impl Drop for Instance {
    fn drop(&mut self) {
        if self.trace && !self.dispatch.is_null() {
            eprintln!("native-wasm: jsc calls={}", self.calls);
        }
        unsafe { JSGlobalContextRelease(self.ctx) };
        self.live.set(self.live.get() - 1);
    }
}

impl Instance {
    fn eval(&self, script: &CStr) -> Option<Handle> {
        unsafe {
            let text = JSStringCreateWithUTF8CString(script.as_ptr());
            if text.is_null() {
                return None;
            }
            let mut error = null_mut();
            let result = JSEvaluateScript(self.ctx, text, null_mut(), null_mut(), 1, &mut error);
            JSStringRelease(text);
            (error.is_null() && !result.is_null()).then_some(result)
        }
    }

    fn call(&self, function: Handle, args: &[Handle]) -> Option<Handle> {
        let mut error = null_mut();
        let result = unsafe {
            JSObjectCallAsFunction(
                self.ctx,
                function,
                null_mut(),
                args.len(),
                args.as_ptr(),
                &mut error,
            )
        };
        (error.is_null() && !result.is_null()).then_some(result)
    }

    // 指针只在下一次 JSC API 调用之前有效。每次复制前重新取得 buffer，兼容 grow(0)。
    fn bytes(&self, buffer: Handle, len: usize) -> Option<*mut u8> {
        let mut error = null_mut();
        unsafe {
            if JSObjectGetArrayBufferByteLength(self.ctx, buffer, &mut error) != len
                || !error.is_null()
            {
                return None;
            }
            let ptr = JSObjectGetArrayBufferBytesPtr(self.ctx, buffer, &mut error);
            (error.is_null() && !ptr.is_null()).then_some(ptr.cast())
        }
    }

    fn sync(&self, mirror: *mut u8, upload: bool) -> Option<()> {
        if self.size != 0 {
            unsafe {
                let buffer = self.call(
                    self.dispatch,
                    &[JSValueMakeNumber(
                        self.ctx,
                        if upload { -2.0 } else { -1.0 },
                    )],
                )?;
                let native = self.bytes(buffer, self.size)?;
                if upload {
                    mirror.copy_to_nonoverlapping(native, self.size);
                } else {
                    native.copy_to_nonoverlapping(mirror, self.size);
                }
            }
        }
        Some(())
    }

    fn open(
        binary: &[u8],
        mirror: *mut u8,
        size: usize,
        live: &Rc<Cell<usize>>,
        trace: bool,
    ) -> Option<Self> {
        if !(8..=MAX_BINARY).contains(&binary.len())
            || size > MAX_MEMORY
            || live.get() >= MAX_INSTANCES
        {
            return None;
        }
        let ctx = unsafe { JSGlobalContextCreate(null_mut()) };
        if ctx.is_null() {
            return None;
        }
        live.set(live.get() + 1);
        let mut vm = Self {
            ctx,
            dispatch: null_mut(),
            size,
            calls: 0,
            live: live.clone(),
            trace,
        };
        unsafe {
            JSContextGroupSetExecutionTimeLimit(JSContextGetGroup(ctx), 2.0, None, null_mut());
            let allocate = vm.eval(ALLOCATE)?;
            let input = vm.call(allocate, &[JSValueMakeNumber(ctx, binary.len() as f64)])?;
            let dst = vm.bytes(input, binary.len())?;
            binary.as_ptr().copy_to_nonoverlapping(dst, binary.len());
        }
        vm.dispatch = vm.eval(INSTANTIATE)?;
        vm.sync(mirror, false)?;
        if trace {
            eprintln!("native-wasm: jsc module={} memory={size}", binary.len());
        }
        Some(vm)
    }

    fn invoke<'js>(
        &mut self,
        ctx: &Ctx<'js>,
        index: u32,
        args: Array<'js>,
        buffer: ArrayBuffer<'js>,
    ) -> Option<Value<'js>> {
        let count = args.len();
        if index >= 256 || count > MAX_ARGS {
            return None;
        }
        let mut argv = [null_mut(); MAX_ARGS + 1];
        argv[0] = unsafe { JSValueMakeNumber(self.ctx, index as f64) };
        for (i, slot) in argv[1..=count].iter_mut().enumerate() {
            *slot = unsafe { JSValueMakeNumber(self.ctx, args.get::<f64>(i).ok()?) };
        }
        // 调用方持有 ArrayBuffer，复制期间不进入 QuickJS；JSC 没有任何宿主回调或导入。
        let raw = buffer.as_raw()?;
        let mirror = raw.cast::<u8>().as_ptr();
        if raw.len() != self.size {
            return None;
        }
        self.sync(mirror, true)?;
        self.calls += 1;
        let result = self
            .call(self.dispatch, &argv[..=count])
            .and_then(|result| unsafe {
                if JSValueIsUndefined(self.ctx, result) {
                    Some(Value::new_undefined(ctx.clone()))
                } else if JSValueIsNumber(self.ctx, result) {
                    Some(Value::new_float(
                        ctx.clone(),
                        JSValueToNumber(self.ctx, result, null_mut()),
                    ))
                } else {
                    None
                }
            });
        // 即使执行中途陷阱，陷阱前完成的写入也对调用方可见。
        self.sync(mirror, false)?;
        result
    }
}

pub(super) type Assets = super::worker::Assets;

pub(super) fn install<'js>(ctx: &Ctx<'js>, assets: &Assets) -> rquickjs::Result<()> {
    if std::env::var_os("WEAPP_CONTAINER_NATIVE_WASM").as_deref() != Some(OsStr::new("1")) {
        return Ok(());
    }
    install_enabled(ctx, assets)
}

fn install_enabled<'js>(ctx: &Ctx<'js>, assets: &Assets) -> rquickjs::Result<()> {
    let trace = std::env::var_os("WEAPP_CONTAINER_WEBGL_TRACE").as_deref() == Some(OsStr::new("1"));
    let files = assets.clone();
    let read = Function::new(
        ctx.clone(),
        move |ctx: Ctx<'js>, path: String| -> rquickjs::Result<Value<'js>> {
            let files = files.borrow();
            match files.get(path.strip_prefix('/').unwrap_or(&path)) {
                Some(bytes) => Ok(ArrayBuffer::new_copy::<u8>(ctx, bytes.as_slice())?.into_value()),
                None => Ok(Value::new_null(ctx)),
            }
        },
    )?;
    ctx.globals().set("__container_native_wasm_asset", read)?;
    let live = Rc::new(Cell::new(0));
    #[cfg(feature = "compiled-wasm")]
    let compiler = {
        let cache =
            std::env::var_os("WEAPP_CONTAINER_WASM_CACHE").as_deref() == Some(OsStr::new("1"));
        linked::install(ctx, live.clone(), trace, cache)?;
        compiled::Compiler::new(compiled::Profile::Fixed, cache)
    };
    let open = Function::new(
        ctx.clone(),
        move |ctx: Ctx<'js>,
              binary: ArrayBuffer<'js>,
              buffer: ArrayBuffer<'js>|
              -> rquickjs::Result<Value<'js>> {
            #[cfg(feature = "compiled-wasm")]
            if let Some(mut vm) = compiled::Machine::open(&compiler, &binary, &buffer, &live, trace)
            {
                let invoke = Function::new(
                    ctx,
                    MutFn::new(
                        move |ctx: Ctx<'js>,
                              index: u32,
                              args: Array<'js>,
                              buffer: ArrayBuffer<'js>| {
                            vm.invoke(&ctx, index, args, buffer)
                                .unwrap_or_else(|| Value::new_null(ctx))
                        },
                    ),
                )?;
                invoke.set("nativeBackend", "wasmtime")?;
                return Ok(invoke.into_value());
            }
            let vm = buffer.as_raw().and_then(|raw| {
                Instance::open(
                    unsafe { binary.as_bytes() }?,
                    raw.cast::<u8>().as_ptr(),
                    raw.len(),
                    &live,
                    trace,
                )
            });
            let Some(mut vm) = vm else {
                return Ok(Value::new_null(ctx));
            };
            let invoke = Function::new(
                ctx,
                MutFn::new(
                    move |ctx: Ctx<'js>, index: u32, args: Array<'js>, buffer: ArrayBuffer<'js>| {
                        vm.invoke(&ctx, index, args, buffer)
                            .unwrap_or_else(|| Value::new_null(ctx))
                    },
                ),
            )?;
            Ok(invoke.into_value())
        },
    )?;
    open.set("maxArgs", MAX_ARGS as u32)?;
    ctx.globals().set("__container_native_wasm", open)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixed_numeric_abi_keeps_wide_exports_native_and_falls_back_above_the_limit() {
        // Four i32s followed by f64s. Return last - first to check both ends of the bridge.
        fn module(n: u8) -> Vec<u8> {
            let mut b = vec![
                0,
                97,
                115,
                109,
                1,
                0,
                0,
                0,
                1,
                n + 5,
                1,
                96,
                n,
                127,
                127,
                127,
                127,
            ];
            b.extend(std::iter::repeat_n(124, usize::from(n - 4)));
            b.extend_from_slice(&[
                1,
                124,
                3,
                2,
                1,
                0,
                5,
                4,
                1,
                1,
                1,
                1,
                7,
                16,
                2,
                6,
                109,
                101,
                109,
                111,
                114,
                121,
                2,
                0,
                3,
                114,
                117,
                110,
                0,
                0,
                10,
                10,
                1,
                8,
                0,
                32,
                n - 1,
                32,
                0,
                183,
                161,
                11,
            ]);
            b
        }
        let rt = rquickjs::Runtime::new().unwrap();
        let js = rquickjs::Context::full(&rt).unwrap();
        let files = Assets::default();
        *files.borrow_mut() = std::sync::Arc::new(
            [19, 32, 33]
                .into_iter()
                .map(|n| (format!("{n}.wasm"), module(n)))
                .collect(),
        );
        js.with(|ctx| {
            install_enabled(&ctx, &files).unwrap();
            ctx.eval::<(), _>(container_core::worker_webassembly_bootstrap())
                .unwrap();
            let pending: rquickjs::Promise = ctx
                .eval(
                    r#"
(async () => {
  const results = [];
  for (const n of [19, 32, 33]) {
    const {instance} = await WXWebAssembly.instantiate(n + '.wasm', {});
    const args = Array(n).fill(0);
    args[0] = -7;
    args[n-1] = n + 0.25;
    results.push(instance.nativeBackend || 'js', instance.exports.run(...args));
  }
  return results.join('/');
})()
"#,
                )
                .unwrap();
            let native = if cfg!(feature = "compiled-wasm") {
                "wasmtime"
            } else {
                "jsc"
            };
            assert_eq!(
                pending.finish::<String>().unwrap(),
                format!("{native}/26.25/{native}/39.25/js/40.25")
            );
        });
    }

    #[test]
    fn native_fixed_memory_survives_a_trap_and_remains_isolated() {
        // (func (result i32) i32.const 0 i32.load8_u)；第二个导出先写入再陷阱。
        let bytes = [
            0, 97, 115, 109, 1, 0, 0, 0, 1, 8, 2, 96, 0, 1, 127, 96, 0, 0, 3, 3, 2, 0, 1, 5, 4, 1,
            1, 1, 1, 7, 13, 3, 1, 109, 2, 0, 1, 114, 0, 0, 1, 116, 0, 1, 10, 20, 2, 7, 0, 65, 0,
            45, 0, 0, 11, 10, 0, 65, 0, 65, 42, 58, 0, 0, 0, 11,
        ];
        let rt = rquickjs::Runtime::new().unwrap();
        let js = rquickjs::Context::full(&rt).unwrap();
        js.with(|ctx| {
            let live = Rc::new(Cell::new(0));
            let buffer = ArrayBuffer::new(ctx.clone(), vec![0u8; 65536]).unwrap();
            let data = buffer.as_raw().unwrap().cast::<u8>().as_ptr();
            #[cfg(feature = "compiled-wasm")]
            {
                let binary = ArrayBuffer::new_copy(ctx.clone(), &bytes[..]).unwrap();
                let compiler = compiled::Compiler::new(compiled::Profile::Fixed, false);
                let mut machine =
                    compiled::Machine::open(&compiler, &binary, &buffer, &live, false).unwrap();
                unsafe {
                    *data = 17;
                }
                let mut invoke = |index| {
                    machine.invoke(
                        &ctx,
                        index,
                        Array::new(ctx.clone()).unwrap(),
                        buffer.clone(),
                    )
                };
                assert_eq!(invoke(1).unwrap().as_number(), Some(17.));
                assert!(invoke(2).is_none());
                assert_eq!(invoke(1).unwrap().as_number(), Some(42.));
                assert_eq!(unsafe { *data }, 42);
            }
            let mut vm = Instance::open(&bytes, data, 65536, &live, false).unwrap();
            unsafe {
                *data = 17;
            }
            let mut call = |index| {
                vm.invoke(
                    &ctx,
                    index,
                    Array::new(ctx.clone()).unwrap(),
                    buffer.clone(),
                )
            };
            assert_eq!(call(1).unwrap().as_number(), Some(17.));
            assert!(call(2).is_none());
            assert_eq!(call(1).unwrap().as_number(), Some(42.));
            let mut second = Instance::open(&bytes, data, 65536, &live, false).unwrap();
            assert_eq!(
                second
                    .invoke(&ctx, 1, Array::new(ctx.clone()).unwrap(), buffer)
                    .unwrap()
                    .as_number(),
                Some(0.)
            );
        });
    }
}
