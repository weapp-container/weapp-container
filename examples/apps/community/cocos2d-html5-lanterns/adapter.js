// Minimal browser surface for the Cocos2d-html5 canvas runtime. WeChat games
// ship this kind of adapter beside the engine; it is not a DOM implementation.
var info = wx.getWindowInfo ? wx.getWindowInfo() : { windowWidth: 375, windowHeight: 667, pixelRatio: 1 };
var screen = (typeof canvas !== 'undefined' && canvas) ? canvas : wx.createCanvas();

window.innerWidth = info.windowWidth || screen.width || 375;
window.innerHeight = info.windowHeight || screen.height || 667;
window.devicePixelRatio = info.pixelRatio || 1;
window.pageXOffset = 0;
window.pageYOffset = 0;
if (!window.navigator) {
  window.navigator = {
    userAgent: 'WeappContainer Linux',
    appVersion: '5.0 (Linux)',
    language: 'en',
    platform: 'Linux',
    msPointerEnabled: false,
  };
}
if (!window.location) {
  window.location = { href: 'game://lanterns/', protocol: 'game:', search: '', hash: '' };
}
if (!window.console) window.console = { log: function() {}, warn: function() {}, error: function() {}, info: function() {} };

var store = {};
window.localStorage = {
  getItem: function(key) { return Object.prototype.hasOwnProperty.call(store, key) ? store[key] : null; },
  setItem: function(key, value) { store[String(key)] = String(value); },
  removeItem: function(key) { delete store[key]; },
  clear: function() { store = {}; },
};

function HTMLElement() {}
window.HTMLElement = HTMLElement;
window.Element = HTMLElement;
window.Node = HTMLElement;

function Audio() {}
Audio.prototype.play = function() {};
Audio.prototype.pause = function() {};
Audio.prototype.load = function() {};
window.Audio = Audio;

function XMLHttpRequest() { this.readyState = 0; this.status = 0; this.responseText = ''; }
XMLHttpRequest.prototype.open = function() {};
XMLHttpRequest.prototype.setRequestHeader = function() {};
XMLHttpRequest.prototype.addEventListener = function(type, callback) { this['on' + type] = callback; };
XMLHttpRequest.prototype.removeEventListener = function() {};
XMLHttpRequest.prototype.send = function() {
  var callback = this.onerror;
  if (typeof callback === 'function') callback.call(this);
};
window.XMLHttpRequest = XMLHttpRequest;

var byId = {};
function appendChild(node) {
  if (node.parentNode && node.parentNode.removeChild) node.parentNode.removeChild(node);
  node.parentNode = this;
  this.childNodes.push(node);
  return node;
}
function insertBefore(node, reference) {
  if (node.parentNode && node.parentNode.removeChild) node.parentNode.removeChild(node);
  node.parentNode = this;
  var index = this.childNodes.indexOf(reference);
  if (index < 0) this.childNodes.push(node);
  else this.childNodes.splice(index, 0, node);
  return node;
}
function removeChild(node) {
  var index = this.childNodes.indexOf(node);
  if (index >= 0) this.childNodes.splice(index, 1);
  if (node.parentNode === this) node.parentNode = null;
  return node;
}
function listen(target) {
  var listeners = {};
  target.addEventListener = function(type, callback) {
    (listeners[type] || (listeners[type] = [])).push(callback);
  };
  target.removeEventListener = function(type, callback) {
    var list = listeners[type] || [];
    listeners[type] = list.filter(function(item) { return item !== callback; });
  };
  target.dispatchEvent = function(event) {
    event.target = event.target || target;
    event.currentTarget = target;
    if (!event.stopPropagation) event.stopPropagation = function() {};
    if (!event.preventDefault) event.preventDefault = function() {};
    var list = (listeners[event.type] || []).slice();
    for (var index = 0; index < list.length; index += 1) list[index].call(target, event);
    return true;
  };
  return target;
}

function element(tag) {
  var node = {
    tagName: String(tag || '').toUpperCase(),
    style: {},
    className: '',
    childNodes: [],
    parentNode: null,
    id: '',
    clientWidth: window.innerWidth,
    get clientHeight() {
      // LabelTTF measures a hidden div with an inline font size and one line
      // of text. A viewport-sized result moves the label outside the canvas.
      var fontSize = this.style.fontSize;
      if (this.innerHTML && typeof fontSize === 'string' && /^(?:\d+(?:\.\d+)?|\.\d+)px$/.test(fontSize)) {
        return Math.ceil(parseFloat(fontSize) * 1.2);
      }
      return window.innerHeight;
    },
    clientLeft: 0,
    clientTop: 0,
    scrollLeft: 0,
    scrollTop: 0,
  };
  node.setAttribute = function(name, value) {
    if (name === 'id') {
      node.id = String(value);
      byId[node.id] = node;
    } else node[name] = value;
  };
  node.getAttribute = function(name) { return node[name]; };
  node.appendChild = appendChild;
  node.insertBefore = insertBefore;
  node.removeChild = removeChild;
  node.focus = function() {};
  node.getBoundingClientRect = function() {
    return { left: 0, top: 0, width: node.clientWidth || 0, height: node.clientHeight || 0, right: node.clientWidth || 0, bottom: node.clientHeight || 0 };
  };
  listen(node);
  return node;
}

function adoptCanvas(node) {
  node.tagName = 'CANVAS';
  node.style = node.style || {};
  node.className = node.className || '';
  node.childNodes = node.childNodes || [];
  if (!node.setAttribute) {
    node.setAttribute = function(name, value) {
      if (name === 'width' || name === 'height') node[name] = Number(value);
      else if (name === 'id') {
        node.id = String(value);
        byId[node.id] = node;
      } else node[name] = value;
    };
  }
  if (!node.getAttribute) node.getAttribute = function(name) { return node[name]; };
  if (!node.appendChild) node.appendChild = appendChild;
  if (!node.insertBefore) node.insertBefore = insertBefore;
  if (!node.removeChild) node.removeChild = removeChild;
  if (!node.focus) node.focus = function() {};
  if (!node.getBoundingClientRect) {
    node.getBoundingClientRect = function() {
      return { left: 0, top: 0, width: node.width || 0, height: node.height || 0, right: node.width || 0, bottom: node.height || 0 };
    };
  }
  if (!node.addEventListener) listen(node);
  return node;
}

var documentElement = element('html');
var body = element('body');
documentElement.appendChild(body);
documentElement.ontouchstart = null;
var document = {
  documentElement: documentElement,
  body: body,
  ontouchstart: null,
  hidden: undefined,
  createElement: function(tag) {
    if (String(tag || '').toLowerCase() === 'canvas') {
      return adoptCanvas(wx.createOffscreenCanvas({ type: '2d', width: 300, height: 150 }));
    }
    return element(tag);
  },
  getElementById: function(id) { return byId[id] || null; },
  getElementsByTagName: function() { return []; },
  querySelector: function(selector) {
    if (typeof selector === 'string' && selector.charAt(0) === '#') return byId[selector.slice(1)] || null;
    return null;
  },
  addEventListener: function() {},
  removeEventListener: function() {},
};
window.document = document;

adoptCanvas(screen);
screen.id = 'gameCanvas';
byId.gameCanvas = screen;
if (!screen.setAttribute) {
  screen.setAttribute = function(name, value) {
    if (name === 'width' || name === 'height') screen[name] = Number(value);
    else if (name === 'id') {
      screen.id = String(value);
      byId[screen.id] = screen;
    } else screen[name] = value;
  };
} else {
  var previousSetAttribute = screen.setAttribute;
  screen.setAttribute = function(name, value) {
    if (name === 'width' || name === 'height') screen[name] = Number(value);
    else previousSetAttribute.call(screen, name, value);
  };
}
body.appendChild(screen);
if (!window.addEventListener) listen(window);
window.getComputedStyle = function() {
  return {
    width: (window.innerWidth || 0) + 'px',
    height: (window.innerHeight || 0) + 'px',
    display: 'block',
    getPropertyValue: function() { return ''; },
  };
};

function relay(method, type) {
  wx[method](function(event) {
    var changed = (event.changedTouches || event.touches || []).map(function(point) {
      return {
        identifier: point.identifier,
        x: point.x,
        y: point.y,
        pageX: point.pageX == null ? point.x : point.pageX,
        pageY: point.pageY == null ? point.y : point.pageY,
        clientX: point.clientX == null ? point.x : point.clientX,
        clientY: point.clientY == null ? point.y : point.clientY,
      };
    });
    screen.dispatchEvent({
      type: type,
      touches: changed,
      changedTouches: changed,
      target: screen,
    });
  });
}
relay('onTouchStart', 'touchstart');
relay('onTouchMove', 'touchmove');
relay('onTouchEnd', 'touchend');
relay('onTouchCancel', 'touchcancel');
