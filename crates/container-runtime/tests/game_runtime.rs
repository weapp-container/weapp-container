//! Portable schema-v4 mini-game events, lifecycle, Canvas and frame coverage.
//! This is headless/QuickJS evidence and does not certify WeChat DevTools or a device.
#![cfg(feature = "quickjs-native")]

use container_bridge::{op, BridgeEnvelope};
use container_core::EngineKind;
use container_ir::{
    hex_digest, AppInfo, CapabilitySupport, CompilerInfo, ContainerManifestV1, Module,
    ModuleFormat, ModuleScope,
};
use container_runtime::{Session, SessionConfig};
use serde_json::{json, Value};

#[path = "game_runtime/sprites.rs"]
mod sprites;

const GAME_JSON: &str = r#"{"deviceOrientation":"portrait"}"#;
const GAME_JS: &str = r#"
GameGlobal.gameLoaded = true;
const canvas = wx.createCanvas();
canvas.__proto__.__proto__ = { adapterMarker: 7 };
const context = canvas.getContext('2d');
let touches = 0;
let ended = 0;
let cancelled = 0;
let shown = 0;
let keys = [];
let keyUps = [];
let moved = 0;
let scene = 0;
let hidden = 0;
let motion = [];
let acceleration = [];
let keyboardHeight = -1;
let audioInterruptions = 0;
let memoryLevel = '';
let resize = [];
let frames = [];
let cancelledFrames = 0;
function paint(color) {
  context.fillStyle = color;
  context.fillRect(0, 0, 2, 2);
  context.draw();
}
paint('#ff0000');
wx.onTouchStart(function(event) {
  touches += event.touches.length;
  paint('#0000ff');
});
wx.onTouchMove(function(event) { moved = event.changedTouches[0].x; });
wx.onTouchEnd(function() { ended += 1; });
wx.onTouchCancel(function() { cancelled += 1; });
wx.onShow(function(options) { shown += 1; scene = options.scene || 0; });
wx.onHide(function() { hidden += 1; });
wx.onKeyDown(function(event) { keys.push(event.key); });
wx.onKeyUp(function(event) { keyUps.push(event.key); });
wx.onDeviceMotionChange(function(event) { motion.push([event.alpha, event.beta, event.gamma]); });
wx.onAccelerometerChange(function(event) { acceleration.push([event.x, event.y, event.z]); });
wx.onKeyboardHeightChange(function(event) { keyboardHeight = event.height; });
wx.onAudioInterruptionBegin(function() { audioInterruptions += 1; });
wx.onAudioInterruptionEnd(function() { audioInterruptions += 1; });
wx.onMemoryWarning(function(event) { memoryLevel = event.level; });
wx.onWindowResize(function(event) {
  resize.push([event.size.windowWidth, event.size.windowHeight]);
  paint('#00ff00');
});
exports.scheduleFrames = function() {
  requestAnimationFrame(function(timestamp) { frames.push(timestamp); });
  requestAnimationFrame(function(timestamp) { frames.push(timestamp); });
};
exports.scheduleCancelledFrame = function() {
  var id = requestAnimationFrame(function() { cancelledFrames += 1; });
  cancelAnimationFrame(id);
};
exports.state = function() {
    return {value: {
    loaded: GameGlobal.gameLoaded, globalAlias: GameGlobal === globalThis, adapterMarker: canvas.adapterMarker, touches, ended, cancelled, moved, shown, scene, hidden, keys, keyUps,
    motion, acceleration, keyboardHeight, audioInterruptions, memoryLevel, resize,
    frames, cancelledFrames
  }};
};
"#;

fn game_manifest(game_js: &str) -> ContainerManifestV1 {
    let mut manifest = ContainerManifestV1 {
        schema_version: 4,
        compiler: CompilerInfo {
            name: "weapp-vite".into(),
            commit: "game-runtime-test".into(),
            platform: "weapp".into(),
        },
        app: AppInfo {
            app_json: "game.json".into(),
            entry_module: "game.js".into(),
        },
        modules: vec![
            Module {
                id: "module:game.json".into(),
                sha256: hex_digest(GAME_JSON.as_bytes()),
                format: ModuleFormat::Json,
                scope: ModuleScope::App,
                dependencies: vec![],
            },
            Module {
                id: "module:game.js".into(),
                sha256: hex_digest(game_js.as_bytes()),
                format: ModuleFormat::Commonjs,
                scope: ModuleScope::App,
                dependencies: vec![],
            },
        ],
        ..Default::default()
    };
    for name in [
        "wx.createCanvas",
        "wx.createCanvasContext",
        "wx.createOffscreenCanvas",
        "wx.canvas.draw",
        "wx.getWindowInfo",
        "wx.onTouchStart",
        "wx.offTouchStart",
        "wx.onTouchMove",
        "wx.offTouchMove",
        "wx.onTouchEnd",
        "wx.offTouchEnd",
        "wx.onTouchCancel",
        "wx.offTouchCancel",
        "wx.onShow",
        "wx.offShow",
        "wx.onHide",
        "wx.offHide",
        "wx.onKeyDown",
        "wx.offKeyDown",
        "wx.onKeyUp",
        "wx.offKeyUp",
        "wx.onDeviceMotionChange",
        "wx.offDeviceMotionChange",
        "wx.onAccelerometerChange",
        "wx.offAccelerometerChange",
        "wx.onKeyboardHeightChange",
        "wx.offKeyboardHeightChange",
        "wx.onAudioInterruptionBegin",
        "wx.offAudioInterruptionBegin",
        "wx.onAudioInterruptionEnd",
        "wx.offAudioInterruptionEnd",
        "wx.onMemoryWarning",
        "wx.offMemoryWarning",
        "wx.onWindowResize",
        "wx.offWindowResize",
        "requestAnimationFrame",
        "cancelAnimationFrame",
    ] {
        manifest
            .capabilities
            .insert(name.into(), CapabilitySupport::Full);
    }
    manifest.refresh_integrity().unwrap();
    manifest
}

fn dispatch(
    session: &mut Session,
    sequence: &mut u64,
    operation: &str,
    payload: Value,
) -> container_bridge::BridgeBatch {
    *sequence += 1;
    session.dispatch(BridgeEnvelope::request(
        "session-1",
        format!("game-{sequence}"),
        operation,
        payload,
    ))
}

#[test]
fn schema_v4_game_starts_canvas_and_dispatches_touch() {
    let mut session = Session::new(
        game_manifest(GAME_JS),
        SessionConfig {
            engine: EngineKind::Quickjs,
            ..Default::default()
        },
    )
    .unwrap();
    let mut sequence = 0;
    let init = dispatch(
        &mut session,
        &mut sequence,
        op::APP_INIT,
        json!({
            "modules": [
                {"id":"module:game.json", "source": GAME_JSON},
                {"id":"module:game.js", "source": GAME_JS}
            ]
        }),
    );
    assert_eq!(init.messages[0].payload["ok"], true, "{init:?}");
    let initial = session
        .canvas_snapshot("game")
        .expect("game startup paints a frame");
    assert_eq!(&initial.pixels[..4], &[255, 0, 0, 255]);

    let state = dispatch(
        &mut session,
        &mut sequence,
        op::MODULE_CALL,
        json!({"moduleId":"module:game.js", "export":"state"}),
    );
    assert_eq!(
        state.messages[0].payload["result"][0]["value"]["loaded"],
        true
    );
    assert_eq!(
        state.messages[0].payload["result"][0]["value"]["globalAlias"],
        true
    );
    assert_eq!(
        state.messages[0].payload["result"][0]["value"]["touches"],
        0
    );

    let touch = dispatch(
        &mut session,
        &mut sequence,
        op::GAME_TOUCH,
        json!({
            "type":"touchstart",
            "touches":[{"identifier":1,"pageX":1,"pageY":1}],
            "changedTouches":[{"identifier":1,"pageX":1,"pageY":1}]
        }),
    );
    assert_eq!(touch.messages[0].payload["ok"], true, "{touch:?}");
    assert_eq!(touch.messages[0].payload["listeners"], 1);
    let blue = session.canvas_snapshot("game").unwrap();
    assert_eq!(&blue.pixels[..4], &[0, 0, 255, 255]);

    let state = dispatch(
        &mut session,
        &mut sequence,
        op::MODULE_CALL,
        json!({"moduleId":"module:game.js", "export":"state"}),
    );
    assert_eq!(
        state.messages[0].payload["result"][0]["value"]["touches"],
        1
    );

    let launch = dispatch(
        &mut session,
        &mut sequence,
        op::APP_LIFECYCLE,
        json!({"event":"launch", "launchOptions":{"scene":42}}),
    );
    assert_eq!(launch.messages[0].payload["ok"], true, "{launch:?}");
    let cancelled_frame = dispatch(
        &mut session,
        &mut sequence,
        op::MODULE_CALL,
        json!({"moduleId":"module:game.js", "export":"scheduleCancelledFrame"}),
    );
    assert_eq!(cancelled_frame.messages[0].payload["ok"], true);
    session.poll_timers(u64::MAX);

    let invalid_legacy_event = dispatch(
        &mut session,
        &mut sequence,
        op::GAME_TOUCH,
        json!({"type":"keydown", "key":"ArrowLeft"}),
    );
    assert_eq!(invalid_legacy_event.messages[0].payload["ok"], false);

    let key = dispatch(
        &mut session,
        &mut sequence,
        op::GAME_EVENT,
        json!({"type":"keydown","key":"ArrowLeft","code":"ArrowLeft","repeat":false}),
    );
    assert_eq!(key.messages[0].payload["ok"], true, "{key:?}");
    assert_eq!(key.messages[0].payload["listeners"], 1);
    for payload in [
        json!({"type":"keyup", "key":"ArrowLeft", "code":"ArrowLeft"}),
        json!({"type":"devicemotionchange", "alpha":1.0, "beta":2.0, "gamma":3.0, "interval":16.0}),
        json!({"type":"accelerometerchange", "x":0.1, "y":0.2, "z":0.3}),
        json!({"type":"keyboardheightchange", "height":120.0, "duration":200.0}),
        json!({"type":"audiointerruptionbegin"}),
        json!({"type":"audiointerruptionend"}),
        json!({"type":"memorywarning", "level":"critical", "usedBytes":1024}),
    ] {
        let result = dispatch(&mut session, &mut sequence, op::GAME_EVENT, payload);
        assert_eq!(result.messages[0].payload["ok"], true, "{result:?}");
    }
    let state = dispatch(
        &mut session,
        &mut sequence,
        op::MODULE_CALL,
        json!({"moduleId":"module:game.js", "export":"state"}),
    );
    let value = &state.messages[0].payload["result"][0]["value"];
    assert_eq!(value["shown"], 1);
    assert_eq!(value["scene"], 42);
    assert_eq!(value["keys"], json!(["ArrowLeft"]));
    assert_eq!(value["keyUps"], json!(["ArrowLeft"]));
    assert_eq!(value["motion"], json!([[1, 2, 3]]));
    assert_eq!(value["acceleration"], json!([[0.1, 0.2, 0.3]]));
    assert_eq!(value["keyboardHeight"], 120);
    assert_eq!(value["audioInterruptions"], 2);
    assert_eq!(value["memoryLevel"], "critical");

    let moved = dispatch(
        &mut session,
        &mut sequence,
        op::GAME_EVENT,
        json!({
            "type":"touchmove",
            "touches":[{"identifier":1,"x":4,"y":3,"pageX":14,"pageY":13}],
            "changedTouches":[{"identifier":1,"x":4,"y":3,"pageX":14,"pageY":13}],
            "timestampMs":16.5
        }),
    );
    assert_eq!(moved.messages[0].payload["ok"], true, "{moved:?}");
    for event_type in ["touchend", "touchcancel"] {
        let result = dispatch(
            &mut session,
            &mut sequence,
            op::GAME_EVENT,
            json!({
                "type": event_type,
                "touches": [],
                "changedTouches": [{"identifier":1,"x":4,"y":3,"pageX":14,"pageY":13}]
            }),
        );
        assert_eq!(result.messages[0].payload["ok"], true, "{result:?}");
        assert_eq!(result.messages[0].payload["listeners"], 1, "{result:?}");
    }

    let resize = session.notify_viewport_resize(8, 6).unwrap();
    assert!(!resize
        .messages
        .iter()
        .any(|message| message.payload["ok"] == false));
    let state = dispatch(
        &mut session,
        &mut sequence,
        op::MODULE_CALL,
        json!({"moduleId":"module:game.js", "export":"state"}),
    );
    assert_eq!(
        state.messages[0].payload["result"][0]["value"]["resize"],
        json!([[8, 6]])
    );
    let resized_canvas = session.canvas_snapshot("game").unwrap();
    assert_eq!((resized_canvas.width, resized_canvas.height), (8, 6));
    assert_eq!(&resized_canvas.pixels[..4], &[0, 255, 0, 255]);

    let hidden = dispatch(
        &mut session,
        &mut sequence,
        op::APP_LIFECYCLE,
        json!({"event":"hide"}),
    );
    assert_eq!(hidden.messages[0].payload["ok"], true, "{hidden:?}");
    let schedule = dispatch(
        &mut session,
        &mut sequence,
        op::MODULE_CALL,
        json!({"moduleId":"module:game.js", "export":"scheduleFrames"}),
    );
    assert_eq!(schedule.messages[0].payload["ok"], true, "{schedule:?}");
    assert!(session.poll_timers(u64::MAX).messages.is_empty());
    let shown = dispatch(
        &mut session,
        &mut sequence,
        op::APP_LIFECYCLE,
        json!({"event":"show", "options":{"scene":43}}),
    );
    assert_eq!(shown.messages[0].payload["ok"], true, "{shown:?}");
    session.poll_timers(u64::MAX);
    let state = dispatch(
        &mut session,
        &mut sequence,
        op::MODULE_CALL,
        json!({"moduleId":"module:game.js", "export":"state"}),
    );
    let value = &state.messages[0].payload["result"][0]["value"];
    assert_eq!(value["hidden"], 1);
    assert_eq!(value["shown"], 2);
    assert_eq!(value["scene"], 43);
    assert_eq!(value["frames"].as_array().unwrap().len(), 2);
    assert_eq!(value["cancelledFrames"], 0);
    assert_eq!(value["ended"], 1);
    assert_eq!(value["cancelled"], 1);
}

#[test]
fn game_presents_webgl_frames_without_claiming_a_2d_context() {
    for kind in ["webgl", "webgl2"] {
        let game = r#"
            const screen = wx.createCanvas();
            screen.width = 4;
            screen.height = 4;
            function start() {
                const gl = screen.getContext('CONTEXT');
                if (!gl || screen.getContext('2d') || screen.getContext('experimental-CONTEXT') !== gl) {
                    throw Error('wrong context');
                }
                const renderer = gl.getParameter(gl.RENDERER);
                exports.renderer = () => ({value:renderer});
                const native = renderer !== 'software-canvas';
                gl.clearColor(0, 0, 1, 1);
                gl.clear(gl.COLOR_BUFFER_BIT);
                if (native) {
                    const fb = gl.createFramebuffer();
                    gl.bindFramebuffer(gl.FRAMEBUFFER, fb);
                    gl.clear(gl.COLOR_BUFFER_BIT);
                    if (gl.getError() !== gl.INVALID_FRAMEBUFFER_OPERATION) throw Error('empty FBO');
                    const color = gl.createTexture();
                    gl.bindTexture(gl.TEXTURE_2D, color);
                    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.NEAREST);
                    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, 2, 2, 0, gl.RGBA, gl.UNSIGNED_BYTE, null);
                    gl.framebufferTexture2D(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.TEXTURE_2D, color, 0);
                    const depth = gl.createRenderbuffer();
                    gl.bindRenderbuffer(gl.RENDERBUFFER, depth);
                    gl.renderbufferStorage(gl.RENDERBUFFER, gl.DEPTH_COMPONENT16, 2, 2);
                    gl.framebufferRenderbuffer(gl.FRAMEBUFFER, gl.DEPTH_ATTACHMENT, gl.RENDERBUFFER, depth);
                    if (gl.checkFramebufferStatus(gl.FRAMEBUFFER) !== gl.FRAMEBUFFER_COMPLETE) throw Error('FBO');
                    if (gl.getParameter(gl.DEPTH_BITS) !== 16) throw Error('FBO depth');
                    gl.clearColor(1, 0, 0, 1);
                    gl.clear(gl.COLOR_BUFFER_BIT | gl.DEPTH_BUFFER_BIT);
                    const texel = new Uint8Array(4);
                    gl.readPixels(1, 1, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, texel);
                    if (texel[0] !== 255 || texel[2] !== 0) throw Error('offscreen readback');
                    if ('CONTEXT' === 'webgl2') {
                        gl.texSubImage2D(gl.TEXTURE_2D, 0, 0, 0, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE,
                            new Uint8Array([0,255,0,255]));
                        gl.readPixels(0, 0, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, texel);
                        if (texel[0] || texel[1] !== 255 || texel[3] !== 255) throw Error('resident patch');
                        gl.readPixels(1, 1, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, texel);
                        if (texel[0] !== 255 || texel[1]) throw Error('patch overwrote neighbor');
                        gl.clear(gl.COLOR_BUFFER_BIT);
                    }
                    gl.bindFramebuffer(gl.FRAMEBUFFER, null);
                }
                const program = gl.createProgram();
                function attach(type, source) {
                    const shader = gl.createShader(type);
                    gl.shaderSource(shader, source);
                    gl.compileShader(shader);
                    if (!gl.getShaderParameter(shader, gl.COMPILE_STATUS)) throw Error(gl.getShaderInfoLog(shader));
                    gl.attachShader(program, shader);
                }
                attach(gl.VERTEX_SHADER, 'attribute vec2 p; void main(){ gl_Position = vec4(p, 0.0, 1.0); }');
                attach(gl.FRAGMENT_SHADER, native
                    ? 'uniform sampler2D color; void main(){ gl_FragColor = texture2D(color, vec2(0.5)); }'
                    : 'void main(){ gl_FragColor = vec4(1.0, 0.0, 0.0, 1.0); }');
                gl.linkProgram(program);
                if (!gl.getProgramParameter(program, gl.LINK_STATUS)) throw Error(gl.getProgramInfoLog(program));
                gl.useProgram(program);
                gl.bindBuffer(gl.ARRAY_BUFFER, gl.createBuffer());
                gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1,-1, 3,-1, -1,3]), gl.STATIC_DRAW);
                const position = gl.getAttribLocation(program, 'p');
                gl.enableVertexAttribArray(position);
                gl.vertexAttribPointer(position, 2, gl.FLOAT, false, 0, 0);
                gl.viewport(0, 0, 4, 2);
                gl.bindBuffer(gl.ELEMENT_ARRAY_BUFFER, gl.createBuffer());
                gl.bufferData(gl.ELEMENT_ARRAY_BUFFER, new Uint8Array([0,1,2]), gl.STATIC_DRAW);
                wx.onTouchStart(() => {
                    if ('CONTEXT' === 'webgl') {
                        const angle = gl.getExtension('ANGLE_instanced_arrays');
                        angle.drawElementsInstancedANGLE(gl.TRIANGLES, 3, gl.UNSIGNED_BYTE, 0, 2);
                    } else gl.drawArrays(gl.TRIANGLES, 0, 3);
                    const pixels = new Uint8Array(8);
                    gl.readPixels(0, 0, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, pixels.subarray(4));
                    if (gl.getError() || pixels[0] || pixels[4] !== 255 || pixels[6]) throw Error('bottom left');
                });
            }
            if ('CONTEXT' === 'webgl') start();
            else requestAnimationFrame(start);
        "#
        .replace("CONTEXT", kind);
        let mut config = SessionConfig {
            engine: EngineKind::Quickjs,
            ..Default::default()
        };
        config.host.window_width = 4;
        config.host.window_height = 4;
        let mut session = Session::new(game_manifest(&game), config).unwrap();
        let mut sequence = 0;
        let init = dispatch(
            &mut session,
            &mut sequence,
            op::APP_INIT,
            json!({"modules": [
                {"id":"module:game.json","source":GAME_JSON},
                {"id":"module:game.js","source":game}
            ]}),
        );
        assert_eq!(init.messages[0].payload["ok"], true, "{kind}: {init:?}");
        let launch = dispatch(
            &mut session,
            &mut sequence,
            op::APP_LIFECYCLE,
            json!({"event":"launch","launchOptions":{"scene":42}}),
        );
        assert_eq!(launch.messages[0].payload["ok"], true, "{launch:?}");
        session.poll_timers(u64::MAX);
        let blue = [0, 0, 255, 255];
        let first = session.canvas_snapshot("game").expect("first GL frame");
        assert_eq!(first.pixels, blue.repeat(16));
        let state = dispatch(
            &mut session,
            &mut sequence,
            op::MODULE_CALL,
            json!({"moduleId":"module:game.js", "export":"renderer"}),
        );
        let renderer = state.messages[0].payload["result"][0]["value"]
            .as_str()
            .expect("WebGL renderer");
        eprintln!("game {kind} renderer: {renderer}");
        let gpu = std::env::var("WEAPP_CONTAINER_WEBGL_GPU").ok();
        if gpu.as_deref() == Some("0") || !cfg!(target_os = "macos") {
            assert_eq!(renderer, "software-canvas");
        } else if cfg!(feature = "native-webgl") && gpu.as_deref() == Some("1") {
            assert!(!renderer.is_empty() && renderer != "software-canvas");
        }
        let touch = dispatch(
            &mut session,
            &mut sequence,
            op::GAME_TOUCH,
            json!({"type":"touchstart","touches":[{"identifier":1,"pageX":1,"pageY":1}],
                "changedTouches":[{"identifier":1,"pageX":1,"pageY":1}]}),
        );
        assert_eq!(touch.messages[0].payload["ok"], true, "{touch:?}");
        let frame = session.canvas_snapshot("game").unwrap();
        assert_eq!(&frame.pixels[..32], blue.repeat(8));
        assert_eq!(&frame.pixels[32..], [255, 0, 0, 255].repeat(8));
        assert!(session.prepare_game_presentation(false).unwrap());
    }
}

#[test]
fn game_webgl2_draws_instanced_uint_with_uniform_ranges_and_texture() {
    // WEAPP_CONTAINER_WEBGL_GPU=1 requires genuine native compilation and
    // readback on macOS. A stencil request must still take the software path.
    for stencil in [false, true] {
        let game = r#"
            const canvas = wx.createCanvas();
            canvas.width = 4;
            canvas.height = 2;
            const gl = canvas.getContext('webgl2', {stencil:STENCIL_REQUEST});
            const renderer = gl.getParameter(gl.RENDERER);
            const native = renderer !== 'software-canvas';
            function check(value, message) { if (!value) throw Error(message); }
            check(gl.getParameter(gl.VERSION).startsWith('WebGL 2.0'), 'context version');
            check(gl.getParameter(gl.STENCIL_BITS) === (STENCIL_REQUEST ? 8 : 0), 'stencil');
            check(gl.getParameter(gl.DEPTH_BITS) === 24, 'depth');
            check(!gl.getExtension('ANGLE_instanced_arrays'), 'WebGL1 extension leak');
            const program = gl.createProgram();
            function attach(type, source) {
                const shader = gl.createShader(type);
                gl.shaderSource(shader, source);
                gl.compileShader(shader);
                check(gl.getShaderParameter(shader, gl.COMPILE_STATUS), gl.getShaderInfoLog(shader));
                check(gl.getShaderSource(shader) === source, 'lost authored shader');
                gl.attachShader(program, shader);
            }
            attach(gl.VERTEX_SHADER, `#version 300 es
                layout(location=3) in highp vec2 p;
                layout(location=2) in float green;
                out float v_green;
                void main() {
                    gl_Position = vec4(p.x + float(gl_InstanceID), p.y, 0.0, 1.0);
                    v_green = green;
                    ${native ? 'if (gl_VertexID >= 4) gl_Position.x = 4.0;' : ''}
                }`);
            attach(gl.FRAGMENT_SHADER, `#version 300 es
                precision highp float;
                in float v_green;
                layout(std140) uniform Tint { vec4 tint; };
                uniform sampler2D tex;
                layout(location=0) out mediump vec4 result;
                void main() {
                    result = texture(tex, vec2(0.5)) * vec4(tint.r, v_green, tint.b, 1.0);
                }`);
            gl.linkProgram(program);
            check(gl.getProgramParameter(program, gl.LINK_STATUS), gl.getProgramInfoLog(program));
            gl.useProgram(program);
            check(gl.getAttribLocation(program, 'p') === 3, 'input location');
            check(gl.getProgramParameter(program, gl.ACTIVE_UNIFORM_BLOCKS) === 1, 'block count');
            const index = gl.getUniformBlockIndex(program, 'Tint');
            check(gl.getActiveUniformBlockParameter(program, index, gl.UNIFORM_BLOCK_DATA_SIZE) === 16, 'block size');
            check(gl.getUniformLocation(program, 'tint') === null, 'exposed block member');
            gl.uniformBlockBinding(program, index, 2);
            const block = gl.createBuffer();
            gl.bindBuffer(gl.UNIFORM_BUFFER, block);
            gl.bufferData(gl.UNIFORM_BUFFER, 272, gl.DYNAMIC_DRAW);
            gl.bufferSubData(gl.UNIFORM_BUFFER, 256, new Float32Array([0,0,1,1]));
            gl.bindBufferRange(gl.UNIFORM_BUFFER, 2, block, 256, 16);
            check(gl.getIndexedParameter(gl.UNIFORM_BUFFER_BINDING, 2) === block, 'opaque UBO');
            const vao = gl.createVertexArray();
            gl.bindVertexArray(vao);
            function attribute(location, width, data) {
                gl.bindBuffer(gl.ARRAY_BUFFER, gl.createBuffer());
                gl.bufferData(gl.ARRAY_BUFFER, new Float32Array(data), gl.STATIC_DRAW);
                gl.vertexAttribPointer(location, width, gl.FLOAT, false, 0, 0);
                gl.enableVertexAttribArray(location);
            }
            attribute(3, 2, [-1,-1, 0,-1, -1,1, 0,1]);
            attribute(2, 1, [0,1]);
            gl.vertexAttribDivisor(2, 1);
            const elements = gl.createBuffer();
            gl.bindBuffer(gl.ELEMENT_ARRAY_BUFFER, elements);
            gl.bufferData(gl.ELEMENT_ARRAY_BUFFER, new Uint32Array([99,0,1,2,2,1,3]), gl.STATIC_DRAW);
            gl.bindVertexArray(null);
            gl.bindBuffer(gl.ARRAY_BUFFER, null);
            gl.bindVertexArray(vao);
            check(gl.getParameter(gl.ELEMENT_ARRAY_BUFFER_BINDING) === elements, 'VAO index buffer');
            check(gl.getVertexAttrib(2, gl.VERTEX_ATTRIB_ARRAY_DIVISOR) === 1, 'VAO divisor');
            const texture = gl.createTexture();
            gl.bindTexture(gl.TEXTURE_2D, texture);
            gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.NEAREST);
            gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA8, 1, 1, 0, gl.RGBA, gl.UNSIGNED_BYTE,
                new Uint8Array([0,0,255,255]));
            gl.uniform1i(gl.getUniformLocation(program, 'tex'), 0);
            if (native) {
                for (const handle of [program, vao, elements, block, texture]) {
                    check(Object.keys(handle).length === 0, 'private record exposed');
                }
                gl.bindBufferBase(gl.UNIFORM_BUFFER, 2, {__kind:'buffer'});
                check(gl.getError() === gl.INVALID_OPERATION, 'forged buffer');
                gl.bindVertexArray({__kind:'vertex-array'});
                check(gl.getError() === gl.INVALID_OPERATION, 'forged VAO');
                const legacy = gl.createShader(gl.VERTEX_SHADER);
                gl.shaderSource(legacy, 'void main(){gl_Position = vec4(float(gl_InstanceID));}');
                gl.compileShader(legacy);
                check(!gl.getShaderParameter(legacy, gl.COMPILE_STATUS), 'ES 1.00 instance ID');
            }
            gl.enable(gl.DEPTH_TEST);
            gl.clear(gl.COLOR_BUFFER_BIT | gl.DEPTH_BUFFER_BIT);
            function draw(expected) {
                gl.drawElementsInstanced(gl.TRIANGLES, 6, gl.UNSIGNED_INT, 4, 2);
                const pixels = new Uint8Array(16);
                gl.readPixels(0, 0, 4, 1, gl.RGBA, gl.UNSIGNED_BYTE, pixels);
                check(gl.getError() === gl.NO_ERROR && pixels.join(',') === expected, 'pixels: ' + pixels);
            }
            const blue = '0,0,255,255,0,0,255,255,0,0,255,255,0,0,255,255';
            draw(blue);
            gl.texSubImage2D(gl.TEXTURE_2D, 0, 0, 0, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE,
                new Uint8Array([255,255,255,255]));
            gl.bufferSubData(gl.UNIFORM_BUFFER, 256, new Float32Array([1,0,0,1]));
            draw(blue); // Equal depth must reject both instances.
            gl.clearBufferfv(gl.DEPTH, 0, [1]);
            draw('255,0,0,255,255,0,0,255,255,255,0,255,255,255,0,255');
            gl.deleteBuffer(block);
            check(!gl.getIndexedParameter(gl.UNIFORM_BUFFER_BINDING, 2), 'deleted UBO');
            gl.drawElementsInstanced(gl.TRIANGLES, 6, gl.UNSIGNED_INT, 4, 2);
            check(gl.getError() === gl.INVALID_OPERATION, 'unbound block');
            gl.deleteVertexArray(vao);
            check(!gl.isVertexArray(vao) && !gl.getParameter(gl.VERTEX_ARRAY_BINDING), 'deleted VAO');
            exports.renderer = () => ({value:renderer});
        "#
        .replace("STENCIL_REQUEST", if stencil { "true" } else { "false" });
        let mut config = SessionConfig {
            engine: EngineKind::Quickjs,
            ..Default::default()
        };
        config.host.window_width = 4;
        config.host.window_height = 2;
        let mut session = Session::new(game_manifest(&game), config).unwrap();
        let mut sequence = 0;
        let init = dispatch(
            &mut session,
            &mut sequence,
            op::APP_INIT,
            json!({"modules": [
                {"id":"module:game.json","source":GAME_JSON},
                {"id":"module:game.js","source":game}
            ]}),
        );
        assert_eq!(init.messages[0].payload["ok"], true, "{init:?}");
        let launch = dispatch(
            &mut session,
            &mut sequence,
            op::APP_LIFECYCLE,
            json!({"event":"launch","launchOptions":{"scene":42}}),
        );
        assert_eq!(launch.messages[0].payload["ok"], true, "{launch:?}");
        let result = dispatch(
            &mut session,
            &mut sequence,
            op::MODULE_CALL,
            json!({"moduleId":"module:game.js","export":"renderer"}),
        );
        let renderer = result.messages[0].payload["result"][0]["value"]
            .as_str()
            .unwrap_or_else(|| panic!("WebGL 2 draw failed: {result:?}"));
        let gpu = std::env::var("WEAPP_CONTAINER_WEBGL_GPU").ok();
        if stencil || gpu.as_deref() == Some("0") || !cfg!(target_os = "macos") {
            assert_eq!(renderer, "software-canvas");
        } else if cfg!(feature = "native-webgl") && gpu.as_deref() == Some("1") {
            assert!(!renderer.is_empty() && renderer != "software-canvas");
        }
        let row = [
            255, 0, 0, 255, 255, 0, 0, 255, 255, 255, 0, 255, 255, 255, 0, 255,
        ];
        assert_eq!(
            session.canvas_snapshot("game").unwrap().pixels,
            row.repeat(2)
        );
    }
}

#[test]
fn game_reuses_an_offscreen_bitmap_until_the_source_changes() {
    let game_js = r#"
        const screen = wx.createCanvas().getContext('2d');
        const cache = wx.createOffscreenCanvas({width: 2, height: 2});
        const context = cache.getContext('2d');
        function paint(color) {
            context.fillStyle = color;
            context.fillRect(0, 0, 2, 2);
        }
        exports.sample = function() {
            screen.drawImage(cache, 0, 0);
            screen.draw();
        };
        exports.repaint = function() { paint('#00ff00'); exports.sample(); };
        exports.reset = function() {
            paint('#0000ff');
            cache.width = cache.width;
            if (context.fillStyle !== '#000000') throw Error('resize retained drawing state');
            exports.sample();
        };
        exports.resize = function() { cache.height = 3; exports.sample(); };
        exports.resetWithReserve = function() {
            cache.width = cache.width;
            context.draw(true);
            exports.sample();
        };
        exports.sampleBlank = function() {
            const blank = wx.createOffscreenCanvas({width: 2, height: 2});
            screen.fillStyle = '#ff0000';
            screen.fillRect(0, 0, 4, 4);
            screen.globalCompositeOperation = 'copy';
            screen.drawImage(blank, 0, 0);
            screen.draw();
        };
        paint('#ff0000');
        exports.sample();
    "#;
    let mut session = Session::new(
        game_manifest(game_js),
        SessionConfig {
            engine: EngineKind::Quickjs,
            ..Default::default()
        },
    )
    .unwrap();
    let mut sequence = 0;
    let init = dispatch(
        &mut session,
        &mut sequence,
        op::APP_INIT,
        json!({
            "modules": [
                {"id":"module:game.json", "source": GAME_JSON},
                {"id":"module:game.js", "source": game_js}
            ]
        }),
    );
    assert_eq!(init.messages[0].payload["ok"], true, "{init:?}");
    let point = |session: &Session| session.canvas_snapshot("game").unwrap().pixels[..4].to_vec();
    assert_eq!(point(&session), [255, 0, 0, 255]);

    for (export, expected) in [
        ("sample", [255, 0, 0, 255]),
        ("repaint", [0, 255, 0, 255]),
        ("sample", [0, 255, 0, 255]),
        ("reset", [0, 0, 0, 0]),
        ("resize", [0, 0, 0, 0]),
        ("repaint", [0, 255, 0, 255]),
        ("resetWithReserve", [0, 0, 0, 0]),
        ("sampleBlank", [0, 0, 0, 0]),
    ] {
        let previous_source = session.canvas_snapshot("__offscreen_1").unwrap().frame_id;
        let result = dispatch(
            &mut session,
            &mut sequence,
            op::MODULE_CALL,
            json!({"moduleId":"module:game.js", "export":export}),
        );
        assert_eq!(result.messages[0].payload["ok"], true, "{result:?}");
        assert_eq!(point(&session), expected, "{export}");
        if export == "sample" {
            assert_eq!(
                session.canvas_snapshot("__offscreen_1").unwrap().frame_id,
                previous_source,
                "reading a clean source must not publish another frame"
            );
        }
    }
    let resized = session.canvas_snapshot("__offscreen_1").unwrap();
    assert_eq!((resized.width, resized.height), (2, 3));
    let display = session.canvas_snapshot("game").unwrap();
    assert_eq!(&display.pixels[8..12], &[255, 0, 0, 255]);
}
