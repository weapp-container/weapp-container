//! Private synchronous wx.createImage decoder. File permissions and callbacks
//! remain in AppService; the codec receives only data already owned by the VM.
use base64::prelude::{Engine as _, BASE64_STANDARD, BASE64_STANDARD_NO_PAD};
use container_core::static_image;
use rquickjs::{Ctx, Function, Object, TypedArray, Value};

const MAX_ENCODED: usize = 8 * 1024 * 1024;
const MAX_SIDE: u32 = 2048;
const MAX_RGBA: usize = MAX_SIDE as usize * MAX_SIDE as usize * 4;

fn decode<'js>(ctx: Ctx<'js>, input: Value<'js>) -> rquickjs::Result<Value<'js>> {
    let invalid = || Value::new_null(ctx.clone());
    let storage;
    let view;
    let bytes = if let Some(payload) = input.as_string() {
        let text = payload.to_string()?;
        if text.len() > MAX_ENCODED.div_ceil(3) * 4 {
            return Ok(invalid());
        }
        let codec = if text.ends_with('=') {
            BASE64_STANDARD
        } else {
            BASE64_STANDARD_NO_PAD
        };
        let Ok(decoded) = codec.decode(text) else {
            return Ok(invalid());
        };
        storage = decoded;
        storage.as_slice()
    } else {
        view = TypedArray::<u8>::from_value(input)?;
        // SAFETY: `view` stays alive and no JS is invoked before the decoder
        // finishes reading the bytes. Only owned pixels leave the codec.
        let Some(bytes) = (unsafe { view.as_bytes() }) else {
            return Ok(invalid());
        };
        bytes
    };
    // Undefined delegates only BMP to its existing portable implementation.
    // A failed native decode must not retry a less restrictive codec.
    if bytes.starts_with(b"BM") {
        return Ok(Value::new_undefined(ctx));
    }
    if bytes.len() > MAX_ENCODED {
        return Ok(invalid());
    }
    let Ok(pixels) = static_image::decode(bytes, MAX_SIDE, MAX_RGBA, MAX_RGBA) else {
        return Ok(invalid());
    };
    let image = Object::new_proto(ctx.clone(), None)?;
    image.set("width", pixels.width())?;
    image.set("height", pixels.height())?;
    // Charge retained bytes to the QuickJS heap rather than keeping an
    // unaccounted external Vec alive for every game image.
    image.set("pixels", TypedArray::<u8>::new_copy(ctx, pixels.as_raw())?)?;
    Ok(image.into_value())
}

fn encode(pixels: TypedArray<'_, u8>) -> rquickjs::Result<String> {
    // SAFETY: no JS runs while the view is borrowed; encode returns owned data.
    let bytes = unsafe { pixels.as_bytes() }
        .ok_or_else(|| rquickjs::Error::new_from_js("detached sprite", "RGBA"))?;
    Ok(BASE64_STANDARD.encode(bytes))
}

pub(super) fn install(ctx: &Ctx<'_>) -> rquickjs::Result<()> {
    ctx.globals().set(
        "__container_host_encode_sprite",
        Function::new(ctx.clone(), encode)?,
    )?;
    ctx.globals().set(
        "__container_host_decode_sprite",
        Function::new(ctx.clone(), decode)?,
    )
}
