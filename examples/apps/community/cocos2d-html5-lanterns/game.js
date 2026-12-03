// Lantern catcher built with Cocos2d-html5's canvas renderer, plus one
// cc.Sprite whose pixels come from a decoded PNG. WebGL is probed on a
// separate canvas so the screen canvas stays 2D. The probe can clear and
// read pixels; it cannot compile shaders. WebAssembly is still absent.
var SPRITE_PNG = 'data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAACAAAAAgCAYAAABzenr0AAAALUlEQVR4nO3OIQEAAAwCMPrneT8eAzMxvzTXpQgICAgICAgICAgICAgICKwDD0AwyJci7HnYAAAAAElFTkSuQmCC';
var spriteImage = wx.createImage();
spriteImage.src = SPRITE_PNG;
var limits = (function() {
  var probe = wx.createOffscreenCanvas({ type: '2d', width: 2, height: 2 });
  var webgl = null;
  var webglError = null;
  var webglClear = null;
  var webglCompile = null;
  try {
    webgl = probe.getContext('webgl');
    if (webgl) {
      webgl.clearColor(0, 1, 0, 1);
      webgl.clear(webgl.COLOR_BUFFER_BIT);
      var pixels = new Uint8Array(4);
      webgl.readPixels(0, 0, 1, 1, webgl.RGBA, webgl.UNSIGNED_BYTE, pixels);
      webglClear = [pixels[0], pixels[1], pixels[2], pixels[3]];
      var shader = webgl.createShader(webgl.FRAGMENT_SHADER);
      webgl.shaderSource(shader, 'void main(){gl_FragColor=vec4(1.0,0.0,0.0,1.0);}');
      webgl.compileShader(shader);
      webglCompile = webgl.getShaderParameter(shader, webgl.COMPILE_STATUS);
    }
  } catch (error) {
    webglError = error && (error.code || error.message) || String(error);
  }
  var webgl2 = null;
  try { webgl2 = probe.getContext('webgl2'); }
  catch (error) { webgl2 = null; }
  return {
    webgl: webgl ? 'software' : null,
    webglError: webglError,
    webglClear: webglClear,
    webglCompile: webglCompile,
    webgl2: webgl2 ? 'present' : null,
    webAssembly: typeof WebAssembly,
    wxWebAssembly: typeof WXWebAssembly,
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
