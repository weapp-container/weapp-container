use super::*;

// Use a common WebGL 2 subset: the original software renderer has no GPU
// framebuffer attachment path. Sample through a shader on every backend.
const SCENE: &str = r#"
    const images = inputs.map(url => {
        const img = wx.createImage();
        img.src = url;
        if (!img.complete || img.width !== side || img.height !== side) throw Error('invalid PNG');
        return img;
    });
    // The original host takes a 2D context on the primary canvas at startup.
    const canvas = screenTarget ? wx.createCanvas() : wx.createOffscreenCanvas({width: 4, height: 4});
    const gl = canvas.getContext('webgl2');
    const program = gl.createProgram();
    function attach(type, source) {
        const s = gl.createShader(type);
        gl.shaderSource(s, source);
        gl.compileShader(s);
        if (!gl.getShaderParameter(s, gl.COMPILE_STATUS)) throw Error(gl.getShaderInfoLog(s));
        gl.attachShader(program, s);
    }
    attach(gl.VERTEX_SHADER, 'attribute vec2 p; void main(){ gl_Position = vec4(p,0.0,1.0); }');
    attach(gl.FRAGMENT_SHADER, 'precision highp float; uniform sampler2D tex; uniform vec2 uv; void main(){ gl_FragColor = texture2D(tex,uv); }');
    gl.linkProgram(program);
    if (!gl.getProgramParameter(program, gl.LINK_STATUS)) throw Error(gl.getProgramInfoLog(program));
    gl.useProgram(program);
    gl.bindBuffer(gl.ARRAY_BUFFER, gl.createBuffer());
    gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1,-1, 3,-1, -1,3]), gl.STATIC_DRAW);
    const attr = gl.getAttribLocation(program, 'p');
    gl.enableVertexAttribArray(attr);
    gl.vertexAttribPointer(attr, 2, gl.FLOAT, false, 0, 0);
    const uv = gl.getUniformLocation(program, 'uv');
    gl.uniform1i(gl.getUniformLocation(program, 'tex'), 0);
    const t = gl.TEXTURE_2D;
    gl.bindTexture(t, gl.createTexture());
    gl.texParameteri(t, gl.TEXTURE_MIN_FILTER, gl.NEAREST);
    gl.texParameteri(t, gl.TEXTURE_MAG_FILTER, gl.NEAREST);
    gl.viewport(0,0,4,4);
    const define = img => gl.texImage2D(t, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, img);
    const rgba = new Uint8Array(4);
    function sample(x, y) {
        gl.uniform2f(uv, (x + .5) / side, (y + .5) / side);
        gl.drawArrays(gl.TRIANGLES, 0, 3);
        gl.readPixels(0, 0, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, rgba);
        if (gl.getError()) throw Error('texture draw failed');
        return Array.from(rgba);
    }
    const patch = new Uint8Array(8 * 8 * 4).fill(255);
    let i = 0;
    exports.reset = () => { i = 0; define(images[0]); return {value: sample(7,11)} };
    exports.repeat = () => { define(images[0]); return {value: sample(7,11)} };
    exports.switchImage = () => { i ^= 1; define(images[i]); return {value: sample(7,11)} };
    exports.load = () => { i ^= 1; images[0].src = inputs[i]; return {value: [images[0].width, images[0].height]} };
    exports.combined = () => { exports.load(); return exports.repeat() };
    exports.patch = () => {
        i ^= 1;
        patch[0] = i ? 101 : 57;
        gl.texSubImage2D(t, 0, 7, 11, 8, 8, gl.RGBA, gl.UNSIGNED_BYTE, patch);
        return {value: sample(7,11)};
    };
    exports.outside = () => ({value: sample(6,11)});
    exports.bitmap = () => ({value: images[0].__containerBitmap.rgba});
    exports.renderer = () => ({value: gl.getParameter(gl.RENDERER)});
"#;

fn scene(side: u32) -> (Game, Vec<u8>) {
    let pixels = [17u8, 213].map(|red| {
        (0..side * side)
            .flat_map(|i| [red, (i % side) as u8, (i / side) as u8, 255])
            .collect::<Vec<_>>()
    });
    let inputs = pixels.each_ref().map(|bytes| {
        use image::codecs::png::{CompressionType, FilterType, PngEncoder};
        let mut png = Vec::new();
        // The 128px PNGs have a clear Adler-32 high bit for the legacy guest.
        PngEncoder::new_with_quality(&mut png, CompressionType::Default, FilterType::Avg)
            .write_image(bytes, side, side, ExtendedColorType::Rgba8)
            .unwrap();
        format!("data:image/png;base64,{}", BASE64_STANDARD.encode(png))
    });
    let screen = std::env::var_os("WEAPP_CONTAINER_WEBGL_GPU").is_some();
    let code = format!(
        "const side={side}, screenTarget={screen}, inputs={};\n",
        json!(inputs)
    ) + SCENE;
    let [_, last] = pixels;
    (Game::new(&code), last)
}

#[cfg(all(feature = "native-webgl", target_os = "macos"))]
#[test]
#[ignore = "requires accelerated macOS WebGL 2"]
fn sprite_reuse_requires_unchanged_pixels_and_unpack_state() {
    let png = png_uri(
        2,
        &[255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 0, 0, 0, 255],
    );
    let other = png_uri(2, &[123; 16]);
    let mut game = Game::new(
        &(format!("const red='{png}', other='{other}';\n")
            + r#"
        exports.test = () => {
            const gl = wx.createCanvas().getContext('webgl2');
            if (gl.getParameter(gl.RENDERER) === 'software-canvas') throw Error('expected GPU');
            const t = gl.TEXTURE_2D, f = gl.FRAMEBUFFER, image = wx.createImage();
            gl.bindFramebuffer(f, gl.createFramebuffer());
            function bind() {
                const texture = gl.createTexture();
                gl.bindTexture(t, texture);
                gl.framebufferTexture2D(f, gl.COLOR_ATTACHMENT0, t, texture, 0);
                return texture;
            }
            const first = bind();
            const upload = () => gl.texImage2D(t, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, image);
            function read() {
                const p = new Uint8Array(4);
                gl.readPixels(0,0,1,1,gl.RGBA,gl.UNSIGNED_BYTE,p);
                if (gl.getError()) throw Error('bad read');
                return Array.from(p);
            }
            image.src = red;
            upload(); upload();
            const result = [read()];
            gl.clearColor(0, 1, 0, 1);
            gl.clear(gl.COLOR_BUFFER_BIT);
            result.push(read());
            upload();
            result.push(read());
            gl.pixelStorei(gl.UNPACK_FLIP_Y_WEBGL, true);
            upload();
            result.push(read());
            gl.pixelStorei(gl.UNPACK_FLIP_Y_WEBGL, false);
            upload();
            result.push(read());
            gl.pixelStorei(gl.UNPACK_SKIP_ROWS, 1);
            upload();
            result.push(gl.getError() === gl.INVALID_OPERATION);
            gl.pixelStorei(gl.UNPACK_SKIP_ROWS, 0);
            const publicId = image.__containerBitmap.id;
            image.src = other;
            image.__containerBitmap.id = publicId;
            upload();
            result.push(read());
            gl.deleteTexture(first);
            bind(); upload();
            result.push(read());
            image.__containerBitmap.rgba = 'broken';
            upload();
            result.push(gl.getError() === gl.INVALID_OPERATION);
            const canvas = wx.createOffscreenCanvas({type:'2d', width:2, height:2});
            const paint = canvas.getContext('2d');
            Object.defineProperty(Object.prototype, 'id', {value:99, writable:true, configurable:true});
            try {
                for (const color of ['#ff0000', '#00ff00']) {
                    paint.fillStyle = color;
                    paint.fillRect(0,0,2,2);
                    gl.texImage2D(t,0,gl.RGBA,gl.RGBA,gl.UNSIGNED_BYTE,canvas);
                    result.push(read());
                }
            } finally { delete Object.prototype.id; }
            return {value: result};
        };
    "#),
    );
    let red = [255, 0, 0, 255];
    assert_eq!(
        game.call("test"),
        json!([
            red,
            [0, 255, 0, 255],
            red,
            [0, 0, 255, 255],
            red,
            true,
            [123, 123, 123, 123],
            [123, 123, 123, 123],
            true,
            red,
            [0, 255, 0, 255]
        ])
    );
}

#[cfg(all(feature = "native-webgl", target_os = "macos"))]
#[test]
#[ignore = "requires accelerated macOS WebGL 2"]
fn atlas_patches_survive_sampling_redefinition_and_framebuffer_handoff() {
    let mut game = Game::new(
        &("const screenTarget=true, side=128, inputs=[];\n".to_owned()
            + SCENE
            + r#"
        exports.update = () => {
            if (gl.getParameter(gl.RENDERER) === 'software-canvas') throw Error('hardware required');
            const color = (x, y, red) => gl.texSubImage2D(t,0,x,y,1,1,gl.RGBA,gl.UNSIGNED_BYTE,new Uint8Array([red,0,0,255]));
            const defineBlank = () => gl.texImage2D(t,0,gl.RGBA8,side,side,0,gl.RGBA,gl.UNSIGNED_BYTE,null);
            defineBlank();
            color(7,11,17); // no driver allocation yet
            const samples = [sample(7,11)];
            color(7,11,33);
            color(6,11,77);
            color(7,11,99);
            samples.push(sample(7,11), sample(6,11));
            color(128,11,45);
            samples.push(gl.getError() === gl.INVALID_VALUE);
            const texture = gl.getParameter(gl.TEXTURE_BINDING_2D);
            gl.bindFramebuffer(gl.FRAMEBUFFER,gl.createFramebuffer());
            gl.framebufferTexture2D(gl.FRAMEBUFFER,gl.COLOR_ATTACHMENT0,t,texture,0);
            gl.readPixels(6,11,1,1,gl.RGBA,gl.UNSIGNED_BYTE,rgba);
            samples.push(Array.from(rgba));
            gl.bindFramebuffer(gl.FRAMEBUFFER,null);
            defineBlank();
            color(6,11,55); // old GPU allocation must not override the new blank
            samples.push(sample(7,11), sample(6,11));
            return {value: samples};
        };
    "#),
    );
    assert_eq!(
        game.call("update"),
        json!([
            [17, 0, 0, 255],
            [99, 0, 0, 255],
            [77, 0, 0, 255],
            true,
            [77, 0, 0, 255],
            [0, 0, 0, 0],
            [55, 0, 0, 255]
        ])
    );
}

#[test]
#[ignore = "benchmark: identical software and hardware sampling workload"]
fn benchmark_texture_stream() {
    measure(128, &["load", "repeat", "switchImage", "patch", "combined"]);
}

#[cfg(all(feature = "native-webgl", target_os = "macos"))]
#[test]
#[ignore = "benchmark: 4 MiB textures, requires accelerated macOS WebGL 2"]
fn benchmark_texture_atlas() {
    assert_eq!(
        std::env::var("WEAPP_CONTAINER_WEBGL_GPU").as_deref(),
        Ok("1")
    );
    measure(1024, &["repeat", "switchImage", "patch"]);
}

fn measure(side: u32, modes: &[&str]) {
    for &mode in modes {
        let (mut game, pixels) = scene(side);
        let renderer = game.call("renderer");
        if std::env::var("WEAPP_CONTAINER_WEBGL_GPU").as_deref() == Ok("1") {
            assert_ne!(renderer, "software-canvas", "hardware requested");
        } else {
            assert_eq!(renderer, "software-canvas");
        }
        assert_eq!(game.call("reset"), json!([17, 7, 11, 255]));
        let mut samples = Vec::new();
        for i in 0..11 {
            let start = Instant::now();
            let result = game.call(mode);
            let elapsed = start.elapsed().as_nanos();
            let expected = match mode {
                "load" => json!([side, side]),
                "repeat" => json!([17, 7, 11, 255]),
                "patch" => json!([if i % 2 == 0 { 101 } else { 57 }, 255, 255, 255]),
                _ => json!([if i % 2 == 0 { 213 } else { 17 }, 7, 11, 255]),
            };
            assert_eq!(result, expected, "{mode} step {i} on {renderer}");
            if i >= 2 {
                samples.push(elapsed);
            }
        }
        if mode == "patch" {
            assert_eq!(game.call("outside"), json!([17, 6, 11, 255]));
        }
        if matches!(mode, "combined" | "load") {
            assert_eq!(game.call("bitmap"), BASE64_STANDARD.encode(pixels));
        }
        samples.sort_unstable();
        eprintln!(
            "texture mode={mode} side={side} renderer={renderer} warmup=2 samples_ns={samples:?} median_ns={}",
            samples[4]
        );
    }
}
