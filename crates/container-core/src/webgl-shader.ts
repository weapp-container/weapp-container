// GLSL ES subset parser shared by WebGL 1 and the WebGL 2 lowering pass.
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
  let symbols = Object.create(null);
  const prelude = [];
  let wrotePosition = false;
  let wroteFrag = false;
  let discards = false, usesFragCoord = false, usesFrontFacing = false;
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
  function declare(name, type, kind, token = tokens[pos - 1]) {
    if (!name || token.t !== "id") __webgl_fail("expected a name");
    if (name.indexOf("gl_") === 0 || name === "discard") __webgl_fail("cannot declare " + name);
    if (Object.prototype.hasOwnProperty.call(symbols, name)) __webgl_fail("duplicate declaration " + name);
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
    if (name === "gl_FragCoord" && stage === "fragment") {
      usesFragCoord = true;
      return { type: "vec4", kind: "input" };
    }
    if (name === "gl_FrontFacing" && stage === "fragment") {
      usesFrontFacing = true;
      return { type: "bool", kind: "input" };
    }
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
    if (name === "abs" || name === "sign" || name === "floor" || name === "fract" || name === "sin" || name === "cos") {
      if (args.length === 1 && (__webgl_is_scalar(types[0]) || __webgl_is_vec(types[0]))) return __webgl_is_scalar(types[0]) ? "float" : types[0];
      __webgl_fail("invalid " + name);
    }
    if (name === "min" || name === "max") {
      if (args.length === 2 && __webgl_is_scalar(types[0]) && __webgl_is_scalar(types[1])) return "float";
      if (args.length === 2 && __webgl_is_vec(types[0]) && (types[0] === types[1] || __webgl_is_scalar(types[1]))) return types[0];
      __webgl_fail("invalid " + name);
    }
    if (name === "smoothstep") {
      if (args.length === 3 && __webgl_is_scalar(types[2]) && __webgl_is_scalar(types[0]) && __webgl_is_scalar(types[1])) return "float";
      if (args.length === 3 && __webgl_is_vec(types[2]) && ((types[0] === types[2] && types[1] === types[2]) || (__webgl_is_scalar(types[0]) && __webgl_is_scalar(types[1])))) return types[2];
      __webgl_fail("invalid smoothstep");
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
    if (tok.t === "num") { next(); return { k: "num", d: [tok.v], t: "float" }; }
    if (accept("(")) {
      const expr = parseExpr();
      expect(")");
      return maybeSwizzle(expr);
    }
    if (tok.t !== "id") __webgl_fail("unexpected token '" + tok.v + "'");
    const name = next().v;
    if (name === "true" || name === "false") return { k: "bool", v: name === "true", t: "bool" };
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
      const fn = helpers[name];
      if (fn) {
        if (fn.types.length !== args.length || fn.types.some((type, i) => !__webgl_same_type(type, args[i].t))) __webgl_fail("invalid arguments to " + name);
        // GLSL arguments have value semantics. Multiple tests and texture
        // taps using a single argument should not repeat its computation.
        const inputs = args.map(x => x.k === "num" || x.k === "var" ? x : { k: "input", x, slot: inputCount++, t: x.t });
        return maybeSwizzle(expand(fn.expr, inputs, new Map()));
      }
      const type = callType(name, args);
      if (!type) __webgl_fail("function " + name + " is not in the software GLSL subset");
      return maybeSwizzle({ k: "call", name: name, args: args, t: type });
    }
    const symbol = lookup(name);
    if (symbol.kind === "param") return maybeSwizzle({ k: "param", index: symbol.index, t: symbol.type });
    return maybeSwizzle({ k: "var", name: symbol.slot || name, t: symbol.type });
  }
  function parseUnary() {
    if (accept("+")) return parseUnary();
    if (accept("-")) {
      const expr = parseUnary();
      if (!__webgl_is_vec(expr.t) && !__webgl_is_scalar(expr.t)) __webgl_fail("cannot negate " + expr.t);
      return { k: "un", op: "-", x: expr, t: __webgl_is_scalar(expr.t) ? "float" : expr.t };
    }
    if (accept("!")) return { k: "not", x: boolean(parseUnary()), t: "bool" };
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
  function parseComparison() {
    let condition = parseAdd();
    const op = peek().v;
    if (op === "<" || op === ">" || op === "<=" || op === ">=" || op === "==" || op === "!=") {
      next();
      const right = parseAdd();
      const boolEquality = (op === "==" || op === "!=") && condition.t === "bool" && right.t === "bool";
      if (!boolEquality && (!__webgl_is_scalar(condition.t) || !__webgl_is_scalar(right.t))) __webgl_fail("comparison requires scalars");
      condition = { k: "compare", op, l: condition, r: right, t: "bool" };
    }
    return condition;
  }
  function boolean(expr) {
    if (expr.t !== "bool") __webgl_fail("conditional requires a boolean");
    return expr;
  }
  function parseAnd() {
    let left = parseComparison();
    while (accept("&&")) left = { k: "and", l: boolean(left), r: boolean(parseComparison()), t: "bool" };
    return left;
  }
  function parseExpr() {
    let condition = parseAnd();
    while (accept("||")) condition = { k: "or", l: boolean(condition), r: boolean(parseAnd()), t: "bool" };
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
  // Pure helpers lower to the same expression IR as a ternary. Clone per
  // call so derivative sampling cannot share a UV cache between call sites.
  // Bound substitution work before creating nodes; no dynamic code or loops.
  const helpers = Object.create(null);
  let expansion = 20000, inputCount = 0;
  function expand(expr, args, slots) {
    if (--expansion < 0) __webgl_fail("helper expansion is too large");
    if (expr.k === "param") return args ? expand(args[expr.index], null) : expr;
    const copy = { ...expr };
    if (args && expr.k === "input") {
      if (!slots.has(expr.slot)) slots.set(expr.slot, inputCount++);
      copy.slot = slots.get(expr.slot);
    }
    for (const key of ["x", "l", "r", "condition", "yes", "no"]) {
      if (expr[key]) copy[key] = expand(expr[key], args, slots);
    }
    if (expr.args) copy.args = expr.args.map(item => expand(item, args, slots));
    return copy;
  }
  function condition() {
    expect("(");
    const test = boolean(parseExpr());
    expect(")");
    return test;
  }
  function parseHelper(type) {
    const name = next().v;
    if (helpers[name] || symbols[name] || isType(name) || name === "main" || name === "discard" || name.startsWith("gl_") || type === "sampler2D") __webgl_fail("invalid helper " + name);
    expect("(");
    const outer = symbols;
    symbols = Object.create(outer);
    const types = [];
    if (!accept(")")) {
      do {
        accept("in");
        const paramType = next().v;
        if (!isType(paramType) || paramType === "sampler2D") __webgl_fail("invalid parameter type");
        const param = next().v;
        declare(param, paramType, "param");
        symbols[param].index = types.length;
        types.push(paramType);
      } while (accept(","));
      expect(")");
    }
    expect("{");
    function result() {
      const block = accept("{");
      expect("return");
      const value = parseInitializer(type);
      expect(";");
      if (block) expect("}");
      return value;
    }
    let expr;
    if (accept("if")) {
      const test = condition();
      const yes = result();
      accept("else");
      expr = { k: "select", condition: test, yes, no: result(), t: type };
    } else expr = result();
    expect("}");
    helpers[name] = { types, expr };
    symbols = outer;
  }
  let serial = 0;
  function block() {
    const outer = symbols;
    symbols = Object.create(outer);
    const statements = parseStatements(!accept("{"));
    symbols = outer;
    return statements;
  }
  function parseStatements(single = false) {
    const list = [];
    let first = true;
    while (single ? first : !accept("}")) {
      first = false;
      if (accept("if")) {
        const test = condition();
        const yes = block();
        list.push({ k: "if", test, yes, no: accept("else") ? block() : [] });
        continue;
      }
      if (!peek() || peek().t === "eof") __webgl_fail("unterminated main");
      if (accept(";")) continue;
      const word = peek().v;
      if (accept("discard")) {
        if (stage !== "fragment") __webgl_fail("discard belongs in the fragment shader");
        expect(";");
        discards = true;
        list.push({ k: "discard" });
        continue;
      }
      if (word === "for" || word === "while" || word === "do" || word === "return" || word === "switch" || word === "struct" || word === "layout") {
        __webgl_fail(word + " is not supported");
      }
      const isConst = accept("const");
      if (peek().v === "lowp" || peek().v === "mediump" || peek().v === "highp") next();
      if (peek().t === "id" && (isType(peek().v) || peek().v === "bool")) {
        const type = next().v;
        if (type === "sampler2D") __webgl_fail("local samplers are not supported");
        do {
          const name = next().v;
          const declaration = tokens[pos - 1];
          let init = null;
          if (accept("=")) init = parseInitializer(type);
          else if (isConst) __webgl_fail(name + " requires an initializer");
          declare(name, type, isConst ? "const" : "local", declaration);
          const slot = symbols[name].slot = "$" + serial++;
          list.push({ k: "decl", name: slot, type, init });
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
        if (new Set(mask).size !== mask.length) __webgl_fail("repeated component in assignment");
      }
      if (!writable(symbol)) __webgl_fail("cannot assign to " + name);
      const target = mask ? maskType(mask) : symbol.type;
      const op = next().v;
      if (!["=", "+=", "-=", "*=", "/="].includes(op)) __webgl_fail("expected assignment");
      let expr = parseExpr();
      expect(";");
      if (op !== "=") {
        const current = { k: "var", name: symbol.slot || name, t: symbol.type };
        const left = mask ? { k: "swiz", x: current, mask, t: target } : current;
        expr = { k: "bin", op: op[0], l: left, r: expr, t: __webgl_bin_type(op[0], target, expr.t) };
      }
      if (!__webgl_same_type(target, expr.t)) __webgl_fail("cannot assign " + expr.t + " to " + target);
      if (name === "gl_Position") wrotePosition = true;
      if (name === "gl_FragColor") wroteFrag = true;
      list.push({ k: "store", name: symbol.slot || name, mask, expr });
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
      if (stage === "fragment" && !wroteFrag && !discards) __webgl_fail("fragment shader must write gl_FragColor or discard");
      return { ok: true, log: "", kind: stage, attributes, uniforms, varyings, statements: body, discards, usesFragCoord, usesFrontFacing };
    }
    if (accept("invariant")) continue;
    const isConst = accept("const");
    let storage = null;
    if (!isConst && (peek().v === "attribute" || peek().v === "uniform" || peek().v === "varying")) storage = next().v;
    if (peek().v === "lowp" || peek().v === "mediump" || peek().v === "highp") next();
    if (!peek() || !isType(peek().v)) __webgl_fail("unsupported declaration '" + (peek() ? peek().v : "eof") + "'");
    const type = next().v;
    if (!storage && !isConst && peek().t === "id" && tokens[pos + 1].v === "(") { parseHelper(type); continue; }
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

// Lower straight-line stages once per link. Assignments produce fresh result
// slots, so aliases and simultaneous swizzles observe the previous value.
// Control flow with side effects and helper inputs use the lane interpreter.
function __webgl_stage(statements, vars, uniforms) {
  const ops = [];
  function branch(expr) {
    const start = ops.length;
    const value = expression(expr);
    if (!value) return null;
    const body = ops.splice(start);
    return () => {
      for (let i = 0; i < body.length; i++) body[i]();
      return value;
    };
  }
  function expression(expr) {
    if (expr.k === "num") return expr.d;
    if (expr.k === "var") return vars[expr.name] || uniforms[expr.name]?.data;
    if (expr.k === "bool") return [Number(expr.v)];
    const n = expr.t === "bool" ? 1 : __webgl_type_size(expr.t);
    const out = new Float64Array(n);
    if (expr.k === "select") {
      const test = expression(expr.condition), yes = branch(expr.yes), no = branch(expr.no);
      if (!test || !yes || !no) return null;
      ops.push(() => out.set(test[0] ? yes() : no()));
    } else if (expr.k === "swiz" || expr.k === "un") {
      const src = expression(expr.x), mask = expr.mask;
      if (!src) return null;
      ops.push(mask
        ? () => { for (let i = 0; i < n; i++) out[i] = src[mask[i]]; }
        : () => { for (let i = 0; i < n; i++) out[i] = -src[i]; });
    } else if (expr.k === "ctor") {
      const args = expr.args.map(expression);
      if (args.some(x => !x)) return null;
      if (args.length === 1 && args[0].length === 1) {
        const step = expr.t === "mat4" ? 5 : expr.t === "mat2" ? 3 : 1;
        ops.push(() => { for (let i = 0; i < n; i += step) out[i] = args[0][0]; });
      } else {
        ops.push(() => {
          let offset = 0;
          for (let i = 0; i < args.length; i++) {
            const arg = args[i];
            for (let j = 0; j < arg.length; j++) out[offset++] = arg[j];
          }
        });
      }
    } else if (expr.k === "call") {
      const args = expr.args.map(expression);
      if (args.some(x => !x)) return null;
      const [a, b, c] = args, name = expr.name;
      if (__webgl_component_call(name)) ops.push(() => __webgl_each(name, a, b, c, out));
      else if (name === "clamp") ops.push(() => __webgl_clamp_vector(a, b, c, out));
      else if (name === "normalize" || name === "length") {
        ops.push(() => {
          let length = 0;
          for (let i = 0; i < a.length; i++) length += a[i] * a[i];
          length = Math.sqrt(length);
          if (name === "length") out[0] = length;
          else for (let i = 0; i < n; i++) out[i] = length ? a[i] / length : 0;
        });
      } else if (name === "step") {
        ops.push(() => { for (let i = 0; i < n; i++) out[i] = b[i] < a[a.length === 1 ? 0 : i] ? 0 : 1; });
      } else {
        if (name === "texture2D") return null;
        const fn = name === "fract" ? x => x - Math.floor(x) : Math[name];
        ops.push(() => { for (let i = 0; i < n; i++) out[i] = fn(a[i]); });
      }
    } else if (expr.k === "bin" || expr.k === "compare") {
      const a = expression(expr.l), b = expression(expr.r);
      if (!a || !b) return null;
      if (expr.k === "compare") {
        ops.push(() => { out[0] = __webgl_compare(expr.op, a[0], b[0]); });
      } else if (expr.l.t === "mat2" || expr.l.t === "mat4" || expr.r.t === "mat4") {
        const size = expr.l.t === "mat2" ? 2 : 4;
        const rows = expr.l.t === "vec4" ? 1 : size, columns = expr.r.t === "mat4" ? size : 1;
        ops.push(() => {
          for (let col = 0; col < columns; col++) for (let row = 0; row < rows; row++) {
            let sum = 0;
            for (let k = 0; k < size; k++) sum += a[k * rows + row] * b[col * size + k];
            out[col * rows + row] = sum;
          }
        });
      } else ops.push(__webgl_vector_kernel(expr.op, a, b, out));
    } else return null;
    return out;
  }
  for (const stmt of statements) {
    if (stmt.k !== "decl" && stmt.k !== "store") return null;
    const src = stmt.k === "decl" ? stmt.init : stmt.expr;
    const result = src ? expression(src) : new Float64Array(stmt.type === "bool" ? 1 : __webgl_type_size(stmt.type));
    if (!result) return null;
    if (!stmt.mask) vars[stmt.name] = result;
    else {
      const old = vars[stmt.name], out = new Float64Array(old.length), mask = stmt.mask;
      ops.push(() => {
        for (let i = 0; i < out.length; i++) out[i] = old[i];
        for (let i = 0; i < mask.length; i++) out[mask[i]] = result[i];
      });
      vars[stmt.name] = out;
    }
  }
  return () => { for (let i = 0; i < ops.length; i++) ops[i](); };
}
