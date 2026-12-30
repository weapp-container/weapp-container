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
  const linked = draw.linked;
  const vertices = [];
  for (let i = 0; i < draw.count; i += 1) {
    let index = draw.first + i;
    if (draw.indices) {
      index = __webgl_read_index(draw.indices, i);
      if (index < 0) return 1282;
    }
    const env = __webgl_vertex_env(draw, linked, index);
    if (env.error) return env.error;
    __webgl_exec(linked.vertexStatements, env);
    const pos = env.vars.gl_Position;
    const varyings = Object.create(null);
    for (let v = 0; v < linked.varyings.length; v += 1) {
      const name = linked.varyings[v].name;
      const value = env.vars[name];
      varyings[name] = value ? value.d : __webgl_zero_list(__webgl_type_size(linked.varyings[v].type));
    }
    vertices.push({ x: pos.d[0], y: pos.d[1], z: pos.d[2], w: pos.d[3], varyings: varyings });
  }
  const triangles = [];
  if (mode === 4) {
    for (let i = 0; i + 2 < vertices.length; i += 3) triangles.push([vertices[i], vertices[i + 1], vertices[i + 2]]);
  } else if (mode === 5) {
    for (let i = 0; i + 2 < vertices.length; i += 1) {
      if ((i & 1) === 0) triangles.push([vertices[i], vertices[i + 1], vertices[i + 2]]);
      else triangles.push([vertices[i + 1], vertices[i], vertices[i + 2]]);
    }
  } else {
    for (let i = 1; i + 1 < vertices.length; i += 1) triangles.push([vertices[0], vertices[i], vertices[i + 1]]);
  }
  for (let t = 0; t < triangles.length; t += 1) __webgl_raster_triangle(draw, linked, triangles[t][0], triangles[t][1], triangles[t][2]);
  return 0;
}
function __webgl_fail(message) { throw new Error("software GLSL subset: " + message); }
function __webgl_type_size(type) {
  if (type === "float" || type === "int") return 1;
  if (type === "vec2") return 2;
  if (type === "vec3") return 3;
  if (type === "vec4") return 4;
  if (type === "mat2") return 4;
  if (type === "mat4") return 16;
  return 0;
}
function __webgl_zero_list(size) {
  const data = [];
  for (let i = 0; i < size; i += 1) data.push(0);
  return data;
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
function __webgl_exec(statements, env) {
  for (let i = 0; i < statements.length; i += 1) {
    const statement = statements[i];
    if (statement.k === "decl") {
      env.vars[statement.name] = statement.init ? __webgl_eval(statement.init, env) : { t: statement.type === "int" ? "float" : statement.type, d: __webgl_zero_list(__webgl_type_size(statement.type)) };
      continue;
    }
    const value = __webgl_eval(statement.expr, env);
    if (!statement.mask) {
      env.vars[statement.name] = value;
      continue;
    }
    const current = env.vars[statement.name];
    const data = current ? current.d.slice() : __webgl_zero_list(4);
    for (let c = 0; c < statement.mask.length; c += 1) data[statement.mask[c]] = value.d[c];
    env.vars[statement.name] = { t: current ? current.t : "vec4", d: data };
  }
}
function __webgl_eval(expr, env) {
  if (expr.k === "num") return { t: "float", d: [expr.v] };
  if (expr.k === "var") {
    const value = env.vars[expr.name];
    return value ? { t: expr.t, d: value.d } : { t: expr.t, d: __webgl_zero_list(__webgl_type_size(expr.t)) };
  }
  if (expr.k === "swiz") {
    const value = __webgl_eval(expr.x, env);
    const data = [];
    for (let i = 0; i < expr.mask.length; i += 1) data.push(value.d[expr.mask[i]]);
    return { t: expr.t, d: data };
  }
  if (expr.k === "un") {
    const value = __webgl_eval(expr.x, env);
    const data = [];
    for (let i = 0; i < value.d.length; i += 1) data.push(-value.d[i]);
    return { t: value.t, d: data };
  }
  if (expr.k === "ctor") return __webgl_construct(expr, env);
  if (expr.k === "call") return __webgl_call(expr, env);
  if (expr.k === "select") {
    const branch = __webgl_eval(expr.condition, env) ? expr.yes : expr.no;
    return __webgl_eval(branch, env);
  }
  const left = __webgl_eval(expr.l, env);
  const right = __webgl_eval(expr.r, env);
  if (expr.k === "compare") {
    // 布尔值仅供条件表达式选取分支，不需要分配分量数组。
    const a = left.d[0], b = right.d[0];
    switch (expr.op) {
      case "<": return a < b;
      case ">": return a > b;
      case "<=": return a <= b;
      case ">=": return a >= b;
      case "==": return a === b;
      case "!=": return a !== b;
    }
  }
  return __webgl_apply_bin(expr.op, left, right);
}
function __webgl_construct(expr, env) {
  const args = [];
  for (let i = 0; i < expr.args.length; i += 1) args.push(__webgl_eval(expr.args[i], env));
  if (expr.typeName === "mat2" && args.length === 1 && args[0].d.length === 1) {
    const v = args[0].d[0];
    return { t: "mat2", d: [v, 0, 0, v] };
  }
  if (expr.typeName === "mat4" && args.length === 1 && args[0].d.length === 1) {
    const v = args[0].d[0];
    return { t: "mat4", d: [v, 0, 0, 0, 0, v, 0, 0, 0, 0, v, 0, 0, 0, 0, v] };
  }
  if ((expr.typeName === "vec2" || expr.typeName === "vec3" || expr.typeName === "vec4") && args.length === 1 && args[0].d.length === 1) {
    const data = [];
    const n = __webgl_type_size(expr.typeName);
    for (let i = 0; i < n; i += 1) data.push(args[0].d[0]);
    return { t: expr.t, d: data };
  }
  const data = [];
  for (let i = 0; i < args.length; i += 1) for (let c = 0; c < args[i].d.length; c += 1) data.push(args[i].d[c]);
  return { t: expr.t, d: data };
}
function __webgl_call(expr, env) {
  if (expr.name === "texture2D") {
    const uv = __webgl_eval(expr.args[1], env);
    const unit = Object.prototype.hasOwnProperty.call(env.samplers, expr.args[0].name) ? env.samplers[expr.args[0].name] : 0;
    const texture = env.textures && unit >= 0 && unit < env.textures.length ? env.textures[unit] : null;
    return { t: "vec4", d: __webgl_sample(texture, uv.d[0], uv.d[1]) };
  }
  const args = [];
  for (let i = 0; i < expr.args.length; i += 1) args.push(__webgl_eval(expr.args[i], env));
  if (expr.name === "dot") {
    let sum = 0;
    for (let i = 0; i < args[0].d.length; i += 1) sum += args[0].d[i] * args[1].d[i];
    return { t: "float", d: [sum] };
  }
  if (expr.name === "length") {
    let sum = 0;
    for (let i = 0; i < args[0].d.length; i += 1) sum += args[0].d[i] * args[0].d[i];
    return { t: "float", d: [Math.sqrt(sum)] };
  }
  if (expr.name === "normalize") {
    let sum = 0;
    for (let i = 0; i < args[0].d.length; i += 1) sum += args[0].d[i] * args[0].d[i];
    const length = Math.sqrt(sum);
    const data = [];
    for (let i = 0; i < args[0].d.length; i += 1) data.push(length ? args[0].d[i] / length : 0);
    return { t: args[0].t, d: data };
  }
  if (expr.name === "abs" || expr.name === "floor" || expr.name === "fract" || expr.name === "sin" || expr.name === "cos") {
    const data = [];
    for (let i = 0; i < args[0].d.length; i += 1) {
      const value = args[0].d[i];
      if (expr.name === "abs") data.push(Math.abs(value));
      else if (expr.name === "floor") data.push(Math.floor(value));
      else if (expr.name === "sin") data.push(Math.sin(value));
      else if (expr.name === "cos") data.push(Math.cos(value));
      else data.push(value - Math.floor(value));
    }
    return { t: expr.t, d: data };
  }
  function component(index, value) { return value.d.length === 1 ? value.d[0] : value.d[index]; }
  if (expr.name === "min" || expr.name === "max") {
    const n = Math.max(args[0].d.length, args[1].d.length);
    const data = [];
    for (let i = 0; i < n; i += 1) {
      const a = component(i, args[0]);
      const b = component(i, args[1]);
      data.push(expr.name === "min" ? Math.min(a, b) : Math.max(a, b));
    }
    return { t: expr.t, d: data };
  }
  if (expr.name === "step") {
    const n = Math.max(args[0].d.length, args[1].d.length);
    const data = [];
    for (let i = 0; i < n; i += 1) data.push(component(i, args[1]) < component(i, args[0]) ? 0 : 1);
    return { t: expr.t, d: data };
  }
  if (expr.name === "clamp") {
    const n = args[0].d.length;
    const data = [];
    for (let i = 0; i < n; i += 1) {
      const value = args[0].d[i];
      const lo = component(i, args[1]);
      const hi = component(i, args[2]);
      data.push(Math.min(hi, Math.max(lo, value)));
    }
    return { t: expr.t, d: data };
  }
  if (expr.name === "mix") {
    const n = args[0].d.length;
    const data = [];
    for (let i = 0; i < n; i += 1) {
      const a = args[0].d[i];
      const b = args[1].d.length === 1 ? args[1].d[0] : args[1].d[i];
      const t = component(i, args[2]);
      data.push(a * (1 - t) + b * t);
    }
    return { t: expr.t, d: data };
  }
  return { t: expr.t, d: [0] };
}
function __webgl_apply_bin(op, left, right) {
  if (op === "*" && left.t === "mat2" && right.t === "vec2") {
    const m = left.d, v = right.d;
    return { t: "vec2", d: [m[0] * v[0] + m[2] * v[1], m[1] * v[0] + m[3] * v[1]] };
  }
  if (op === "*" && left.t === "mat4" && right.t === "vec4") return { t: "vec4", d: __webgl_mul_mv(left.d, right.d) };
  if (op === "*" && left.t === "mat4" && right.t === "mat4") return { t: "mat4", d: __webgl_mul_mm(left.d, right.d) };
  if (op === "*" && left.t === "vec4" && right.t === "mat4") return { t: "vec4", d: __webgl_mul_vm(left.d, right.d) };
  if (__webgl_is_scalar(left.t) && __webgl_is_scalar(right.t)) {
    const a = left.d[0];
    const b = right.d[0];
    const value = op === "+" ? a + b : op === "-" ? a - b : op === "*" ? a * b : (b === 0 ? 0 : a / b);
    return { t: "float", d: [value] };
  }
  const n = Math.max(left.d.length, right.d.length);
  const data = [];
  for (let i = 0; i < n; i += 1) {
    const a = left.d.length === 1 ? left.d[0] : left.d[i];
    const b = right.d.length === 1 ? right.d[0] : right.d[i];
    data.push(op === "+" ? a + b : op === "-" ? a - b : op === "*" ? a * b : (b === 0 ? 0 : a / b));
  }
  return { t: left.d.length === 1 ? right.t : left.t, d: data };
}
function __webgl_mul_mv(m, v) {
  const x = v[0], y = v[1], z = v[2], w = v[3];
  return [
    m[0] * x + m[4] * y + m[8] * z + m[12] * w,
    m[1] * x + m[5] * y + m[9] * z + m[13] * w,
    m[2] * x + m[6] * y + m[10] * z + m[14] * w,
    m[3] * x + m[7] * y + m[11] * z + m[15] * w
  ];
}
function __webgl_mul_vm(v, m) {
  const x = v[0], y = v[1], z = v[2], w = v[3];
  return [
    x * m[0] + y * m[1] + z * m[2] + w * m[3],
    x * m[4] + y * m[5] + z * m[6] + w * m[7],
    x * m[8] + y * m[9] + z * m[10] + w * m[11],
    x * m[12] + y * m[13] + z * m[14] + w * m[15]
  ];
}
function __webgl_mul_mm(a, b) {
  const out = [];
  for (let col = 0; col < 4; col += 1) {
    for (let row = 0; row < 4; row += 1) {
      out[col * 4 + row] = a[row] * b[col * 4] + a[4 + row] * b[col * 4 + 1] + a[8 + row] * b[col * 4 + 2] + a[12 + row] * b[col * 4 + 3];
    }
  }
  return out;
}
function __webgl_vertex_env(draw, linked, index) {
  const env = { vars: Object.create(null), samplers: Object.create(null), textures: draw.textures, error: 0 };
  env.vars.gl_Position = { t: "vec4", d: [0, 0, 0, 1] };
  env.vars.gl_PointSize = { t: "float", d: [1] };
  __webgl_load_uniforms(env, draw.uniforms, linked.uniforms);
  for (let i = 0; i < linked.vertexVaryings.length; i += 1) {
    const varying = linked.vertexVaryings[i];
    env.vars[varying.name] = { t: varying.type, d: __webgl_zero_list(__webgl_type_size(varying.type)) };
  }
  for (let i = 0; i < linked.attributes.length; i += 1) {
    const attribute = linked.attributes[i];
    const sourceAttrib = draw.attribs[attribute.location];
    const fetchIndex = sourceAttrib && sourceAttrib.divisor ? Math.floor((draw.instanceId | 0) / sourceAttrib.divisor) : index;
    const fetched = __webgl_read_attrib(sourceAttrib, fetchIndex);
    if (!fetched) return { error: 1282 };
    const data = [];
    const size = __webgl_type_size(attribute.type);
    for (let c = 0; c < size; c += 1) data.push(fetched[c]);
    env.vars[attribute.name] = { t: attribute.type, d: data };
  }
  return env;
}
function __webgl_fragment_env(draw, linked, varyings) {
  const env = { vars: Object.create(null), samplers: Object.create(null), textures: draw.textures };
  env.vars.gl_FragColor = { t: "vec4", d: [0, 0, 0, 0] };
  __webgl_load_uniforms(env, draw.uniforms, linked.uniforms);
  for (let i = 0; i < linked.varyings.length; i += 1) {
    const varying = linked.varyings[i];
    env.vars[varying.name] = { t: varying.type, d: varyings[varying.name] || __webgl_zero_list(__webgl_type_size(varying.type)) };
  }
  return env;
}
function __webgl_load_uniforms(env, values, uniforms) {
  for (let i = 0; i < uniforms.length; i += 1) {
    const uniform = uniforms[i];
    const slot = values ? values[uniform.name] : null;
    if (uniform.type === "sampler2D") {
      env.samplers[uniform.name] = slot ? slot.unit | 0 : 0;
      continue;
    }
    const size = __webgl_type_size(uniform.type);
    const data = [];
    for (let c = 0; c < size; c += 1) data.push(slot && slot.data && c < slot.data.length ? slot.data[c] : (uniform.type === "mat4" && c % 5 === 0 ? 1 : 0));
    env.vars[uniform.name] = { t: uniform.type === "int" ? "float" : uniform.type, d: data };
  }
}
function __webgl_read_attrib(attrib, index) {
  if (!attrib || !attrib.enabled || !attrib.data) {
    const value = attrib && attrib.value ? attrib.value : [0, 0, 0, 1];
    return [value[0], value[1], value[2], value[3]];
  }
  const typeSize = attrib.type === 5126 ? 4 : attrib.type === 5123 ? 2 : attrib.type === 5121 || attrib.type === 5120 ? 1 : 0;
  if (!typeSize || attrib.size < 1 || attrib.size > 4) return null;
  const stride = attrib.stride || attrib.size * typeSize;
  const base = attrib.offset + index * stride;
  if (base < 0 || base + attrib.size * typeSize > attrib.data.length) return null;
  const out = [0, 0, 0, 1];
  for (let c = 0; c < attrib.size; c += 1) {
    const byte = base + c * typeSize;
    let value = 0;
    if (attrib.type === 5126) value = __webgl_f32(attrib.data, byte);
    else if (attrib.type === 5121) value = attrib.data[byte];
    else if (attrib.type === 5120) value = attrib.data[byte] > 127 ? attrib.data[byte] - 256 : attrib.data[byte];
    else value = attrib.data[byte] | (attrib.data[byte + 1] << 8);
    if (attrib.normalized) {
      if (attrib.type === 5121) value /= 255;
      else if (attrib.type === 5120) value = Math.max(value / 127, -1);
      else if (attrib.type === 5123) value /= 65535;
    }
    out[c] = value;
  }
  return out;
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
function __webgl_raster_triangle(draw, linked, v0, v1, v2) {
  if (!(v0.w > 0) || !(v1.w > 0) || !(v2.w > 0)) return;
  const vp = draw.viewport;
  function sx(v) { return (v.x / v.w * 0.5 + 0.5) * vp[2] + vp[0]; }
  function sy(v) { return (v.y / v.w * 0.5 + 0.5) * vp[3] + vp[1]; }
  const x0 = sx(v0), y0 = sy(v0), x1 = sx(v1), y1 = sy(v1), x2 = sx(v2), y2 = sy(v2);
  // Positive area is counter-clockwise in the y-up framebuffer.
  function edge(ax, ay, bx, by, px, py) {
    return (bx - ax) * (py - ay) - (by - ay) * (px - ax);
  }
  const area = edge(x0, y0, x1, y1, x2, y2);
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
  minX = Math.max(minX, vp[0], 0);
  minY = Math.max(minY, vp[1], 0);
  maxX = Math.min(maxX, vp[0] + vp[2], draw.width);
  maxY = Math.min(maxY, vp[1] + vp[3], draw.height);
  if (draw.scissorEnabled) {
    minX = Math.max(minX, draw.scissor[0]);
    minY = Math.max(minY, draw.scissor[1]);
    maxX = Math.min(maxX, draw.scissor[0] + draw.scissor[2]);
    maxY = Math.min(maxY, draw.scissor[1] + draw.scissor[3]);
  }
  if (maxX <= minX || maxY <= minY) return;
  const invW0 = 1 / v0.w, invW1 = 1 / v1.w, invW2 = 1 / v2.w;
  for (let y = minY; y < maxY; y += 1) {
    for (let x = minX; x < maxX; x += 1) {
      const px = x + 0.5, py = y + 0.5;
      const b0 = edge(x1, y1, x2, y2, px, py) / area;
      const b1 = edge(x2, y2, x0, y0, px, py) / area;
      const b2 = edge(x0, y0, x1, y1, px, py) / area;
      if (b0 < -1e-5 || b1 < -1e-5 || b2 < -1e-5) continue;
      const w0 = b0 * invW0, w1 = b1 * invW1, w2 = b2 * invW2;
      const sum = w0 + w1 + w2;
      if (!(sum !== 0)) continue;
      if ((draw.depthBuffer || draw.stencilBuffer) && __container_webgl_reject_fragment(draw, x, y, w0, w1, w2, v0, v1, v2)) continue;
      const interpolated = Object.create(null);
      for (let v = 0; v < linked.varyings.length; v += 1) {
        const name = linked.varyings[v].name;
        const a = v0.varyings[name], b = v1.varyings[name], c = v2.varyings[name];
        const data = [];
        const size = a.length;
        for (let cIndex = 0; cIndex < size; cIndex += 1) data.push((w0 * a[cIndex] + w1 * b[cIndex] + w2 * c[cIndex]) / sum);
        interpolated[name] = data;
      }
      const env = __webgl_fragment_env(draw, linked, interpolated);
      __webgl_exec(linked.fragmentStatements, env);
      const color = env.vars.gl_FragColor.d;
      __webgl_write_pixel(draw, x, y, color);
    }
  }
}
function __webgl_write_pixel(draw, x, y, color) {
  if (x < 0 || y < 0 || x >= draw.width || y >= draw.height) return;
  const offset = (y * draw.width + x) * 4;
  const src = [__webgl_clamp01(color[0]), __webgl_clamp01(color[1]), __webgl_clamp01(color[2]), __webgl_clamp01(color[3])];
  const dst = [draw.framebuffer[offset] / 255, draw.framebuffer[offset + 1] / 255, draw.framebuffer[offset + 2] / 255, draw.framebuffer[offset + 3] / 255];
  const out = src.slice();
  if (draw.blendEnabled) {
    for (let c = 0; c < 4; c += 1) {
      const srcFactor = __webgl_blend_factor(c === 3 ? draw.blendSrcA : draw.blendSrcRgb, src, dst, c);
      const dstFactor = __webgl_blend_factor(c === 3 ? draw.blendDstA : draw.blendDstRgb, src, dst, c);
      out[c] = src[c] * srcFactor + dst[c] * dstFactor;
    }
  }
  const mask = draw.colorMask;
  if (mask[0]) draw.framebuffer[offset] = __webgl_byte(out[0]);
  if (mask[1]) draw.framebuffer[offset + 1] = __webgl_byte(out[1]);
  if (mask[2]) draw.framebuffer[offset + 2] = __webgl_byte(out[2]);
  if (mask[3]) draw.framebuffer[offset + 3] = __webgl_byte(out[3]);
}
function __webgl_blend_factor(mode, src, dst, channel) {
  const srcValue = channel === 3 ? src[3] : src[channel];
  const dstValue = channel === 3 ? dst[3] : dst[channel];
  if (mode === 0) return 0;
  if (mode === 1) return 1;
  if (mode === 770) return src[3];
  if (mode === 771) return 1 - src[3];
  if (mode === 772) return dst[3];
  if (mode === 773) return 1 - dst[3];
  if (mode === 768) return srcValue;
  if (mode === 769) return 1 - srcValue;
  if (mode === 774) return dstValue;
  if (mode === 775) return 1 - dstValue;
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
function __webgl_sample(texture, u, v) {
  if (!__webgl_texture_complete(texture)) return [0, 0, 0, 1];
  if (texture.magFilter === 9729) return __webgl_sample_linear(texture, u, v);
  return __webgl_texel(texture, __webgl_nearest(u, texture.width, texture.wrapS), __webgl_nearest(v, texture.height, texture.wrapT));
}
function __webgl_sample_linear(texture, u, v) {
  const x = u * texture.width - 0.5;
  const y = v * texture.height - 0.5;
  const x0 = Math.floor(x);
  const y0 = Math.floor(y);
  const fx = x - x0;
  const fy = y - y0;
  const c00 = __webgl_texel_index(texture, x0, y0);
  const c10 = __webgl_texel_index(texture, x0 + 1, y0);
  const c01 = __webgl_texel_index(texture, x0, y0 + 1);
  const c11 = __webgl_texel_index(texture, x0 + 1, y0 + 1);
  const data = [0, 0, 0, 0];
  for (let i = 0; i < 4; i += 1) {
    const a = c00[i] * (1 - fx) + c10[i] * fx;
    const b = c01[i] * (1 - fx) + c11[i] * fx;
    data[i] = a * (1 - fy) + b * fy;
  }
  return data;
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
function __webgl_texel_index(texture, x, y) {
  return __webgl_texel(texture, __webgl_wrap_index(x, texture.width, texture.wrapS), __webgl_wrap_index(y, texture.height, texture.wrapT));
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
function __webgl_texel(texture, x, y) {
  const offset = (y * texture.width + x) * 4;
  return [texture.data[offset] / 255, texture.data[offset + 1] / 255, texture.data[offset + 2] / 255, texture.data[offset + 3] / 255];
}
