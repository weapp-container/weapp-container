// Optional CPU bridge. Keep the callable out of guest globals and programs.
// Record the same values, guard identities and already clipped vertices used
// by the JS pass. No shader source, host IDs or retained buffers cross here.
const __container_cpu_filter = (function() {
  const invoke = globalThis.__container_host_cpu_filter;
  delete globalThis.__container_host_cpu_filter;
  if (typeof invoke !== "function") return null;
  const Words = Float64Array, Pixels = Uint8Array, Table = Map;
  const get = Function.call.bind(Map.prototype.get);
  const set = Function.call.bind(Map.prototype.set);
  const append = Function.call.bind(Array.prototype.push);
  const copy = Function.call.bind(Pixels.prototype.set);
  const typed = Object.getPrototypeOf(Pixels.prototype);
  const getter = (proto, name) => Function.call.bind(Object.getOwnPropertyDescriptor(proto, name).get);
  const buffer = getter(typed, "buffer"), offset = getter(typed, "byteOffset");
  const length = getter(ArrayBuffer.prototype, "byteLength");
  const define = Object.defineProperty;
  const floor = Math.floor, ceil = Math.ceil, min = Math.min, max = Math.max;
  // Wire v2: same register encoding; the result contains only the requested rect.
  // Indices are backwards only. The Rust decoder checks every width and bound.
  const arithmetic = { "+":3, "-":4, "*":5, "/":6, min:7, max:8, dot:9, mix:10, smoothstep:11 };
  const comparisons = { "<":12, ">":13, "<=":14, ">=":15, "==":16, "!=":17 };
  return function(draw, linked, env) {
    const w = draw.width, h = draw.height, vp = draw.viewport;
    if (!w || !h || w * h > 1048576 || draw.count > 1536 || linked.varyings.length > 8
      || linked.discards || linked.usesFrontFacing || linked.usesFragCoord || draw.cullEnabled
      || draw.stencilBuffer || (draw.depthTest && draw.depthBuffer)) return null;
    if (draw.blendEnabled && (draw.blendSrcRgb !== 1 || draw.blendSrcA !== 1
      || draw.blendDstRgb !== 771 || draw.blendDstA !== 771)) return null;
    const s = draw.scissorEnabled ? draw.scissor : vp;
    const x = Math.max(0, vp[0], s[0]), y = Math.max(0, vp[1], s[1]);
    const right = Math.min(w, vp[0]+vp[2], s[0]+s[2]), top = Math.min(h, vp[1]+vp[3], s[1]+s[3]);
    if (right <= x || top <= y) return null;
    const ids = new Table(), textures = new Table();
    let next = 0, color = -1, valid = true;
    const tape = [], images = [buffer(draw.framebuffer)], verts = [];
    const header = [2, w, h, x, y, right, top, 0, +draw.blendEnabled, linked.varyings.length];
    for (let i = 0; i < 4; i++) if (draw.colorMask[i]) header[7] |= 1 << i;
    for (const v of linked.varyings) {
      const data = env.vars[v.name].d;
      append(header, data.length);
      set(ids, data, next++);
    }
    // Fixed-width operands go straight to the tape. Avoid a rest array
    // and another spread for every scalar instruction in the draw.
    function emit(dest, op, a, b, c, d) {
      if (next === 256) valid = false;
      if (dest != null) set(ids, dest, next);
      if (d !== undefined) append(tape, op, a, b, c, d);
      else if (c !== undefined) append(tape, op, a, b, c);
      else if (b !== undefined) append(tape, op, a, b);
      else append(tape, op, a);
      return next++;
    }
    function vector(dest, op, width, items) {
      const id = emit(dest, op, width);
      for (let i = 0; i < items.length; i++) append(tape, items[i]);
      return id;
    }
    function ref(d) {
      const known = get(ids, d);
      if (known !== undefined) return known;
      // Constant expression folded by the JS planner.
      return vector(d, 0, d.length, d);
    }
    function source(image) {
      const slot = get(textures, image);
      if (slot !== undefined) return slot;
      const index = images.length - 1;
      if (index >= 8 || !image.data || offset(image.data)) { valid = false; return 0; }
      set(textures, image, index);
      append(header, image.width, image.height, image.wrapS, image.wrapT, +(image.magFilter === 9729));
      // Appending through an inherited numeric setter would publish a private
      // texture buffer. Define an own element, as the canvas bridge does.
      define(images, images.length, { __proto__: null, value: buffer(image.data), enumerable: true });
      return index;
    }
    // Guards are encoded as register + 1. Zero is an unconditional tap.
    function branch(parent, test, when) {
      let id = get(ids, test);
      if (!when) id = emit(null, 20, id);
      if (parent) id = emit(null, 18, parent - 1, id);
      return id + 1;
    }
    function vertex(v) {
      if (verts.length >= 1536 || !(v.w > 0)) { valid = false; return; }
      append(verts, v);
    }
    return {
      binary(d, name, a, b, c) {
        if (c) emit(d, arithmetic[name], ref(a.d), ref(b.d), ref(c.d));
        else emit(d, arithmetic[name], ref(a.d), ref(b.d));
      },
      gather(d, args, mask) {
        const parts = [];
        if (mask) {
          const a = ref(args[0].d);
          for (const i of mask) append(parts, a, i);
        } else {
          for (const input of args) {
            const a = ref(input.d);
            for (let i = 0; i < input.d.length; i++) append(parts, a, i);
          }
          if (parts.length === 2) while (parts.length < 2*d.length) append(parts, parts[0], 0);
        }
        vector(d, 1, d.length, parts);
      },
      negate(d, a) { emit(d, 2, ref(a.d)); },
      matrix(d, m, v) {
        // GLSL matrices are column-major. Reuse the validated row dot and
        // gather operations rather than introducing arbitrary matrix memory.
        const parts = [], input = ref(v);
        for (let i = 0; i < 4; i++) {
          const row = emit(null, 0, 4);
          append(tape, m[i], m[i+4], m[i+8], m[i+12]);
          append(parts, emit(null, 9, row, input), 0);
        }
        vector(d, 1, 4, parts);
      },
      clamp(d, x, lo, hi) {
        const lower = emit(null, 8, ref(x), ref(lo));
        emit(d, 7, lower, ref(hi));
      },
      update(d, check, old, value, mask) {
        const src = ref(old), rhs = ref(value), parts = [];
        for (let i = 0; i < d.length; i++) {
          const j = mask.indexOf(i);
          if (j < 0) append(parts, src, i);
          else append(parts, rhs, j);
        }
        const changed = vector(null, 1, d.length, parts);
        emit(d, 22, get(ids, check), changed, src);
      },
      compare(test, op, a, i, b, j) { emit(test, comparisons[op], ref(a.d), i, ref(b.d), j); },
      logic(test, op, a, b) { emit(test, op === "and" ? 18 : 19, get(ids, a), get(ids, b)); },
      branch,
      sample(d, bound, guard, border) {
        // Each sampler-choice arm conditionally replaces the preceding arm.
        const previous = get(ids, d);
        const fallback = border ? ref(border) + 1 : previous === undefined ? 0 : previous + 1;
        emit(d, 21, source(bound.texture), ref(bound.xy), guard, fallback);
      },
      finish(d) { color = ref(d); },
      triangle(a,b,c) { vertex(a); vertex(b); vertex(c); },
      submit() {
        if (!valid || !verts.length || color < 0 || offset(draw.framebuffer)) return false;
        let stride = 3;
        for (let i = 0; i < linked.varyings.length; i++) stride += header[10+i];
        const size = header.length + tape.length + 3 + verts.length * stride;
        if (size > 32768) return false;
        const words = new Words(size);
        copy(words, header);
        let cursor = header.length;
        words[cursor++] = next - linked.varyings.length;
        copy(words, tape, cursor);
        cursor += tape.length;
        words[cursor++] = color;
        words[cursor++] = verts.length;
        // Match the rasterizer: projected bounds before subpixel rounding,
        // intersected with the viewport, target and current scissor.
        let left = right, bottom = top, endX = x, endY = y;
        for (const v of verts) {
          const px = (v.x / v.w * 0.5 + 0.5) * vp[2] + vp[0];
          const py = (v.y / v.w * 0.5 + 0.5) * vp[3] + vp[1];
          if (px < left) left = px;
          if (py < bottom) bottom = py;
          if (px > endX) endX = px;
          if (py > endY) endY = py;
          words[cursor++] = px;
          words[cursor++] = py;
          words[cursor++] = 1 / v.w;
          for (const varying of linked.varyings) {
            const value = v.varyings[varying.name];
            copy(words, value, cursor);
            cursor += value.length;
          }
        }
        words[3] = left = max(x, floor(left));
        words[4] = bottom = max(y, floor(bottom));
        words[5] = endX = min(right, ceil(endX));
        words[6] = endY = min(top, ceil(endY));
        if (left >= endX || bottom >= endY) return false;
        const rowBytes = (endX - left) * 4, rows = endY - bottom;
        const result = invoke(buffer(words), images);
        if (!result || length(result) !== rowBytes * rows) return false;
        if (rowBytes === w * 4 && rows === h) {
          // Adopt the transferred allocation. The next pass borrows this same
          // storage; no shadow image or host-side texture cache is required.
          draw.framebuffer = new Pixels(result);
        } else if (rowBytes === w * 4 || rows === 1) {
          copy(draw.framebuffer, new Pixels(result), (bottom * w + left) * 4);
        } else {
          for (let i = 0; i < rows; i++) {
            const row = new Pixels(result, i * rowBytes, rowBytes);
            copy(draw.framebuffer, row, ((bottom + i) * w + left) * 4);
          }
        }
        return true;
      }
    };
  };
})();

// Bind a single-lane texture pass once per draw. Each written value gets a
// distinct register: a later assignment cannot change an earlier operand.
// No generated source, no references retained across draws. Unsupported IR,
// derivative quads and side effects keep the regular interpreter.
function __webgl_texture_pass(linked, env) {
  const filter = env.filter;
  if (linked.discards || linked.usesFrontFacing || env.quad) return null;
  const statements = linked.fragmentStatements;
  for (const s of statements) if (s.mask) return null;
  const vars = Object.create(null);
  for (const v of linked.varyings) vars[v.name] = { d: env.vars[v.name].d, varying: true };
  if (linked.usesFragCoord) vars.gl_FragCoord = { d: env.vars.gl_FragCoord.d, varying: true };
  // Limit preparation independently of the shader's compile-time limits.
  let remaining = 1024;
  let guarded = false;
  const ops = [];
  const inputs = new Map();
  function register(d, varying, run) {
    if (varying) ops.push(run);
    else run();
    return { d, varying };
  }
  function read(expr) {
    if (--remaining < 0) return null;
    if (expr.k === "num") return expr;
    if (expr.k === "var") return vars[expr.name] || env.vars[expr.name];
    if (expr.k === "input") {
      if (!inputs.has(expr.slot)) inputs.set(expr.slot, read(expr.x));
      return inputs.get(expr.slot);
    }
    const n = __webgl_type_size(expr.t);
    if (!n || n > 4 || expr.t === "mat2") return null;
    const d = __webgl_zero_list(n);
    if (expr.k === "swiz" || expr.k === "un") {
      const x = read(expr.x);
      if (!x) return null;
      const a = x.d, mask = expr.mask;
      if (filter && x.varying) {
        if (mask) filter.gather(d, [x], mask);
        else filter.negate(d, x);
      }
      return register(d, x.varying, mask
        ? () => { for (let i = 0; i < n; i++) d[i] = a[mask[i]]; }
        : () => { for (let i = 0; i < n; i++) d[i] = -a[i]; });
    }
    if (expr.k === "bin") {
      if (expr.l.t === "mat4" && expr.r.t === "vec4" && expr.op === "*") {
        const m = read(expr.l), v = read(expr.r);
        if (!m || m.varying || !v) return null;
        if (filter && v.varying) filter.matrix(d, m.d, v.d);
        return register(d, v.varying, () => __webgl_mul_mv(m.d, v.d, d));
      }
      if (expr.l.t === "mat2" || expr.l.t === "mat4" || expr.r.t === "mat4") return null;
      const a = read(expr.l), b = read(expr.r);
      if (!a || !b) return null;
      if (filter && (a.varying || b.varying)) filter.binary(d, expr.op, a, b);
      return register(d, a.varying || b.varying, __webgl_vector_kernel(expr.op, a.d, b.d, d));
    }
    if (expr.k === "ctor") {
      const args = expr.args.map(read);
      if (args.some(x => !x)) return null;
      const varying = args.some(x => x.varying);
      if (filter && varying) filter.gather(d, args);
      return register(d, varying, () => {
        if (args.length === 1 && args[0].d.length === 1) d.fill(args[0].d[0]);
        else {
          let offset = 0;
          for (let i = 0; i < args.length; i++) {
            const data = args[i].d;
            for (let j = 0; j < data.length; j++) d[offset++] = data[j];
          }
        }
      });
    }
    if (expr.k === "call" && expr.name === "clamp") {
      const x = read(expr.args[0]), lo = read(expr.args[1]), hi = read(expr.args[2]);
      if (!x || !lo || !hi) return null;
      const varying = x.varying || lo.varying || hi.varying;
      if (filter && varying) filter.clamp(d, x.d, lo.d, hi.d);
      return register(d, varying, () => __webgl_clamp_vector(x.d, lo.d, hi.d, d));
    }
    if (expr.k === "call" && __webgl_component_call(expr.name)) {
      const a = read(expr.args[0]), b = read(expr.args[1]);
      const c = expr.args.length === 3 ? read(expr.args[2]) : null;
      if (!a || !b || (expr.args.length === 3 && !c)) return null;
      const varying = a.varying || b.varying || c?.varying;
      if (filter && varying) filter.binary(d, expr.name, a, b, c);
      return register(d, varying, () => __webgl_each(expr.name, a.d, b.d, c?.d, d));
    }
    // Compiling a dependent read under a short-circuit or ternary would
    // schedule it even for pixels outside the guard. Keep those programs
    // on the interpreter, including nested guards in helper arguments.
    if (guarded) return null;
    if (expr.k === "call" && expr.name === "texture2D") return sample(expr, d);
    if (expr.k === "select") {
      const yes = expr.yes.k === "call" && expr.yes.name === "texture2D";
      const fetch = yes ? expr.yes : expr.no, border = yes ? expr.no : expr.yes;
      if (fetch.k !== "call" || fetch.name !== "texture2D") return null;
      guarded = true;
      const check = condition(expr.condition);
      const fill = read(border);
      if (!check || !fill || fill.varying) return null;
      const result = sample(fetch, d, check, yes, fill.d);
      guarded = false;
      return result;
    }
    return null;
  }
  function condition(expr) {
    if (--remaining < 0) return null;
    if (expr.k === "or" || expr.k === "and") {
      const a = condition(expr.l), b = condition(expr.r);
      if (!a || !b) return null;
      const test = expr.k === "or" ? () => a() || b() : () => a() && b();
      if (filter) filter.logic(test, expr.k, a, b);
      return test;
    }
    if (expr.k !== "compare" || expr.l.t === "bool") return null;
    // Read scalar swizzles in place. Border tests commonly compare several
    // components of the same coordinate; none need a temporary vector.
    const l = expr.l, r = expr.r;
    const a = read(l.k === "swiz" ? l.x : l), b = read(r.k === "swiz" ? r.x : r);
    if (!a || !b) return null;
    const i = l.k === "swiz" ? l.mask[0] : 0, j = r.k === "swiz" ? r.mask[0] : 0;
    // Bind the component reads and operator once. Deep short-circuit guards
    // are evaluated per tap, not just once per fragment.
    const test = compare(expr.op, a.d, i, b.d, j);
    if (filter && test) filter.compare(test, expr.op, a, i, b, j);
    return test;
  }
  function compare(op, x, i, y, j) {
    switch (op) {
      case "<": return () => x[i] < y[j];
      case ">": return () => x[i] > y[j];
      case "<=": return () => x[i] <= y[j];
      case ">=": return () => x[i] >= y[j];
      case "==": return () => x[i] === y[j];
      case "!=": return () => x[i] !== y[j];
      default: return null;
    }
  }
  function bindSample(expr) {
    const unit = env.samplers[expr.args[0].name];
    const texture = unit >= 0 && unit < env.textures.length ? env.textures[unit] : null;
    if (!__webgl_texture_complete(texture) || texture.minFilter !== texture.magFilter) return null;
    const uv = read(expr.args[1]);
    return uv && { texture, xy: uv.d, linear: texture.magFilter === 9729, varying: uv.varying };
  }
  function sample(expr, d, check, when, border) {
    const bound = bindSample(expr);
    if (!bound) return null;
    const { texture, xy, linear } = bound;
    if (filter && (check || bound.varying)) {
      filter.sample(d, bound, check ? filter.branch(0, check, when) : 0, border);
    }
    return register(d, !!check || bound.varying, () => {
      if (check && check() !== when) {
        for (let i = 0; i < 4; i++) d[i] = border[i];
      } else __webgl_filter_level(texture, 0, xy, linear, d);
    });
  }
  // Ordered sampler selection: every path must assign exactly one whole
  // value to the same destination. Only the selected texture is sampled.
  function choose(node, result, guard = 0) {
    if (--remaining < 0) return null;
    if (node.k === "if") {
      if (node.yes.length !== 1 || node.no.length !== 1) return null;
      const test = condition(node.test);
      if (!test) return null;
      const yes = choose(node.yes[0], result, filter ? filter.branch(guard, test, true) : 0);
      const no = choose(node.no[0], result, filter ? filter.branch(guard, test, false) : 0);
      if (!yes || !no) return null;
      return () => { if (test()) yes(); else no(); };
    }
    if (node.k !== "store" || node.mask || (result.name && node.name !== result.name)) return null;
    const expr = node.expr;
    if (expr.k !== "call" || expr.name !== "texture2D") return null;
    const start = ops.length;
    const bound = bindSample(expr);
    if (!bound) return null;
    if (filter) filter.sample(result.d, bound, guard);
    result.name = node.name;
    // UV transforms (e.g. atlas swizzles) belong to this arm only.
    const local = start < ops.length ? ops.splice(start) : null;
    const { texture, xy, linear } = bound;
    return () => {
      if (local) for (let i = 0; i < local.length; i++) local[i]();
      __webgl_filter_level(texture, 0, xy, linear, result.d);
    };
  }
  // A conditional write to vector components becomes a fresh value. No
  // lookup is allowed in its guarded expression. Preserve aliases of old.
  function update(node, store) {
    const previous = vars[store.name];
    if (!previous) return false;
    const check = condition(node.test), rhs = read(store.expr);
    if (!check || !rhs) return false;
    const mask = store.mask, old = previous.d, d = __webgl_zero_list(old.length);
    if (filter) filter.update(d, check, old, rhs.d, mask);
    vars[store.name] = register(d, true, () => {
      for (let i = 0; i < old.length; i++) d[i] = old[i];
      if (check()) for (let i = 0; i < mask.length; i++) d[mask[i]] = rhs.d[i];
    });
    return true;
  }
  for (const s of statements) {
    if (s.k === "if" && s.yes.length === 1 && !s.no.length && s.yes[0].mask) {
      guarded = true;
      if (!update(s, s.yes[0])) return null;
      guarded = false;
      continue;
    }
    if (s.k === "if") {
      const result = { d: [0, 0, 0, 0], name: null, varying: true };
      guarded = true;
      const run = choose(s, result);
      if (!run) return null;
      guarded = false;
      ops.push(run);
      vars[result.name] = result;
      continue;
    }
    if (s.k === "decl" && !s.init) continue;
    const value = read(s.init || s.expr);
    if (!value) return null;
    vars[s.name] = value;
  }
  const color = vars.gl_FragColor;
  if (!color) return null;
  if (filter) filter.finish(color.d);
  return () => {
    for (let i = 0; i < ops.length; i++) ops[i]();
    return color.d;
  };
}
