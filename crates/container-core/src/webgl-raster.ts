// Software rasterizer for a GLSL ES 1.00 subset. It compiles, links, and
// paints triangles into the WebGL drawing buffer. It is not a GPU, not
// WebGL feature parity, and it does not execute arbitrary Unity or
// Creator 3 shaders.
//
// The shader parser accepts bounded expressions, if/else, fragment discard,
// and pure return helpers. Loops, arrays and function-like macros fail compilation.
// Only triangles execute. Both versions support software depth and stencil.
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
    fragmentStatements: fragment.statements,
    discards: fragment.discards,
    usesFragCoord: fragment.usesFragCoord,
    usesFrontFacing: fragment.usesFrontFacing,
    vertexPlan: undefined,
    fragmentPlan: undefined
  };
}
function __container_webgl_draw(draw) {

  const mode = draw.mode;
  if (mode !== 4 && mode !== 5 && mode !== 6) return mode === 0 || mode === 1 || mode === 2 || mode === 3 ? 1282 : 1280;
  if (!draw.linked) return 1282;
  if ((draw.count | 0) === 0) return 0;
  for (let i = 0; i < draw.attribs.length; i += 1) {
    const attrib = draw.attribs[i];
    if (attrib && attrib.enabled && !attrib.data) return 1282;
  }
  const linked = draw.linked;
  if (draw.target) {
    // Sampling from a color attachment being written would feed earlier pixels
    // of the same draw back into later fragments. Merely binding it is legal.
    for (const uniform of linked.uniforms) {
      if (uniform.type !== "sampler2D") continue;
      const unit = draw.uniforms[uniform.name]?.unit ?? 0;
      if (draw.textures[unit] === draw.target.color) return 1282;
    }
  }
  // Validate the entire stream before the first triangle writes a pixel.
  let highest = draw.first + draw.count - 1;
  if (draw.indices) {
    if (__webgl_read_index(draw.indices, draw.count - 1) < 0) return 1282;
    highest = 0;
    for (let i = 0; i < draw.count; i++) highest = Math.max(highest, __webgl_read_index(draw.indices, i));
  }
  for (const attribute of linked.attributes) {
    const slot = draw.attribs[attribute.location];
    const last = slot.divisor ? Math.floor(draw.instanceId / slot.divisor) : highest;
    if (slot.enabled && !__webgl_attrib_fits(slot, last)) return 1282;
  }
  if (linked.vertexPlan === undefined) linked.vertexPlan = __webgl_vertex_plan(linked, draw.uniforms);
  const plan = linked.vertexPlan;
  const lanes = __webgl_fragments(draw, linked);
  // Only the bounded host pass needs to retain submitted vertices. Software
  // lists, strips and fans all fit in a ring of three, including after clipping.
  const filter = lanes[0].pass && lanes[0].filter;
  const triangles = filter ? [] : null;
  const vertices = [], triangle = [];
  for (let i = 0; i < draw.count; i++) {
    const index = draw.indices ? __webgl_read_index(draw.indices, i) : draw.first + i;
    const slot = mode === 6 && i ? 2 - (i % 2) : i % 3;
    if (plan) {
      vertices[slot] = plan(draw, index, filter ? null : vertices[slot]);
    } else {
      const env = __webgl_vertex_env(draw, linked, index);
      __webgl_exec(linked.vertexStatements, env);
      const pos = env.vars.gl_Position.d, varyings = Object.create(null);
      for (const item of linked.varyings) varyings[item.name] = env.vars[item.name].d;
      vertices[slot] = { x: pos[0], y: pos[1], z: pos[2], w: pos[3], varyings };
    }
    if (i < 2 || (mode === 4 && slot !== 2)) continue;
    const first = mode === 6 ? 0 : (i + 1) % 3;
    const second = mode === 6 ? 3 - slot : (i + 2) % 3;
    const flip = mode === 5 && (i & 1);
    triangle[0] = vertices[flip ? second : first];
    triangle[1] = vertices[flip ? first : second];
    triangle[2] = vertices[slot];
    if (filter) triangles.push(triangle.slice());
    __webgl_clip(draw, linked, lanes, triangle, filter);
  }
  if (filter && !filter.submit()) {
    for (let t = 0; t < triangles.length; t++) __webgl_clip(draw, linked, lanes, triangles[t]);
  }
  // Release the draw-local lane cycle immediately on reference-counted VMs.
  if (lanes.length === 4) lanes.length = 0;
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
function __webgl_preprocess(source, highPrecision = false) {
  if (source.length > 262144) return { error: "software GLSL subset: shader source is too large" };
  const stripped = __webgl_strip_comments(source).replace(/\r\n?/g, "\n").replace(/\\\n/g, "");
  const defines = Object.create(null);
  defines.GL_ES = "1";
  if (highPrecision) defines.GL_FRAGMENT_PRECISION_HIGH = "1";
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
// Return true when a discard terminates this invocation, including inside
// nested branches. Ordinary assignments only update the lane's variables.
function __webgl_exec(statements, env) {
  for (let i = 0; i < statements.length; i++) {
    const statement = statements[i];
    if (statement.k === "discard") return true;
    if (statement.k === "if") {
      const branch = __webgl_eval(statement.test, env) ? statement.yes : statement.no;
      if (__webgl_exec(branch, env)) return true;
    } else __webgl_statement(statement, env);
  }
  return false;
}
// Implicit texture derivatives read all four coordinates at the same program
// point. A branch must not let any lane sample before its neighbours have
// computed their local UVs. Keep the branch mask for nested conditionals.
function __webgl_quad_exec(statements, lanes, mask) {
  // A discarded neighbour still supplies derivatives after reconvergence,
  // but can never contribute coverage to the framebuffer again.
  let discarded = 0;
  for (let j = 0; j < statements.length; j++) {
    const statement = statements[j];
    if (statement.k === "discard") return mask;
    if (statement.k === "if") {
      let yes = 0;
      for (let i = 0; i < 4; i++) {
        if ((mask & (1 << i)) && __webgl_eval(statement.test, lanes[i])) yes |= 1 << i;
      }
      if (yes) discarded |= __webgl_quad_exec(statement.yes, lanes, yes);
      if (mask !== yes) discarded |= __webgl_quad_exec(statement.no, lanes, mask ^ yes);
      if (discarded === mask) return mask;
    } else {
      for (let i = 0; i < 4; i++) {
        if (mask & (1 << i)) __webgl_statement(statement, lanes[i]);
      }
    }
  }
  return discarded;
}
function __webgl_statement(statement, env) {
  if (statement.k === "decl") {
    if (statement.init) env.vars[statement.name] = __webgl_eval(statement.init, env);
    else if (statement.type === "bool") env.vars[statement.name] = false;
    else env.vars[statement.name] = { t: statement.type === "int" ? "float" : statement.type, d: __webgl_zero_list(__webgl_type_size(statement.type)) };
    return;
  }
  const value = __webgl_eval(statement.expr, env);
  if (!statement.mask) {
    env.vars[statement.name] = value;
    return;
  }
  const current = env.vars[statement.name];
  const data = current ? current.d.slice() : __webgl_zero_list(4);
  for (let c = 0; c < statement.mask.length; c += 1) data[statement.mask[c]] = value.d[c];
  env.vars[statement.name] = { t: current ? current.t : "vec4", d: data };
}
function __webgl_eval(expr, env) {
  if (expr.k === "num") return expr;
  if (expr.k === "var") {
    const value = env.vars[expr.name];
    return value ?? { t: expr.t, d: __webgl_zero_list(__webgl_type_size(expr.t)) };
  }
  if (expr.k === "input") {
    const inputs = env.inputs || (env.inputs = []);
    let cached = inputs[expr.slot];
    if (!cached) cached = inputs[expr.slot] = { step: -1, value: null };
    if (cached.step !== env.step) {
      cached.value = __webgl_eval(expr.x, env);
      cached.step = env.step;
    }
    return cached.value;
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
  if (expr.k === "bool") return expr.v;
  if (expr.k === "not") return !__webgl_eval(expr.x, env);
  if (expr.k === "and") return __webgl_eval(expr.l, env) && __webgl_eval(expr.r, env);
  if (expr.k === "or") return __webgl_eval(expr.l, env) || __webgl_eval(expr.r, env);
  if (expr.k === "select") {
    const branch = __webgl_eval(expr.condition, env) ? expr.yes : expr.no;
    return __webgl_eval(branch, env);
  }
  const left = __webgl_eval(expr.l, env);
  const right = __webgl_eval(expr.r, env);
  if (expr.k === "compare") {
    // 布尔值仅供条件表达式选取分支，不需要分配分量数组。
    if (expr.l.t === "bool") return expr.op === "==" ? left === right : left !== right;
    return __webgl_compare(expr.op, left.d[0], right.d[0]);
  }
  return __webgl_apply_bin(expr.op, left, right);
}
function __webgl_compare(op, a, b) {
  switch (op) {
    case "<": return a < b;
    case ">": return a > b;
    case "<=": return a <= b;
    case ">=": return a >= b;
    case "==": return a === b;
    case "!=": return a !== b;
  }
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
    const unit = Object.prototype.hasOwnProperty.call(env.samplers, expr.args[0].name) ? env.samplers[expr.args[0].name] : 0;
    const texture = env.textures && unit >= 0 && unit < env.textures.length ? env.textures[unit] : null;
    return { t: "vec4", d: __webgl_sample(texture, expr.args[1], env) };
  }
  const args = [];
  for (let i = 0; i < expr.args.length; i += 1) args.push(__webgl_eval(expr.args[i], env));
  if (__webgl_component_call(expr.name)) {
    const data = new Array(__webgl_type_size(expr.t));
    __webgl_each(expr.name, args[0].d, args[1].d, args[2]?.d, data);
    return { t: expr.t, d: data };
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
  if (expr.name === "abs" || expr.name === "sign" || expr.name === "floor" || expr.name === "fract" || expr.name === "sin" || expr.name === "cos") {
    const data = [];
    for (let i = 0; i < args[0].d.length; i += 1) {
      const value = args[0].d[i];
      if (expr.name === "abs") data.push(Math.abs(value));
      else if (expr.name === "sign") data.push(Math.sign(value));
      else if (expr.name === "floor") data.push(Math.floor(value));
      else if (expr.name === "sin") data.push(Math.sin(value));
      else if (expr.name === "cos") data.push(Math.cos(value));
      else data.push(value - Math.floor(value));
    }
    return { t: expr.t, d: data };
  }
  function component(index, value) { return value.d.length === 1 ? value.d[0] : value.d[index]; }
  if (expr.name === "step") {
    const n = Math.max(args[0].d.length, args[1].d.length);
    const data = [];
    for (let i = 0; i < n; i += 1) data.push(component(i, args[1]) < component(i, args[0]) ? 0 : 1);
    return { t: expr.t, d: data };
  }
  if (expr.name === "clamp") {
    const data = new Array(args[0].d.length);
    __webgl_clamp_vector(args[0].d, args[1].d, args[2].d, data);
    return { t: expr.t, d: data };
  }
  return { t: expr.t, d: [0] };
}
function __webgl_vector_op(op, left, right, data) {
  const scalarLeft = left.length === 1, scalarRight = right.length === 1;
  for (let i = 0; i < data.length; i++) {
    const a = left[scalarLeft ? 0 : i], b = right[scalarRight ? 0 : i];
    data[i] = op === "+" ? a + b : op === "-" ? a - b : op === "*" ? a * b : (b === 0 ? 0 : a / b);
  }
}
function __webgl_vector_kernel(op, left, right, data) {
  const l = left.length === 1 ? 0 : 1, r = right.length === 1 ? 0 : 1;
  const n = data.length;
  switch (op) {
    case "+": return () => { for (let i = 0; i < n; i++) data[i] = left[i * l] + right[i * r]; };
    case "-": return () => { for (let i = 0; i < n; i++) data[i] = left[i * l] - right[i * r]; };
    case "*": return () => { for (let i = 0; i < n; i++) data[i] = left[i * l] * right[i * r]; };
    default: return () => __webgl_vector_op(op, left, right, data);
  }
}
function __webgl_component_call(name) {
  return name === "min" || name === "max" || name === "dot" || name === "smoothstep" || name === "mix";
}
function __webgl_each(name, a, b, c, data) {
  if (name === "dot") {
    let sum = 0;
    for (let i = 0; i < a.length; i++) sum += a[i] * b[i];
    data[0] = sum;
    return;
  }
  for (let i = 0; i < data.length; i++) {
    const x = a[a.length === 1 ? 0 : i], y = b[b.length === 1 ? 0 : i];
    if (name === "min") data[i] = Math.min(x, y);
    else if (name === "max") data[i] = Math.max(x, y);
    else {
      const z = c[c.length === 1 ? 0 : i];
      if (name === "mix") data[i] = x * (1 - z) + y * z;
      else {
        const t = __webgl_clamp01((z - x) / (y - x));
        data[i] = t * t * (3 - 2 * t);
      }
    }
  }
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
  const data = new Array(Math.max(left.d.length, right.d.length));
  __webgl_vector_op(op, left.d, right.d, data);
  return { t: left.d.length === 1 ? right.t : left.t, d: data };
}
function __webgl_mul_mv(m, v, d = [0, 0, 0, 0]) {
  const x = v[0], y = v[1], z = v[2], w = v[3];
  for (let i = 0; i < 4; i++) d[i] = m[i]*x + m[i+4]*y + m[i+8]*z + m[i+12]*w;
  return d;
}
function __webgl_clamp_vector(x, lo, hi, d) {
  for (let i = 0; i < d.length; i++) {
    d[i] = Math.min(hi[hi.length === 1 ? 0 : i], Math.max(lo[lo.length === 1 ? 0 : i], x[i]));
  }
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
function __webgl_vertex_plan(linked, uniforms) {
  const vars = Object.create(null);
  vars.gl_Position = [0, 0, 0, 1];
  vars.gl_PointSize = [1];
  for (const item of linked.vertexVaryings) vars[item.name] = new Float64Array(__webgl_type_size(item.type));
  const attributes = linked.attributes.map(item => {
    const data = vars[item.name] = new Float64Array(__webgl_type_size(item.type));
    return { location: item.location, data };
  });
  const run = __webgl_stage(linked.vertexStatements, vars, uniforms);
  if (!run) return null;
  const pos = vars.gl_Position, varyings = linked.varyings;
  return (draw, index, vertex) => {
    for (let i = 0; i < attributes.length; i++) {
      const { location, data } = attributes[i];
      const slot = draw.attribs[location];
      if (slot.enabled) __webgl_read_attrib_into(slot, slot.divisor ? Math.floor(draw.instanceId / slot.divisor) : index, data);
      else for (let c = 0; c < data.length; c++) data[c] = slot.value[c];
    }
    run();
    if (!vertex) {
      vertex = { x: 0, y: 0, z: 0, w: 0, varyings: Object.create(null) };
      for (const item of varyings) vertex.varyings[item.name] = new Float64Array(__webgl_type_size(item.type));
    }
    vertex.x = pos[0]; vertex.y = pos[1]; vertex.z = pos[2]; vertex.w = pos[3];
    for (let i = 0; i < varyings.length; i++) {
      const name = varyings[i].name;
      vertex.varyings[name].set(vars[name]);
    }
    return vertex;
  };
}
function __webgl_vertex_env(draw, linked, index) {
  const env = { vars: Object.create(null), samplers: Object.create(null), textures: draw.textures };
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
    const data = new Float64Array(__webgl_type_size(attribute.type));
    if (sourceAttrib.enabled) __webgl_read_attrib_into(sourceAttrib, fetchIndex, data);
    else for (let c = 0; c < data.length; c++) data[c] = sourceAttrib.value[c];
    env.vars[attribute.name] = { t: attribute.type, d: data };
  }
  return env;
}
// When min and mag agree, a fragment is independent. Otherwise run 2x2
// fragment quads in lockstep so texture calls see the neighbouring UVs at
// the same point in the shader, even at the viewport and triangle edges.
function __webgl_fragments(draw, linked) {
  if (linked.fragmentPlan) return linked.fragmentPlan;
  const first = { vars: Object.create(null), samplers: Object.create(null), textures: draw.textures, pass: null, filter: null };
  __webgl_load_uniforms(first, draw.uniforms, linked.uniforms);
  const lanes = [first];
  let sampled = false;
  for (const name in first.samplers) {
    sampled = true;
    const texture = draw.textures[first.samplers[name]];
    if (texture && texture.minFilter !== texture.magFilter && __webgl_texture_complete(texture)) {
      const quad = { lanes, coords: new Map(), step: 0 };
      for (let i = 1; i < 4; i++) lanes.push({ vars: Object.assign(Object.create(null), first.vars), samplers: first.samplers, textures: draw.textures });
      for (let i = 0; i < 4; i++) {
        lanes[i].quad = quad;
        lanes[i].lane = i;
      }
      break;
    }
  }
  for (let i = 0; i < lanes.length; i++) {
    lanes[i].step = 0;
    if (linked.usesFragCoord) lanes[i].vars.gl_FragCoord = { t: "vec4", d: [0, 0, 0, 0] };
  }
  for (let i = 0; i < linked.varyings.length; i++) {
    const varying = linked.varyings[i];
    for (let j = 0; j < lanes.length; j++) {
      lanes[j].vars[varying.name] = { t: varying.type, d: __webgl_zero_list(__webgl_type_size(varying.type)) };
    }
  }
  if (sampled && lanes.length === 1) {
    if (__container_cpu_filter) first.filter = __container_cpu_filter(draw, linked, first);
    first.pass = __webgl_texture_pass(linked, first);
  } else if (!sampled && linked.fragmentPlan === undefined && !linked.discards && !linked.usesFrontFacing) {
    const vars = Object.create(null);
    for (const item of linked.varyings) vars[item.name] = first.vars[item.name].d;
    if (linked.usesFragCoord) vars.gl_FragCoord = first.vars.gl_FragCoord.d;
    vars.gl_FragColor = [0, 0, 0, 0];
    const run = __webgl_stage(linked.fragmentStatements, vars, draw.uniforms);
    if (run) {
      first.pass = () => { run(); return vars.gl_FragColor; };
      linked.fragmentPlan = lanes;
    } else linked.fragmentPlan = null;
  }
  return lanes;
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
function __webgl_attrib_fits(attrib, index) {
  const bytes = attrib.size * (attrib.type === 5126 ? 4 : attrib.type === 5123 ? 2 : 1);
  return attrib.offset + index * (attrib.stride || bytes) + bytes <= attrib.data.length;
}
function __webgl_read_attrib_into(attrib, index, out) {
  const typeSize = attrib.type === 5126 ? 4 : attrib.type === 5123 ? 2 : 1;
  const base = attrib.offset + index * (attrib.stride || attrib.size * typeSize);
  for (let c = 0; c < out.length; c++) {
    if (c >= attrib.size) {
      out[c] = c === 3 ? 1 : 0;
      continue;
    }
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
// Clip in homogeneous coordinates. Carry all varyings to the generated
// vertices before division by w; perspective correction happens in raster.
function __webgl_clip_distance(vertex, plane) {
  const value = plane < 2 ? vertex.x : plane < 4 ? vertex.y : vertex.z;
  return plane & 1 ? vertex.w - value : vertex.w + value;
}
function __webgl_cut_vertex(a, b, da, db, varyings) {
  // Always interpolate from the inside endpoint, even when the adjacent
  // triangle presents this edge in the opposite direction.
  if (da < 0) return __webgl_cut_vertex(b, a, db, da, varyings);
  const t = da / (da - db);
  const mix = (x, y) => x + (y - x) * t;
  const result = Object.create(null);
  for (const item of varyings) {
    const x = a.varyings[item.name], y = b.varyings[item.name];
    const values = [];
    for (let i = 0; i < x.length; i++) values.push(mix(x[i], y[i]));
    result[item.name] = values;
  }
  return { x: mix(a.x, b.x), y: mix(a.y, b.y), z: mix(a.z, b.z), w: mix(a.w, b.w), varyings: result };
}
function __webgl_clip(draw, linked, lanes, triangle, filter) {
  for (let plane = 0; plane < 6; plane++) {
    let a = triangle[triangle.length - 1];
    let da = __webgl_clip_distance(a, plane);
    let clipped = da < 0 ? [] : null;
    for (let j = 0; j < triangle.length; j++) {
      const b = triangle[j], db = __webgl_clip_distance(b, plane);
      if (db < 0 && !clipped) clipped = triangle.slice(0, j);
      if ((db < 0) !== (da < 0) && db !== 0 && da !== 0) {
        clipped.push(__webgl_cut_vertex(a, b, da, db, linked.varyings));
      }
      if (clipped && db >= 0) clipped.push(b);
      a = b;
      da = db;
    }
    if (clipped) {
      if (clipped.length < 3) return;
      triangle = clipped;
    }
  }
  for (let i = 1; i + 1 < triangle.length; i++) {
    if (filter) filter.triangle(triangle[0], triangle[i], triangle[i + 1]);
    else __webgl_raster_triangle(draw, linked, lanes, triangle[0], triangle[i], triangle[i + 1]);
  }
}
// gl_FragCoord.z is the same window depth as the depth test, before
// attachment-specific quantization. The weights already include 1/w.
function __webgl_window_depth(draw, w0, w1, w2, v0, v1, v2) {
  const zNumer = w0 * v0.z + w1 * v1.z + w2 * v2.z;
  const wNumer = w0 * v0.w + w1 * v1.w + w2 * v2.w;
  const windowZ = wNumer !== 0 ? __webgl_clamp01((zNumer / wNumer) * 0.5 + 0.5) : 0;
  return draw.depthNear + windowZ * (draw.depthFar - draw.depthNear);
}
function __webgl_raster_triangle(draw, linked, lanes, v0, v1, v2) {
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
  // Half-open coverage: exactly one triangle owns an edge. Quantizing the
  // edge equations avoids cracks between faces calculated in opposite order.
  const fixed = value => Math.round(value * 256);
  const ax = fixed(x0), ay = fixed(y0), bx = fixed(x1), by = fixed(y1), cx = fixed(x2), cy = fixed(y2);
  const coverageArea = edge(ax, ay, bx, by, cx, cy);
  if (!coverageArea) return;
  const ccw = coverageArea > 0;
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
  function inclusive(x, y, u, v) { return (v === y ? u > x : v < y) === ccw; }
  const edge0 = inclusive(bx, by, cx, cy), edge1 = inclusive(cx, cy, ax, ay), edge2 = inclusive(ax, ay, bx, by);
  const stencil = draw.stencilBuffer && (front ? draw.front : draw.back);
  // Rejection can write stencil even on failure. Only shaders that cannot
  // discard may run those tests before shading.
  const test = stencil || (draw.depthTest && draw.depthBuffer);
  const early = test && !linked.discards, late = test && linked.discards;
  if (linked.usesFrontFacing) {
    for (let i = 0; i < lanes.length; i++) lanes[i].vars.gl_FrontFacing = front;
  }
  const pass = lanes[0].pass;
  const stride = lanes.length === 4 ? 2 : 1;
  const empty = { t: "vec4", d: [0, 0, 0, 0] };
  for (let y = minY - minY % stride; y < maxY; y += stride) {
    for (let x = minX - minX % stride; x < maxX; x += stride) {
      let mask = 0;
      for (let i = 0; i < lanes.length; i++) {
        const sx = x + (i & 1), sy = y + (i >> 1);
        const px = sx + 0.5, py = sy + 0.5;
        const b0 = edge(x1, y1, x2, y2, px, py) / area;
        const b1 = edge(x2, y2, x0, y0, px, py) / area;
        const b2 = edge(x0, y0, x1, y1, px, py) / area;
        const w0 = b0 * invW0, w1 = b1 * invW1, w2 = b2 * invW2;
        const sum = w0 + w1 + w2;
        const fx = px * 256, fy = py * 256;
        const e0 = edge(bx, by, cx, cy, fx, fy), e1 = edge(cx, cy, ax, ay, fx, fy), e2 = edge(ax, ay, bx, by, fx, fy);
        if (sx >= minX && sy >= minY && sx < maxX && sy < maxY && sum !== 0
          && (e0 === 0 ? edge0 : (e0 > 0) === ccw) && (e1 === 0 ? edge1 : (e1 > 0) === ccw) && (e2 === 0 ? edge2 : (e2 > 0) === ccw)
          && (!early || !__container_webgl_reject_fragment(draw, stencil, sx, sy, w0, w1, w2, v0, v1, v2))) {
          mask |= 1 << i;
          if (late) {
            lanes[i].w0 = w0;
            lanes[i].w1 = w1;
            lanes[i].w2 = w2;
          }
        }
        if (!mask && stride === 1) continue;
        lanes[i].step++;
        const vars = lanes[i].vars;
        vars.gl_FragColor = empty;
        if (linked.usesFragCoord) {
          const coord = vars.gl_FragCoord.d;
          coord[0] = px;
          coord[1] = py;
          coord[2] = __webgl_window_depth(draw, w0, w1, w2, v0, v1, v2);
          coord[3] = sum;
        }
        for (let v = 0; v < linked.varyings.length; v++) {
          const name = linked.varyings[v].name;
          const a = v0.varyings[name], b = v1.varyings[name], c = v2.varyings[name];
          const data = vars[name].d;
          for (let k = 0; k < a.length; k++) data[k] = (w0 * a[k] + w1 * b[k] + w2 * c[k]) / sum;
        }
      }
      if (!mask) continue;
      const statements = linked.fragmentStatements;
      if (stride === 1) {
        if (pass) {
          __webgl_write_pixel(draw, x, y, pass());
          continue;
        }
        if (__webgl_exec(statements, lanes[0])) continue;
        if (!late) {
          __webgl_write_pixel(draw, x, y, lanes[0].vars.gl_FragColor.d);
          continue;
        }
      } else {
        lanes[0].quad.step++;
        mask &= ~__webgl_quad_exec(statements, lanes, 15);
      }
      for (let i = 0; i < lanes.length; i++) {
        if (!(mask & (1 << i))) continue;
        const lane = lanes[i], sx = x + (i & 1), sy = y + (i >> 1);
        if (late && __container_webgl_reject_fragment(draw, stencil, sx, sy, lane.w0, lane.w1, lane.w2, v0, v1, v2)) continue;
        __webgl_write_pixel(draw, sx, sy, lane.vars.gl_FragColor.d);
      }
    }
  }
}
function __webgl_write_pixel(draw, x, y, color) {
  if (x < 0 || y < 0 || x >= draw.width || y >= draw.height) return;
  const offset = (y * draw.width + x) * 4;
  if (!draw.blendEnabled) {
    for (let c = 0; c < 4; c++) {
      if (draw.colorMask[c]) draw.framebuffer[offset + c] = __webgl_byte(color[c]);
    }
    return;
  }
  // Premultiplied source-over shares both factors across all channels.
  if (draw.blendSrcRgb === 1 && draw.blendSrcA === 1 && draw.blendDstRgb === 771 && draw.blendDstA === 771) {
    const keep = 1 - __webgl_clamp01(color[3]);
    for (let c = 0; c < 4; c++) {
      if (!draw.colorMask[c]) continue;
      const dst = draw.framebuffer[offset + c] / 255;
      draw.framebuffer[offset + c] = __webgl_byte(__webgl_clamp01(color[c]) + dst * keep);
    }
    return;
  }
  const alpha = __webgl_clamp01(color[3]), dstAlpha = draw.framebuffer[offset + 3] / 255;
  for (let c = 0; c < 4; c++) {
    if (!draw.colorMask[c]) continue;
    const src = __webgl_clamp01(color[c]), dst = draw.framebuffer[offset + c] / 255;
    const srcFactor = __webgl_blend_factor(c === 3 ? draw.blendSrcA : draw.blendSrcRgb, src, dst, alpha, dstAlpha);
    const dstFactor = __webgl_blend_factor(c === 3 ? draw.blendDstA : draw.blendDstRgb, src, dst, alpha, dstAlpha);
    draw.framebuffer[offset + c] = __webgl_byte(src * srcFactor + dst * dstFactor);
  }
}
function __webgl_blend_factor(mode, srcValue, dstValue, alpha, dstAlpha) {
  if (mode === 0) return 0;
  if (mode === 1) return 1;
  if (mode === 770) return alpha;
  if (mode === 771) return 1 - alpha;
  if (mode === 772) return dstAlpha;
  if (mode === 773) return 1 - dstAlpha;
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
  if (!texture.version2 && !pot && (mip || texture.wrapS !== 33071 || texture.wrapT !== 33071)) return false;
  return true;
}
function __webgl_pot(value) { return value > 0 && (value & (value - 1)) === 0; }
