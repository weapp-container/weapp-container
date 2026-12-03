// Software WebAssembly for the QuickJS mini-game bootstrap. QuickJS has no
// wasm engine, so this interprets a deterministic subset and installs it only
// when `WebAssembly` is missing. A native engine, including V8, keeps its
// own WebAssembly and is left unchanged. `WXWebAssembly` is the WeChat
// mini-game name adapters look up, installed with this interpreter.
//
// The subset is the WebAssembly 1.0 instruction set, plus multi-value blocks,
// sign-extension, non-trapping float-to-int, typed select, memory.copy and
// memory.fill. SIMD, threads, shared memory, exception handling, tail calls,
// GC, reference values other than funcref, and passive bulk-memory segments
// fail compilation with a log. A module larger than 16 MiB is rejected.
// Memories stop at 1024 pages (64 MiB). grow() replaces `.buffer` and cannot
// detach the previous ArrayBuffer. One JavaScript entry stops after 8e6
// steps or 128 nested calls. `.wasm.br` is not decompressed.
const __container_install_webassembly = (function() {
  const I32 = 0x7f, I64 = 0x7e, F32 = 0x7d, F64 = 0x7c, FUNCREF = 0x70, EMPTY = 0x40;
  const PAGE = 65536;
  const MAX_PAGES = 1024;
  const MAX_TABLE = 100000;
  const MAX_BYTES = 16 * 1024 * 1024;
  const MAX_FUNCS = 100000;
  const MAX_DEPTH = 128;
  const MAX_STEPS = 8000000;
  const MAX_INSTR = 1000000;
  const ORDER = [1, 2, 3, 4, 5, 6, 7, 8, 9, 12, 10, 11];
  const TYPE_NAME = { 0x7f: "i32", 0x7e: "i64", 0x7d: "f32", 0x7c: "f64" };
  const NAME_TYPE = { i32: I32, i64: I64, f32: F32, f64: F64 };
  let active = null;

  function makeError(name) {
    function WasmError(message) {
      if (!(this instanceof WasmError)) return new WasmError(message);
      this.name = name;
      this.message = message == null ? "" : String(message);
    }
    WasmError.prototype = Object.create(Error.prototype);
    WasmError.prototype.constructor = WasmError;
    WasmError.prototype.toString = function() { return this.name + ": " + this.message; };
    return WasmError;
  }
  function withActive(ctx, run) {
    const previous = active;
    active = ctx;
    try { return run(); }
    finally { active = previous; }
  }
  function trap(message) { throw new active.RuntimeError(message); }
  function zero(type) { return type === I64 ? 0n : 0; }
  function isValType(byte) { return byte === I32 || byte === I64 || byte === F32 || byte === F64; }

  function Reader(data, pc, end) {
    this.data = data;
    this.pc = pc || 0;
    this.end = end == null ? data.length : end;
  }
  Reader.prototype.remaining = function() { return this.end - this.pc; };
  Reader.prototype.u8 = function() {
    if (this.pc >= this.end) throw this.fail;
    return this.data[this.pc++];
  };
  Reader.prototype.peek = function() {
    if (this.pc >= this.end) throw this.fail;
    return this.data[this.pc];
  };
  Reader.prototype.take = function(n) {
    if (n < 0 || this.pc + n > this.end) throw this.fail;
    const out = this.data.subarray(this.pc, this.pc + n);
    this.pc += n;
    return out;
  };
  Reader.prototype.sub = function(n) {
    if (n < 0 || this.pc + n > this.end) throw this.fail;
    const child = new Reader(this.data, this.pc, this.pc + n);
    child.fail = this.fail;
    this.pc += n;
    return child;
  };
  function readLeb(reader, signed, bits) {
    let result = 0n;
    let shift = 0n;
    const maxBytes = Math.ceil(bits / 7);
    for (let i = 0; i < maxBytes; i++) {
      const byte = reader.u8();
      result |= BigInt(byte & 0x7f) << shift;
      shift += 7n;
      if ((byte & 0x80) === 0) {
        if (signed && (byte & 0x40) !== 0 && shift < BigInt(bits)) result |= -1n << shift;
        const value = signed ? BigInt.asIntN(bits, result) : BigInt.asUintN(bits, result);
        return bits <= 32 ? Number(value) : value;
      }
    }
    throw reader.fail;
  }
  function u32(reader) { return readLeb(reader, false, 32); }
  function s32(reader) { return readLeb(reader, true, 32); }
  function s64(reader) { return readLeb(reader, true, 64); }
  function readVec(reader, item) {
    const count = u32(reader);
    if (count > MAX_FUNCS) throw reader.fail;
    const out = [];
    for (let i = 0; i < count; i++) out.push(item(reader, i));
    return out;
  }
  function readName(reader) {
    const bytes = reader.take(u32(reader));
    let out = "";
    for (let i = 0; i < bytes.length; i++) {
      const c = bytes[i];
      if (c < 0x80) { out += String.fromCharCode(c); continue; }
      if ((c & 0xe0) === 0xc0 && i + 1 < bytes.length) {
        out += String.fromCharCode(((c & 0x1f) << 6) | (bytes[++i] & 0x3f));
        continue;
      }
      if ((c & 0xf0) === 0xe0 && i + 2 < bytes.length) {
        const code = ((c & 0x0f) << 12) | ((bytes[++i] & 0x3f) << 6) | (bytes[++i] & 0x3f);
        out += String.fromCharCode(code);
        continue;
      }
      if ((c & 0xf8) === 0xf0 && i + 3 < bytes.length) {
        let code = ((c & 0x07) << 18) | ((bytes[++i] & 0x3f) << 12) | ((bytes[++i] & 0x3f) << 6) | (bytes[++i] & 0x3f);
        code -= 0x10000;
        out += String.fromCharCode(0xd800 + (code >> 10), 0xdc00 + (code & 0x3ff));
        continue;
      }
      throw reader.fail;
    }
    return out;
  }
  function readLimits(reader) {
    const flags = reader.u8();
    if ((flags & 2) !== 0) throw new reader.fail.constructor("shared memories are not supported");
    if (flags !== 0 && flags !== 1) throw new reader.fail.constructor("unsupported limit flags " + flags);
    const min = u32(reader);
    const max = flags === 1 ? u32(reader) : null;
    if (min > 65536 || (max != null && (max < min || max > 65536))) throw reader.fail;
    return { min: min, max: max };
  }
  function readValType(reader) {
    const byte = reader.u8();
    if (!isValType(byte)) throw reader.fail;
    return byte;
  }
  function readBlockType(reader, types) {
    const byte = reader.peek();
    if (byte === EMPTY) { reader.u8(); return { params: [], results: [] }; }
    if (isValType(byte)) { reader.u8(); return { params: [], results: [byte] }; }
    const index = s32(reader);
    if (index < 0 || index >= types.length) throw reader.fail;
    return types[index];
  }
  const scratch = new DataView(new ArrayBuffer(8));
  function readF32(reader) {
    const bytes = reader.take(4);
    for (let i = 0; i < 4; i++) scratch.setUint8(i, bytes[i]);
    return scratch.getFloat32(0, true);
  }
  function readF64(reader) {
    const bytes = reader.take(8);
    for (let i = 0; i < 8; i++) scratch.setUint8(i, bytes[i]);
    return scratch.getFloat64(0, true);
  }

  const typeOf = new Array(256);
  const exec = new Array(256);
  function def(op, pop, push, fn) { typeOf[op] = { pop: pop, push: push }; exec[op] = fn; }
  function i32bin(fn) {
    return function(stack) {
      const b = stack.pop() | 0;
      const a = stack.pop() | 0;
      stack.push(fn(a, b) | 0);
    };
  }
  function i32cmp(fn) {
    return function(stack) {
      const b = stack.pop() | 0;
      const a = stack.pop() | 0;
      stack.push(fn(a, b) ? 1 : 0);
    };
  }
  function i64bin(fn) {
    return function(stack) {
      const b = stack.pop();
      const a = stack.pop();
      stack.push(fn(BigInt.asIntN(64, a), BigInt.asIntN(64, b)));
    };
  }
  function i64cmp(fn) {
    return function(stack) {
      const b = BigInt.asIntN(64, stack.pop());
      const a = BigInt.asIntN(64, stack.pop());
      stack.push(fn(a, b) ? 1 : 0);
    };
  }
  function f32un(fn) {
    return function(stack) { stack.push(Math.fround(fn(stack.pop()))); };
  }
  function f32bin(fn) {
    return function(stack) {
      const b = stack.pop();
      const a = stack.pop();
      stack.push(Math.fround(fn(a, b)));
    };
  }
  function f64un(fn) { return function(stack) { stack.push(fn(stack.pop())); }; }
  function f64bin(fn) {
    return function(stack) {
      const b = stack.pop();
      const a = stack.pop();
      stack.push(fn(a, b));
    };
  }
  function rotl32(a, b) {
    const n = b & 31;
    const u = a >>> 0;
    if (n === 0) return a | 0;
    return ((u << n) | (u >>> (32 - n))) | 0;
  }
  function rotr32(a, b) {
    const n = b & 31;
    const u = a >>> 0;
    if (n === 0) return a | 0;
    return ((u >>> n) | (u << (32 - n))) | 0;
  }
  function clz64(value) {
    let u = BigInt.asUintN(64, value);
    if (u === 0n) return 64;
    let count = 0;
    for (let bit = 63; bit >= 0; bit--) {
      if (((u >> BigInt(bit)) & 1n) !== 0n) break;
      count++;
    }
    return count;
  }
  function ctz32(value) {
    const u = value >>> 0;
    if (u === 0) return 32;
    return 31 - Math.clz32(u & -u);
  }
  function ctz64(value) {
    let u = BigInt.asUintN(64, value);
    if (u === 0n) return 64;
    let count = 0;
    while ((u & 1n) === 0n) { u >>= 1n; count++; }
    return count;
  }
  function popcnt32(value) {
    let u = value >>> 0;
    let count = 0;
    while (u) { u &= u - 1; count++; }
    return count;
  }
  function popcnt64(value) {
    let u = BigInt.asUintN(64, value);
    let count = 0;
    while (u) { u &= u - 1n; count++; }
    return count;
  }
  function rotl64(a, b) {
    const n = BigInt.asUintN(64, b) & 63n;
    const u = BigInt.asUintN(64, a);
    if (n === 0n) return BigInt.asIntN(64, u);
    return BigInt.asIntN(64, ((u << n) | (u >> (64n - n))) & ((1n << 64n) - 1n));
  }
  function rotr64(a, b) {
    const n = BigInt.asUintN(64, b) & 63n;
    const u = BigInt.asUintN(64, a);
    if (n === 0n) return BigInt.asIntN(64, u);
    return BigInt.asIntN(64, ((u >> n) | (u << (64n - n))) & ((1n << 64n) - 1n));
  }
  function divs32(a, b) {
    if (b === 0 || (a === -2147483648 && b === -1)) trap("integer divide by zero");
    return (a / b) | 0;
  }
  function divu32(a, b) {
    const ua = a >>> 0;
    const ub = b >>> 0;
    if (ub === 0) trap("integer divide by zero");
    return Math.floor(ua / ub) | 0;
  }
  function rems32(a, b) {
    if (b === 0) trap("integer divide by zero");
    if (a === -2147483648 && b === -1) return 0;
    return (a % b) | 0;
  }
  function remu32(a, b) {
    const ua = a >>> 0;
    const ub = b >>> 0;
    if (ub === 0) trap("integer divide by zero");
    return (ua % ub) | 0;
  }
  function divs64(a, b) {
    if (b === 0n || (a === -9223372036854775808n && b === -1n)) trap("integer divide by zero");
    return a / b;
  }
  function divu64(a, b) {
    const ua = BigInt.asUintN(64, a);
    const ub = BigInt.asUintN(64, b);
    if (ub === 0n) trap("integer divide by zero");
    return BigInt.asIntN(64, ua / ub);
  }
  function rems64(a, b) {
    if (b === 0n) trap("integer divide by zero");
    if (a === -9223372036854775808n && b === -1n) return 0n;
    return a % b;
  }
  function remu64(a, b) {
    const ua = BigInt.asUintN(64, a);
    const ub = BigInt.asUintN(64, b);
    if (ub === 0n) trap("integer divide by zero");
    return BigInt.asIntN(64, ua % ub);
  }
  function nearest(value) {
    if (!Number.isFinite(value)) return value;
    const negative = value < 0 || Object.is(value, -0);
    const magnitude = Math.abs(value);
    const floor = Math.floor(magnitude);
    const diff = magnitude - floor;
    let rounded = diff > 0.5 ? floor + 1 : diff < 0.5 ? floor : (floor % 2 === 0 ? floor : floor + 1);
    if (rounded === 0) return negative ? -0 : 0;
    return negative ? -rounded : rounded;
  }
  function copysign(magnitude, sign) {
    const negative = sign < 0 || Object.is(sign, -0) || (Number.isNaN(sign) && Object.is(sign, -Math.abs(sign)));
    const abs = Math.abs(magnitude);
    if (Number.isNaN(magnitude)) return negative ? -abs : abs;
    if (abs === 0) return negative ? -0 : 0;
    return negative ? -abs : abs;
  }
  function fmin(a, b) {
    if (Number.isNaN(a) || Number.isNaN(b)) return NaN;
    return Math.min(a, b);
  }
  function fmax(a, b) {
    if (Number.isNaN(a) || Number.isNaN(b)) return NaN;
    return Math.max(a, b);
  }
  function truncSigned32(value) {
    if (!Number.isFinite(value) || value <= -2147483649 || value >= 2147483648) trap("integer overflow");
    return Math.trunc(value) | 0;
  }
  function truncUnsigned32(value) {
    if (!Number.isFinite(value) || value <= -1 || value >= 4294967296) trap("integer overflow");
    return Math.trunc(value) >>> 0;
  }
  function truncSigned64(value) {
    if (!Number.isFinite(value) || value < -9223372036854775808 || value >= 9223372036854775808) trap("integer overflow");
    return BigInt(Math.trunc(value));
  }
  function truncUnsigned64(value) {
    if (!Number.isFinite(value) || value <= -1 || value >= 18446744073709551616) trap("integer overflow");
    return BigInt.asIntN(64, BigInt(Math.trunc(value < 0 ? 0 : value)));
  }
  (function installNumeric() {
    def(0x45, [I32], [I32], function(stack) { stack.push((stack.pop() | 0) === 0 ? 1 : 0); });
    for (let op = 0x46; op <= 0x4f; op++) def(op, [I32, I32], [I32], null);
    exec[0x46] = i32cmp(function(a, b) { return a === b; });
    exec[0x47] = i32cmp(function(a, b) { return a !== b; });
    exec[0x48] = i32cmp(function(a, b) { return a < b; });
    exec[0x49] = i32cmp(function(a, b) { return (a >>> 0) < (b >>> 0); });
    exec[0x4a] = i32cmp(function(a, b) { return a > b; });
    exec[0x4b] = i32cmp(function(a, b) { return (a >>> 0) > (b >>> 0); });
    exec[0x4c] = i32cmp(function(a, b) { return a <= b; });
    exec[0x4d] = i32cmp(function(a, b) { return (a >>> 0) <= (b >>> 0); });
    exec[0x4e] = i32cmp(function(a, b) { return a >= b; });
    exec[0x4f] = i32cmp(function(a, b) { return (a >>> 0) >= (b >>> 0); });
    def(0x50, [I64], [I32], function(stack) { stack.push(stack.pop() === 0n ? 1 : 0); });
    for (let op = 0x51; op <= 0x5a; op++) def(op, [I64, I64], [I32], null);
    exec[0x51] = i64cmp(function(a, b) { return a === b; });
    exec[0x52] = i64cmp(function(a, b) { return a !== b; });
    exec[0x53] = i64cmp(function(a, b) { return a < b; });
    exec[0x54] = i64cmp(function(a, b) { return BigInt.asUintN(64, a) < BigInt.asUintN(64, b); });
    exec[0x55] = i64cmp(function(a, b) { return a > b; });
    exec[0x56] = i64cmp(function(a, b) { return BigInt.asUintN(64, a) > BigInt.asUintN(64, b); });
    exec[0x57] = i64cmp(function(a, b) { return a <= b; });
    exec[0x58] = i64cmp(function(a, b) { return BigInt.asUintN(64, a) <= BigInt.asUintN(64, b); });
    exec[0x59] = i64cmp(function(a, b) { return a >= b; });
    exec[0x5a] = i64cmp(function(a, b) { return BigInt.asUintN(64, a) >= BigInt.asUintN(64, b); });
    for (let op = 0x5b; op <= 0x60; op++) def(op, [F32, F32], [I32], null);
    exec[0x5b] = function(stack) { const b = stack.pop(), a = stack.pop(); stack.push(a === b ? 1 : 0); };
    exec[0x5c] = function(stack) { const b = stack.pop(), a = stack.pop(); stack.push(a !== b ? 1 : 0); };
    exec[0x5d] = function(stack) { const b = stack.pop(), a = stack.pop(); stack.push(a < b ? 1 : 0); };
    exec[0x5e] = function(stack) { const b = stack.pop(), a = stack.pop(); stack.push(a > b ? 1 : 0); };
    exec[0x5f] = function(stack) { const b = stack.pop(), a = stack.pop(); stack.push(a <= b ? 1 : 0); };
    exec[0x60] = function(stack) { const b = stack.pop(), a = stack.pop(); stack.push(a >= b ? 1 : 0); };
    for (let op = 0x61; op <= 0x66; op++) def(op, [F64, F64], [I32], null);
    exec[0x61] = function(stack) { const b = stack.pop(), a = stack.pop(); stack.push(a === b ? 1 : 0); };
    exec[0x62] = function(stack) { const b = stack.pop(), a = stack.pop(); stack.push(a !== b ? 1 : 0); };
    exec[0x63] = function(stack) { const b = stack.pop(), a = stack.pop(); stack.push(a < b ? 1 : 0); };
    exec[0x64] = function(stack) { const b = stack.pop(), a = stack.pop(); stack.push(a > b ? 1 : 0); };
    exec[0x65] = function(stack) { const b = stack.pop(), a = stack.pop(); stack.push(a <= b ? 1 : 0); };
    exec[0x66] = function(stack) { const b = stack.pop(), a = stack.pop(); stack.push(a >= b ? 1 : 0); };
    def(0x67, [I32], [I32], function(stack) { stack.push(Math.clz32(stack.pop() >>> 0)); });
    def(0x68, [I32], [I32], function(stack) { stack.push(ctz32(stack.pop())); });
    def(0x69, [I32], [I32], function(stack) { stack.push(popcnt32(stack.pop())); });
    def(0x6a, [I32, I32], [I32], i32bin(function(a, b) { return a + b; }));
    def(0x6b, [I32, I32], [I32], i32bin(function(a, b) { return a - b; }));
    def(0x6c, [I32, I32], [I32], i32bin(function(a, b) { return Math.imul(a, b); }));
    def(0x6d, [I32, I32], [I32], i32bin(divs32));
    def(0x6e, [I32, I32], [I32], i32bin(divu32));
    def(0x6f, [I32, I32], [I32], i32bin(rems32));
    def(0x70, [I32, I32], [I32], i32bin(remu32));
    def(0x71, [I32, I32], [I32], i32bin(function(a, b) { return a & b; }));
    def(0x72, [I32, I32], [I32], i32bin(function(a, b) { return a | b; }));
    def(0x73, [I32, I32], [I32], i32bin(function(a, b) { return a ^ b; }));
    def(0x74, [I32, I32], [I32], i32bin(function(a, b) { return a << b; }));
    def(0x75, [I32, I32], [I32], i32bin(function(a, b) { return a >> b; }));
    def(0x76, [I32, I32], [I32], i32bin(function(a, b) { return a >>> b; }));
    def(0x77, [I32, I32], [I32], i32bin(rotl32));
    def(0x78, [I32, I32], [I32], i32bin(rotr32));
    def(0x79, [I64], [I64], function(stack) { stack.push(BigInt(clz64(stack.pop()))); });
    def(0x7a, [I64], [I64], function(stack) { stack.push(BigInt(ctz64(stack.pop()))); });
    def(0x7b, [I64], [I64], function(stack) { stack.push(BigInt(popcnt64(stack.pop()))); });
    def(0x7c, [I64, I64], [I64], i64bin(function(a, b) { return BigInt.asIntN(64, a + b); }));
    def(0x7d, [I64, I64], [I64], i64bin(function(a, b) { return BigInt.asIntN(64, a - b); }));
    def(0x7e, [I64, I64], [I64], i64bin(function(a, b) { return BigInt.asIntN(64, a * b); }));
    def(0x7f, [I64, I64], [I64], i64bin(divs64));
    def(0x80, [I64, I64], [I64], i64bin(divu64));
    def(0x81, [I64, I64], [I64], i64bin(rems64));
    def(0x82, [I64, I64], [I64], i64bin(remu64));
    def(0x83, [I64, I64], [I64], i64bin(function(a, b) { return a & b; }));
    def(0x84, [I64, I64], [I64], i64bin(function(a, b) { return a | b; }));
    def(0x85, [I64, I64], [I64], i64bin(function(a, b) { return a ^ b; }));
    def(0x86, [I64, I64], [I64], i64bin(function(a, b) { return BigInt.asIntN(64, a << (BigInt.asUintN(64, b) & 63n)); }));
    def(0x87, [I64, I64], [I64], i64bin(function(a, b) { return a >> (BigInt.asUintN(64, b) & 63n); }));
    def(0x88, [I64, I64], [I64], i64bin(function(a, b) { return BigInt.asIntN(64, BigInt.asUintN(64, a) >> (BigInt.asUintN(64, b) & 63n)); }));
    def(0x89, [I64, I64], [I64], i64bin(rotl64));
    def(0x8a, [I64, I64], [I64], i64bin(rotr64));
    def(0x8b, [F32], [F32], f32un(Math.abs));
    def(0x8c, [F32], [F32], f32un(function(a) { return -a; }));
    def(0x8d, [F32], [F32], f32un(Math.ceil));
    def(0x8e, [F32], [F32], f32un(Math.floor));
    def(0x8f, [F32], [F32], f32un(Math.trunc));
    def(0x90, [F32], [F32], f32un(nearest));
    def(0x91, [F32], [F32], f32un(Math.sqrt));
    def(0x92, [F32, F32], [F32], f32bin(function(a, b) { return a + b; }));
    def(0x93, [F32, F32], [F32], f32bin(function(a, b) { return a - b; }));
    def(0x94, [F32, F32], [F32], f32bin(function(a, b) { return a * b; }));
    def(0x95, [F32, F32], [F32], f32bin(function(a, b) { return a / b; }));
    def(0x96, [F32, F32], [F32], f32bin(fmin));
    def(0x97, [F32, F32], [F32], f32bin(fmax));
    def(0x98, [F32, F32], [F32], f32bin(copysign));
    def(0x99, [F64], [F64], f64un(Math.abs));
    def(0x9a, [F64], [F64], f64un(function(a) { return -a; }));
    def(0x9b, [F64], [F64], f64un(Math.ceil));
    def(0x9c, [F64], [F64], f64un(Math.floor));
    def(0x9d, [F64], [F64], f64un(Math.trunc));
    def(0x9e, [F64], [F64], f64un(nearest));
    def(0x9f, [F64], [F64], f64un(Math.sqrt));
    def(0xa0, [F64, F64], [F64], f64bin(function(a, b) { return a + b; }));
    def(0xa1, [F64, F64], [F64], f64bin(function(a, b) { return a - b; }));
    def(0xa2, [F64, F64], [F64], f64bin(function(a, b) { return a * b; }));
    def(0xa3, [F64, F64], [F64], f64bin(function(a, b) { return a / b; }));
    def(0xa4, [F64, F64], [F64], f64bin(fmin));
    def(0xa5, [F64, F64], [F64], f64bin(fmax));
    def(0xa6, [F64, F64], [F64], f64bin(copysign));
    def(0xa7, [I64], [I32], function(stack) { stack.push(Number(BigInt.asIntN(64, stack.pop()) & 0xffffffffn) | 0); });
    def(0xa8, [F32], [I32], function(stack) { stack.push(truncSigned32(Math.fround(stack.pop()))); });
    def(0xa9, [F32], [I32], function(stack) { stack.push(truncUnsigned32(Math.fround(stack.pop()))); });
    def(0xaa, [F64], [I32], function(stack) { stack.push(truncSigned32(stack.pop())); });
    def(0xab, [F64], [I32], function(stack) { stack.push(truncUnsigned32(stack.pop())); });
    def(0xac, [I32], [I64], function(stack) { stack.push(BigInt(stack.pop() | 0)); });
    def(0xad, [I32], [I64], function(stack) { stack.push(BigInt(stack.pop() >>> 0)); });
    def(0xae, [F32], [I64], function(stack) { stack.push(truncSigned64(Math.fround(stack.pop()))); });
    def(0xaf, [F32], [I64], function(stack) { stack.push(truncUnsigned64(Math.fround(stack.pop()))); });
    def(0xb0, [F64], [I64], function(stack) { stack.push(truncSigned64(stack.pop())); });
    def(0xb1, [F64], [I64], function(stack) { stack.push(truncUnsigned64(stack.pop())); });
    def(0xb2, [I32], [F32], function(stack) { stack.push(Math.fround(stack.pop() | 0)); });
    def(0xb3, [I32], [F32], function(stack) { stack.push(Math.fround(stack.pop() >>> 0)); });
    def(0xb4, [I64], [F32], function(stack) { stack.push(Math.fround(Number(BigInt.asIntN(64, stack.pop())))); });
    def(0xb5, [I64], [F32], function(stack) { stack.push(Math.fround(Number(BigInt.asUintN(64, stack.pop())))); });
    def(0xb6, [F64], [F32], function(stack) { stack.push(Math.fround(stack.pop())); });
    def(0xb7, [I32], [F64], function(stack) { stack.push(stack.pop() | 0); });
    def(0xb8, [I32], [F64], function(stack) { stack.push(stack.pop() >>> 0); });
    def(0xb9, [I64], [F64], function(stack) { stack.push(Number(BigInt.asIntN(64, stack.pop()))); });
    def(0xba, [I64], [F64], function(stack) { stack.push(Number(BigInt.asUintN(64, stack.pop()))); });
    def(0xbb, [F32], [F64], function(stack) { stack.push(Math.fround(stack.pop())); });
    def(0xbc, [F32], [I32], function(stack) { scratch.setFloat32(0, stack.pop(), true); stack.push(scratch.getInt32(0, true)); });
    def(0xbd, [F64], [I64], function(stack) {
      scratch.setFloat64(0, stack.pop(), true);
      const lo = BigInt(scratch.getUint32(0, true));
      const hi = BigInt(scratch.getUint32(4, true));
      stack.push(BigInt.asIntN(64, lo | (hi << 32n)));
    });
    def(0xbe, [I32], [F32], function(stack) { scratch.setInt32(0, stack.pop() | 0, true); stack.push(scratch.getFloat32(0, true)); });
    def(0xbf, [I64], [F64], function(stack) {
      const u = BigInt.asUintN(64, stack.pop());
      scratch.setUint32(0, Number(u & 0xffffffffn), true);
      scratch.setUint32(4, Number((u >> 32n) & 0xffffffffn), true);
      stack.push(scratch.getFloat64(0, true));
    });
    def(0xc0, [I32], [I32], function(stack) { stack.push((stack.pop() << 24) >> 24); });
    def(0xc1, [I32], [I32], function(stack) { stack.push((stack.pop() << 16) >> 16); });
    def(0xc2, [I64], [I64], function(stack) { stack.push(BigInt.asIntN(64, BigInt.asIntN(8, stack.pop()))); });
    def(0xc3, [I64], [I64], function(stack) { stack.push(BigInt.asIntN(64, BigInt.asIntN(16, stack.pop()))); });
    def(0xc4, [I64], [I64], function(stack) { stack.push(BigInt.asIntN(64, BigInt.asIntN(32, stack.pop()))); });
  })();

  function toBytes(source, ctx) {
    if (source instanceof ArrayBuffer) return new Uint8Array(source.slice(0));
    if (ArrayBuffer.isView(source)) return new Uint8Array(source.buffer.slice(source.byteOffset, source.byteOffset + source.byteLength));
    throw new TypeError("WebAssembly expects a BufferSource");
  }
