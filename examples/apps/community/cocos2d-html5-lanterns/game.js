// Lantern catcher built with Cocos2d-html5's canvas renderer, plus one
// cc.Sprite whose pixels come from a decoded PNG. WebGL is probed on a
// separate canvas so the screen canvas stays 2D. The probe clears, compiles
// a one-line shader, and paints a red triangle. A Clang wasm object is
// instantiated on the software WebAssembly / WXWebAssembly surface.
var SPRITE_PNG = 'data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAACAAAAAgCAYAAABzenr0AAAALUlEQVR4nO3OIQEAAAwCMPrneT8eAzMxvzTXpQgICAgICAgICAgICAgICKwDD0AwyJci7HnYAAAAAElFTkSuQmCC';
var spriteImage = wx.createImage();
spriteImage.src = SPRITE_PNG;
var limits = (function() {
  var probe = wx.createOffscreenCanvas({ type: '2d', width: 4, height: 4 });
  var webgl = null;
  var webglError = null;
  var webglClear = null;
  var webglCompile = null;
  var webglTriangle = null;
  var webglLog = '';
  var webglDrawError = null;
  try {
    webgl = probe.getContext('webgl');
    if (webgl) {
      webgl.clearColor(0, 1, 0, 1);
      webgl.clear(webgl.COLOR_BUFFER_BIT);
      var pixels = new Uint8Array(4);
      webgl.readPixels(0, 0, 1, 1, webgl.RGBA, webgl.UNSIGNED_BYTE, pixels);
      webglClear = [pixels[0], pixels[1], pixels[2], pixels[3]];
      var vertex = webgl.createShader(webgl.VERTEX_SHADER);
      webgl.shaderSource(vertex, 'attribute vec2 a_position;void main(){gl_Position=vec4(a_position,0.0,1.0);}');
      webgl.compileShader(vertex);
      var shader = webgl.createShader(webgl.FRAGMENT_SHADER);
      webgl.shaderSource(shader, 'void main(){gl_FragColor=vec4(1.0,0.0,0.0,1.0);}');
      webgl.compileShader(shader);
      webglCompile = webgl.getShaderParameter(shader, webgl.COMPILE_STATUS);
      var program = webgl.createProgram();
      webgl.attachShader(program, vertex);
      webgl.attachShader(program, shader);
      webgl.linkProgram(program);
      webgl.useProgram(program);
      var buffer = webgl.createBuffer();
      webgl.bindBuffer(webgl.ARRAY_BUFFER, buffer);
      webgl.bufferData(webgl.ARRAY_BUFFER, new Float32Array([-1, -1, 3, -1, -1, 3]), webgl.STATIC_DRAW);
      var location = webgl.getAttribLocation(program, 'a_position');
      webgl.enableVertexAttribArray(location);
      webgl.vertexAttribPointer(location, 2, webgl.FLOAT, false, 0, 0);
      webgl.drawArrays(webgl.TRIANGLES, 0, 3);
      webgl.readPixels(0, 0, 1, 1, webgl.RGBA, webgl.UNSIGNED_BYTE, pixels);
      webglTriangle = [pixels[0], pixels[1], pixels[2], pixels[3]];
      webglDrawError = webgl.getError();
      webglLog = webgl.getShaderInfoLog(vertex) || webgl.getShaderInfoLog(shader) || webgl.getProgramInfoLog(program) || '';
    }
  } catch (error) {
    webglError = error && (error.code || error.message) || String(error);
  }
  var webgl2SameCanvas = null;
  try { webgl2SameCanvas = probe.getContext('webgl2'); }
  catch (error) { webgl2SameCanvas = null; }
  var webgl2 = null;
  var webgl2Error = null;
  var webgl2Version = null;
  var depthBits = null;
  var stencilBits = null;
  var webgl2Left = null;
  var webgl2Right = null;
  var webgl2Pixels = null;
  try {
    var surface = wx.createOffscreenCanvas({ type: '2d', width: 8, height: 8 });
    webgl2 = surface.getContext('webgl2', { depth: true, stencil: true });
    if (webgl2) {
      webgl2Version = webgl2.getParameter(webgl2.VERSION);
      depthBits = webgl2.getParameter(webgl2.DEPTH_BITS);
      stencilBits = webgl2.getParameter(webgl2.STENCIL_BITS);
      var vs = webgl2.createShader(webgl2.VERTEX_SHADER);
      webgl2.shaderSource(vs, '#version 300 es\nlayout(location=0) in vec2 a_position;\nlayout(location=1) in vec4 a_inst;\nlayout(location=2) in vec3 a_color;\nout vec3 v_color;\nvoid main(){gl_Position=vec4(a_position+a_inst.xy,a_inst.z,1.0);v_color=a_color;}');
      webgl2.compileShader(vs);
      var fs = webgl2.createShader(webgl2.FRAGMENT_SHADER);
      webgl2.shaderSource(fs, '#version 300 es\nprecision mediump float;\nin vec3 v_color;\nout vec4 fragColor;\nvoid main(){fragColor=vec4(v_color,1.0);}');
      webgl2.compileShader(fs);
      var program = webgl2.createProgram();
      webgl2.attachShader(program, vs);
      webgl2.attachShader(program, fs);
      webgl2.linkProgram(program);
      webgl2.useProgram(program);
      var vao = webgl2.createVertexArray();
      webgl2.bindVertexArray(vao);
      var positions = webgl2.createBuffer();
      webgl2.bindBuffer(webgl2.ARRAY_BUFFER, positions);
      webgl2.bufferData(webgl2.ARRAY_BUFFER, new Float32Array([-1, -1, 3, -1, -1, 3]), webgl2.STATIC_DRAW);
      webgl2.enableVertexAttribArray(0);
      webgl2.vertexAttribPointer(0, 2, webgl2.FLOAT, false, 0, 0);
      var instances = webgl2.createBuffer();
      webgl2.bindBuffer(webgl2.ARRAY_BUFFER, instances);
      webgl2.bufferData(webgl2.ARRAY_BUFFER, new Float32Array([0, 0, 0.5, 0, 1, 0, -0.5, 0]), webgl2.STATIC_DRAW);
      webgl2.enableVertexAttribArray(1);
      webgl2.vertexAttribPointer(1, 4, webgl2.FLOAT, false, 0, 0);
      webgl2.vertexAttribDivisor(1, 1);
      var colors = webgl2.createBuffer();
      webgl2.bindBuffer(webgl2.ARRAY_BUFFER, colors);
      webgl2.bufferData(webgl2.ARRAY_BUFFER, new Float32Array([1, 0, 0, 0, 1, 0]), webgl2.STATIC_DRAW);
      webgl2.enableVertexAttribArray(2);
      webgl2.vertexAttribPointer(2, 3, webgl2.FLOAT, false, 0, 0);
      webgl2.vertexAttribDivisor(2, 1);
      webgl2.bindVertexArray(null);
      webgl2.bindBuffer(webgl2.ARRAY_BUFFER, webgl2.createBuffer());
      webgl2.bindVertexArray(vao);
      webgl2.clearColor(0, 0, 1, 1);
      webgl2.clear(webgl2.COLOR_BUFFER_BIT | webgl2.DEPTH_BUFFER_BIT);
      webgl2.enable(webgl2.DEPTH_TEST);
      webgl2.drawArraysInstanced(webgl2.TRIANGLES, 0, 3, 2);
      var pixels = new Uint8Array(8 * 8 * 4);
      webgl2.readPixels(0, 0, 8, 8, webgl2.RGBA, webgl2.UNSIGNED_BYTE, pixels);
      webgl2Pixels = [];
      for (var p = 0; p < pixels.length; p++) webgl2Pixels.push(pixels[p]);
      webgl2Left = [pixels[0], pixels[1], pixels[2], pixels[3]];
      webgl2Right = [pixels[16], pixels[17], pixels[18], pixels[19]];
      if (!webgl2.getShaderParameter(vs, webgl2.COMPILE_STATUS) || !webgl2.getShaderParameter(fs, webgl2.COMPILE_STATUS) || !webgl2.getProgramParameter(program, webgl2.LINK_STATUS)) {
        webgl2Error = webgl2.getShaderInfoLog(vs) || webgl2.getShaderInfoLog(fs) || webgl2.getProgramInfoLog(program) || 'link';
      }
      var drawError = webgl2.getError();
      if (!webgl2Error && drawError) webgl2Error = 'gl ' + drawError;
    }
  } catch (error) {
    webgl2Error = error && (error.message || error.errMsg) || String(error);
  }
  // clang-18 --target=wasm32 -c -O2 -nostdlib fixtures/linux-headless-e2e/clang-add.c
  // Relocatable object, not a linked player. Imports env memory and table.
  var WASM_B64 = 'AGFzbQEAAAABkYCAgAADYAJ/fwF/YAJ/fwBgAX8BfwK6gICAAAIDZW52D19fbGluZWFyX21lbW9yeQIAAANlbnYZX19pbmRpcmVjdF9mdW5jdGlvbl90YWJsZQFwAAADhICAgAADAAECB5aAgIAAAwNhZGQAAAVzdG9yZQABBGxvYWQAAgqbgICAAAMHACABIABqCwkAIAAgATYCAAsHACAAKAIACwCrgICAAAdsaW5raW5nAgicgICAAAMApAEAA2FkZACkAQEFc3RvcmUApAECBGxvYWQAuICAgAAJcHJvZHVjZXJzAQxwcm9jZXNzZWQtYnkBDFVidW50dSBjbGFuZxExOC4xLjMgKDF1YnVudHUxKQCsgICAAA90YXJnZXRfZmVhdHVyZXMCKw9tdXRhYmxlLWdsb2JhbHMrCHNpZ24tZXh0';
  var wasmAdd = null;
  var wasmLoad = null;
  var wasmMemory = null;
  var wxWasmAdd = null;
  var wasmInstantiate = null;
  var wasmError = null;
  function wasmBytes(text) {
    var alphabet = 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/';
    var out = [];
    var buffer = 0;
    var bits = 0;
    for (var i = 0; i < text.length; i++) {
      var value = alphabet.indexOf(text.charAt(i));
      if (value < 0) continue;
      buffer = (buffer << 6) | value;
      bits += 6;
      if (bits >= 8) {
        bits -= 8;
        out.push((buffer >> bits) & 255);
      }
    }
    return new Uint8Array(out);
  }
  try {
    var bytes = wasmBytes(WASM_B64);
    var wasmModule = new WebAssembly.Module(bytes);
    var memory = new WebAssembly.Memory({ initial: 1 });
    var table = new WebAssembly.Table({ initial: 0, element: 'anyfunc' });
    var instance = new WebAssembly.Instance(wasmModule, {
      env: { __linear_memory: memory, __indirect_function_table: table },
    });
    wasmAdd = instance.exports.add(20, 22);
    instance.exports.store(4, 16909060);
    wasmLoad = instance.exports.load(4);
    var view = new Uint8Array(memory.buffer);
    wasmMemory = (view[4] | (view[5] << 8) | (view[6] << 16) | (view[7] << 24)) >>> 0;
    var pending = WebAssembly.instantiate(bytes, {
      env: {
        __linear_memory: new WebAssembly.Memory({ initial: 1 }),
        __indirect_function_table: new WebAssembly.Table({ initial: 0, element: 'anyfunc' }),
      },
    });
    if (pending && typeof pending.then === 'function') {
      wasmInstantiate = 'promise';
      pending.then(function() {}, function() {});
    }
    var wxInstance = new WXWebAssembly.Instance(wasmModule, {
      env: {
        __linear_memory: new WXWebAssembly.Memory({ initial: 1 }),
        __indirect_function_table: new WXWebAssembly.Table({ initial: 0, element: 'anyfunc' }),
      },
    });
    wxWasmAdd = wxInstance.exports.add(7, 35);
  } catch (error) {
    wasmError = error && (error.message || error.errMsg) || String(error);
  }
  return {
    webgl: webgl ? 'software' : null,
    webglError: webglError,
    webglClear: webglClear,
    webglCompile: webglCompile,
    webglTriangle: webglTriangle,
    webglDrawError: webglDrawError,
    webglLog: webglLog,
    webgl2SameCanvas: webgl2SameCanvas ? 'present' : null,
    webgl2: webgl2 ? 'software' : null,
    webgl2Error: webgl2Error,
    webgl2Version: webgl2Version,
    depthBits: depthBits,
    stencilBits: stencilBits,
    webgl2Left: webgl2Left,
    webgl2Right: webgl2Right,
    webgl2Pixels: webgl2Pixels,
    webAssembly: typeof WebAssembly,
    wxWebAssembly: typeof WXWebAssembly,
    wasmAdd: wasmAdd,
    wasmLoad: wasmLoad,
    wasmMemory: wasmMemory,
    wxWasmAdd: wxWasmAdd,
    wasmInstantiate: wasmInstantiate,
    wasmError: wasmError,
    audioContext: typeof (globalThis.AudioContext || globalThis.webkitAudioContext),
  };
})();
require('./adapter.js');
var cc = require('./engine/cocos2d-html5.canvas.js');

var state = globalThis.__lantern = {
  engine: '',
  render: '',
  frames: 0,
  time: 0,
  score: 0,
  alive: 4,
  bootError: '',
  spriteWidth: spriteImage.width || 0,
  spriteHeight: spriteImage.height || 0,
  spriteError: spriteImage.width ? '' : 'decode',
  limits: limits,
  lanterns: [
    { x: 70, baseY: 220, phase: 0.2, radius: 22, alive: true, color: cc.color(255, 176, 64, 255) },
    { x: 150, baseY: 300, phase: 1.1, radius: 16, alive: true, color: cc.color(255, 96, 96, 255) },
    { x: 230, baseY: 250, phase: 2.0, radius: 18, alive: true, color: cc.color(120, 210, 255, 255) },
    { x: 300, baseY: 340, phase: 2.8, radius: 14, alive: true, color: cc.color(176, 255, 140, 255) },
  ],
};

var Sky = cc.Scene.extend({
  onEnter: function() {
    this._super();
    var size = cc.director.getWinSize();
    this.addChild(new cc.LayerColor(cc.color(12, 18, 46, 255), size.width, size.height));
    var ground = new cc.LayerColor(cc.color(32, 44, 36, 255), size.width, 64);
    this.addChild(ground);
    var ink = new cc.DrawNode();
    this.addChild(ink);
    var label = new cc.LabelTTF('score 0', 'Arial', 28);
    label.setFontFillColor(cc.color(255, 236, 186));
    label.setPosition(size.width / 2, size.height - 46);
    this.addChild(label);
    if (spriteImage.width > 0) {
      var texture = new cc.Texture2D();
      texture.initWithElement(spriteImage);
      texture.handleLoadedTexture();
      var sprite = new cc.Sprite(texture);
      sprite.setPosition(56, 140);
      this.addChild(sprite);
    } else {
      state.spriteError = 'decode';
    }
    var motion = new cc.Node();
    motion.update = function(dt) {
      state.frames += 1;
      state.time += dt;
      ink.clear();
      ink.drawDot(cc.p(size.width * 0.78, size.height * 0.78), 34, cc.color(255, 244, 214, 255));
      for (var index = 0; index < state.lanterns.length; index += 1) {
        var lantern = state.lanterns[index];
        if (!lantern.alive) continue;
        var y = lantern.baseY + Math.sin(state.time * 1.8 + lantern.phase) * 26;
        ink.drawDot(cc.p(lantern.x, y), lantern.radius, lantern.color);
      }
    };
    this.addChild(motion);
    motion.scheduleUpdate();
    cc.eventManager.addListener({
      event: cc.EventListener.TOUCH_ONE_BY_ONE,
      swallowTouches: true,
      onTouchBegan: function() {
        for (var index = 0; index < state.lanterns.length; index += 1) {
          if (!state.lanterns[index].alive) continue;
          state.lanterns[index].alive = false;
          state.alive -= 1;
          state.score += 1;
          label.setString('score ' + state.score);
          return true;
        }
        return true;
      },
    }, this);
  },
});

try {
  cc.game.run({
    id: 'gameCanvas',
    renderMode: 1,
    debugMode: 0,
    showFPS: false,
    frameRate: 60,
  }, function() {
    state.engine = cc.ENGINE_VERSION;
    state.render = cc._renderType === cc.game.RENDER_TYPE_CANVAS ? 'canvas' : String(cc._renderType);
    cc.director.runScene(new Sky());
  });
} catch (error) {
  state.bootError = String(error && (error.stack || error.message) || error);
  throw error;
}

exports.status = function() {
  return {
    engine: state.engine,
    render: state.render,
    frames: state.frames,
    score: state.score,
    alive: state.alive,
    bootError: state.bootError,
    spriteWidth: state.spriteWidth,
    spriteHeight: state.spriteHeight,
    spriteError: state.spriteError,
    limits: state.limits,
  };
};
