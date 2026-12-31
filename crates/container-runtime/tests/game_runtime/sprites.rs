use super::*;
use base64::prelude::{Engine as _, BASE64_STANDARD};
use image::{ExtendedColorType, ImageEncoder};
use std::time::Instant;

#[path = "textures.rs"]
mod textures;

struct Game {
    session: Session,
    sequence: u64,
}

impl Game {
    fn new(source: &str) -> Self {
        Self::with_capabilities(source, &[])
    }

    fn with_capabilities(source: &str, extra: &[&str]) -> Self {
        let mut manifest = game_manifest(source);
        for name in extra {
            manifest
                .capabilities
                .insert((*name).into(), CapabilitySupport::Partial);
        }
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

#[test]
fn game_images_decode_static_formats_and_retire_pixels_before_error() {
    let rgba = [91, 42, 213, 117];
    let mut webp = Vec::new();
    image::codecs::webp::WebPEncoder::new_lossless(&mut webp)
        .write_image(&rgba, 1, 1, ExtendedColorType::Rgba8)
        .unwrap();
    let mut jpeg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new(&mut jpeg)
        .write_image(&[96, 96, 96], 1, 1, ExtendedColorType::Rgb8)
        .unwrap();
    let mut bmp = Vec::new();
    bmp.extend_from_slice(b"BM");
    bmp.resize(58, 0);
    bmp[10] = 54;
    bmp[14] = 40;
    bmp[18] = 1;
    bmp[22] = 1;
    bmp[26] = 1;
    bmp[28] = 24;
    bmp[54..57].copy_from_slice(&[3, 2, 1]);
    let png = png_uri(1, &rgba);
    let inputs = [
        png.trim_end_matches('=').to_owned(),
        format!("data:image/jpeg;base64,{}", BASE64_STANDARD.encode(jpeg)),
        format!("data:image/webp;base64,{}", BASE64_STANDARD.encode(webp)),
        format!("data:image/bmp;base64,{}", BASE64_STANDARD.encode(bmp)),
        format!(
            "data:image/rgba8;width=1;height=1;base64,{}",
            BASE64_STANDARD.encode(rgba)
        ),
        "data:image/png;base64,iVBORw0KGgo=".into(),
        "data:image/png;base64,bad!".into(),
    ];
    let source = format!("const inputs={};\n", json!(inputs))
        + r#"
        const image = wx.createImage(), events = [], results = [];
        image.onload = () => events.push('load');
        image.onerror = () => events.push('error');
        for (const src of inputs) {
            image.src = src;
            results.push([image.complete, image.width, image.height, image.__containerBitmap?.rgba ?? null]);
        }
        if (events.length || typeof globalThis.__container_host_decode_sprite !== 'undefined') throw Error('exposed bridge or synchronous event');
        exports.result = () => ({value: {events, results}});
    "#;
    let mut game = Game::new(&source);
    game.session.poll_timers(u64::MAX);
    let result = game.call("result");
    assert_eq!(
        result["events"],
        json!(["load", "load", "load", "load", "load", "error", "error"])
    );
    for (i, expected) in [rgba, [96, 96, 96, 255], rgba, [1, 2, 3, 255], rgba]
        .iter()
        .enumerate()
    {
        assert_eq!(
            result["results"][i],
            json!([true, 1, 1, BASE64_STANDARD.encode(expected)])
        );
    }
    for i in [5, 6] {
        assert_eq!(result["results"][i], json!([true, 0, 0, null]));
    }
}

#[test]
fn game_file_images_use_sandboxed_bytes_and_cannot_reuse_a_failed_read() {
    let rgba = [3, 17, 255, 211];
    let uri = png_uri(1, &rgba);
    let bytes = BASE64_STANDARD
        .decode(uri.split_once(',').unwrap().1)
        .unwrap();
    let source = format!("const bytes = new Uint8Array({});\n", json!(bytes))
        + r#"
        exports.result = () => {
            const fs = wx.getFileSystemManager();
            fs.writeFileSync('sprite.png', bytes.buffer);
            const img = wx.createImage();
            img.src = 'sprite.png';
            const pixel = img.__containerBitmap?.rgba;
            img.src = 'missing.png';
            return {value: [pixel, img.complete, img.width, !!img.__containerBitmap]};
        };
    "#;
    let mut game = Game::with_capabilities(
        &source,
        &[
            "wx.getFileSystemManager",
            "wx.fs.readFileSync",
            "wx.fs.writeFileSync",
        ],
    );
    assert_eq!(
        game.call("result"),
        json!([BASE64_STANDARD.encode(rgba), true, 0, false])
    );
}

#[test]
fn game_images_bound_dimensions_and_reject_animated_or_truncated_input() {
    let mut wide = Vec::new();
    image::codecs::png::PngEncoder::new(&mut wide)
        .write_image(&vec![0; 2049 * 4], 2049, 1, ExtendedColorType::Rgba8)
        .unwrap();
    let mut animated = BASE64_STANDARD
        .decode(png_uri(1, &[0; 4]).split_once(',').unwrap().1)
        .unwrap();
    animated.splice(33..33, *b"\0\0\0\x08acTL\0\0\0\x02\0\0\0\0\0\0\0\0");
    let inputs = [wide, animated, b"RIFF\x10\0\0\0WEBPANIM\0\0\0\0".to_vec()]
        .map(|bytes| format!("data:image/png;base64,{}", BASE64_STANDARD.encode(bytes)));
    let mut game = Game::new(
        &(format!("const inputs={};\n", json!(inputs))
            + r#"
        exports.result = () => ({value: inputs.map(src => {
            const img = new Image();
            img.src = src;
            return [img.complete, img.width, img.height, !!img.__containerBitmap];
        })});
    "#),
    );
    assert_eq!(game.call("result"), json!(vec![(true, 0, 0, false); 3]));
}

#[test]
fn game_draw_image_keeps_the_pixels_recorded_before_the_source_changed() {
    let red = png_uri(1, &[255, 0, 0, 255]);
    let blue = png_uri(1, &[0, 0, 255, 255]);
    let game = Game::new(&format!(
        r#"
        const image = wx.createImage();
        const ctx = wx.createCanvas().getContext('2d');
        image.src = '{red}';
        ctx.drawImage(image, 0, 0);
        image.src = '{blue}';
        ctx.drawImage(image, 1, 0);
        ctx.drawImage(image, 2, 0);
        ctx.draw();
    "#
    ));
    let frame = game.session.canvas_snapshot("game").unwrap();
    assert_eq!(
        &frame.pixels[..12],
        &[255, 0, 0, 255, 0, 0, 255, 255, 0, 0, 255, 255]
    );
}

#[cfg(all(feature = "native-webgl", target_os = "macos"))]
#[test]
#[ignore = "requires accelerated macOS CGL"]
fn gpu_sprite_upload_preserves_snapshot_and_unpack_semantics() {
    let rgba = [
        200, 80, 40, 128, 0, 255, 0, 255, 7, 8, 9, 255, 90, 6, 0, 255,
    ];
    let png = png_uri(2, &rgba);
    for kind in ["webgl", "webgl2"] {
        let mut game = Game::new(
            &(format!("const kind='{kind}', src='{png}';\n")
                + r#"
            const gl = wx.createCanvas().getContext(kind);
            if (gl.getParameter(gl.RENDERER) === 'software-canvas') throw Error('hardware required');
            const image = wx.createImage();
            image.src = src;
            const t = gl.TEXTURE_2D, f = gl.FRAMEBUFFER;
            gl.bindTexture(t, gl.createTexture());
            gl.bindFramebuffer(f, gl.createFramebuffer());
            gl.framebufferTexture2D(f, gl.COLOR_ATTACHMENT0, t, gl.getParameter(gl.TEXTURE_BINDING_2D), 0);
            const upload = () => gl.texImage2D(t, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, image);
            function sample() {
                const pixels = new Uint8Array(16);
                gl.readPixels(0, 0, 2, 2, gl.RGBA, gl.UNSIGNED_BYTE, pixels);
                if (gl.getError()) throw Error('readPixels');
                return Array.from(pixels);
            }
            exports.result = () => {
                upload();
                const patch = new Uint8Array([1, 2, 3, 255]);
                gl.texSubImage2D(t, 0, 0, 0, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, patch);
                const changed = sample();
                upload();
                const restored = sample();
                gl.pixelStorei(gl.UNPACK_FLIP_Y_WEBGL, true);
                gl.pixelStorei(gl.UNPACK_PREMULTIPLY_ALPHA_WEBGL, true);
                if (kind === 'webgl2') gl.texSubImage2D(t, 0, 0, 0, gl.RGBA, gl.UNSIGNED_BYTE, image);
                else upload();
                image.src = 'data:image/png;base64,broken';
                const transformed = sample();
                const canvas = wx.createOffscreenCanvas({width:2, height:2});
                const paint = canvas.getContext('2d');
                paint.fillStyle = '#336699';
                paint.fillRect(0,0,2,2);
                gl.pixelStorei(gl.UNPACK_FLIP_Y_WEBGL, false);
                gl.pixelStorei(gl.UNPACK_PREMULTIPLY_ALPHA_WEBGL, false);
                gl.texImage2D(t, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, canvas);
                paint.clearRect(0,0,2,2);
                gl.texSubImage2D(t, 0, 0, 0, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, patch);
                const original = Array.from(paint.getImageData(0,0,1,1).data);
                return {value: [changed, restored, transformed, sample(), original]};
            };
        "#),
        );
        let mut changed = rgba;
        changed[..4].copy_from_slice(&[1, 2, 3, 255]);
        let transformed = [
            7, 8, 9, 255, 90, 6, 0, 255, 100, 40, 20, 128, 0, 255, 0, 255,
        ];
        assert_eq!(
            game.call("result"),
            json!([
                changed,
                rgba,
                transformed,
                [1, 2, 3, 255, 51, 102, 153, 255, 51, 102, 153, 255, 51, 102, 153, 255],
                [0, 0, 0, 0]
            ]),
            "{kind}"
        );
    }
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
