let __container_next_bitmap = 0;
// Capture the callback before app code runs. It has no surface IDs, file
// operations or global registration; its sole binary result is a fresh mask.
const __container_offscreen_text = (function() {
  const native = globalThis.__container_host_offscreen_text;
  delete globalThis.__container_host_offscreen_text;
  const stringify = JSON.stringify, setPrototype = Object.setPrototypeOf, Bytes = Uint8Array, Metrics = Float32Array;
  return function(text, size, face, draw, measure) {
    if (typeof native !== "function" || text.length > 65536) return null;
    const bold = !!face && face.bold, monospace = !!face && face.monospace;
    if (draw) setPrototype(draw.matrix, null);
    const result = native(stringify({ __proto__:null, text, size, bold, monospace, draw, measure }));
    if (!result) return null;
    if (draw) return new Bytes(result);
    if (typeof result === "number") return { width: result };
    const values = new Metrics(result);
    return { width: values[0], actualBoundingBoxLeft: values[1], actualBoundingBoxRight: values[2],
      actualBoundingBoxAscent: values[3], actualBoundingBoxDescent: values[4] };
  };
})();
const __container_canvas_intrinsics = (function() {
  const define = Object.defineProperty;
  const gradients = new WeakMap(), snapshots = new WeakMap();
  return {
    create: Object.create,
    define,
    defineProperties: Object.defineProperties,
    detach: Object.setPrototypeOf,
    string: String,
    Bytes: Uint8Array,
    gradient: gradients.get.bind(gradients),
    registerGradient: gradients.set.bind(gradients),
    paintSnapshot: snapshots.get.bind(snapshots),
    registerPaintSnapshot: snapshots.set.bind(snapshots),
    isArray: Array.isArray,
    descriptor: Object.getOwnPropertyDescriptor,
    hasOwn: Function.prototype.call.bind(Object.prototype.hasOwnProperty),
    append: function(array, value) {
      define(array, array.length, {__proto__:null, value:value, writable:true, enumerable:true, configurable:true});
    },
    finite: Number.isFinite,
    floor: Math.floor,
    min: Math.min,
    round: Math.round,
    fround: Math.fround
  };
})();
function __container_canvas_context(canvasId, component) {
  if (__container_capability("wx.createCanvasContext") === "unsupported") {
    throw __container_error("wx.createCanvasContext", "unsupported");
  }
  const id = String(canvasId || "");
  return __container_canvas_context_impl(id, null, __container_owned_canvases.context(id, component));
}
function __container_canvas_context_impl(canvasId, canvasSize, owner, scheduleNode, previewDraw, registerReadback) {
  if (__container_capability("wx.createCanvasContext") === "unsupported") {
    throw __container_error("wx.createCanvasContext", "unsupported");
  }
  let vectorReadback = false;
  const state = {
    canvasId: String(canvasId || ""), commands: [], commandBytes: 0, admitting: false, recording: false,
    commandItems: 0,
    bitmapReset: false, bitmapSubmitted: false,
    nodeQueued: false, nodePending: false, nodeReset: 0,
    drawing: defaults(), stack: [], bitmaps: __container_canvas_intrinsics.create(null)
  };
  const api = {};
  function invalid(message, code) {
    throw { errMsg: "wx.canvas.draw:fail " + message, code: code || "ERR_INVALID_REQUEST", api: "wx.canvas.draw" };
  }
  function defaults() {
    return {fillStyle:"#000000", strokeStyle:"#000000", lineWidth:1,
      globalAlpha:1, globalCompositeOperation:"source-over", imageSmoothingEnabled:true,
      fontSize:10, font:"10px sans-serif", face:null, lineCap:"butt", lineJoin:"miter", miterLimit:10,
      lineDash:[], lineDashOffset:0, textAlign:"start", textBaseline:"alphabetic"};
  }
  function saved(drawing) {
    // Dash arrays are immutable owned command snapshots, so saves can share
    // them without multiplying a large dash pattern by the save-stack depth.
    return {fillStyle:drawing.fillStyle, strokeStyle:drawing.strokeStyle,
      lineWidth:drawing.lineWidth, globalAlpha:drawing.globalAlpha,
      globalCompositeOperation:drawing.globalCompositeOperation,
      imageSmoothingEnabled:drawing.imageSmoothingEnabled,
      fontSize:drawing.fontSize, font:drawing.font, face:drawing.face, lineCap:drawing.lineCap, lineJoin:drawing.lineJoin,
      miterLimit:drawing.miterLimit, lineDash:drawing.lineDash,
      lineDashOffset:drawing.lineDashOffset, textAlign:drawing.textAlign,
      textBaseline:drawing.textBaseline};
  }
  function scalar(value) {
    if (typeof value !== "number" || !__container_canvas_intrinsics.finite(value)
        || !__container_canvas_intrinsics.finite(__container_canvas_intrinsics.fround(value)))
      invalid("canvas state requires a finite native scalar");
    return value;
  }
  function normalize(op, args) {
    // Work only on the already owned snapshot. Reject invalid numeric/enum
    // stroke state before enqueue. Paint parsing remains renderer admission.
    const value = args[0];
    if (op === "fillText" || op === "strokeText") {
      // CanvasRenderingContext2D converts the text argument with String().
      // Game adapters commonly pass numeric scores directly.
      args[0] = __container_canvas_intrinsics.string(value);
    } else if (op === "setTransform" || op === "transform") {
      if (args.length < 6) invalid("canvas transform requires six scalars");
      for (let index = 0; index < 6; index += 1) scalar(args[index]);
    } else if (op === "arcTo") {
      if (args.length < 5) invalid("canvas arcTo requires five scalars");
      for (let index = 0; index < 5; index += 1) scalar(args[index]);
      if (args[4] < 0) invalid("canvas arcTo radius must be non-negative");
    } else if (op === "setFillStyle" || op === "setStrokeStyle") {
      if (typeof value !== "string") invalid("canvas paint requires a color string");
    } else if (op === "setLineCap") {
      if (value !== "butt" && value !== "round" && value !== "square") invalid("invalid line cap");
    } else if (op === "setLineJoin") {
      if (value !== "miter" && value !== "round" && value !== "bevel") invalid("invalid line join");
    } else if (op === "setLineWidth" || op === "setMiterLimit") {
      args[0] = scalar(value) < 0 ? 0 : value;
    } else if (op === "setGlobalAlpha") {
      scalar(value); args[0] = value < 0 ? 0 : value > 1 ? 1 : value;
    } else if (op === "setFontSize") {
      args[0] = scalar(value) < 1 ? 1 : value;
    } else if (op === "setLineDash") {
      if (!__container_canvas_intrinsics.isArray(value)) invalid("line dash requires an array");
      let period = 0;
      const copies = value.length % 2 === 1 ? 2 : 1;
      for (let copy = 0; copy < copies; copy += 1) {
        for (let index = 0; index < value.length; index += 1) {
          const interval = scalar(value[index]);
          if (interval < 0) invalid("line dash intervals must be non-negative");
          period = __container_canvas_intrinsics.fround(period + __container_canvas_intrinsics.fround(interval));
          if (!__container_canvas_intrinsics.finite(period)) invalid("line dash period must fit a native scalar");
        }
      }
      if (args.length > 1) args[1] = scalar(args[1]);
      else __container_canvas_intrinsics.append(args, 0);
    } else if (op === "setTextAlign") {
      if (value !== "start" && value !== "end" && value !== "left" && value !== "right" && value !== "center") invalid("invalid text alignment");
    } else if (op === "setTextBaseline") {
      if (value !== "top" && value !== "hanging" && value !== "middle" && value !== "alphabetic" && value !== "ideographic" && value !== "bottom") invalid("invalid text baseline");
    } else if (op === "save" && state.stack.length >= 256) {
      invalid("canvas save depth exceeded", "ERR_RESOURCE_LIMIT");
    }
  }
  function applyState(entry) {
    const drawing = state.drawing, args = entry.args;
    switch (entry.op) {
      case "setFillStyle": drawing.fillStyle = __container_canvas_intrinsics.paintSnapshot(entry) || args[0]; break;
      case "setStrokeStyle": drawing.strokeStyle = __container_canvas_intrinsics.paintSnapshot(entry) || args[0]; break;
      case "setLineWidth": drawing.lineWidth = args[0]; break;
      case "setGlobalAlpha": drawing.globalAlpha = args[0]; break;
      case "setGlobalCompositeOperation": drawing.globalCompositeOperation = args[0]; break;
      case "setImageSmoothing": drawing.imageSmoothingEnabled = args[0]; break;
      case "setFontSize":
        drawing.fontSize = args[0];
        drawing.font = String(args[0]) + "px sans-serif";
        drawing.face = null;
        break;
      case "setLineCap": drawing.lineCap = args[0]; break;
      case "setLineJoin": drawing.lineJoin = args[0]; break;
      case "setMiterLimit": drawing.miterLimit = args[0]; break;
      case "setLineDash": drawing.lineDash = args[0]; drawing.lineDashOffset = args[1]; break;
      case "setTextAlign": drawing.textAlign = args[0]; break;
      case "setTextBaseline": drawing.textBaseline = args[0]; break;
      case "save": __container_canvas_intrinsics.append(state.stack, saved(drawing)); break;
      case "restore":
        if (state.stack.length) { state.drawing = state.stack[state.stack.length - 1]; state.stack.length -= 1; }
        break;
    }
  }
  // Commands only carry owned JSON primitives/arrays. The generic clone's
  // fallback returns the caller's object on cycles or failed serialization;
  // that would poison a later draw and retain mutable application state.
  function snapshot(args) {
    let remaining = 65536;
    let bytes = 0;
    function copy(value, depth) {
      if ((bytes += 8) + state.commandBytes > 4194304) invalid("canvas pending byte budget exceeded", "ERR_RESOURCE_LIMIT");
      if (--remaining < 0 || depth > 8) invalid("canvas argument budget exceeded");
      if (value === undefined || value === null) return null;
      if (typeof value === "number") {
        if (!__container_canvas_intrinsics.finite(value)) invalid("canvas arguments must be finite");
        return value;
      }
      if (typeof value === "string") {
        bytes += value.length * 2;
        if (bytes + state.commandBytes > 4194304) invalid("canvas pending byte budget exceeded", "ERR_RESOURCE_LIMIT");
        return value;
      }
      if (typeof value === "boolean") return value;
      if (!__container_canvas_intrinsics.isArray(value)) invalid("canvas argument requires a primitive or array");
      if (value.length > remaining) invalid("canvas argument budget exceeded");
      const result = [];
      for (let index = 0; index < value.length; index += 1) {
        const descriptor = __container_canvas_intrinsics.descriptor(value, index);
        if (descriptor && !__container_canvas_intrinsics.hasOwn(descriptor, "value")) invalid("canvas arguments cannot contain accessors");
        __container_canvas_intrinsics.append(result, copy(descriptor ? descriptor.value : undefined, depth + 1));
      }
      return result;
    }
    const result = [];
    for (let index = 0; index < args.length; index += 1) __container_canvas_intrinsics.append(result, copy(args[index], 0));
    return {values:result, bytes:bytes};
  }
  function fontSizeFromCss(value) {
    // Mini-games set `ctx.font` to a CSS shorthand such as "bold 48px sans-serif".
    // The legacy draw protocol carries the px size. Offscreen text also
    // snapshots the authored face for its private synchronous reader.
    if (typeof value !== "string") invalid("canvas font requires a string");
    const match = /(\d+(?:\.\d+)?)px/i.exec(value);
    if (!match) invalid("canvas font requires a px size");
    return Number(match[1]);
  }
  function setPaint(op, value) {
    const data = __container_canvas_intrinsics.gradient(value);
    // Keep the ordinary color argument for older consumers. Only owned arrays
    // cross the bridge; a live brush must never enter the serialized record.
    if (data) command(op, [data.color, data.args, data.stops], data);
    else command(op, [value]);
  }
  function refreshPaint(op, style) {
    // addColorStop mutates the brush, including references held by save().
    // Snapshot again only on the first draw after a mutation.
    if (typeof style !== "string" && style.count !== style.data.stops.length)
      setPaint(op, style.data.brush);
  }
  // The recorder owns all arrays returned by snapshot(). Strip prototypes
  // before native JSON encoding so no inherited toJSON hook can run.
  function detachAndCount(array) {
    __container_canvas_intrinsics.detach(array, null);
    let items = array.length;
    for (let i = 0; i < array.length; i++) {
      if (__container_canvas_intrinsics.isArray(array[i])) items += detachAndCount(array[i]);
    }
    return items;
  }
  function command(op, args, gradientData) {
    if (state.recording) invalid("cannot mutate a canvas while copying command arguments");
    if (op === "fill" || op === "fillRect" || op === "fillText") refreshPaint("setFillStyle", state.drawing.fillStyle);
    if (op === "stroke" || op === "strokeRect" || op === "strokeText") refreshPaint("setStrokeStyle", state.drawing.strokeStyle);
    // Offscreen paths may be rasterized locally without crossing the native command bridge.
    if (state.commands.length >= (registerReadback ? 32768 : 16384)) invalid("canvas command budget exceeded", "ERR_RESOURCE_LIMIT");
    let values;
    state.recording = true;
    try { values = snapshot(args); }
    finally { state.recording = false; }
    const originalLength = values.values.length;
    normalize(op, values.values);
    values.bytes += (values.values.length - originalLength) * 8;
    if (values.bytes + state.commandBytes > 4194304) invalid("canvas pending byte budget exceeded", "ERR_RESOURCE_LIMIT");
    schedule();
    const entry = { __proto__:null, op: op, args: values.values };
    if (registerReadback && (op === "fillText" || op === "strokeText"))
      __container_canvas_intrinsics.define(entry, "face", { __proto__:null, value:state.drawing.face });
    if (gradientData) {
      __container_canvas_intrinsics.registerPaintSnapshot(entry, {data:gradientData, count:entry.args[2].length});
      if (canvasSize && !owner) vectorReadback = true;
    }
    if (canvasSize && !owner && (op === "fill" || op === "stroke" || op === "clip"
        || (registerReadback && (op === "fillText" || op === "strokeText"))
        || (!identity && (op === "fillRect" || op === "clearRect")))) {
      vectorReadback = true;
    }
    if (owner) {
      if (typeof op !== "string") invalid("invalid canvas operation");
      state.commandItems += 3 + detachAndCount(entry.args); // record, op, args and values
    }
    __container_canvas_intrinsics.append(state.commands, entry);
    state.commandBytes += values.bytes;
    applyState(entry);
    return api;
  }
  api.setFillStyle = function(value) { setPaint("setFillStyle", value); };
  api.setStrokeStyle = function(value) { setPaint("setStrokeStyle", value); };
  ["setLineWidth", "setGlobalAlpha", "setFontSize",
    "setLineDash",
    "setLineCap", "setLineJoin", "setMiterLimit", "setShadow", "setTextAlign",
    "setTextBaseline"].forEach(function(name) {
      api[name] = function() { command(name, arguments); };
    });
  api.save = function() { command("save", arguments); };
  api.restore = function() { command("restore", arguments); };
  ["setTransform", "transform", "clip"].forEach(function(name) {
    api[name] = function() { command(name, arguments); };
  });
  api.arcTo = function() { command("arcTo", arguments); };
  if (canvasSize) api.ellipse = function(x, y, rx, ry, rotation, start, end, counterclockwise) {
    if (rx < 0 || ry < 0) throw new RangeError("ellipse radii must be non-negative");
    if (!rx || !ry) return;
    command("save", []);
    command("translate", [x, y]);
    if (rotation) command("rotate", [rotation]);
    command("scale", [rx, ry]);
    command("arc", [0, 0, 1, start, end, !!counterclockwise]);
    command("restore", []);
  };
  ["fillRect", "strokeRect", "clearRect", "beginPath", "closePath", "moveTo", "lineTo",
    "arc", "rect", "fill", "stroke", "fillText", "strokeText", "translate", "rotate", "scale", "quadraticCurveTo", "bezierCurveTo"].forEach(function(name) {
      api[name] = function() { return command(name, arguments); };
    });
  const compositeNames = {
    "source-over": true, "source-in": true, "source-out": true, "source-atop": true,
    "destination-over": true, "destination-in": true, "destination-out": true, "destination-atop": true,
    "lighter": true, "copy": true, "xor": true, "multiply": true, "screen": true, "overlay": true,
    "darken": true, "lighten": true, "color-dodge": true, "color-burn": true, "hard-light": true,
    "soft-light": true, "difference": true, "exclusion": true, "hue": true, "saturation": true,
    "color": true, "luminosity": true
  };
  function bitmapSource(source) {
    const bitmap = source && source.__containerBitmap;
    if (bitmap && bitmap.width > 0 && bitmap.height > 0 && typeof bitmap.rgba === "string") return bitmap;
    return null;
  }
  api.drawImage = function(source) {
    if (previewDraw) {
      if (typeof source !== "string" || !source || ![3, 5, 9].includes(arguments.length)) invalid("drawImage requires an image path and 2, 4, or 8 coordinates");
      return command("drawImage", arguments);
    }
    const numeric = [];
    for (let index = 1; index < arguments.length; index += 1) numeric.push(Number(arguments[index]));
    const bitmap = bitmapSource(source);
    let sx = 0, sy = 0, sw = 0, sh = 0, dx = 0, dy = 0, dw = 0, dh = 0;
    if (bitmap) { sw = bitmap.width; sh = bitmap.height; }
    else if (source && source.__containerCanvasId) { sw = Number(source.width) || 0; sh = Number(source.height) || 0; }
    else return api;
    if (numeric.length === 2) { dx = numeric[0]; dy = numeric[1]; dw = sw; dh = sh; }
    else if (numeric.length === 4) { dx = numeric[0]; dy = numeric[1]; dw = numeric[2]; dh = numeric[3]; }
    else if (numeric.length >= 8) {
      sx = numeric[0]; sy = numeric[1]; sw = numeric[2]; sh = numeric[3];
      dx = numeric[4]; dy = numeric[5]; dw = numeric[6]; dh = numeric[7];
    } else invalid("drawImage requires 2, 4, or 8 numeric arguments");
    if (bitmap) {
      state.bitmaps[bitmap.id] = { id: bitmap.id, width: bitmap.width, height: bitmap.height, rgba: bitmap.rgba };
      return command("drawImage", ["bitmap", bitmap.id, sx, sy, sw, sh, dx, dy, dw, dh]);
    }
    if (source.__containerCanvasId !== state.canvasId) {
      const context = source.getContext && source.getContext("2d");
      if (context && context.__containerFlushCanvasSource) context.__containerFlushCanvasSource();
    }
    return command("drawImage", ["canvas", String(source.__containerCanvasId), Number(source.width) || 0, Number(source.height) || 0, sx, sy, sw, sh, dx, dy, dw, dh]);
  };
  function gradient(args) {
    for (let i = 0; i < args.length; i++) scalar(args[i]);
    if (args.length === 6 && (args[2] < 0 || args[5] < 0)) invalid("gradient radii must be non-negative");
    const data = {args:args, stops:[], color:"transparent", brush:null};
    const brush = {
      addColorStop: function(offset, value) {
        if (scalar(offset) < 0 || offset > 1) invalid("gradient offset must be in [0, 1]");
        if (data.stops.length >= 256) invalid("gradient stop budget exceeded", "ERR_RESOURCE_LIMIT");
        if (!parseColor(value, true)) invalid("invalid gradient color");
        __container_canvas_intrinsics.append(data.stops, [offset,value]);
        data.color = value;
      },
      toString: function() { return data.color; }
    };
    data.brush = brush;
    __container_canvas_intrinsics.registerGradient(brush, data);
    return brush;
  }
  function paintValue(style) {
    return typeof style === "string" ? style : style.data.brush;
  }
  api.measureText = function(value) {
    const text = __container_canvas_intrinsics.string(value == null ? "" : value), drawing = state.drawing;
    const metrics = registerReadback && __container_offscreen_text(text, drawing.fontSize, drawing.face, undefined,
      { __proto__:null, align:drawing.textAlign, baseline:drawing.textBaseline });
    return metrics || { width: text.length * drawing.fontSize * 0.6 };
  };
  api.createLinearGradient = function(x0,y0,x1,y1) { return gradient([x0,y0,x1,y1]); };
  api.createRadialGradient = function(x0,y0,r0,x1,y1,r1) { return gradient([x0,y0,r0,x1,y1,r1]); };
  const ClampedArray = typeof Uint8ClampedArray === "function" ? Uint8ClampedArray : Uint8Array;
  api.createImageData = function(width, height) {
    const w = Math.max(0, Math.floor(Number(width) || 0));
    const h = Math.max(0, Math.floor(Number(height) || 0));
    return { width: w, height: h, data: new ClampedArray(w * h * 4) };
  };
  // The simple buffer tracks identity rectangles and putImageData. Offscreen
  // vector reads instead replay the queue into the requested device-space tile.
  let pixelWidth = -1;
  let pixelHeight = -1;
  let pixels = null;
  let identity = true;
  const identityStack = [];
  function updatePixelSize() {
    if (!canvasSize) return false;
    const width = Math.max(0, Math.floor(Number(canvasSize.width) || 0));
    const height = Math.max(0, Math.floor(Number(canvasSize.height) || 0));
    if (width > 2048 || height > 2048) return false;
    if (pixelWidth !== width || pixelHeight !== height) {
      pixelWidth = width;
      pixelHeight = height;
      pixels = null;
    }
    return true;
  }
  function pixelBuffer() {
    if (!updatePixelSize()) return null;
    if (!pixels) pixels = new ClampedArray(pixelWidth * pixelHeight * 4);
    return pixels;
  }
  const namedColors = {__proto__:null, transparent:"#0000", black:"#000", white:"#fff", red:"#f00", green:"#008000", blue:"#00f"};
  function parseColor(color, raw) {
    if (typeof color !== "string") return null;
    const input = color.trim().toLowerCase();
    const text = namedColors[input] || input;
    const hex = /^#([0-9a-fA-F]{3,4}|[0-9a-fA-F]{6}|[0-9a-fA-F]{8})$/.exec(text);
    let red = 0;
    let green = 0;
    let blue = 0;
    let alpha = 255;
    if (hex) {
      let body = hex[1];
      if (body.length <= 4) {
        let expanded = "";
        for (let index = 0; index < body.length; index += 1) expanded += body.charAt(index) + body.charAt(index);
        body = expanded;
      }
      red = parseInt(body.slice(0, 2), 16);
      green = parseInt(body.slice(2, 4), 16);
      blue = parseInt(body.slice(4, 6), 16);
      alpha = body.length === 8 ? parseInt(body.slice(6, 8), 16) : 255;
    } else {
      const fn = /^(rgba?|hsla?)\(([^()]*)\)$/.exec(text);
      if (!fn) return null;
      const hsl = fn[1][0] === "h", values = fn[2].split(",");
      if (hsl ? values.length !== fn[1].length : values.length !== 3 && values.length !== 4) return null;
      for (let i = 0; i < values.length; i++) {
        let part = values[i].trim();
        if (hsl && (i === 1 || i === 2)) {
          if (!part.endsWith("%")) return null;
          part = part.slice(0,-1).trim();
        }
        if (!/^[+-]?(?:\d+(?:\.\d*)?|\.\d+)(?:e[+-]?\d+)?$/.test(part)) return null;
        values[i] = Number(part);
        if (!__container_canvas_intrinsics.finite(__container_canvas_intrinsics.fround(values[i]))) return null;
      }
      const byte = function(n) { return Math.max(0, Math.min(255, Math.round(n))); };
      if (hsl) {
        const hue = ((values[0] % 360) + 360) % 360 / 30;
        const light = Math.max(0, Math.min(1, values[2] / 100));
        const amplitude = Math.max(0, Math.min(1, values[1] / 100)) * Math.min(light, 1-light);
        const channel = function(n) {
          const k = (n + hue) % 12;
          return byte(255 * (light - amplitude * Math.max(-1, Math.min(k-3, 9-k, 1))));
        };
        red = channel(0); green = channel(8); blue = channel(4);
      } else {
        red = byte(values[0]); green = byte(values[1]); blue = byte(values[2]);
      }
      if (values.length === 4) alpha = byte(values[3] * 255);
    }
    const factor = raw ? 1 : state.drawing.globalAlpha;
    const scaled = !isFinite(factor) ? 0 : factor < 0 ? 0 : factor > 1 ? 1 : factor;
    return [red, green, blue, Math.round(alpha * scaled)];
  }
  function paintRect(x, y, w, h, color) {
    if (!identity || !color || !(w > 0) || !(h > 0)) return;
    const buffer = pixelBuffer();
    if (!buffer) return;
    const x0 = Math.max(0, Math.floor(Number(x)));
    const y0 = Math.max(0, Math.floor(Number(y)));
    const x1 = Math.min(pixelWidth, Math.ceil(Number(x) + Number(w)));
    const y1 = Math.min(pixelHeight, Math.ceil(Number(y) + Number(h)));
    for (let row = y0; row < y1; row += 1) {
      for (let col = x0; col < x1; col += 1) {
        const offset = (row * pixelWidth + col) * 4;
        buffer[offset] = color[0];
        buffer[offset + 1] = color[1];
        buffer[offset + 2] = color[2];
        buffer[offset + 3] = color[3];
      }
    }
  }
  const hostFillRect = api.fillRect;
  api.fillRect = function(x, y, w, h) {
    const result = hostFillRect.apply(api, arguments);
    paintRect(x, y, w, h, parseColor(state.drawing.fillStyle));
    return result;
  };
  const hostClearRect = api.clearRect;
  api.clearRect = function(x, y, w, h) {
    const result = hostClearRect.apply(api, arguments);
    paintRect(x, y, w, h, [0, 0, 0, 0]);
    return result;
  };
  const hostSetTransform = api.setTransform;
  api.setTransform = function(a, b, c, d, e, f) {
    const result = hostSetTransform.apply(api, arguments);
    identity = a === 1 && b === 0 && c === 0 && d === 1 && e === 0 && f === 0;
    return result;
  };
  ["transform", "translate", "rotate", "scale"].forEach(function(name) {
    const host = api[name];
    api[name] = function() {
      const result = host.apply(api, arguments);
      identity = false;
      return result;
    };
  });
  const hostSave = api.save;
  const hostRestore = api.restore;
  api.save = function() {
    const result = hostSave.apply(api, arguments);
    identityStack.push(identity);
    return result;
  };
  api.restore = function() {
    const result = hostRestore.apply(api, arguments);
    if (identityStack.length) identity = identityStack.pop();
    return result;
  };
  function readPixels(width, height, tile) {
    // A texture may retain or patch its upload. Vector replay already owns a
    // fresh result; only the persistent rectangle buffer needs a snapshot.
    if (!vectorReadback) {
      const buffer = pixelBuffer();
      return buffer && new __container_canvas_intrinsics.Bytes(buffer);
    }
    if (typeof __container_offscreen_rasterize !== "function") return null;
    return __container_offscreen_rasterize(width,height,state.commands,function(value){return parseColor(value,true);},tile);
  }
  api.getImageData = function(sx, sy, sw, sh) {
    if (!updatePixelSize()) invalid("getImageData requires a sized canvas");
    const width = Math.floor(Number(sw));
    const height = Math.floor(Number(sh));
    if (!(width > 0) || !(height > 0)) invalid("getImageData requires a positive width and height");
    const originX = Math.floor(Number(sx));
    const originY = Math.floor(Number(sy));
    let buffer = pixels;
    if (vectorReadback && state.commands.length) {
      if (width <= 2048 && height <= 2048 && Number.isFinite(originX) && Number.isFinite(originY)) {
        const tile = readPixels(pixelWidth, pixelHeight, { x:originX, y:originY, width, height });
        if (tile) return { width, height, data:new ClampedArray(tile.buffer) };
      } else {
        buffer = readPixels(pixelWidth,pixelHeight) || pixels;
      }
    }
    const data = new ClampedArray(width * height * 4);
    if (!buffer) return { width, height, data };
    for (let row = 0; row < height; row += 1) {
      for (let col = 0; col < width; col += 1) {
        const x = originX + col;
        const y = originY + row;
        if (x < 0 || y < 0 || x >= pixelWidth || y >= pixelHeight) continue;
        const src = (y * pixelWidth + x) * 4;
        const dst = (row * width + col) * 4;
        data[dst] = buffer[src];
        data[dst + 1] = buffer[src + 1];
        data[dst + 2] = buffer[src + 2];
        data[dst + 3] = buffer[src + 3];
      }
    }
    return { width: width, height: height, data: data };
  };
  api.putImageData = function(image, dx, dy) {
    if (!image || !image.data) return api;
    const buffer = pixelBuffer();
    if (!buffer) return api;
    const source = image.data;
    const width = image.width | 0;
    const height = image.height | 0;
    const originX = dx | 0;
    const originY = dy | 0;
    if (!(width > 0) || !(height > 0) || source.length < width * height * 4) return api;
    for (let row = 0; row < height; row += 1) {
      const y = originY + row;
      if (y < 0 || y >= pixelHeight) continue;
      for (let col = 0; col < width; col += 1) {
        const x = originX + col;
        if (x < 0 || x >= pixelWidth) continue;
        const src = (row * width + col) * 4;
        const dst = (y * pixelWidth + x) * 4;
        buffer[dst] = source[src];
        buffer[dst + 1] = source[src + 1];
        buffer[dst + 2] = source[src + 2];
        buffer[dst + 3] = source[src + 3];
      }
    }
    if (typeof encodeBase64 !== "function" || width * height > 1024 * 1024) return api;
    const bytes = new Uint8Array(width * height * 4);
    for (let index = 0; index < bytes.length; index += 1) bytes[index] = source[index] & 255;
    const id = ++__container_next_bitmap;
    state.bitmaps[id] = { id: id, width: width, height: height, rgba: encodeBase64(bytes) };
    const composite = state.drawing.globalCompositeOperation;
    const smoothing = state.drawing.imageSmoothingEnabled;
    if (smoothing) command("setImageSmoothing", [false]);
    if (composite !== "copy") command("setGlobalCompositeOperation", ["copy"]);
    command("drawImage", ["bitmap", id, 0, 0, width, height, originX, originY, width, height]);
    if (composite !== "copy") command("setGlobalCompositeOperation", [composite]);
    if (smoothing) command("setImageSmoothing", [true]);
    return api;
  };
  if (canvasSize) {
    // Shadow blur is still not rasterized. Leaving the call as a command
    // would reject the whole frame, so game canvases ignore it.
    api.setShadow = function() { return api; };
  }
  __container_canvas_intrinsics.defineProperties(api, {
    fillStyle: { get: function() { return paintValue(state.drawing.fillStyle); }, set: function(value) { setPaint("setFillStyle", value); } },
    strokeStyle: { get: function() { return paintValue(state.drawing.strokeStyle); }, set: function(value) { setPaint("setStrokeStyle", value); } },
    lineWidth: { get: function() { return state.drawing.lineWidth; }, set: function(value) { command("setLineWidth", [Number(value)]); } },
    globalAlpha: { get: function() { return state.drawing.globalAlpha; }, set: function(value) { command("setGlobalAlpha", [Number(value)]); } },
    globalCompositeOperation: {
      get: function() { return state.drawing.globalCompositeOperation; },
      set: function(value) {
        if (compositeNames[value]) command("setGlobalCompositeOperation", [value]);
      }
    },
    imageSmoothingEnabled: {
      get: function() { return state.drawing.imageSmoothingEnabled; },
      set: function(value) { command("setImageSmoothing", [!!value]); }
    },
    fontSize: { get: function() { return state.drawing.fontSize; }, set: function(value) { command("setFontSize", [Number(value)]); } },
    // Keep the authored shorthand through save/restore and offscreen readback.
    font: {
      get: function() { return state.drawing.font; },
      set: function(value) {
        const size = fontSizeFromCss(value);
        // Node Canvas forwards the CSS face to the DOM presenter; offscreen and
        // legacy queues use numeric sizes and keep readback face flags private.
        command("setFontSize", scheduleNode ? [size, value] : [size]);
        state.drawing.font = value;
        // Keep only bounded face flags on each queued text operation, never
        // retain an arbitrary CSS string beyond the drawing/save stack.
        if (registerReadback) state.drawing.face = {
          bold: /(?:^|\s)(?:bold|[6-9]00|1000)(?=\s)/i.test(value),
          monospace: /(?:^|[\s,])monospace(?:$|[\s,])/i.test(value)
        };
      }
    },
    textAlign: { get: function() { return state.drawing.textAlign; }, set: function(value) { command("setTextAlign", [value]); } },
    textBaseline: { get: function() { return state.drawing.textBaseline; }, set: function(value) { command("setTextBaseline", [value]); } },
    lineCap: { get: function() { return state.drawing.lineCap; }, set: function(value) { command("setLineCap", [value]); } },
    lineJoin: { get: function() { return state.drawing.lineJoin; }, set: function(value) { command("setLineJoin", [value]); } },
    miterLimit: { get: function() { return state.drawing.miterLimit; }, set: function(value) { command("setMiterLimit", [value]); } },
    lineDashOffset: { get: function() { return state.drawing.lineDashOffset; }, set: function(value) { command("setLineDash", [state.drawing.lineDash, value]); } }
  });
  function submit(reserve, callback) {
    if (state.recording) invalid("cannot submit a canvas while copying command arguments");
    if (state.admitting) invalid("cannot submit a canvas during draw admission");
    if (typeof reserve === "function") { callback = reserve; reserve = false; }
    state.admitting = true;
    try {
      const count = state.commands.length, bytes = state.commandBytes;
      if (count > 16384) invalid("canvas command budget exceeded", "ERR_RESOURCE_LIMIT");
      const commands = owner ? __container_canvas_intrinsics.detach([], null) : [];
      for (let index = 0; index < count; index += 1) {
        if (owner) commands[index] = state.commands[index];
        else __container_canvas_intrinsics.append(commands, state.commands[index]);
      }
      const packed = owner && { __proto__:null, array: commands, children: state.commandItems };
      const options = { canvasId: state.canvasId, reserve: !!reserve && !state.bitmapReset, commands: commands };
      const bitmaps = [];
      const seen = __container_canvas_intrinsics.create(null);
      for (let index = 0; index < count; index += 1) {
        const entry = commands[index];
        if (entry.op === "drawImage" && entry.args[0] === "bitmap") {
          const id = entry.args[1];
          if (!seen[id] && state.bitmaps[id]) {
            seen[id] = true;
            __container_canvas_intrinsics.append(bitmaps, state.bitmaps[id]);
          }
        }
      }
      if (bitmaps.length) options.bitmaps = bitmaps;
      if (canvasSize) { options.width = canvasSize.width; options.height = canvasSize.height; }
      if (!previewDraw && typeof callback === "function") options.success = callback;
      const reset = state.nodeReset;
      const result = previewDraw ? previewDraw(options, callback, bytes)
        : owner ? __container_owned_canvases.draw(owner, options, callback, scheduleNode ? function(accepted) {
        state.nodePending = false;
        if (accepted && state.nodeReset === reset) state.bitmapReset = false;
        if (state.commands.length || state.nodeReset !== reset) schedule();
      } : undefined, packed) : __container_api_call("wx.canvas.draw", options);
      if (scheduleNode) state.nodePending = true;
      else state.bitmapReset = false;
      state.bitmapSubmitted = true;
      // reserve preserves renderer pixels/history, never the submitted JS
      // queue. Only consume the admitted prefix; synchronous enqueue failure
      // keeps it available for an explicit retry, and reentrant new work stays.
      const retained = [];
      for (let index = count; index < state.commands.length; index += 1) __container_canvas_intrinsics.append(retained, state.commands[index]);
      state.commands = retained;
      if (bitmaps.length) {
        const keep = __container_canvas_intrinsics.create(null);
        for (let i = 0; i < retained.length; i += 1) {
          const entry = retained[i];
          if (entry.op === "drawImage" && entry.args[0] === "bitmap") {
            keep[entry.args[1]] = state.bitmaps[entry.args[1]];
          }
        }
        state.bitmaps = keep;
      }
      state.commandBytes -= bytes;
      if (packed) state.commandItems -= packed.children;
      // Legacy draw keeps pixels with reserve, but every admitted draw starts
      // a fresh drawing context (including paths/transforms/save stack). New
      // work enqueued reentrantly belongs to that next batch. Replay its owned
      // state commands; never evaluate application getters a second time.
      if (!scheduleNode) {
        state.drawing = defaults(); state.stack = [];
        for (let index = 0; index < retained.length; index += 1) applyState(retained[index]);
      }
      return result;
    }
    finally { state.admitting = false; }
  };
  function schedule() {
    if (scheduleNode && !state.nodeQueued && !state.nodePending) {
      scheduleNode(flushNode);
      state.nodeQueued = true;
    }
  }
  function flushNode() {
    state.nodeQueued = false;
    if (state.bitmapReset || state.commands.length) submit(true);
  }
  if (!scheduleNode) api.draw = submit;
  __container_canvas_intrinsics.define(api, "__containerFlushGameFrame", {
    value: function(force) { if (force || state.bitmapReset || state.commands.length) api.draw(); },
    configurable: false,
    enumerable: false,
    writable: false
  });
  __container_canvas_intrinsics.define(api, "__containerFlushCanvasSource", {
    // The first read needs a transparent bitmap even if there is no drawing.
    // Later reads reuse it until a draw or resize changes the source.
    value: function() { api.__containerFlushGameFrame(!state.bitmapSubmitted); }
  });
  __container_canvas_intrinsics.define(api, "__containerResizeGameCanvas", {
    value: function() {
      if (state.recording || state.admitting) invalid("cannot resize a canvas during draw admission");
      schedule();
      vectorReadback = false;
      pixels = null;
      identity = true;
      identityStack.length = 0;
      state.commands = [];
      state.bitmaps = __container_canvas_intrinsics.create(null);
      state.commandBytes = 0;
      state.commandItems = 0;
      state.drawing = defaults();
      state.stack = [];
      state.bitmapReset = true;
      if (scheduleNode) state.nodeReset += 1;
    },
    configurable: false,
    enumerable: false,
    writable: false
  });
  if (registerReadback) registerReadback(readPixels);
  return api;
}
// Offscreen canvas uses the same batched CanvasFrame contract as an on-page
// canvas, but allocates an isolated renderer surface id.  The provider still
// owns native/GPU resources; the deterministic sandbox commits an RGBA raster
// snapshot, so callers never observe a fabricated successful draw.
function __container_canvas_context_for(canvas, kind, attributes, context2d, webgl, webgl2, current, setKind) {
  const requested = String(kind || "2d");
  let normalized = requested;
  if (requested === "webgl" || requested === "experimental-webgl") normalized = "webgl";
  else if (requested === "webgl2" || requested === "experimental-webgl2") normalized = "webgl2";
  // All contexts share the first successful selection on this canvas.
  if (normalized !== "2d" && normalized !== "webgl" && normalized !== "webgl2") return null;
  const existing = current();
  if (existing && existing !== normalized) return null;
  // Attribute getters can reenter getContext while a native surface opens.
  if (!existing) setKind("creating");
  let created;
  try {
    created = normalized === "webgl2" ? webgl2(attributes) : normalized === "webgl" ? webgl(attributes) : context2d();
    return created || null;
  } finally {
    if (!existing) setKind(created ? normalized : null);
  }
}
// Keep the original 2D reader private. Neither a copied canvas id nor a
// replacement getContext/getImageData can grant access to another surface.
const __container_offscreen_readers = (function() {
  const readers = new WeakMap();
  return { get: readers.get.bind(readers), set: readers.set.bind(readers) };
})();
function __container_offscreen_image_bytes(source) {
  const read = __container_offscreen_readers.get(source);
  return read ? read() : undefined;
}
function __container_create_offscreen_canvas(options) {
  const name = "wx.createOffscreenCanvas";
  if (__container_capability(name) === "unsupported") throw __container_error(name, "unsupported");
  const source = __container_options(options);
  const type = source.type == null ? "2d" : String(source.type);
  if (type !== "2d") {
    const error = { errMsg: name + ":fail type must be 2d", code: "ERR_INVALID_REQUEST", api: name };
    __container_errors.push(error);
    throw error;
  }
  const width = source.width == null ? 300 : Number(source.width);
  const height = source.height == null ? 150 : Number(source.height);
  if (!isFinite(width) || !isFinite(height) || width < 0 || height < 0 || width > 16384 || height > 16384) {
    const error = { errMsg: name + ":fail width and height must be finite values in [0, 16384]", code: "ERR_INVALID_REQUEST", api: name };
    __container_errors.push(error);
    throw error;
  }
  const canvasId = "__offscreen_" + (++globalThis.__container_offscreen_canvas_id);
  const state = { canvasId: canvasId, width: Math.floor(width), height: Math.floor(height) };
  let context = null;
  let contextKind = null;
  let webgl = null;
  let readPixels = null;
  function context2d() {
    if (!context) {
      context = __container_canvas_context_impl(canvasId, state, null, null, null, function(reader) {readPixels = reader;});
    }
    return context;
  }
  const canvas = {
    __containerCanvasId: canvasId,
    get width() { return state.width; },
    set width(value) {
      const number = Number(value);
      if (!isFinite(number) || number < 0 || number > 16384) throw { errMsg: name + ":fail invalid width", code: "ERR_INVALID_REQUEST", api: name };
      if (context) context.__containerResizeGameCanvas();
      state.width = Math.floor(number);
    },
    get height() { return state.height; },
    set height(value) {
      const number = Number(value);
      if (!isFinite(number) || number < 0 || number > 16384) throw { errMsg: name + ":fail invalid height", code: "ERR_INVALID_REQUEST", api: name };
      if (context) context.__containerResizeGameCanvas();
      state.height = Math.floor(number);
    },
    getContext: function(kind, attributes) {
      return __container_canvas_context_for(canvas, kind, attributes, function() {
        const value = context2d();
        if (!value.canvas) value.canvas = canvas;
        return value;
      }, function(attribs) { return webgl || (webgl = __container_create_webgl_context(canvas, null, false, attribs)); }, function(attribs) {
        return webgl || (webgl = __container_create_webgl2_context(canvas, attribs));
      }, function() { return contextKind; }, function(next) { contextKind = next; });
    },
    toDataURL: function() {
      const error = { errMsg: name + ":fail toDataURL requires a host snapshot provider", code: "ERR_UNSUPPORTED_CAPABILITY", api: name };
      __container_errors.push(error);
      return Promise.reject(error);
    }
  };
  __container_offscreen_readers.set(canvas, function() {
    const w = state.width;
    const h = state.height;
    if (contextKind !== "2d" || !w || !h || w > 2048 || h > 2048) return null;
    const bytes = readPixels(w,h);
    return bytes ? { width: w, height: h, bytes, id: 0 } : null;
  });
  return canvas;
}
// GL readback starts at the lower left. Flip once during replay, not in
// readPixels, and split the surface into at most 4 MiB per decoded bitmap.
function __container_gl_frame(canvasId, width, height, buffer, premultiplied, nativeEncode) {
  if (width < 1 || width > 2048 || height < 1 || height > 2048 || buffer.byteLength !== width * height * 4) {
    throw new RangeError("invalid WebGL bitmap dimensions");
  }
  const kind = canvasId === "game" ? "frameBitmap" : "bitmap";
  const commands = [
    { op: "setTransform", args: [1, 0, 0, -1, 0, height] },
    { op: "setImageSmoothing", args: [false] }
  ];
  const bitmaps = [];
  const {floor, min, round, append} = __container_canvas_intrinsics;
  const rows = floor(1024 * 1024 / width);
  for (let y = 0; y < height; y += rows) {
    const count = min(rows, height - y);
    const id = bitmaps.length + 1;
    const offset = y * width * 4, length = count * width * 4;
    append(commands, { op: "drawImage", args: [kind, id, 0, 0, width, count, 0, y, width, count] });
    if (nativeEncode) {
      const rgba = nativeEncode(buffer, premultiplied, offset, length);
      append(bitmaps, { id, width, height: count, rgba });
      continue;
    }
    let bytes = buffer.subarray(offset, offset + length);
    // Replay expects straight RGBA. Copy only strips requiring conversion.
    if (premultiplied) {
      let copied = false;
      for (let i = 0; i < length; i += 4) {
        const a = bytes[i + 3];
        if (!a || a === 255) continue;
        if (!copied) { bytes = bytes.slice(); copied = true; }
        for (let j = i; j < i + 3; j++) bytes[j] = min(255, round(bytes[j] * 255 / a));
      }
    }
    append(bitmaps, { id, width, height: count, rgba: encodeBase64(bytes) });
  }
  return { canvasId, width, height, reserve: false, commands, bitmaps };
}
function __container_create_game_canvas(width, height) {
  const name = "wx.createCanvas";
  if (__container_capability(name) === "unsupported") throw __container_error(name, "unsupported");
  const dimension = function(value, fallback) {
    const number = Number(value);
    return isFinite(number) && number > 0 && number <= 16384 ? Math.floor(number) : fallback;
  };
  const resizeDimension = function(value, axis) {
    const number = Number(value);
    if (!isFinite(number) || number < 0 || number > 16384) {
      throw { errMsg: name + ":fail invalid " + axis, code: "ERR_INVALID_REQUEST", api: name };
    }
    return Math.floor(number);
  };
  const size = {
    width: dimension(width, 300),
    height: dimension(height, 150)
  };
  const canvasId = "game";
  const presentation = {
    __proto__: null, id: canvasId, context: canvasId, layer: false, size,
    submit(frame) { return __container_api_call("wx.canvas.draw", frame); }
  };
  let context = null;
  let contextKind = null;
  let webgl = null;
  function context2d() {
    if (!context) {
      context = __container_canvas_context_impl(canvasId, size, null);
    }
    return context;
  }
  // WeChat's web adapter extends the Canvas instance's prototype chain. Give
  // it an instance-owned mutable layer instead of Object.prototype.
  const canvasPrototype = __container_canvas_intrinsics.create(Object.prototype);
  const canvas = __container_canvas_intrinsics.create(canvasPrototype);
  __container_canvas_intrinsics.define(canvas, "__containerCanvasId", { value: canvasId });
  __container_canvas_intrinsics.defineProperties(canvas, {
    __containerFlushGameFrame: {
      value: function(force) {
        // Do not claim 2D before a game's first animation callback chooses GL.
        if (context) context.__containerFlushGameFrame(force);
        else if (webgl) presentation.flush(force);
      }
    },
    width: {
      get: function() { return size.width; },
      set: function(value) {
        const width = resizeDimension(value, "width");
        if (context) context.__containerResizeGameCanvas();
        else if (webgl) webgl.__containerResizeGameCanvas();
        size.width = width;
      }
    },
    height: {
      get: function() { return size.height; },
      set: function(value) {
        const height = resizeDimension(value, "height");
        if (context) context.__containerResizeGameCanvas();
        else if (webgl) webgl.__containerResizeGameCanvas();
        size.height = height;
      }
    },
    getContext: {
      value: function(kind, attributes) {
        // A screen canvas exposes context.canvas so renderers can read its
        // bitmap size while applying transforms. The first context kind wins;
        // a later request for the other kind returns null, matching HTML.
        return __container_canvas_context_for(canvas, kind, attributes, function() {
          const value = context2d();
          if (!value.canvas) value.canvas = canvas;
          return value;
        }, function(attribs) {
          return webgl || (webgl = __container_create_webgl_context(canvas, presentation, false, attribs));
        }, function(attribs) {
          return webgl || (webgl = __container_create_webgl2_context(canvas, attribs, presentation));
        }, function() { return contextKind; }, function(next) { contextKind = next; });
      },
      enumerable: true
    },
    toDataURL: {
      value: function() {
        const error = { errMsg: name + ":fail toDataURL requires a host snapshot provider", code: "ERR_UNSUPPORTED_CAPABILITY", api: name };
        __container_errors.push(error);
        return Promise.reject(error);
      },
      enumerable: true
    }
  });
  return canvas;
}
