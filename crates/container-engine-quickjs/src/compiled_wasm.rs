//! 固定内存、无导入的数值模块。两端都可能改写任意字节，不假设业务 ABI。
use super::*;
use wasmtime::{
    Config, Engine, Func, Memory, Module, Store, StoreLimits, StoreLimitsBuilder, Val, ValType,
};

pub(super) const DEFAULT_FUEL: u64 = 500_000_000;

// 只有可信本地开发进程可显式申请额外预算，两个 Wasmtime 通道共用相同上限。
pub(super) fn call_budget() -> u64 {
    if std::env::var_os("WEAPP_CONTAINER_WASM_HIGH_BUDGET").as_deref() == Some(OsStr::new("1")) {
        1_000_000_000
    } else {
        DEFAULT_FUEL
    }
}

pub(super) struct Machine {
    store: Store<StoreLimits>,
    functions: Vec<Option<Func>>,
    memory: Memory,
    live: Rc<Cell<usize>>,
    trace: bool,
    call_budget: u64,
    peak_fuel: u64,
    calls: u64,
    sent: usize,
    received: usize,
}

pub(super) fn sync(from: &[u8], to: &mut [u8]) -> usize {
    let mut bytes = 0;
    for (a, b) in from.chunks(4096).zip(to.chunks_mut(4096)) {
        if a != b {
            b.copy_from_slice(a);
            bytes += a.len();
        }
    }
    bytes
}

impl Machine {
    pub(super) fn open(
        binary: &ArrayBuffer<'_>,
        buffer: &ArrayBuffer<'_>,
        live: &Rc<Cell<usize>>,
        trace: bool,
    ) -> Option<Self> {
        let bytes = unsafe { binary.as_bytes() }?;
        let raw = buffer.as_raw()?;
        if live.get() >= MAX_INSTANCES
            || bytes.len() > MAX_BINARY
            || raw.is_empty()
            || raw.len() > MAX_MEMORY
        {
            return None;
        }
        let mut config = Config::new();
        config.consume_fuel(true);
        let engine = Engine::new(&config).ok()?;
        let module = Module::new(&engine, bytes).ok()?;
        if module.imports().next().is_some() {
            return None;
        }
        let mut store = Store::new(
            &engine,
            StoreLimitsBuilder::new()
                .memory_size(MAX_MEMORY)
                .memories(1)
                .table_elements(100000)
                .build(),
        );
        store.limiter(|s| s);
        store.set_fuel(DEFAULT_FUEL).ok()?;
        let guest = wasmtime::Instance::new(&mut store, &module, &[]).ok()?;
        let mut memory = None;
        let mut functions = Vec::new();
        for item in guest.exports(&mut store) {
            let value = item.into_extern();
            if let Some(m) = value.clone().into_memory() {
                memory = Some(m);
            }
            functions.push(value.into_func());
        }
        let memory = memory?;
        let ty = memory.ty(&store);
        if ty.maximum() != Some(ty.minimum()) || memory.data_size(&store) != raw.len() {
            return None;
        }
        // ArrayBuffer 由当前调用持有，借用期间无 QuickJS 回调。
        let mirror =
            unsafe { std::slice::from_raw_parts_mut(raw.cast::<u8>().as_ptr(), raw.len()) };
        let received = sync(memory.data(&store), mirror);
        live.set(live.get() + 1);
        Some(Self {
            store,
            memory,
            functions,
            live: live.clone(),
            trace,
            call_budget: call_budget(),
            peak_fuel: 0,
            calls: 0,
            sent: 0,
            received,
        })
    }
    pub(super) fn invoke<'js>(
        &mut self,
        ctx: &Ctx<'js>,
        index: u32,
        args: Array<'js>,
        buffer: ArrayBuffer<'js>,
    ) -> Option<Value<'js>> {
        let function = self.functions.get(index as usize).copied().flatten()?;
        let ty = function.ty(&self.store);
        let n = args.len();
        if n > MAX_ARGS || n != ty.params().len() || ty.results().len() > 1 {
            return None;
        }
        let mut params = [Val::I32(0); MAX_ARGS];
        for (i, t) in ty.params().enumerate() {
            let v = args.get::<f64>(i).ok()?;
            params[i] = match t {
                ValType::I32 => Val::I32((v.trunc() % 4294967296.0) as i64 as i32),
                ValType::F32 => Val::F32((v as f32).to_bits()),
                ValType::F64 => Val::F64(v.to_bits()),
                _ => return None,
            };
        }
        let mut out = [Val::I32(0)];
        let raw = buffer.as_raw()?;
        if raw.len() != self.memory.data_size(&self.store) {
            return None;
        }
        self.store.set_fuel(self.call_budget).ok()?;
        // 无导入、固定内存，不跨 QuickJS 调用持有指针。陷阱前的写入仍须同步。
        let mirror =
            unsafe { std::slice::from_raw_parts_mut(raw.cast::<u8>().as_ptr(), raw.len()) };
        self.sent += sync(mirror, self.memory.data_mut(&mut self.store));
        self.calls += 1;
        let count = ty.results().len();
        let result = function.call(&mut self.store, &params[..n], &mut out[..count]);
        self.received += sync(self.memory.data(&self.store), mirror);
        if self.trace {
            self.peak_fuel = self
                .peak_fuel
                .max(self.call_budget - self.store.get_fuel().ok()?);
            if let Err(error) = &result {
                eprintln!("native-wasm: {error:#}");
            }
        }
        result.ok()?;
        if count == 0 {
            return Some(Value::new_undefined(ctx.clone()));
        }
        Some(Value::new_float(
            ctx.clone(),
            match out[0] {
                Val::I32(x) => x as f64,
                Val::F32(x) => f32::from_bits(x) as f64,
                Val::F64(x) => f64::from_bits(x),
                _ => return None,
            },
        ))
    }
}
impl Drop for Machine {
    fn drop(&mut self) {
        self.live.set(self.live.get() - 1);
        if self.trace {
            eprintln!("native-wasm: peak_fuel={}", self.peak_fuel);
            eprintln!(
                "native-wasm: wasmtime calls={} upload={} download={}",
                self.calls, self.sent, self.received
            );
        }
    }
}

#[test]
fn sparse_sync_copies_only_changed_pages() {
    let mut source = [0u8; 16384];
    let mut target = source;
    source[4095] = 1;
    source[8192] = 2;
    assert_eq!(sync(&source, &mut target), 8192);
    assert_eq!(source, target);
    assert_eq!(sync(&source, &mut target), 0);
}
