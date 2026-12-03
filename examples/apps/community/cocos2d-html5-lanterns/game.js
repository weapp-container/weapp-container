// Lantern catcher built with Cocos2d-html5's canvas renderer, actions scheduler,
// DrawNode, LayerColor and LabelTTF. Sprites are vector dots: this path has no
// decoded drawImage. WebGL and WebAssembly are probed and left unused.
var limits = (function() {
  var webgl = null;
  var webglError = null;
  try { webgl = canvas.getContext('webgl'); }
  catch (error) { webglError = error && (error.code || error.message) || String(error); }
  return {
    webgl: webgl ? 'present' : null,
    webglError: webglError,
    webgl2: canvas.getContext('webgl2') ? 'present' : null,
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
    limits: state.limits,
  };
};
