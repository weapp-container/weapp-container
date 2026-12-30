// Software rasterizer for a GLSL ES 1.00 subset. It compiles, links, and
// paints triangles into the WebGL drawing buffer. It is not a GPU, not
// WebGL feature parity, and it does not execute arbitrary Unity or
// Creator 3 shaders.
//
// Accepted shaders are straight-line: attribute / uniform / varying
// declarations, const initializers, swizzles, vec, mat2 and mat4 constructors,
// + - * /, scalar comparisons, ?:, texture2D(sampler, vec2), sin, cos, dot, length,
// normalize, abs, floor, fract, min, max, clamp, mix, and step.
// #ifdef / #ifndef / #if / #else / #endif and object-like #define are
// expanded. if, loops, discard, arrays, and function-like macros fail
// compilation with a log. Points, lines, and mipmap filtering are not
// executed. Depth and stencil run only when the draw carries those buffers
// (the WebGL 2 context). Triangles with a vertex at w <= 0 are dropped
// instead of clipped. Texture sampling uses level 0 and the mag filter; a
// mipmap min filter stays incomplete until generateMipmap, and even then
// only level 0 is read.
function __container_webgl_compile_shader(stage, source) {
  const empty = { ok: false, log: "", kind: stage, attributes: [], uniforms: [], varyings: [], statements: [] };
  try {
    if (stage !== "vertex" && stage !== "fragment") return { ok: false, log: "software GLSL subset: unknown shader stage", kind: stage, attributes: [], uniforms: [], varyings: [], statements: [] };
    const prepared = __webgl_preprocess(String(source == null ? "" : source));
    if (prepared.error) return { ok: false, log: prepared.error, kind: stage, attributes: [], uniforms: [], varyings: [], statements: [] };
    return __webgl_parse_shader(stage, prepared.text);
  } catch (error) {
    empty.log = error && error.message ? error.message : "software GLSL subset: compile failed";
    return empty;
  }
}
function __container_webgl_link_shaders(vertex, fragment, bindings) {
  if (!vertex || !vertex.ok || vertex.kind !== "vertex") return { ok: false, log: "vertex shader failed to compile" };
  if (!fragment || !fragment.ok || fragment.kind !== "fragment") return { ok: false, log: "fragment shader failed to compile" };
  const names = Object.create(null);
  function claim(list) {
    for (let i = 0; i < list.length; i += 1) {
      const item = list[i];
      if (names[item.name] && names[item.name] !== item.kind) return "name " + item.name + " is declared as both " + names[item.name] + " and " + item.kind;
      names[item.name] = item.kind;
    }
    return "";
  }
  const clash = claim(vertex.attributes) || claim(vertex.uniforms) || claim(vertex.varyings) || claim(fragment.uniforms) || claim(fragment.varyings);
  if (clash) return { ok: false, log: clash };
  const varyings = [];
  for (let i = 0; i < fragment.varyings.length; i += 1) {
    const varying = fragment.varyings[i];
    let match = null;
    for (let j = 0; j < vertex.varyings.length; j += 1) if (vertex.varyings[j].name === varying.name) match = vertex.varyings[j];
    if (!match) return { ok: false, log: "fragment varying " + varying.name + " is not declared in the vertex shader" };
    if (match.type !== varying.type) return { ok: false, log: "varying " + varying.name + " is " + match.type + " in the vertex shader and " + varying.type + " in the fragment shader" };
    varyings.push({ name: varying.name, type: varying.type });
  }
  const uniforms = [];
  function addUniform(item) {
    for (let i = 0; i < uniforms.length; i += 1) {
      if (uniforms[i].name !== item.name) continue;
      if (uniforms[i].type !== item.type) return false;
      return true;
    }
    uniforms.push({ name: item.name, type: item.type });
    return true;
  }
  for (let i = 0; i < vertex.uniforms.length; i += 1) if (!addUniform(vertex.uniforms[i])) return { ok: false, log: "uniform " + vertex.uniforms[i].name + " type mismatch" };
  for (let i = 0; i < fragment.uniforms.length; i += 1) if (!addUniform(fragment.uniforms[i])) return { ok: false, log: "uniform " + fragment.uniforms[i].name + " type mismatch" };
  const used = Object.create(null);
  const attributes = [];
  for (let i = 0; i < vertex.attributes.length; i += 1) attributes.push({ name: vertex.attributes[i].name, type: vertex.attributes[i].type, location: -1 });
  for (let i = 0; i < attributes.length; i += 1) {
    const binding = bindings && Object.prototype.hasOwnProperty.call(bindings, attributes[i].name) ? bindings[attributes[i].name] : null;
    if (binding == null) continue;
    const loc = binding | 0;
    if (loc < 0 || loc >= 16 || used[loc]) return { ok: false, log: "attribute location " + loc + " is already assigned" };
    attributes[i].location = loc;
    used[loc] = true;
  }
  for (let i = 0; i < attributes.length; i += 1) {
    if (attributes[i].location >= 0) continue;
    let loc = -1;
    for (let slot = 0; slot < 16; slot += 1) if (!used[slot]) { loc = slot; break; }
    if (loc < 0) return { ok: false, log: "too many attributes" };
    attributes[i].location = loc;
    used[loc] = true;
  }
  return {
    ok: true,
    log: "",
    attributes: attributes,
    uniforms: uniforms,
    varyings: varyings,
    vertexVaryings: vertex.varyings,
    vertexStatements: vertex.statements,
    fragmentStatements: fragment.statements
  };
}
function __container_webgl_draw(draw) {
  if (draw.framebufferBound) return 1286;
  const mode = draw.mode;
  if (mode !== 4 && mode !== 5 && mode !== 6) return mode === 0 || mode === 1 || mode === 2 || mode === 3 ? 1282 : 1280;
  if (!draw.linked) return 1282;
  if ((draw.count | 0) === 0) return 0;
  for (let i = 0; i < draw.attribs.length; i += 1) {
    const attrib = draw.attribs[i];
    if (attrib && attrib.enabled && !attrib.data) return 1282;
  }
  const plan = __webgl_plan(draw.linked);
  const { vertices, attributes, stride, outputs } = plan;
  const count = draw.count;
  // Reject incomplete buffers before painting even a prefix of the draw.
  let highest = draw.first + count - 1;
  if (draw.indices) {
    if (__webgl_read_index(draw.indices, count - 1) < 0) return 1282;
    highest = 0;
    for (let i = 0; i < count; i++) highest = Math.max(highest, __webgl_read_index(draw.indices, i));
  }
  for (const slot of attributes) {
    const attrib = draw.attribs[slot.location];
    if (!attrib || !attrib.enabled) {
      for (let c = 0; c < slot.data.length; c++) slot.data[c] = attrib ? attrib.value[c] : (c === 3 ? 1 : 0);
      continue;
    }
    const index = attrib.divisor ? Math.floor(draw.instanceId / attrib.divisor) : highest;
    if (!__webgl_read_attrib_into(attrib, index, slot.data)) return 1282;
  }
  for (const {name, type, data} of plan.uniforms) {
    const slot = draw.uniforms && draw.uniforms[name];
    if (type === 'sampler2D') data[0] = slot ? slot.unit | 0 : 0;
    else for (let i = 0; i < data.length; i++) {
      data[i] = slot && slot.data && i < slot.data.length ? slot.data[i] : (type === 'mat4' && i % 5 === 0 ? 1 : 0);
    }
  }
  draw.complete = draw.textures.map(__webgl_texture_complete);
  for (let i = 0; i < count; i++) {
    const index = draw.indices ? __webgl_read_index(draw.indices, i) : draw.first + i;
    for (let j = 0; j < attributes.length; j++) {
      const slot = attributes[j], attrib = draw.attribs[slot.location];
      if (attrib && attrib.enabled && !attrib.divisor) __webgl_read_attrib_into(attrib, index, slot.data);
    }
    plan.runVertex(draw);
    const slot = mode === 6 && i ? 2 - (i % 2) : i % 3;
    let pos = slot * stride;
    for (let j = 0; j < outputs.length; j++) {
      const values = outputs[j];
      for (let c = 0; c < values.length; c++) vertices[pos++] = values[c];
    }
    if (i < 2 || (mode === 4 && slot !== 2)) continue;
    const first = mode === 6 ? 0 : (i + 1) % 3;
    const second = mode === 6 ? 3 - slot : (i + 2) % 3;
    const flip = mode === 5 && (i & 1);
    __webgl_raster_triangle(draw, plan, (flip ? second : first) * stride, (flip ? first : second) * stride, slot * stride);
  }
  return 0;
}
function __webgl_fail(message) { throw new Error("software GLSL subset: " + message); }
function __webgl_type_size(type) {
  if (type === "float" || type === "int" || type === "bool") return 1;
  if (type === "vec2") return 2;
  if (type === "vec3") return 3;
  if (type === "vec4") return 4;
  if (type === "mat2") return 4;
  if (type === "mat4") return 16;
  return 0;
}
function __webgl_same_type(left, right) {
  if (left === right) return true;
  return (left === "float" || left === "int") && (right === "float" || right === "int");
}
function __webgl_is_vec(type) { return type === "vec2" || type === "vec3" || type === "vec4"; }
function __webgl_is_scalar(type) { return type === "float" || type === "int"; }
function __webgl_preprocess(source) {
  if (source.length > 262144) return { error: "software GLSL subset: shader source is too large" };
  const stripped = __webgl_strip_comments(source).replace(/\r\n?/g, "\n").replace(/\\\n/g, "");
  const defines = Object.create(null);
  defines.GL_ES = "1";
  const stack = [];
  const out = [];
  const lines = stripped.split("\n");
  function emitting() {
    for (let i = 0; i < stack.length; i += 1) if (!stack[i].take) return false;
    return true;
  }
  for (let lineIndex = 0; lineIndex < lines.length; lineIndex += 1) {
    const raw = lines[lineIndex];
    const trimmed = raw.trim();
    if (trimmed.charAt(0) === "#") {
      const body = trimmed.slice(1).trim();
      const splitAt = body.search(/\s/);
      const directive = splitAt < 0 ? body : body.slice(0, splitAt);
      const rest = splitAt < 0 ? "" : body.slice(splitAt).trim();
      if (directive === "version" || directive === "extension") continue;
      if (directive === "define") {
        if (!emitting()) continue;
        const nameMatch = /^([A-Za-z_][A-Za-z0-9_]*)/.exec(rest);
        if (!nameMatch) return { error: "software GLSL subset: invalid #define" };
        const name = nameMatch[1];
        if (rest.charAt(name.length) === "(") return { error: "software GLSL subset: function-like #define " + name + " is not supported" };
        defines[name] = rest.slice(name.length).trim() || "1";
        continue;
      }
      if (directive === "undef") {
        if (emitting() && rest) delete defines[rest.split(/\s+/)[0]];
        continue;
      }
      if (directive === "ifdef" || directive === "ifndef") {
        const name = rest.split(/\s+/)[0];
        if (!name) return { error: "software GLSL subset: invalid #" + directive };
        const present = Object.prototype.hasOwnProperty.call(defines, name);
        stack.push({ take: directive === "ifdef" ? present : !present, elseUsed: false });
        continue;
      }
      if (directive === "if") {
        const value = __webgl_if_expr(rest, defines);
        if (value.error) return value;
        stack.push({ take: !!value.value, elseUsed: false });
        continue;
      }
      if (directive === "else") {
        if (!stack.length || stack[stack.length - 1].elseUsed) return { error: "software GLSL subset: invalid #else" };
        stack[stack.length - 1].take = !stack[stack.length - 1].take;
        stack[stack.length - 1].elseUsed = true;
        continue;
      }
      if (directive === "endif") {
        if (!stack.length) return { error: "software GLSL subset: #endif without #if" };
        stack.pop();
        continue;
      }
      return { error: "software GLSL subset: unsupported preprocessor directive #" + directive };
    }
    if (emitting()) out.push(__webgl_expand(raw, defines));
  }
  if (stack.length) return { error: "software GLSL subset: unterminated #if" };
  return { text: out.join("\n").replace(/precision\s+(?:lowp|mediump|highp)\s+[A-Za-z_][A-Za-z0-9_]*\s*;/g, " ") };
}
function __webgl_strip_comments(source) {
  let out = "";
  let i = 0;
  while (i < source.length) {
    const a = source.charAt(i);
    const b = source.charAt(i + 1);
    if (a === "/" && b === "/") {
      while (i < source.length && source.charAt(i) !== "\n") i += 1;
      continue;
    }
    if (a === "/" && b === "*") {
      i += 2;
      while (i < source.length && !(source.charAt(i) === "*" && source.charAt(i + 1) === "/")) {
        if (source.charAt(i) === "\n") out += "\n";
        i += 1;
      }
      i += 2;
      continue;
    }
    out += a;
    i += 1;
  }
  return out;
}
function __webgl_expand(text, defines) {
  let current = text;
  for (let pass = 0; pass < 8; pass += 1) {
    let next = "";
    let changed = false;
    for (let i = 0; i < current.length; i += 1) {
      const code = current.charCodeAt(i);
      const ident = (code >= 65 && code <= 90) || (code >= 97 && code <= 122) || code === 95;
      if (!ident) { next += current.charAt(i); continue; }
      let j = i + 1;
      while (j < current.length) {
        const c = current.charCodeAt(j);
        if (!((c >= 65 && c <= 90) || (c >= 97 && c <= 122) || (c >= 48 && c <= 57) || c === 95)) break;
        j += 1;
      }
      const word = current.slice(i, j);
      if (Object.prototype.hasOwnProperty.call(defines, word)) { next += defines[word]; changed = true; }
      else next += word;
      i = j - 1;
    }
    current = next;
    if (!changed) break;
  }
  return current;
}
function __webgl_if_expr(text, defines) {
  const tokens = __webgl_tokenize(text);
  let pos = 0;
  function parseOr() {
    let left = parseAnd();
    while (tokens[pos] && tokens[pos].v === "||") { pos += 1; left = left || parseAnd(); }
    return left;
  }
  function parseAnd() {
    let left = parseUnary();
    while (tokens[pos] && tokens[pos].v === "&&") { pos += 1; left = left && parseUnary(); }
    return left;
  }
  function parseUnary() {
    if (tokens[pos] && tokens[pos].v === "!") { pos += 1; return !parseUnary(); }
    return parsePrimary();
  }
  function parsePrimary() {
    const tok = tokens[pos++];
    if (!tok || tok.t === "eof") throw new Error("empty");
    if (tok.t === "num") return tok.v !== 0;
    if (tok.v === "(") {
      const value = parseOr();
      if (!tokens[pos] || tokens[pos].v !== ")") throw new Error("paren");
      pos += 1;
      return value;
    }
    if (tok.t === "id" && tok.v === "defined") {
      let name = "";
      if (tokens[pos] && tokens[pos].v === "(") {
        pos += 1;
        if (tokens[pos] && tokens[pos].t === "id") name = tokens[pos++].v;
        if (!tokens[pos] || tokens[pos].v !== ")") throw new Error("defined");
        pos += 1;
      } else if (tokens[pos] && tokens[pos].t === "id") name = tokens[pos++].v;
      else throw new Error("defined");
      return Object.prototype.hasOwnProperty.call(defines, name);
    }
    if (tok.t === "id") {
      if (!Object.prototype.hasOwnProperty.call(defines, tok.v)) return false;
      const expanded = __webgl_expand(defines[tok.v], defines).trim();
      const n = Number(expanded);
      return expanded !== "" && n !== 0 && !Number.isNaN(n);
    }
    throw new Error("token");
  }
  try {
    const value = !!parseOr();
    if (tokens[pos] && tokens[pos].t !== "eof") return { error: "software GLSL subset: unsupported #if expression" };
    return { value: value };
  } catch (_) {
    return { error: "software GLSL subset: unsupported #if expression" };
  }
}
function __webgl_tokenize(text) {
  const tokens = [];
  let i = 0;
  while (i < text.length) {
    const c = text.charAt(i);
    if (c === " " || c === "\n" || c === "\t" || c === "\r" || c === "\f") { i += 1; continue; }
    const code = text.charCodeAt(i);
    if ((code >= 65 && code <= 90) || (code >= 97 && code <= 122) || c === "_") {
      let j = i + 1;
      while (j < text.length) {
        const n = text.charCodeAt(j);
        if (!((n >= 65 && n <= 90) || (n >= 97 && n <= 122) || (n >= 48 && n <= 57) || text.charAt(j) === "_")) break;
        j += 1;
      }
      tokens.push({ t: "id", v: text.slice(i, j) });
      i = j;
      continue;
    }
    if ((c >= "0" && c <= "9") || (c === "." && text.charAt(i + 1) >= "0" && text.charAt(i + 1) <= "9")) {
      let j = i;
      if (text.charAt(j) === ".") j += 1;
      while (text.charAt(j) >= "0" && text.charAt(j) <= "9") j += 1;
      if (text.charAt(j) === ".") {
        j += 1;
        while (text.charAt(j) >= "0" && text.charAt(j) <= "9") j += 1;
      }
      if (text.charAt(j) === "e" || text.charAt(j) === "E") {
        const mark = j;
        j += 1;
        if (text.charAt(j) === "+" || text.charAt(j) === "-") j += 1;
        const digit = j;
        while (text.charAt(j) >= "0" && text.charAt(j) <= "9") j += 1;
        if (j === digit) j = mark;
      }
      const value = Number(text.slice(i, j));
      if (!isFinite(value)) __webgl_fail("invalid number");
      tokens.push({ t: "num", v: value });
      i = j;
      continue;
    }
    const two = text.slice(i, i + 2);
    if (two === "==" || two === "!=" || two === "<=" || two === ">=" || two === "&&" || two === "||" || two === "++" || two === "--" || two === "+=" || two === "-=" || two === "*=" || two === "/=") {
      tokens.push({ t: "sym", v: two });
      i += 2;
      continue;
    }
    tokens.push({ t: "sym", v: c });
    i += 1;
  }
  tokens.push({ t: "eof", v: "" });
  return tokens;
}
function __webgl_parse_shader(stage, text) {
  const tokens = __webgl_tokenize(text);
  if (tokens.length > 20000) __webgl_fail("shader is too large");
  let pos = 0;
  const attributes = [];
  const uniforms = [];
  const varyings = [];
  const symbols = Object.create(null);
  const prelude = [];
  let wrotePosition = false;
  let wroteFrag = false;
  function peek() { return tokens[pos]; }
  function next() { return tokens[pos++]; }
  function accept(value) {
    if (tokens[pos] && tokens[pos].v === value) { pos += 1; return true; }
    return false;
  }
  function expect(value) {
    if (!accept(value)) __webgl_fail("expected '" + value + "' near '" + (tokens[pos] ? tokens[pos].v : "eof") + "'");
  }
  function isType(name) {
    return __webgl_is_scalar(name) || __webgl_is_vec(name) || name === "mat2" || name === "mat4" || name === "sampler2D";
  }
  function declare(name, type, kind) {
    if (!name || tokens[pos - 1].t !== "id") __webgl_fail("expected a name");
    if (name.indexOf("gl_") === 0) __webgl_fail("cannot declare " + name);
    if (symbols[name]) __webgl_fail("duplicate declaration " + name);
    if (accept("[")) __webgl_fail("arrays are not supported");
    symbols[name] = { type: type, kind: kind };
  }
  function writable(symbol) {
    if (!symbol) return false;
    if (symbol.kind === "local" || symbol.kind === "builtin") return true;
    return symbol.kind === "varying" && stage === "vertex";
  }
  function builtin(name) {
    if (name === "gl_Position" && stage === "vertex") return { type: "vec4", kind: "builtin" };
    if (name === "gl_PointSize" && stage === "vertex") return { type: "float", kind: "builtin" };
    if (name === "gl_FragColor" && stage === "fragment") return { type: "vec4", kind: "builtin" };
    return null;
  }
  function lookup(name) {
    const symbol = symbols[name] || builtin(name);
    if (!symbol) __webgl_fail("unknown identifier " + name);
    if (symbol.kind === "varying" && stage === "vertex") __webgl_fail("vertex shader cannot read varying " + name);
    return symbol;
  }
  function maskType(mask) { return mask.length === 1 ? "float" : "vec" + mask.length; }
  function swizzleMask(text, size) {
    if (!text || text.length < 1 || text.length > 4) __webgl_fail("invalid swizzle");
    const sets = ["xyzw", "rgba", "stpq"];
    let set = -1;
    const mask = [];
    for (let i = 0; i < text.length; i += 1) {
      const ch = text.charAt(i);
      let found = -1;
      for (let s = 0; s < sets.length; s += 1) {
        const idx = sets[s].indexOf(ch);
        if (idx < 0) continue;
        found = s;
        if (set < 0) set = s;
        if (set !== s) __webgl_fail("mixed swizzle");
        if (idx >= size) __webgl_fail("swizzle exceeds " + size + " components");
        mask.push(idx);
        break;
      }
      if (found < 0) __webgl_fail("invalid swizzle");
    }
    return mask;
  }
  function componentCount(args) {
    let count = 0;
    for (let i = 0; i < args.length; i += 1) {
      const type = args[i].t;
      if (__webgl_is_scalar(type)) count += 1;
      else if (__webgl_is_vec(type)) count += __webgl_type_size(type);
      else __webgl_fail("cannot construct from " + type);
    }
    return count;
  }
  function ctorType(name, args) {
    if (name === "float" || name === "int") {
      if (args.length === 1 && __webgl_is_scalar(args[0].t)) return "float";
      __webgl_fail("invalid " + name + " constructor");
    }
    if (name === "mat4") {
      if (args.length === 1 && __webgl_is_scalar(args[0].t)) return "mat4";
      if (componentCount(args) !== 16) __webgl_fail("mat4 constructor needs 1 or 16 components");
      return "mat4";
    }
    const need = __webgl_type_size(name);
    if (args.length === 1 && __webgl_is_scalar(args[0].t)) return name;
    if (componentCount(args) !== need) __webgl_fail(name + " constructor component count");
    return name;
  }
  function callType(name, args) {
    const types = [];
    for (let i = 0; i < args.length; i += 1) types.push(args[i].t);
    if (name === "texture2D") {
      if (stage === "vertex") __webgl_fail("vertex texture fetches are not supported");
      if (args.length !== 2 || args[0].k !== "var" || args[0].t !== "sampler2D" || args[1].t !== "vec2") __webgl_fail("texture2D(sampler2D, vec2) is the supported form");
      return "vec4";
    }
    if (name === "dot") {
      if (args.length === 2 && __webgl_is_vec(types[0]) && types[0] === types[1]) return "float";
      __webgl_fail("invalid dot");
    }
    if (name === "length" || name === "normalize") {
      if (args.length === 1 && __webgl_is_vec(types[0])) return name === "length" ? "float" : types[0];
      __webgl_fail("invalid " + name);
    }
    if (name === "abs" || name === "floor" || name === "fract" || name === "sin" || name === "cos") {
      if (args.length === 1 && (__webgl_is_scalar(types[0]) || __webgl_is_vec(types[0]))) return __webgl_is_scalar(types[0]) ? "float" : types[0];
      __webgl_fail("invalid " + name);
    }
    if (name === "min" || name === "max") {
      if (args.length === 2 && __webgl_is_scalar(types[0]) && __webgl_is_scalar(types[1])) return "float";
      if (args.length === 2 && __webgl_is_vec(types[0]) && (types[0] === types[1] || __webgl_is_scalar(types[1]))) return types[0];
      __webgl_fail("invalid " + name);
    }
    if (name === "step") {
      if (args.length === 2 && __webgl_is_scalar(types[0]) && __webgl_is_scalar(types[1])) return "float";
      if (args.length === 2 && __webgl_is_vec(types[1]) && (types[0] === types[1] || __webgl_is_scalar(types[0]))) return types[1];
      __webgl_fail("invalid step");
    }
    if (name === "clamp") {
      if (args.length === 3 && __webgl_is_scalar(types[0]) && __webgl_is_scalar(types[1]) && __webgl_is_scalar(types[2])) return "float";
      if (args.length === 3 && __webgl_is_vec(types[0]) && ((types[1] === types[0] && types[2] === types[0]) || (__webgl_is_scalar(types[1]) && __webgl_is_scalar(types[2])))) return types[0];
      __webgl_fail("invalid clamp");
    }
    if (name === "mix") {
      if (args.length === 3 && __webgl_is_scalar(types[0]) && __webgl_is_scalar(types[1]) && __webgl_is_scalar(types[2])) return "float";
      if (args.length === 3 && __webgl_is_vec(types[0]) && types[0] === types[1] && (__webgl_is_scalar(types[2]) || types[2] === types[0])) return types[0];
      __webgl_fail("invalid mix");
    }
    return null;
  }
  function maybeSwizzle(node) {
    if (!accept(".")) return node;
    if (!__webgl_is_vec(node.t) && !__webgl_is_scalar(node.t)) __webgl_fail("cannot swizzle " + node.t);
    const text = peek() && peek().t === "id" ? next().v : "";
    const mask = swizzleMask(text, __webgl_type_size(node.t));
    return { k: "swiz", x: node, mask: mask, t: maskType(mask) };
  }
  function parsePrimary() {
    const tok = peek();
    if (!tok || tok.t === "eof") __webgl_fail("expected an expression");
    if (tok.t === "num") { next(); return { k: "num", v: tok.v, t: "float" }; }
    if (accept("(")) {
      const expr = parseExpr();
      expect(")");
      return maybeSwizzle(expr);
    }
    if (tok.t !== "id") __webgl_fail("unexpected token '" + tok.v + "'");
    const name = next().v;
    if (accept("(")) {
      const args = [];
      if (!accept(")")) {
        args.push(parseExpr());
        while (accept(",")) args.push(parseExpr());
        expect(")");
      }
      if (isType(name) && name !== "sampler2D") {
        return maybeSwizzle({ k: "ctor", typeName: name, args: args, t: ctorType(name, args) });
      }
      const type = callType(name, args);
      if (!type) __webgl_fail("function " + name + " is not in the software GLSL subset");
      return maybeSwizzle({ k: "call", name: name, args: args, t: type });
    }
    const symbol = lookup(name);
    return maybeSwizzle({ k: "var", name: name, t: symbol.type });
  }
  function parseUnary() {
    if (accept("+")) return parseUnary();
    if (accept("-")) {
      const expr = parseUnary();
      if (!__webgl_is_vec(expr.t) && !__webgl_is_scalar(expr.t)) __webgl_fail("cannot negate " + expr.t);
      return { k: "un", op: "-", x: expr, t: __webgl_is_scalar(expr.t) ? "float" : expr.t };
    }
    if (accept("!")) __webgl_fail("boolean operators are not supported");
    return parsePrimary();
  }
  function parseMul() {
    let left = parseUnary();
    while (peek() && (peek().v === "*" || peek().v === "/")) {
      const op = next().v;
      const right = parseUnary();
      left = { k: "bin", op: op, l: left, r: right, t: __webgl_bin_type(op, left.t, right.t) };
    }
    return left;
  }
  function parseAdd() {
    let left = parseMul();
    while (peek() && (peek().v === "+" || peek().v === "-")) {
      const op = next().v;
      const right = parseMul();
      left = { k: "bin", op: op, l: left, r: right, t: __webgl_bin_type(op, left.t, right.t) };
    }
    return left;
  }
  function parseExpr() {
    let condition = parseAdd();
    const op = peek().v;
    if (op === "<" || op === ">" || op === "<=" || op === ">=" || op === "==" || op === "!=") {
      next();
      const right = parseAdd();
      if (!__webgl_is_scalar(condition.t) || !__webgl_is_scalar(right.t)) __webgl_fail("comparison requires scalars");
      condition = { k: "compare", op: op, l: condition, r: right, t: "bool" };
    }
    if (!accept("?")) return condition;
    if (condition.t !== "bool") __webgl_fail("conditional requires a boolean");
    const yes = parseExpr();
    expect(":");
    const no = parseExpr();
    if (yes.t !== no.t || yes.t === "sampler2D") __webgl_fail("invalid conditional operands");
    return { k: "select", condition: condition, yes: yes, no: no, t: yes.t };
  }
  function parseInitializer(type) {
    const expr = parseExpr();
    if (!__webgl_same_type(type, expr.t)) __webgl_fail("cannot assign " + expr.t + " to " + type);
    return expr;
  }
  function parseStatements() {
    const list = [];
    while (!accept("}")) {
      if (!peek() || peek().t === "eof") __webgl_fail("unterminated main");
      if (accept(";")) continue;
      const word = peek().v;
      if (word === "if" || word === "for" || word === "while" || word === "do" || word === "discard" || word === "return" || word === "switch" || word === "struct" || word === "layout") {
        __webgl_fail(word + " is not supported");
      }
      const isConst = accept("const");
      if (peek().v === "lowp" || peek().v === "mediump" || peek().v === "highp") next();
      if (peek().t === "id" && isType(peek().v)) {
        const type = next().v;
        if (type === "sampler2D") __webgl_fail("local samplers are not supported");
        do {
          const name = next().v;
          declare(name, type, isConst ? "const" : "local");
          let init = null;
          if (accept("=")) init = parseInitializer(type);
          else if (isConst) __webgl_fail(name + " requires an initializer");
          list.push({ k: "decl", name: name, type: type, init: init });
        } while (accept(","));
        expect(";");
        continue;
      }
      if (!peek() || peek().t !== "id") __webgl_fail("expected a statement");
      const name = next().v;
      if (accept("(")) __webgl_fail("function calls cannot be statements");
      let mask = null;
      const symbol = symbols[name] || builtin(name);
      if (!symbol) __webgl_fail("unknown identifier " + name);
      if (accept(".")) {
        const text = peek() && peek().t === "id" ? next().v : "";
        if (!__webgl_is_vec(symbol.type)) __webgl_fail("cannot swizzle " + symbol.type);
        mask = swizzleMask(text, __webgl_type_size(symbol.type));
      }
      if (peek() && (peek().v === "+=" || peek().v === "-=" || peek().v === "*=" || peek().v === "/=" || peek().v === "++" || peek().v === "--")) {
        __webgl_fail(peek().v + " is not supported");
      }
      expect("=");
      const expr = parseExpr();
      expect(";");
      if (!writable(symbol)) __webgl_fail("cannot assign to " + name);
      const target = mask ? maskType(mask) : symbol.type;
      if (!__webgl_same_type(target, expr.t)) __webgl_fail("cannot assign " + expr.t + " to " + target);
      if (name === "gl_Position") wrotePosition = true;
      if (name === "gl_FragColor") wroteFrag = true;
      list.push({ k: "store", name: name, mask: mask, expr: expr });
    }
    return list;
  }
  while (peek() && peek().t !== "eof") {
    if (peek().v === "void") {
      expect("void");
      expect("main");
      expect("(");
      expect(")");
      expect("{");
      const body = prelude.concat(parseStatements());
      if (peek() && peek().t !== "eof") __webgl_fail("tokens after main");
      if (stage === "vertex" && !wrotePosition) __webgl_fail("vertex shader must write gl_Position");
      if (stage === "fragment" && !wroteFrag) __webgl_fail("fragment shader must write gl_FragColor");
      return { ok: true, log: "", kind: stage, attributes: attributes, uniforms: uniforms, varyings: varyings, statements: body };
    }
    if (accept("invariant")) continue;
    const isConst = accept("const");
    let storage = null;
    if (!isConst && (peek().v === "attribute" || peek().v === "uniform" || peek().v === "varying")) storage = next().v;
    if (peek().v === "lowp" || peek().v === "mediump" || peek().v === "highp") next();
    if (!peek() || !isType(peek().v)) __webgl_fail("unsupported declaration '" + (peek() ? peek().v : "eof") + "'");
    const type = next().v;
    if (storage === "attribute" && stage !== "vertex") __webgl_fail("attributes belong in the vertex shader");
    if (storage && (type === "mat2" || (storage !== "uniform" && (type === "sampler2D" || type === "mat4")))) {
      __webgl_fail("unsupported " + storage + " type " + type);
    }
    const target = storage === "attribute" ? attributes : storage === "uniform" ? uniforms : varyings;
    do {
      const name = next().v;
      declare(name, type, storage || (isConst ? "const" : "local"));
      if (storage) target.push({ name: name, type: type, kind: storage });
      else {
        if (!accept("=")) __webgl_fail(name + " requires an initializer");
        prelude.push({ k: "decl", name: name, type: type, init: parseInitializer(type) });
      }
    } while (accept(","));
    expect(";");
  }
  __webgl_fail("missing void main");
  return { ok: false, log: "software GLSL subset: missing void main", kind: stage, attributes: [], uniforms: [], varyings: [], statements: [] };
}
function __webgl_bin_type(op, left, right) {
  if (op === "*" && left === "mat2" && right === "vec2") return "vec2";
  if (op === "*" && left === "mat4" && right === "vec4") return "vec4";
  if (op === "*" && left === "mat4" && right === "mat4") return "mat4";
  if (op === "*" && left === "vec4" && right === "mat4") return "vec4";
  if (left === "mat4" || right === "mat4") __webgl_fail("matrices only multiply by mat4 or vec4");
  if (__webgl_is_scalar(left) && __webgl_is_scalar(right)) return "float";
  if (__webgl_is_scalar(left) && __webgl_is_vec(right)) return right;
  if (__webgl_is_vec(left) && (__webgl_is_scalar(right) || left === right)) return left;
  __webgl_fail("cannot apply " + op + " to " + left + " and " + right);
  return "float";
}
// Lower the validated straight-line GLSL subset once per link. Every assignment
// names a fresh result, so swizzles and earlier reads cannot see later writes.
// No shader text is evaluated as JavaScript. A draw only updates input slots.
const __webgl_plans = new WeakMap();
function __webgl_plan(linked) {
  const cached = __webgl_plans.get(linked);
  if (cached) return cached;
  const vertex = Object.create(null), fragment = Object.create(null);
  const uniforms = linked.uniforms.map(({ name, type }) => {
    const data = new Float64Array(type === 'sampler2D' ? 1 : __webgl_type_size(type));
    vertex[name] = fragment[name] = data;
    return { name, type, data };
  });
  const attributes = linked.attributes.map(({ name, type, location }) => {
    const data = new Float64Array(__webgl_type_size(type));
    vertex[name] = data;
    return { location, data };
  });
  vertex.gl_Position = [0, 0, 0, 1];
  vertex.gl_PointSize = [1];
  fragment.gl_FragColor = [0, 0, 0, 0];
  for (const item of linked.vertexVaryings) vertex[item.name] = new Float64Array(__webgl_type_size(item.type));
  const runVertex = __webgl_stage(linked.vertexStatements, vertex);
  const outputs = [vertex.gl_Position];
  let width = 0;
  for (const item of linked.varyings) {
    outputs.push(vertex[item.name]);
    width += __webgl_type_size(item.type);
  }
  const interpolated = new Float64Array(width);
  let offset = 0;
  for (const item of linked.varyings) {
    const end = offset + __webgl_type_size(item.type);
    fragment[item.name] = interpolated.subarray(offset, end);
    offset = end;
  }
  const runFragment = __webgl_stage(linked.fragmentStatements, fragment);
  const plan = {
    uniforms, attributes, runVertex, outputs, interpolated, runFragment,
    color: fragment.gl_FragColor, stride: 4 + width,
    // Triangle list, strip and fan all need at most three resident vertices.
    vertices: new Float64Array(3 * (4 + width)), depth: [{}, {}, {}],
  };
  __webgl_plans.set(linked, plan);
  return plan;
}

function __webgl_stage(statements, variables) {
  const ops = [];
  // Lower both arms once but execute only the selected instructions per invocation.
  function branch(expr) {
    const start = ops.length;
    const value = expression(expr);
    const body = ops.splice(start);
    return draw => {
      for (let i = 0; i < body.length; i++) body[i](draw);
      return value;
    };
  }
  function expression(expr) {
    if (expr.k === 'num') return [expr.v];
    if (expr.k === 'var') return variables[expr.name] || new Float64Array(__webgl_type_size(expr.t));
    const out = new Float64Array(__webgl_type_size(expr.t));
    if (expr.k === 'select') {
      const condition = expression(expr.condition), yes = branch(expr.yes), no = branch(expr.no);
      ops.push(draw => out.set(condition[0] ? yes(draw) : no(draw)));
    } else if (expr.k === 'swiz') {
      const src = expression(expr.x), mask = expr.mask;
      ops.push(() => { for (let i = 0; i < mask.length; i++) out[i] = src[mask[i]]; });
    } else if (expr.k === 'un') {
      const src = expression(expr.x);
      ops.push(() => { for (let i = 0; i < out.length; i++) out[i] = -src[i]; });
    } else if (expr.k === 'ctor') {
      const args = expr.args.map(expression);
      if (args.length === 1 && args[0].length === 1) {
        const scalar = args[0], step = expr.t === 'mat4' ? 5 : expr.t === 'mat2' ? 3 : 1;
        ops.push(() => { for (let i = 0; i < out.length; i += step) out[i] = scalar[0]; });
      } else {
        ops.push(() => {
          let at = 0;
          for (let i = 0; i < args.length; i++) {
            const src = args[i];
            for (let j = 0; j < src.length; j++) out[at++] = src[j];
          }
        });
      }
    } else if (expr.k === 'call') {
      const [a, b, c] = expr.args.map(expression);
      const fn = expr.name;
      if (fn === 'texture2D') {
        ops.push(draw => __webgl_sample_into(draw.textures, draw.complete, a[0], b[0], b[1], out));
      } else if (fn === 'dot' || fn === 'length' || fn === 'normalize') {
        const rhs = b || a;
        ops.push(() => {
          let dot = 0;
          for (let i = 0; i < a.length; i++) dot += a[i] * rhs[i];
          if (fn === 'dot') out[0] = dot;
          else {
            const length = Math.sqrt(dot);
            if (fn === 'length') out[0] = length;
            else for (let i = 0; i < out.length; i++) out[i] = length ? a[i] / length : 0;
          }
        });
      } else ops.push(__webgl_vector_op(fn, out, a, b, c));
    } else {
      const a = expression(expr.l), b = expression(expr.r);
      if (expr.l.t === 'mat2' || expr.l.t === 'mat4' || expr.r.t === 'mat4') {
        const size = expr.l.t === 'mat2' ? 2 : 4;
        const rows = expr.l.t === 'vec4' ? 1 : size, columns = expr.r.t === 'mat4' ? size : 1;
        ops.push(() => {
          for (let col = 0; col < columns; col++) {
            for (let row = 0; row < rows; row++) {
              let sum = 0;
              for (let k = 0; k < size; k++) sum += a[k * rows + row] * b[col * size + k];
              out[col * rows + row] = sum;
            }
          }
        });
      } else ops.push(__webgl_vector_op(expr.op, out, a, b));
    }
    return out;
  }
  for (const stmt of statements) {
    const src = stmt.k === 'decl' ? stmt.init : stmt.expr;
    const result = src ? expression(src) : new Float64Array(__webgl_type_size(stmt.type));
    if (!stmt.mask) variables[stmt.name] = result;
    else {
      const old = variables[stmt.name], out = new Float64Array(old.length), mask = stmt.mask;
      ops.push(() => {
        for (let i = 0; i < out.length; i++) out[i] = old[i];
        for (let i = 0; i < mask.length; i++) out[mask[i]] = result[i];
      });
      variables[stmt.name] = out;
    }
  }
  return draw => { for (let i = 0; i < ops.length; i++) ops[i](draw); };
}

function __webgl_vector_op(op, out, a, b, c) {
  const ai = a.length === 1 ? 0 : 1, bi = !b || b.length === 1 ? 0 : 1, ci = !c || c.length === 1 ? 0 : 1;
  return () => {
    for (let i = 0; i < out.length; i++) {
      const x = a[i * ai], y = b && b[i * bi], z = c && c[i * ci];
      switch (op) {
        case '+': out[i] = x + y; break;
        case '-': out[i] = x - y; break;
        case '*': out[i] = x * y; break;
        case '/': out[i] = y === 0 ? 0 : x / y; break;
        case '<': out[i] = x < y; break;
        case '>': out[i] = x > y; break;
        case '<=': out[i] = x <= y; break;
        case '>=': out[i] = x >= y; break;
        case '==': out[i] = x === y; break;
        case '!=': out[i] = x !== y; break;
        case 'sin': out[i] = Math.sin(x); break;
        case 'cos': out[i] = Math.cos(x); break;
        case 'abs': out[i] = Math.abs(x); break;
        case 'floor': out[i] = Math.floor(x); break;
        case 'fract': out[i] = x - Math.floor(x); break;
        case 'min': out[i] = Math.min(x, y); break;
        case 'max': out[i] = Math.max(x, y); break;
        case 'step': out[i] = y < x ? 0 : 1; break;
        case 'clamp': out[i] = Math.min(z, Math.max(y, x)); break;
        case 'mix': out[i] = x * (1 - z) + y * z; break;
        default: __webgl_fail('unknown shader operation');
      }
    }
  };
}
function __webgl_read_attrib_into(attrib, index, out) {
  const type = attrib.type;
  const typeSize = type === 5126 ? 4 : type === 5123 ? 2 : type === 5121 || type === 5120 ? 1 : 0;
  const attribSize = attrib.size;
  if (!typeSize || attribSize < 1 || attribSize > 4) return false;
  const stride = attrib.stride || attribSize * typeSize;
  const base = attrib.offset + index * stride;
  const data = attrib.data;
  if (base < 0 || base + attribSize * typeSize > data.length) return false;
  const normalized = attrib.normalized;
  for (let c = 0; c < out.length; c += 1) {
    if (c >= attribSize) {
      out[c] = c === 3 ? 1 : 0;
      continue;
    }
    const byte = base + c * typeSize;
    let value = 0;
    if (type === 5126) {
      value = __webgl_f32(data, byte);
    } else if (type === 5121) {
      value = data[byte];
    } else if (type === 5120) {
      value = data[byte] > 127 ? data[byte] - 256 : data[byte];
    } else {
      value = data[byte] | (data[byte + 1] << 8);
    }
    if (normalized) {
      if (type === 5121) value /= 255;
      else if (type === 5120) value = Math.max(value / 127, -1);
      else if (type === 5123) value /= 65535;
    }
    out[c] = value;
  }
  return true;
}
function __webgl_f32(bytes, offset) {
  const bits = (bytes[offset] | (bytes[offset + 1] << 8) | (bytes[offset + 2] << 16) | (bytes[offset + 3] << 24)) >>> 0;
  const sign = bits >>> 31;
  const exp = (bits >>> 23) & 255;
  const frac = bits & 8388607;
  if (exp === 255) return frac ? NaN : (sign ? -Infinity : Infinity);
  if (exp === 0) return (sign ? -1 : 1) * Math.pow(2, -149) * frac;
  return (sign ? -1 : 1) * Math.pow(2, exp - 127) * (1 + frac / 8388608);
}
function __webgl_read_index(indices, i) {
  const stride = indices.type === 5125 ? 4 : indices.type === 5123 ? 2 : indices.type === 5121 ? 1 : 0;
  if (!stride || !indices.data) return -1;
  const offset = (indices.offset | 0) + i * stride;
  if (offset < 0 || offset + stride > indices.data.length) return -1;
  if (indices.type === 5121) return indices.data[offset];
  if (indices.type === 5125) return (indices.data[offset] | (indices.data[offset + 1] << 8) | (indices.data[offset + 2] << 16) | (indices.data[offset + 3] << 24)) >>> 0;
  return indices.data[offset] | (indices.data[offset + 1] << 8);
}
function __webgl_raster_triangle(draw, plan, off0, off1, off2) {
  const verts = plan.vertices, vBuf = plan.interpolated, outColor = plan.color;
  const vw0 = verts[off0 + 3], vw1 = verts[off1 + 3], vw2 = verts[off2 + 3];
  if (!(vw0 > 0) || !(vw1 > 0) || !(vw2 > 0)) return;
  const vp = draw.viewport;
  const vp0 = vp[0], vp1 = vp[1], vp2 = vp[2], vp3 = vp[3];
  const x0 = (verts[off0] / vw0 * 0.5 + 0.5) * vp2 + vp0;
  const y0 = (verts[off0 + 1] / vw0 * 0.5 + 0.5) * vp3 + vp1;
  const x1 = (verts[off1] / vw1 * 0.5 + 0.5) * vp2 + vp0;
  const y1 = (verts[off1 + 1] / vw1 * 0.5 + 0.5) * vp3 + vp1;
  const x2 = (verts[off2] / vw2 * 0.5 + 0.5) * vp2 + vp0;
  const y2 = (verts[off2 + 1] / vw2 * 0.5 + 0.5) * vp3 + vp1;

  const dx01 = x1 - x0, dy01 = y1 - y0;
  // Positive area is counter-clockwise in the y-up framebuffer.
  const area = dx01 * (y2 - y0) - dy01 * (x2 - x0);
  if (!(Math.abs(area) > 1e-8)) return;
  const ccw = area > 0;
  const front = draw.frontFace === 2305 ? ccw : !ccw;
  if (draw.cullEnabled) {
    if (draw.cullFace === 1032) return;
    if (draw.cullFace === 1029 && !front) return;
    if (draw.cullFace === 1028 && front) return;
  }

  let minX = Math.floor(Math.min(x0, x1, x2));
  let minY = Math.floor(Math.min(y0, y1, y2));
  let maxX = Math.ceil(Math.max(x0, x1, x2));
  let maxY = Math.ceil(Math.max(y0, y1, y2));
  const width = draw.width;
  const height = draw.height;
  minX = Math.max(minX, vp0, 0);
  minY = Math.max(minY, vp1, 0);
  maxX = Math.min(maxX, vp0 + vp2, width);
  maxY = Math.min(maxY, vp1 + vp3, height);
  if (draw.scissorEnabled) {
    const sc = draw.scissor;
    minX = Math.max(minX, sc[0]);
    minY = Math.max(minY, sc[1]);
    maxX = Math.min(maxX, sc[0] + sc[2]);
    maxY = Math.min(maxY, sc[1] + sc[3]);
  }
  if (maxX <= minX || maxY <= minY) return;

  const dx12 = x2 - x1, dy12 = y2 - y1;
  const dx20 = x0 - x2, dy20 = y0 - y2;
  const invW0 = 1 / vw0, invW1 = 1 / vw1, invW2 = 1 / vw2;
  const hasDepthOrStencil = !!(draw.depthBuffer || draw.stencilBuffer);
  const tv0 = plan.depth[0], tv1 = plan.depth[1], tv2 = plan.depth[2];
  if (hasDepthOrStencil) {
    tv0.z = verts[off0 + 2]; tv0.w = vw0;
    tv1.z = verts[off1 + 2]; tv1.w = vw1;
    tv2.z = verts[off2 + 2]; tv2.w = vw2;
  }

  const varyingFloats = vBuf.length;
  const v0Off = off0 + 4;
  const v1Off = off1 + 4;
  const v2Off = off2 + 4;
  const fragFn = plan.runFragment;
  const framebuffer = draw.framebuffer;
  const blendEnabled = draw.blendEnabled;
  const blendSrcRgb = draw.blendSrcRgb;
  const blendDstRgb = draw.blendDstRgb;
  const blendSrcA = draw.blendSrcA;
  const blendDstA = draw.blendDstA;
  const mask = draw.colorMask;
  const anyColorWrite = mask[0] || mask[1] || mask[2] || mask[3];

  for (let y = minY; y < maxY; y += 1) {
    const py = y + 0.5;
    const row0 = dx12 * (py - y1);
    const row1 = dx20 * (py - y2);
    const row2 = dx01 * (py - y0);
    const rowOffset = y * width;
    for (let x = minX; x < maxX; x += 1) {
      const px = x + 0.5;
      const b0 = (row0 - dy12 * (px - x1)) / area;
      if (b0 < -1e-5) continue;
      const b1 = (row1 - dy20 * (px - x2)) / area;
      if (b1 < -1e-5) continue;
      const b2 = (row2 - dy01 * (px - x0)) / area;
      if (b2 < -1e-5) continue;
      const w0 = b0 * invW0, w1 = b1 * invW1, w2 = b2 * invW2;
      const sum = w0 + w1 + w2;
      if (!(sum !== 0)) continue;
      if (hasDepthOrStencil && __container_webgl_reject_fragment(draw, x, y, w0, w1, w2, tv0, tv1, tv2)) continue;
      if (!anyColorWrite) continue;

      for (let vi = 0; vi < varyingFloats; vi += 1) {
        vBuf[vi] = (w0 * verts[v0Off + vi] + w1 * verts[v1Off + vi] + w2 * verts[v2Off + vi]) / sum;
      }
      fragFn(draw);

      const offset = (rowOffset + x) * 4;
      const alpha = __webgl_clamp01(outColor[3]);
      const destAlpha = blendEnabled ? framebuffer[offset + 3] / 255 : 0;
      for (let c = 0; c < 4; c++) {
        if (!mask[c]) continue;
        const value = __webgl_clamp01(outColor[c]);
        if (!blendEnabled) framebuffer[offset + c] = Math.round(value * 255);
        else {
          const dest = framebuffer[offset + c] / 255;
          const srcFactor = __webgl_blend_factor_scalar(c === 3 ? blendSrcA : blendSrcRgb, value, dest, alpha, destAlpha);
          const dstFactor = __webgl_blend_factor_scalar(c === 3 ? blendDstA : blendDstRgb, value, dest, alpha, destAlpha);
          framebuffer[offset + c] = __webgl_byte(value * srcFactor + dest * dstFactor);
        }
      }
    }
  }
}
function __webgl_blend_factor_scalar(mode, srcVal, dstVal, srcA, dstA) {
  if (mode === 0) return 0;
  if (mode === 1) return 1;
  if (mode === 770) return srcA;
  if (mode === 771) return 1 - srcA;
  if (mode === 772) return dstA;
  if (mode === 773) return 1 - dstA;
  if (mode === 768) return srcVal;
  if (mode === 769) return 1 - srcVal;
  if (mode === 774) return dstVal;
  if (mode === 775) return 1 - dstVal;
  return 0;
}
function __webgl_clamp01(value) {
  if (!(value > 0)) return 0;
  return value > 1 ? 1 : value;
}
function __webgl_byte(value) { return Math.round(__webgl_clamp01(value) * 255); }
function __webgl_texture_complete(texture) {
  if (!texture || (!texture.data && !texture.resident) || texture.width < 1 || texture.height < 1) return false;
  const min = texture.minFilter;
  const mip = min === 9984 || min === 9985 || min === 9986 || min === 9987;
  if (mip && !texture.mipmap) return false;
  const pot = __webgl_pot(texture.width) && __webgl_pot(texture.height);
  if (!pot && (mip || texture.wrapS !== 33071 || texture.wrapT !== 33071)) return false;
  return true;
}
function __webgl_pot(value) { return value > 0 && (value & (value - 1)) === 0; }
function __webgl_sample_into(textures, texComplete, unit, u, v, out) {
  if (!textures || unit < 0 || unit >= textures.length || !texComplete[unit]) {
    out[0] = 0; out[1] = 0; out[2] = 0; out[3] = 1;
    return;
  }
  const texture = textures[unit];
  const tw = texture.width;
  const th = texture.height;
  const data = texture.data;
  if (texture.magFilter === 9729) {
    const x = u * tw - 0.5;
    const y = v * th - 0.5;
    const x0 = Math.floor(x);
    const y0 = Math.floor(y);
    const fx = x - x0;
    const fy = y - y0;
    const oneMinusFx = 1 - fx;
    const oneMinusFy = 1 - fy;
    const wrapS = texture.wrapS;
    const wrapT = texture.wrapT;
    const ix0 = __webgl_wrap_index(x0, tw, wrapS);
    const ix1 = __webgl_wrap_index(x0 + 1, tw, wrapS);
    const iy0 = __webgl_wrap_index(y0, th, wrapT) * tw;
    const iy1 = __webgl_wrap_index(y0 + 1, th, wrapT) * tw;
    const o00 = (iy0 + ix0) * 4;
    const o10 = (iy0 + ix1) * 4;
    const o01 = (iy1 + ix0) * 4;
    const o11 = (iy1 + ix1) * 4;
    for (let c = 0; c < 4; c++) {
      const a = (data[o00 + c] / 255) * oneMinusFx + (data[o10 + c] / 255) * fx;
      const b = (data[o01 + c] / 255) * oneMinusFx + (data[o11 + c] / 255) * fx;
      out[c] = a * oneMinusFy + b * fy;
    }
    return;
  }
  const tx = __webgl_nearest(u, tw, texture.wrapS);
  const ty = __webgl_nearest(v, th, texture.wrapT);
  const offset = (ty * tw + tx) * 4;
  out[0] = data[offset] / 255;
  out[1] = data[offset + 1] / 255;
  out[2] = data[offset + 2] / 255;
  out[3] = data[offset + 3] / 255;
}
function __webgl_nearest(norm, size, mode) {
  if (mode === 33071) {
    if (!(norm > 0)) return 0;
    if (norm >= 1) return size - 1;
    const index = Math.floor(norm * size);
    return index >= size ? size - 1 : index;
  }
  if (mode === 33648) {
    let w = norm % 2;
    if (w < 0) w += 2;
    if (w > 1) w = 2 - w;
    if (w >= 1) return size - 1;
    if (!(w > 0)) return 0;
    const index = Math.floor(w * size);
    return index >= size ? size - 1 : index;
  }
  let w = norm % 1;
  if (w < 0) w += 1;
  const index = Math.floor(w * size);
  return index >= size || index < 0 ? 0 : index;
}
function __webgl_wrap_index(index, size, mode) {
  if (mode === 33071) {
    if (index < 0) return 0;
    if (index >= size) return size - 1;
    return index;
  }
  if (mode === 33648) {
    const period = size * 2;
    let i = index % period;
    if (i < 0) i += period;
    if (i >= size) i = period - 1 - i;
    return i;
  }
  let i = index % size;
  if (i < 0) i += size;
  return i;
}
