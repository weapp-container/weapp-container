//! Only owned values cross the channel. Views snapshot their visible bytes, not their backing store.

use rquickjs::function::This;
use rquickjs::object::Property;
use rquickjs::{
    Array, ArrayBuffer, Atom, Ctx, Error, Exception, Function, IntoJs, Object, Result, Value, qjs,
};

const MAX_MESSAGE_BYTES: usize = 16 * 1024 * 1024;
const MAX_MESSAGE_DEPTH: usize = 32;
const MAX_MESSAGE_NODES: usize = 4096;

#[derive(Debug)]
pub(super) enum WorkerValue {
    Undefined,
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Bytes(Vec<u8>),
    Array(Vec<WorkerValue>),
    Object(Vec<(String, WorkerValue)>),
}

// QuickJS exposes native typed-array ranges, but DataView requires its intrinsic getters.
// Capture them before guest code can replace them. rquickjs clears runtime userdata before
// JS_FreeRuntime; these handles never leave their owning runtime.
#[derive(rquickjs::JsLifetime)]
struct Intrinsics<'js> {
    object_class: qjs::JSClassID,
    buffer: Function<'js>,
    byte_offset: Function<'js>,
    byte_length: Function<'js>,
}

pub(super) fn install<'js>(ctx: &Ctx<'js>) -> Result<()> {
    let globals = ctx.globals();
    let object: Object = globals.get("Object")?;
    let prototype: Object = object.get("prototype")?;
    let descriptor: Function = object.get("getOwnPropertyDescriptor")?;
    let data_view: Object = globals.get::<_, Object>("DataView")?.get("prototype")?;
    let getter = |name: &str| -> Result<Function<'js>> {
        descriptor
            .call::<_, Object>((data_view.as_value(), name))?
            .get("get")
    };
    ctx.store_userdata(Intrinsics {
        // SAFETY: prototype is a live value; this class query neither invokes JS nor retains it.
        object_class: unsafe { qjs::JS_GetClassID(prototype.as_raw()) },
        buffer: getter("buffer")?,
        byte_offset: getter("byteOffset")?,
        byte_length: getter("byteLength")?,
    })?;
    Ok(())
}

struct Encoder<'a, 'js> {
    intrinsics: &'a Intrinsics<'js>,
    ancestors: Vec<Object<'js>>,
    bytes_left: usize,
    nodes_left: usize,
}

pub(super) fn encode(value: Value<'_>) -> Result<WorkerValue> {
    let ctx = value.ctx();
    let intrinsics = ctx
        .userdata::<Intrinsics>()
        .ok_or_else(|| Exception::throw_internal(ctx, "worker message intrinsics not installed"))?;
    Encoder {
        intrinsics: &intrinsics,
        ancestors: Vec::new(),
        bytes_left: MAX_MESSAGE_BYTES,
        nodes_left: MAX_MESSAGE_NODES - 1, // root
    }
    .value(&value)
}

impl<'js> Encoder<'_, 'js> {
    fn charge(&mut self, ctx: &Ctx<'js>, len: usize) -> Result<()> {
        self.bytes_left = self
            .bytes_left
            .checked_sub(len)
            .ok_or_else(|| Exception::throw_range(ctx, "worker message exceeds byte limit"))?;
        Ok(())
    }

    fn string(&mut self, string: rquickjs::String<'js>) -> Result<String> {
        let ctx = string.ctx().clone();
        let text = string.to_cstring()?;
        self.charge(&ctx, text.len())?;
        Ok(text.validate()?.as_str().to_owned())
    }

    fn value(&mut self, value: &Value<'js>) -> Result<WorkerValue> {
        if value.is_undefined() {
            return Ok(WorkerValue::Undefined);
        }
        if value.is_null() {
            return Ok(WorkerValue::Null);
        }
        if let Some(b) = value.as_bool() {
            return Ok(WorkerValue::Bool(b));
        }
        if let Some(n) = value.as_number() {
            return Ok(WorkerValue::Number(n));
        }
        if let Some(s) = value.as_string() {
            return self.string(s.clone()).map(WorkerValue::String);
        }
        let ctx = value.ctx();
        let unsupported = || Exception::throw_type(ctx, "unsupported value in worker message");
        let object = value.as_object().ok_or_else(unsupported)?;
        if let Some(array) = value.as_array() {
            let len = array.len();
            self.enter(object, len)?;
            let mut items = Vec::with_capacity(len);
            for i in 0..len {
                items.push(self.value(&array.get(i)?)?);
            }
            self.ancestors.pop();
            return Ok(WorkerValue::Array(items));
        }

        // SAFETY: all brand queries inspect a live QuickJS value without running guest code.
        if unsafe { qjs::JS_IsArrayBuffer(value.as_raw()) } {
            return self.bytes(value, None);
        }
        if unsafe { qjs::JS_GetTypedArrayType(value.as_raw()) } >= 0 {
            let (buffer, offset, len) = typed_array_range(value)?;
            return self.bytes(&buffer, Some((offset, len)));
        }
        if unsafe { qjs::JS_IsDataView(value.as_raw()) } {
            let view = self.intrinsics;
            let offset = view.byte_offset.call((This(value),))?;
            let len = view.byte_length.call((This(value),))?;
            let buffer = view.buffer.call((This(value),))?;
            return self.bytes(&buffer, Some((offset, len)));
        }
        if unsafe { qjs::JS_GetClassID(value.as_raw()) } != self.intrinsics.object_class {
            return Err(unsupported());
        }
        let keys = object.keys::<Atom>();
        self.enter(object, keys.len())?;
        let mut entries = Vec::with_capacity(keys.len());
        for key in keys {
            let key = key?;
            let name = self.string(key.to_js_string()?)?;
            entries.push((name, self.value(&object.get(key)?)?));
        }
        self.ancestors.pop();
        Ok(WorkerValue::Object(entries))
    }

    // Reserve all immediate children before allocating, including holes in sparse arrays.
    fn enter(&mut self, object: &Object<'js>, children: usize) -> Result<()> {
        let ctx = object.ctx();
        if self.ancestors.contains(object) {
            return Err(Exception::throw_type(ctx, "cyclic worker message"));
        }
        if children != 0 && self.ancestors.len() >= MAX_MESSAGE_DEPTH {
            return Err(Exception::throw_range(
                ctx,
                "worker message exceeds nesting depth",
            ));
        }
        self.nodes_left = self
            .nodes_left
            .checked_sub(children)
            .ok_or_else(|| Exception::throw_range(ctx, "worker message exceeds node limit"))?;
        self.ancestors.push(object.clone());
        Ok(())
    }

    fn bytes(&mut self, value: &Value<'js>, range: Option<(usize, usize)>) -> Result<WorkerValue> {
        let ctx = value.ctx();
        // SAFETY: read the live backing object's brand. Never borrow shared storage as &[u8].
        if !unsafe { qjs::JS_IsArrayBuffer(value.as_raw()) } {
            return Err(Exception::throw_type(ctx, "invalid worker ArrayBuffer"));
        }
        // JS_GetArrayBuffer throws for a detached buffer, even when its length would be zero.
        let buffer = value
            .as_object()
            .and_then(Object::as_array_buffer)
            .ok_or(Error::Exception)?;
        let size = buffer.len();
        let (offset, len) = range.unwrap_or((0, size));
        if offset > size || len > size - offset {
            return Err(Exception::throw_range(
                ctx,
                "worker ArrayBufferView out of bounds",
            ));
        }
        self.charge(ctx, len)?;
        // SAFETY: the non-shared buffer stays rooted and no JS runs while the slice is live.
        let bytes = unsafe { buffer.as_bytes() }.ok_or(Error::Exception)?;
        Ok(WorkerValue::Bytes(bytes[offset..offset + len].to_vec()))
    }
}

fn typed_array_range<'js>(value: &Value<'js>) -> Result<(Value<'js>, usize, usize)> {
    let ctx = value.ctx();
    let (mut offset, mut len) = (0, 0);
    // SAFETY: the typed array belongs to ctx and both out-parameters are live. QuickJS
    // rejects detached/out-of-bounds views and returns an owned buffer reference on success.
    let buffer = unsafe {
        let raw = qjs::JS_GetTypedArrayBuffer(
            ctx.as_raw().as_ptr(),
            value.as_raw(),
            &mut offset,
            &mut len,
            std::ptr::null_mut(),
        );
        if qjs::JS_IsException(raw) {
            return Err(Error::Exception);
        }
        Value::from_raw(ctx.clone(), raw)
    };
    Ok((buffer, offset as usize, len as usize))
}

pub(super) fn decode<'js>(ctx: &Ctx<'js>, value: WorkerValue) -> Result<Value<'js>> {
    match value {
        WorkerValue::Undefined => Ok(Value::new_undefined(ctx.clone())),
        WorkerValue::Null => Ok(Value::new_null(ctx.clone())),
        WorkerValue::Bool(b) => Ok(Value::new_bool(ctx.clone(), b)),
        WorkerValue::Number(n) => Ok(Value::new_number(ctx.clone(), n)),
        WorkerValue::String(s) => s.into_js(ctx),
        WorkerValue::Bytes(bytes) => Ok(ArrayBuffer::new(ctx.clone(), bytes)?.into_value()),
        WorkerValue::Array(items) => {
            let array = Array::new(ctx.clone())?;
            for (index, item) in items.into_iter().enumerate() {
                array
                    .as_object()
                    .prop(index as u32, data_property(decode(ctx, item)?))?;
            }
            Ok(array.into_value())
        }
        WorkerValue::Object(entries) => {
            let object = Object::new(ctx.clone())?;
            for (key, item) in entries {
                object.prop(key, data_property(decode(ctx, item)?))?;
            }
            Ok(object.into_value())
        }
    }
}

// Define own data properties instead of invoking inherited setters (notably __proto__).
fn data_property(value: Value<'_>) -> Property<Value<'_>> {
    Property::from(value).writable().enumerable().configurable()
}

#[cfg(test)]
mod tests {
    use super::*;
    use rquickjs::{Context, Runtime};

    fn with_context(test: impl FnOnce(Ctx<'_>)) {
        let runtime = Runtime::new().unwrap();
        let context = Context::full(&runtime).unwrap();
        context.with(|ctx| {
            install(&ctx).unwrap();
            test(ctx);
        });
    }

    #[test]
    fn views_snapshot_only_the_visible_range_even_with_shadowed_properties() {
        with_context(|ctx| {
            let views = ctx.eval(r#"
                const bytes = Uint8Array.from({length: 24}, (_, i) => i);
                const views = [Int8Array, Uint8Array, Uint8ClampedArray, Int16Array, Uint16Array,
                    Int32Array, Uint32Array, Float16Array, Float32Array, Float64Array,
                    BigInt64Array, BigUint64Array].map(T => new T(bytes.buffer, 8, 8 / T.BYTES_PER_ELEMENT));
                views.push(new DataView(bytes.buffer, 8, 8));
                for (const view of views) Object.defineProperties(view, {
                    buffer: {value: null}, byteOffset: {value: 0}, byteLength: {value: 24}
                });
                Object.defineProperty(DataView.prototype, 'byteOffset', {get() { throw Error(); }});
                views
            "#).unwrap();
            let message = encode(views).unwrap();
            ctx.eval::<(), _>("bytes.fill(0)").unwrap();
            ctx.globals()
                .set("copies", decode(&ctx, message).unwrap())
                .unwrap();
            assert!(ctx.eval::<bool, _>(r#"
                copies.length === views.length && copies.every(copy =>
                    copy instanceof ArrayBuffer && copy.byteLength === 8 &&
                    new Uint8Array(copy).every((byte, i) => byte === i + 8))
            "#).unwrap());
        });
    }

    #[test]
    fn own_keys_and_sparse_values_survive_without_invoking_inherited_setters() {
        with_context(|ctx| {
            let input = ctx.eval(r#"
                const child = Object.create(null);
                child.__proto__ = {polluted: true};
                child.constructor = 1;
                child[Symbol()] = 2;
                Object.defineProperty(child, 'hidden', {value: 3});
                [child, child, , -0, NaN, Infinity, undefined, null]
            "#).unwrap();
            let message = encode(input).unwrap();
            ctx.eval::<(), _>(
                "Object.defineProperty(Array.prototype, '0', {set() { throw Error(); }})",
            )
            .unwrap();
            ctx.globals()
                .set("result", decode(&ctx, message).unwrap())
                .unwrap();
            assert!(ctx.eval::<bool, _>(r#"
                const item = result[0];
                Object.getPrototypeOf(item) === Object.prototype && !item.polluted &&
                Object.keys(item).join() === '__proto__,constructor' && item.constructor === 1 &&
                item.__proto__.polluted && result[1].__proto__.polluted &&
                result.length === 8 && result[2] === undefined && Object.is(result[3], -0) &&
                Number.isNaN(result[4]) && result[5] === Infinity &&
                result[6] === undefined && result[7] === null
            "#).unwrap());
        });
    }

    #[test]
    fn invalid_views_and_over_budget_messages_fail_before_delivery() {
        with_context(|ctx| {
            for source in [
                "const a = {}; a.self = a; a",
                "Array(33).fill(0).reduce(x => [x], 0)",
                "Array(4096)",
                // Exactly 16 MiB of values, plus the single byte of the key.
                "({x: Array(2048).fill('x'.repeat(8192))})",
                "new Proxy({}, {ownKeys() { throw 'unexpected enumeration'; }})",
                "Object.setPrototypeOf(new Map(), null)",
                "const b = new ArrayBuffer(0); b.transfer(); b",
                "const t = new Uint16Array(4); t.buffer.transfer(); t",
                "const d = new DataView(new ArrayBuffer(0)); d.buffer.transfer(); d",
                "const r = new ArrayBuffer(8, {maxByteLength: 8}); const v = new Int32Array(r, 4, 1); r.resize(4); v",
                "const s = new ArrayBuffer(8, {maxByteLength: 8}); const w = new DataView(s, 4, 4); s.resize(4); w",
            ] {
                let value = ctx.eval(source).unwrap();
                assert!(matches!(encode(value), Err(Error::Exception)), "{source}");
                assert!(ctx.catch().is_error(), "{source}");
            }
        });
    }
}
