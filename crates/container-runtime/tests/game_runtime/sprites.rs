use super::*;
use base64::prelude::{Engine as _, BASE64_STANDARD};
use image::{ExtendedColorType, ImageEncoder};
use std::time::Instant;

struct Game {
    session: Session,
    sequence: u64,
}

impl Game {
    fn new(source: &str) -> Self {
        let mut manifest = game_manifest(source);
        manifest
            .capabilities
            .insert("wx.createImage".into(), CapabilitySupport::Full);
        manifest.refresh_integrity().unwrap();
        let mut config = SessionConfig::default();
        config.host.window_width = 4;
        config.host.window_height = 4;
        let mut session = Session::new(manifest, config).unwrap();
        let mut sequence = 0;
        let init = dispatch(
            &mut session,
            &mut sequence,
            op::APP_INIT,
            json!({"modules":[
                {"id":"module:game.json", "source":GAME_JSON},
                {"id":"module:game.js", "source":source}
            ]}),
        );
        assert_eq!(init.messages[0].payload["ok"], true, "{init:?}");
        Self { session, sequence }
    }

    fn call(&mut self, name: &str) -> Value {
        let mut result = dispatch(
            &mut self.session,
            &mut self.sequence,
            op::MODULE_CALL,
            json!({"moduleId":"module:game.js", "export":name}),
        );
        let response = &mut result.messages[0].payload;
        assert_eq!(response["ok"], true, "{response}");
        response["result"][0]["value"].take()
    }
}

fn png_uri(size: u32, rgba: &[u8]) -> String {
    let mut compressed = Vec::new();
    image::codecs::png::PngEncoder::new(&mut compressed)
        .write_image(rgba, size, size, ExtendedColorType::Rgba8)
        .unwrap();
    format!(
        "data:image/png;base64,{}",
        BASE64_STANDARD.encode(compressed)
    )
}

// Alternate two asymmetric images. A stale texture, wrong row order, or
// transparent fallback must fail even when the driver returns GL_NO_ERROR.
fn measure(mode: &str) {
    const SIDE: u32 = 128;
    let pixels = [17u8, 213].map(|red| {
        (0..SIDE * SIDE)
            .flat_map(|i| [red, (i % SIDE) as u8, (i / SIDE) as u8, 255])
            .collect::<Vec<_>>()
    });
    let inputs = pixels.each_ref().map(|bytes| png_uri(SIDE, bytes));
    let source = format!(
        "const inputs={}, mode='{mode}', side={SIDE};\n",
        json!(inputs)
    ) + r#"
        let index = 0;
        const images = inputs.map(() => wx.createImage());
        if (mode === 'upload') images.forEach((img, i) => { img.src = inputs[i] });
        const gl = mode !== 'decode' && wx.createCanvas().getContext('webgl2');
        if (mode !== 'decode' && (!gl || gl.getParameter(gl.RENDERER) === 'software-canvas')) throw Error('hardware WebGL 2 required');
        if (gl) {
            const texture = gl.createTexture();
            gl.bindTexture(gl.TEXTURE_2D, texture);
            gl.bindFramebuffer(gl.FRAMEBUFFER, gl.createFramebuffer());
            gl.framebufferTexture2D(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.TEXTURE_2D, texture, 0);
        }
        exports.renderer = () => ({value: gl ? gl.getParameter(gl.RENDERER) : 'QuickJS'});
        exports.step = () => {
            index ^= 1;
            const img = images[index];
            if (mode !== 'upload') img.src = inputs[index];
            if (!img.complete || img.width !== side || img.height !== side) throw Error('decode failed');
            if (gl) {
                gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, img);
                if (gl.checkFramebufferStatus(gl.FRAMEBUFFER) !== gl.FRAMEBUFFER_COMPLETE) throw Error('incomplete FBO');
                const p = new Uint8Array(4);
                gl.readPixels(7, 11, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, p);
                if (gl.getError() || p[0] !== (index ? 213 : 17) || p[1] !== 7 || p[2] !== 11 || p[3] !== 255) throw Error('incorrect GPU pixel ' + p);
            }
            return {value: index};
        };
        exports.bitmap = () => ({value: images[index].__containerBitmap.rgba});
    "#;
    let mut game = Game::new(&source);
    let renderer = game.call("renderer");
    let mut times = Vec::new();
    for i in 0..11 {
        let start = Instant::now();
        let index = game.call("step");
        let ns = start.elapsed().as_nanos();
        assert_eq!(index, (i + 1) % 2);
        if i >= 2 {
            times.push(ns);
        }
    }
    // Compare complete decoded bytes outside the timed module calls.
    assert_eq!(game.call("bitmap"), BASE64_STANDARD.encode(&pixels[1]));
    times.sort_unstable();
    eprintln!("sprite mode={mode} renderer={renderer} side={SIDE} warmup=2 samples_ns={times:?} median_ns={}", times[times.len()/2]);
}

#[test]
#[ignore = "benchmark: QuickJS PNG data URI to complete image"]
fn benchmark_sprite_decode() {
    measure("decode");
}

#[cfg(all(feature = "native-webgl", target_os = "macos"))]
#[test]
#[ignore = "benchmark: requires accelerated macOS WebGL 2"]
fn benchmark_sprite_upload() {
    measure("upload");
    measure("combined");
}
