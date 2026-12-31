//! Numeric, function-importing modules for the opt-in macOS Wasmtime host.
//! Avoid expanding decoder instructions into QuickJS objects. The two VMs never
//! share an allocation: copy changes only at guest/host call boundaries.
use super::{compiled::sync, *};
use rquickjs::{qjs, BigInt, Persistent};
use std::ptr::NonNull;
use wasmtime::{
    AsContextMut, Caller, Config, Engine, Extern, ExternType, Func, FuncType, Memory, Module,
    OptLevel, Store, StoreLimits, StoreLimitsBuilder, Val, ValType,
};

// Match the interpreter's per-memory limit, not the fixed-memory accelerator's
// narrower ABI. Imports are functions only, with no WASI or host filesystem.
const MAX_LINEAR: usize = 64 << 20;
const MAX_IMPORTS: usize = 128;
const MAX_ARGS: usize = 16;

struct ActiveCall {
    context: NonNull<qjs::JSContext>,
    relay: Persistent<Function<'static>>,
    remaining: usize,
}
struct Host {
    limits: StoreLimits,
    memory: Option<Memory>,
    active: Option<ActiveCall>,
}
struct Linked {
    store: Store<Host>,
    memory: Memory,
    funcs: Vec<Option<Func>>,
    trace: bool,
    call_budget: u64,
    peak_fuel: u64,
    live: Rc<Cell<usize>>,
}
impl Drop for Linked {
    fn drop(&mut self) {
        if self.trace {
            eprintln!("native-wasm: linked peak_fuel={}", self.peak_fuel);
        }
        self.live.set(self.live.get() - 1);
    }
}

fn numeric(ty: &FuncType) -> bool {
    ty.params().len() <= MAX_ARGS
        && ty.results().len() <= 1
        && ty
            .params()
            .chain(ty.results())
            .all(|v| matches!(v, ValType::I32 | ValType::I64 | ValType::F32 | ValType::F64))
}

fn from_js(value: Value<'_>, ty: ValType) -> Option<Val> {
    Some(match ty {
        ValType::I32 => Val::I32((value.as_number()?.trunc() % 4294967296.0) as i64 as i32),
        ValType::I64 => Val::I64(value.into_big_int()?.to_i64().ok()?),
        ValType::F32 => Val::F32((value.as_number()? as f32).to_bits()),
        ValType::F64 => Val::F64(value.as_number()?.to_bits()),
        _ => return None,
    })
}
fn to_js<'js>(ctx: &Ctx<'js>, value: &Val) -> Option<Value<'js>> {
    Some(match *value {
        Val::I32(v) => Value::new_int(ctx.clone(), v),
        Val::I64(v) => BigInt::from_i64(ctx.clone(), v).ok()?.into_value(),
        Val::F32(v) => Value::new_float(ctx.clone(), f32::from_bits(v) as f64),
        Val::F64(v) => Value::new_float(ctx.clone(), f64::from_bits(v)),
        _ => return None,
    })
}

fn upload(
    memory: Memory,
    mut vm: impl AsContextMut<Data = Host>,
    bytes: &ArrayBuffer<'_>,
) -> Option<()> {
    let size = memory.data_size(&vm);
    let new_size = bytes.len();
    if new_size < size || new_size > MAX_LINEAR || !new_size.is_multiple_of(65536) {
        return None;
    }
    if new_size > size {
        memory
            .grow(&mut vm, ((new_size - size) / 65536) as u64)
            .ok()?;
    }
    // No JS runs between borrowing this live buffer and finishing the copy.
    sync(unsafe { bytes.as_bytes() }?, memory.data_mut(&mut vm));
    Some(())
}
fn download(
    memory: Memory,
    vm: impl AsContextMut<Data = Host>,
    relay: &Function<'_>,
) -> Option<()> {
    let size = memory.data_size(&vm);
    let mirror: ArrayBuffer = relay.call((-1, size / 65536)).ok()?;
    let raw = mirror.as_raw()?;
    if raw.len() != size {
        return None;
    }
    // The mirror is rooted for this copy only. Reacquire after every callback:
    // the JS memory may have grown, been detached or replaced during the call.
    let target = unsafe { std::slice::from_raw_parts_mut(raw.cast::<u8>().as_ptr(), size) };
    sync(memory.data(&vm), target);
    Some(())
}

fn imported(
    mut caller: Caller<'_, Host>,
    index: usize,
    argv: &[Val],
    output: &mut [Val],
    result: Option<ValType>,
) -> Option<()> {
    let memory = caller.data().memory?;
    let call = caller.data_mut().active.as_mut()?;
    call.remaining = call.remaining.checked_sub(1)?;
    // Only Linked::invoke installs an ActiveCall while QuickJS holds its runtime
    // lock. Wasmtime calls this synchronously on the same thread. No Ctx/Value
    // escapes this function and no memory slice is held across relay.call().
    let ctx = unsafe { Ctx::from_raw(call.context) };
    let relay = call.relay.clone().restore(&ctx).ok()?;
    download(memory, &mut caller, &relay)?;
    let args = Array::new(ctx.clone()).ok()?;
    for (i, value) in argv.iter().enumerate() {
        args.set(i, to_js(&ctx, value)?).ok()?;
    }
    let value = relay.call::<_, Value>((index, args)).ok()?;
    let mirror: ArrayBuffer = relay.call((-1, 0)).ok()?;
    upload(memory, &mut caller, &mirror)?;
    if value.is_null() {
        return None;
    }
    if let Some(ty) = result {
        output[0] = from_js(value, ty)?;
    }
    Some(())
}

impl Linked {
    fn open(binary: &ArrayBuffer<'_>, live: &Rc<Cell<usize>>, trace: bool) -> Option<Self> {
        if live.get() >= MAX_INSTANCES || !(8..=MAX_BINARY).contains(&binary.len()) {
            return None;
        }
        let mut config = Config::new();
        config
            .consume_fuel(true)
            .cranelift_opt_level(OptLevel::None);
        let engine = Engine::new(&config).ok()?;
        // Module::new validates all code and consumes the slice before returning.
        let module = Module::new(&engine, unsafe { binary.as_bytes() }?).ok()?;
        if module.imports().len() > MAX_IMPORTS || module.exports().len() > 256 {
            return None;
        }
        let mut store = Store::new(
            &engine,
            Host {
                limits: StoreLimitsBuilder::new()
                    .memory_size(MAX_LINEAR)
                    .memories(1)
                    .table_elements(100000)
                    .tables(1)
                    .build(),
                memory: None,
                active: None,
            },
        );
        store.limiter(|s| &mut s.limits);
        store.set_fuel(compiled::DEFAULT_FUEL).ok()?;
        let mut imports = Vec::with_capacity(module.imports().len());
        for (index, item) in module.imports().enumerate() {
            let ExternType::Func(ty) = item.ty() else {
                return None;
            };
            if !numeric(&ty) {
                return None;
            }
            let result = ty.results().next();
            let func = Func::try_new(&mut store, ty, move |caller, args, out| {
                imported(caller, index, args, out, result.clone())
                    .ok_or_else(|| wasmtime::format_err!("native WASM import failed"))
            })
            .ok()?;
            imports.push(Extern::Func(func));
        }
        let instance = wasmtime::Instance::new(&mut store, &module, &imports).ok()?;
        let mut funcs = Vec::new();
        let mut memory = None;
        for item in instance.exports(&mut store) {
            match item.into_extern() {
                Extern::Memory(m) => {
                    memory = Some(m);
                    funcs.push(None);
                }
                Extern::Func(f) => funcs.push(Some(f)),
                _ => return None,
            }
        }
        if !funcs.iter().flatten().all(|f| numeric(&f.ty(&store))) {
            return None;
        }
        let memory = memory?;
        store.data_mut().memory = Some(memory);
        live.set(live.get() + 1);
        Some(Self {
            store,
            memory,
            funcs,
            trace,
            call_budget: compiled::call_budget(),
            peak_fuel: 0,
            live: live.clone(),
        })
    }

    fn invoke<'js>(
        &mut self,
        ctx: &Ctx<'js>,
        index: i32,
        args: Array<'js>,
        relay: Function<'js>,
    ) -> Option<Value<'js>> {
        if index == -1 {
            download(self.memory, &mut self.store, &relay)?;
            return Some(Value::new_undefined(ctx.clone()));
        }
        let f = self.funcs.get(index as usize).copied().flatten()?;
        let ty = f.ty(&self.store);
        if args.len() != ty.params().len() {
            return None;
        }
        let mut params = [Val::I32(0); MAX_ARGS];
        for (i, ty) in ty.params().enumerate() {
            params[i] = from_js(args.get(i).ok()?, ty)?;
        }
        let mirror: ArrayBuffer = relay.call((-1, 0)).ok()?;
        upload(self.memory, &mut self.store, &mirror)?;
        self.store.set_fuel(self.call_budget).ok()?;
        let mut result = [Val::I32(0)];
        let n = ty.results().len();
        self.store.data_mut().active = Some(ActiveCall {
            context: ctx.as_raw(),
            relay: Persistent::save(ctx, relay.clone()),
            remaining: 256,
        });
        let status = f.call(&mut self.store, &params[..args.len()], &mut result[..n]);
        self.store.data_mut().active = None;
        if self.trace {
            self.peak_fuel = self
                .peak_fuel
                .max(self.call_budget - self.store.get_fuel().ok()?);
            if let Err(error) = &status {
                eprintln!("native-wasm: linked export={index} {error:#}");
            }
        }
        download(self.memory, &mut self.store, &relay)?;
        status.ok()?;
        if n == 0 {
            Some(Value::new_undefined(ctx.clone()))
        } else {
            to_js(ctx, &result[0])
        }
    }
}

pub(super) fn install<'js>(
    ctx: &Ctx<'js>,
    live: Rc<Cell<usize>>,
    trace: bool,
) -> rquickjs::Result<()> {
    let open = Function::new(
        ctx.clone(),
        move |ctx: Ctx<'js>, binary: ArrayBuffer<'js>| {
            let Some(mut machine) = Linked::open(&binary, &live, trace) else {
                return Ok::<_, rquickjs::Error>(Value::new_null(ctx));
            };
            if trace {
                eprintln!(
                    "native-wasm: linked numeric module={} memory={}",
                    binary.len(),
                    machine.memory.data_size(&machine.store)
                );
            }
            Ok(Function::new(
                ctx,
                MutFn::new(
                    move |ctx: Ctx<'js>, index: i32, args: Array<'js>, relay: Function<'js>| {
                        machine
                            .invoke(&ctx, index, args, relay)
                            .unwrap_or_else(|| {
                                if trace {
                                    eprintln!("native-wasm: failed numeric export={index}");
                                }
                                Value::new_null(ctx)
                            })
                    },
                ),
            )?
            .into_value())
        },
    )?;
    ctx.globals().set("__container_link_numeric_wasm", open)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linked_guest_growth_recovers_before_upload_and_exhausted_slots_use_software() {
        // run(x): grow up to 2 pages, increment byte 1, return env.f(x) + byte 1.
        let bytes: &[u8] = &[
            0, 97, 115, 109, 1, 0, 0, 0, 1, 6, 1, 96, 1, 127, 1, 127, 2, 9, 1, 3, 101, 110, 118,
            1, 102, 0, 0, 3, 2, 1, 0, 5, 4, 1, 1, 1, 2, 7, 16, 2, 6, 109, 101, 109, 111, 114,
            121, 2, 0, 3, 114, 117, 110, 0, 1, 10, 32, 1, 30, 0, 65, 1, 64, 0, 26, 65, 1, 65,
            1, 45, 0, 0, 65, 1, 106, 58, 0, 0, 32, 0, 16, 0, 65, 1, 45, 0, 0, 106, 11,
        ];
        let rt = rquickjs::Runtime::new().unwrap();
        let js = rquickjs::Context::full(&rt).unwrap();
        js.with(|ctx| {
            install(&ctx, Rc::new(Cell::new(MAX_INSTANCES - 1)), false).unwrap();
            let buffer = ArrayBuffer::new_copy::<u8>(ctx.clone(), bytes).unwrap();
            ctx.globals().set("input", buffer).unwrap();
            ctx.eval::<(), _>("globalThis.__container_native_wasm_asset = () => input").unwrap();
            ctx.eval::<(), _>(container_core::worker_webassembly_bootstrap()).unwrap();
            let pending: rquickjs::Promise = ctx.eval(r#"
(async function(){
  let run, rejected = false, original = false;
  const result = await WXWebAssembly.instantiate('grow.wasm', {env:{f(x){
    try { run(9); } catch(e) { rejected = e instanceof WXWebAssembly.RuntimeError; }
    return x;
  }}});
  const memory = result.instance.exports.memory;
  run = result.instance.exports.run;
  const allocation = new RangeError('allocation');
  memory.grow = () => { throw allocation; };
  try { run(1); } catch(e) { original = e === allocation; }
  delete memory.grow;
  const value = run(3);
  const second = new WXWebAssembly.Instance(result.module, {env:{ f(x) { return x*2; }}});
  return [original, rejected, value, memory.buffer.byteLength, second.exports.run(4), run(5)].join('/');
})()
"#).unwrap();
            assert_eq!(pending.finish::<String>().unwrap(), "true/true/5/131072/9/8");
        });
    }

    #[test]
    fn package_imports_observe_both_memory_directions_and_retire_with_the_instance() {
        // run(x): store8(0, x); return env.f(x) + load8_u(1)
        // An internal 20-parameter signature must not disqualify the public ABI.
        let bytes: &[u8] = &[
            0, 97, 115, 109, 1, 0, 0, 0, 1, 29, 2, 96, 1, 127, 1, 127, 96, 20, 127, 127, 127, 127,
            127, 127, 127, 127, 127, 127, 127, 127, 127, 127, 127, 127, 127, 127, 127, 127, 0, 2,
            9, 1, 3, 101, 110, 118, 1, 102, 0, 0, 3, 2, 1, 0, 5, 4, 1, 1, 1, 3, 7, 16, 2, 6, 109,
            101, 109, 111, 114, 121, 2, 0, 3, 114, 117, 110, 0, 1, 10, 21, 1, 19, 0, 65, 0, 32, 0,
            58, 0, 0, 32, 0, 16, 0, 65, 1, 45, 0, 0, 106, 11,
        ];
        let rt = rquickjs::Runtime::new().unwrap();
        let live = Rc::new(Cell::new(0));
        {
            let js = rquickjs::Context::full(&rt).unwrap();
            js.with(|ctx| {
                install(&ctx, live.clone(), false).unwrap();
                let buffer = ArrayBuffer::new_copy::<u8>(ctx.clone(), bytes).unwrap();
                ctx.globals().set("input", buffer).unwrap();
                ctx.eval::<(), _>("globalThis.__container_native_wasm_asset = () => input").unwrap();
                ctx.eval::<(), _>(container_core::worker_webassembly_bootstrap()).unwrap();
                let pending: rquickjs::Promise = ctx.eval(r#"
(async function(){
  let instance, calls = 0;
  const result = await WXWebAssembly.instantiate('sample.wasm', {env:{f(x){
    const bytes = new Uint8Array(instance.exports.memory.buffer);
    if(bytes[0] !== x)throw Error('stale memory');
    bytes[1] += x;
    calls++;
    if(x === 5)throw Error('callback error');
    return x*2;
  }}});
  instance = result.instance;
  const {memory,run} = instance.exports;
  new Uint8Array(memory.buffer)[1] = 7;
  const a = run(3);
  const old = memory.grow(1);
  let failure;
  try { run(5) } catch(e) { failure = e.message; }
  const b = run(2);
  const second = new WXWebAssembly.Instance(result.module, {env:{ f(x) { return x; }}});
  return [instance.nativeBackend,a,b,old,memory.buffer.byteLength,calls,failure,second.exports.run(4),typeof globalThis.__container_link_numeric_wasm].join('/');
})()
"#).unwrap();
                assert_eq!(pending.finish::<String>().unwrap(), "wasmtime/16/21/1/131072/3/callback error/4/undefined");
            });
        }
        rt.run_gc();
        assert_eq!(live.get(), 0);
    }
}
