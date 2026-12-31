  function compileBytes(ctx, source, metadataOnly = false) {
    const bytes = toBytes(source, ctx);
    if (bytes.length > MAX_BYTES) ctx.fail("module exceeds the 16 MiB software WebAssembly limit");
    if (bytes.length < 8 || bytes[0] !== 0 || bytes[1] !== 0x61 || bytes[2] !== 0x73 || bytes[3] !== 0x6d || bytes[4] !== 1 || bytes[5] !== 0 || bytes[6] !== 0 || bytes[7] !== 0) {
      ctx.fail("invalid WebAssembly magic or version");
    }
    const reader = new Reader(bytes, 8, bytes.length);
    reader.fail = new ctx.CompileError("unexpected end");
    const types = [];
    const imports = [];
    const funcTypes = [];
    const tables = [];
    const memories = [];
    const globals = [];
    const exports = [];
    const elements = [];
    const codes = [];
    const datas = [];
    const custom = [];
    let start = null;
    let dataCount = null;
    let cursor = 0;
    const seen = Object.create(null);
    function fail(message) { ctx.fail(message); }
    function accept(id) {
      if (seen[id]) fail("duplicate section " + id);
      let found = -1;
      for (let i = cursor; i < ORDER.length; i++) if (ORDER[i] === id) { found = i; break; }
      if (found < 0) fail("unexpected section " + id);
      seen[id] = true;
      cursor = found + 1;
    }
    function readInit(body) {
      const op = body.u8();
      let expr;
      if (op === 0x41) expr = { op: "const", type: I32, value: s32(body) };
      else if (op === 0x42) expr = { op: "const", type: I64, value: s64(body) };
      else if (op === 0x43) expr = { op: "const", type: F32, value: readF32(body) };
      else if (op === 0x44) expr = { op: "const", type: F64, value: readF64(body) };
      else if (op === 0x23) expr = { op: "global", index: u32(body) };
      else fail("illegal constant opcode 0x" + op.toString(16));
      if (body.u8() !== 0x0b) fail("constant expression");
      return expr;
    }
    function importGlobalType(index) {
      let seenGlobals = 0;
      for (let i = 0; i < imports.length; i++) {
        if (imports[i].kind !== "global") continue;
        if (seenGlobals === index) return imports[i];
        seenGlobals++;
      }
      return null;
    }
    function checkInit(expr, expected, globalIndex) {
      if (expr.op === "const") {
        if (expr.type !== expected) fail("constant type");
        return;
      }
      const imported = importGlobalType(expr.index);
      const defined = expr.index - imports.filter(function(item) { return item.kind === "global"; }).length;
      const target = imported || (defined >= 0 && defined < globalIndex ? globals[defined] : null);
      if (!target || target.mutable || (target.type !== expected && target.valueType !== expected)) fail("illegal global.get in constant");
    }
    function decodeFunction(type, body) {
      const groups = readVec(body, function(r) { return { count: u32(r), type: readValType(r) }; });
      const localTypes = type.params.slice();
      for (let g = 0; g < groups.length; g++) {
        if (localTypes.length + groups[g].count > MAX_INSTR) fail("too many locals");
        for (let n = 0; n < groups[g].count; n++) localTypes.push(groups[g].type);
      }
      if (!type) fail("function is missing a type");
      const code = [];
      const controls = [{ kind: "func", params: [], results: type.results, height: 0, unreachable: false, ins: null }];
      const values = [];
      function frame() { return controls[controls.length - 1]; }
      function popVal(expected) {
        const current = frame();
        if (values.length === current.height) {
          if (!current.unreachable) fail("type stack underflow");
          return expected == null ? 0 : expected;
        }
        const actual = values.pop();
        if (expected != null && actual !== 0 && actual !== expected) fail("type mismatch");
        return expected != null && actual === 0 ? expected : actual;
      }
      function pushVal(type) { values.push(type); }
      function markUnreachable() {
        const current = frame();
        values.length = current.height;
        current.unreachable = true;
      }
      function popCtrl() {
        const current = frame();
        if (current.unreachable) values.length = current.height;
        for (let i = current.results.length - 1; i >= 0; i--) popVal(current.results[i]);
        if (values.length !== current.height) fail("stack height mismatch");
        controls.pop();
        return current;
      }
      function labelTypes(depth) {
        if (depth < 0 || depth >= controls.length) fail("unknown label");
        const target = controls[controls.length - 1 - depth];
        return target.kind === "loop" ? target.params : target.results;
      }
      function sameTypes(left, right) {
        if (left.length !== right.length) return false;
        for (let i = 0; i < left.length; i++) if (left[i] !== right[i]) return false;
        return true;
      }
      function enter(kind, block, ins) {
        for (let i = block.params.length - 1; i >= 0; i--) popVal(block.params[i]);
        controls.push({ kind: kind, params: block.params, results: block.results, height: values.length, unreachable: false, ins: ins });
        for (let i = 0; i < block.params.length; i++) values.push(block.params[i]);
      }
      while (body.remaining()) {
        if (code.length > MAX_INSTR) fail("function exceeds the software instruction limit");
        const op = body.u8();
        if (op === 0x00) { markUnreachable(); code.push({ op: op }); continue; }
        if (op === 0x01) { code.push({ op: op }); continue; }
        if (op === 0x02 || op === 0x03 || op === 0x04) {
          const block = readBlockType(body, types);
          const ins = { op: op, paramCount: block.params.length, resultCount: block.results.length, end: 0, elsePc: null };
          if (op === 0x04) popVal(I32);
          enter(op === 0x02 ? "block" : op === 0x03 ? "loop" : "if", block, ins);
          code.push(ins);
          continue;
        }
        if (op === 0x05) {
          if (frame().kind !== "if") fail("else without if");
          const saved = popCtrl();
          const elseIns = { op: 0x05, end: 0 };
          code.push(elseIns);
          saved.ins.elsePc = code.length;
          controls.push({ kind: "else", params: saved.params, results: saved.results, height: values.length, unreachable: false, ins: saved.ins, elseIns: elseIns });
          for (let i = 0; i < saved.params.length; i++) values.push(saved.params[i]);
          continue;
        }
        if (op === 0x0b) {
          if (frame().kind === "if" && (frame().params.length || frame().results.length)) fail("if without else");
          const done = popCtrl();
          for (let i = 0; i < done.results.length; i++) values.push(done.results[i]);
          if (done.ins) done.ins.end = code.length;
          if (done.elseIns) done.elseIns.end = code.length;
          code.push({ op: 0x0b });
          if (!controls.length) {
            if (body.remaining()) fail("trailing opcode");
            if (values.length !== type.results.length) fail("function result");
            return { typeIndex: type.index, localTypes: localTypes, code: code };
          }
          continue;
        }
        if (op === 0x0c || op === 0x0d) {
          const depth = u32(body);
          const typesOut = labelTypes(depth);
          if (op === 0x0d) popVal(I32);
          for (let i = typesOut.length - 1; i >= 0; i--) popVal(typesOut[i]);
          if (op === 0x0d) for (let i = 0; i < typesOut.length; i++) values.push(typesOut[i]);
          else markUnreachable();
          code.push({ op: op, label: depth });
          continue;
        }
        if (op === 0x0e) {
          const count = u32(body);
          if (count > MAX_INSTR) fail("br_table");
          const labels = [];
          for (let i = 0; i < count; i++) labels.push(u32(body));
          const def = u32(body);
          const expected = labelTypes(def);
          for (let i = 0; i < labels.length; i++) if (!sameTypes(expected, labelTypes(labels[i]))) fail("br_table type");
          popVal(I32);
          for (let i = expected.length - 1; i >= 0; i--) popVal(expected[i]);
          markUnreachable();
          code.push({ op: op, labels: labels, defaultLabel: def });
          continue;
        }
        if (op === 0x0f) {
          const typesOut = labelTypes(controls.length - 1);
          for (let i = typesOut.length - 1; i >= 0; i--) popVal(typesOut[i]);
          markUnreachable();
          code.push({ op: op });
          continue;
        }
        if (op === 0x10 || op === 0x11) {
          const index = u32(body);
          let callee;
          if (op === 0x10) {
            if (index >= funcTypes.length) fail("unknown function");
            callee = types[funcTypes[index]];
          } else {
            if (index >= types.length) fail("unknown type");
            if (body.u8() !== 0) fail("multi-table call_indirect is not supported");
            callee = types[index];
          }
          if (op === 0x11) popVal(I32);
          for (let i = callee.params.length - 1; i >= 0; i--) popVal(callee.params[i]);
          for (let i = 0; i < callee.results.length; i++) pushVal(callee.results[i]);
          code.push(op === 0x10 ? { op: op, func: index } : { op: op, type: index });
          continue;
        }
        if (op === 0x1a) { popVal(null); code.push({ op: op }); continue; }
        if (op === 0x1b || op === 0x1c) {
          if (op === 0x1c) {
            const count = u32(body);
            if (count !== 1) fail("typed select");
            readValType(body);
          }
          popVal(I32);
          const right = popVal(null);
          const left = popVal(null);
          if (left !== 0 && right !== 0 && left !== right) fail("select type");
          pushVal(left !== 0 ? left : right);
          code.push({ op: 0x1b });
          continue;
        }
        if (op >= 0x20 && op <= 0x24) {
          const index = u32(body);
          if (op <= 0x22) {
            if (index >= localTypes.length) fail("unknown local");
            if (op === 0x20) pushVal(localTypes[index]);
            else popVal(localTypes[index]);
            if (op === 0x22) pushVal(localTypes[index]);
          } else {
            const globalIndex = index;
            const imported = importGlobalType(globalIndex);
            const definedIndex = globalIndex - imports.filter(function(item) { return item.kind === "global"; }).length;
            const global = imported || globals[definedIndex];
            if (!global) fail("unknown global");
            const gtype = global.type || global.valueType;
            if (op === 0x24 && !global.mutable) fail("immutable global");
            if (op === 0x23) pushVal(gtype);
            else popVal(gtype);
          }
          code.push({ op: op, index: index });
          continue;
        }
        if (op >= 0x28 && op <= 0x3e) {
          if (!memories.length && !imports.some(function(item) { return item.kind === "memory"; })) fail("unknown memory");
          const align = u32(body);
          const offset = u32(body);
          const access = memoryAccess(op);
          if (align > access.align) fail("alignment must not exceed the natural alignment");
          if (access.store) popVal(access.type);
          popVal(I32);
          if (!access.store) pushVal(access.type);
          code.push({ op: op, offset: offset, size: access.size, kind: access.kind });
          continue;
        }
        if (op === 0x3f || op === 0x40) {
          if (body.u8() !== 0) fail("multi-memory is not supported");
          if (!memories.length && !imports.some(function(item) { return item.kind === "memory"; })) fail("unknown memory");
          if (op === 0x40) popVal(I32);
          pushVal(I32);
          code.push({ op: op });
          continue;
        }
        if (op >= 0x41 && op <= 0x44) {
          const value = op === 0x41 ? s32(body) : op === 0x42 ? s64(body) : op === 0x43 ? readF32(body) : readF64(body);
          const produced = op === 0x41 ? I32 : op === 0x42 ? I64 : op === 0x43 ? F32 : F64;
          pushVal(produced);
          code.push({ op: op, value: value });
          continue;
        }
        if (op === 0xfc) {
          const sub = u32(body);
          if (sub <= 7) {
            const map = [
              [F32, I32], [F32, I32], [F64, I32], [F64, I32],
              [F32, I64], [F32, I64], [F64, I64], [F64, I64],
            ];
            popVal(map[sub][0]);
            pushVal(map[sub][1]);
            code.push({ op: op, sub: sub });
            continue;
          }
          if (sub === 10) {
            if (body.u8() !== 0 || body.u8() !== 0) fail("multi-memory is not supported");
            popVal(I32); popVal(I32); popVal(I32);
            code.push({ op: op, sub: sub });
            continue;
          }
          if (sub === 11) {
            if (body.u8() !== 0) fail("multi-memory is not supported");
            popVal(I32); popVal(I32); popVal(I32);
            code.push({ op: op, sub: sub });
            continue;
          }
          fail("bulk-memory opcode 0xfc " + sub + " is not supported");
        }
        if (op === 0xfd) fail("SIMD (opcode 0xfd) is not supported");
        if (op === 0xfe) fail("threads and atomics (opcode 0xfe) are not supported");
        if (op === 0xd0 || op === 0xd1 || op === 0xd2) fail("reference-type opcode 0x" + op.toString(16) + " is not supported");
        const simple = typeOf[op];
        if (!simple || !exec[op]) fail("opcode 0x" + op.toString(16) + " is not in the software WebAssembly subset");
        for (let i = simple.pop.length - 1; i >= 0; i--) popVal(simple.pop[i]);
        for (let i = 0; i < simple.push.length; i++) pushVal(simple.push[i]);
        code.push({ op: op });
      }
      fail("missing end");
    }
    try {
      while (reader.remaining()) {
        const id = reader.u8();
        const size = u32(reader);
        const body = reader.sub(size);
        if (id === 0) {
          custom.push({ name: readName(body), bytes: body.take(body.remaining()) });
          continue;
        }
        accept(id);
        if (id === 1) {
          const items = readVec(body, function(r) {
            if (r.u8() !== 0x60) fail("expected function type");
            return { params: readVec(r, readValType), results: readVec(r, readValType), index: types.length };
          });
          for (let i = 0; i < items.length; i++) { items[i].index = i; types.push(items[i]); }
        } else if (id === 2) {
          readVec(body, function(r) {
            const module = readName(r);
            const name = readName(r);
            const kindByte = r.u8();
            const kind = ["function", "table", "memory", "global"][kindByte];
            if (!kind) fail("unsupported import kind");
            const entry = { module: module, name: name, kind: kind };
            if (kindByte === 0) {
              const index = u32(r);
              if (index >= types.length) fail("import type");
              entry.typeIndex = index;
              funcTypes.push(index);
            } else if (kindByte === 1) {
              if (r.u8() !== FUNCREF) fail("only funcref tables are supported");
              entry.limits = readLimits(r);
              if (tables.length || imports.some(function(item) { return item.kind === "table"; })) fail("multiple tables are not supported");
            } else if (kindByte === 2) {
              entry.limits = readLimits(r);
              if (memories.length || imports.some(function(item) { return item.kind === "memory"; })) fail("multiple memories are not supported");
            } else {
              entry.valueType = readValType(r);
              const mut = r.u8();
              if (mut !== 0 && mut !== 1) fail("global mutability");
              entry.mutable = mut === 1;
              entry.type = entry.valueType;
            }
            imports.push(entry);
            return entry;
          });
        } else if (id === 3) {
          readVec(body, function(r) {
            const index = u32(r);
            if (index >= types.length) fail("function type");
            funcTypes.push(index);
            return index;
          });
        } else if (id === 4) {
          readVec(body, function(r) {
            if (r.u8() !== FUNCREF) fail("only funcref tables are supported");
            if (tables.length || imports.some(function(item) { return item.kind === "table"; })) fail("multiple tables are not supported");
            const limits = readLimits(r);
            tables.push(limits);
            return limits;
          });
        } else if (id === 5) {
          readVec(body, function(r) {
            if (memories.length || imports.some(function(item) { return item.kind === "memory"; })) fail("multiple memories are not supported");
            const limits = readLimits(r);
            memories.push(limits);
            return limits;
          });
        } else if (id === 6) {
          readVec(body, function(r) {
            const valueType = readValType(r);
            const mut = r.u8();
            if (mut !== 0 && mut !== 1) fail("global mutability");
            const init = readInit(r);
            checkInit(init, valueType, globals.length);
            const global = { type: valueType, valueType: valueType, mutable: mut === 1, init: init };
            globals.push(global);
            return global;
          });
        } else if (id === 7) {
          const names = Object.create(null);
          readVec(body, function(r) {
            const name = readName(r);
            if (names[name]) fail("duplicate export");
            names[name] = true;
            const kindByte = r.u8();
            const kind = ["function", "table", "memory", "global"][kindByte];
            if (!kind) fail("unsupported export kind");
            const index = u32(r);
            exports.push({ name: name, kind: kind, index: index });
            return name;
          });
        } else if (id === 8) {
          start = u32(body);
        } else if (id === 9) {
          readVec(body, function(r) {
            const flags = r.u8();
            if (flags !== 0) fail("only active MVP element segments are supported");
            const offset = readInit(r);
            checkInit(offset, I32, globals.length);
            const items = readVec(r, function(inner) { return u32(inner); });
            elements.push({ offset: offset, items: items });
            return items;
          });
        } else if (id === 12) {
          dataCount = u32(body);
        } else if (id === 10) {
          const imported = imports.filter(function(item) { return item.kind === "function"; }).length;
          const defined = funcTypes.length - imported;
          const bodies = readVec(body, function(r, index) {
            const size = u32(r);
            const fnBody = r.sub(size);
            if (metadataOnly) return null;
            const type = types[funcTypes[imported + index]];
            return decodeFunction(type, fnBody);
          });
          if (bodies.length !== defined) fail("function and code counts differ");
          for (let i = 0; i < bodies.length; i++) codes.push(bodies[i]);
        } else if (id === 11) {
          readVec(body, function(r) {
            const flags = r.u8();
            if (flags !== 0) fail("passive and explicit-memory data segments are not supported");
            const offset = readInit(r);
            checkInit(offset, I32, globals.length);
            const init = r.take(u32(r));
            datas.push({ offset: offset, bytes: init });
            return init;
          });
        }
        if (body.remaining()) fail("section size mismatch");
      }
    } catch (error) {
      if (error instanceof ctx.CompileError) throw error;
      if (error instanceof ctx.CompileError || error === reader.fail) ctx.fail(error.message || "malformed module");
      throw error;
    }
    if (codes.length !== funcTypes.length - imports.filter(function(item) { return item.kind === "function"; }).length) fail("missing code");
    if (dataCount != null && dataCount !== datas.length) fail("data count mismatch");
    for (let i = 0; i < exports.length; i++) {
      const item = exports[i];
      const count = item.kind === "function" ? funcTypes.length : item.kind === "table" ? tables.length + (imports.some(function(imp) { return imp.kind === "table"; }) ? 1 : 0) : item.kind === "memory" ? memories.length + (imports.some(function(imp) { return imp.kind === "memory"; }) ? 1 : 0) : globals.length + imports.filter(function(imp) { return imp.kind === "global"; }).length;
      if (item.index >= count) fail("export index out of range");
    }
    if (start != null && (start >= funcTypes.length || types[funcTypes[start]].params.length || types[funcTypes[start]].results.length)) fail("invalid start function");
    for (let i = 0; i < elements.length; i++) {
      if (!tables.length && !imports.some(function(item) { return item.kind === "table"; })) fail("element segment without a table");
      for (let n = 0; n < elements[i].items.length; n++) if (elements[i].items[n] >= funcTypes.length) fail("element function index");
    }
    if (datas.length && !memories.length && !imports.some(function(item) { return item.kind === "memory"; })) fail("data segment without a memory");
    return { types: types, imports: imports, funcTypes: funcTypes, tables: tables, memories: memories, globals: globals, exports: exports, elements: elements, codes: codes, datas: datas, custom: custom, start: start };
  }

  function memoryAccess(op) {
    const table = {
      0x28: { type: I32, size: 4, align: 2, kind: "i32", store: false },
      0x29: { type: I64, size: 8, align: 3, kind: "i64", store: false },
      0x2a: { type: F32, size: 4, align: 2, kind: "f32", store: false },
      0x2b: { type: F64, size: 8, align: 3, kind: "f64", store: false },
      0x2c: { type: I32, size: 1, align: 0, kind: "i32.load8_s", store: false },
      0x2d: { type: I32, size: 1, align: 0, kind: "i32.load8_u", store: false },
      0x2e: { type: I32, size: 2, align: 1, kind: "i32.load16_s", store: false },
      0x2f: { type: I32, size: 2, align: 1, kind: "i32.load16_u", store: false },
      0x30: { type: I64, size: 1, align: 0, kind: "i64.load8_s", store: false },
      0x31: { type: I64, size: 1, align: 0, kind: "i64.load8_u", store: false },
      0x32: { type: I64, size: 2, align: 1, kind: "i64.load16_s", store: false },
      0x33: { type: I64, size: 2, align: 1, kind: "i64.load16_u", store: false },
      0x34: { type: I64, size: 4, align: 2, kind: "i64.load32_s", store: false },
      0x35: { type: I64, size: 4, align: 2, kind: "i64.load32_u", store: false },
      0x36: { type: I32, size: 4, align: 2, kind: "i32", store: true },
      0x37: { type: I64, size: 8, align: 3, kind: "i64", store: true },
      0x38: { type: F32, size: 4, align: 2, kind: "f32", store: true },
      0x39: { type: F64, size: 8, align: 3, kind: "f64", store: true },
      0x3a: { type: I32, size: 1, align: 0, kind: "i32.store8", store: true },
      0x3b: { type: I32, size: 2, align: 1, kind: "i32.store16", store: true },
      0x3c: { type: I64, size: 1, align: 0, kind: "i64.store8", store: true },
      0x3d: { type: I64, size: 2, align: 1, kind: "i64.store16", store: true },
      0x3e: { type: I64, size: 4, align: 2, kind: "i64.store32", store: true },
    };
    return table[op];
  }
  function addressOf(record, addr, offset, size) {
    const start = (addr >>> 0) + (offset >>> 0);
    if (start > record.buffer.byteLength || size > record.buffer.byteLength - start) trap("out of bounds memory access");
    return start;
  }
  function rangeCheck(length, addr, size) {
    const start = addr >>> 0;
    const count = size >>> 0;
    if (start > length || count > length - start) trap("out of bounds memory access");
    return start;
  }
  function loadValue(record, ins, addr) {
    const view = record.view;
    const at = addressOf(record, addr, ins.offset, ins.size);
    const kind = ins.kind;
    if (kind === "i32") return view.getInt32(at, true);
    if (kind === "i64") {
      const lo = BigInt(view.getUint32(at, true));
      const hi = BigInt(view.getUint32(at + 4, true));
      return BigInt.asIntN(64, lo | (hi << 32n));
    }
    if (kind === "f32") return view.getFloat32(at, true);
    if (kind === "f64") return view.getFloat64(at, true);
    if (kind === "i32.load8_s") return view.getInt8(at);
    if (kind === "i32.load8_u") return view.getUint8(at);
    if (kind === "i32.load16_s") return view.getInt16(at, true);
    if (kind === "i32.load16_u") return view.getUint16(at, true);
    if (kind === "i64.load8_s") return BigInt(view.getInt8(at));
    if (kind === "i64.load8_u") return BigInt(view.getUint8(at));
    if (kind === "i64.load16_s") return BigInt(view.getInt16(at, true));
    if (kind === "i64.load16_u") return BigInt(view.getUint16(at, true));
    if (kind === "i64.load32_s") return BigInt(view.getInt32(at, true));
    if (kind === "i64.load32_u") return BigInt(view.getUint32(at, true));
    trap("bad load");
  }
  function storeValue(record, ins, addr, value) {
    const view = record.view;
    const at = addressOf(record, addr, ins.offset, ins.size);
    const kind = ins.kind;
    if (kind === "i32") view.setInt32(at, value | 0, true);
    else if (kind === "i64") {
      const u = BigInt.asUintN(64, value);
      view.setUint32(at, Number(u & 0xffffffffn), true);
      view.setUint32(at + 4, Number((u >> 32n) & 0xffffffffn), true);
    } else if (kind === "f32") view.setFloat32(at, Math.fround(value), true);
    else if (kind === "f64") view.setFloat64(at, value, true);
    else if (kind === "i32.store8" || kind === "i64.store8") view.setUint8(at, Number(kind === "i64.store8" ? (value & 0xffn) : (value & 0xff)));
    else if (kind === "i32.store16") view.setUint16(at, value & 0xffff, true);
    else if (kind === "i64.store16") view.setUint16(at, Number(value & 0xffffn), true);
    else if (kind === "i64.store32") view.setUint32(at, Number(BigInt.asUintN(32, value)), true);
    else trap("bad store");
  }
  function pagesOf(record) { return record.buffer.byteLength / PAGE; }
  function growRecord(record, delta) {
    if (typeof delta !== "number" || !Number.isInteger(delta) || delta < 0) return -1;
    const current = pagesOf(record);
    if (delta > 65536 || current > 65536 - delta) return -1;
    const next = current + delta;
    if (next > record.effectiveMax) return -1;
    if (delta === 0) return current;
    const grown = new ArrayBuffer(next * PAGE);
    new Uint8Array(grown).set(new Uint8Array(record.buffer));
    record.buffer = grown;
    record.view = new DataView(grown);
    return current;
  }
  function saturate(sub, value) {
    const signed = sub % 2 === 0;
    const bits = sub % 4 < 2 ? Math.fround(value) : value;
    if (sub < 4) {
      if (Number.isNaN(bits)) return 0;
      if (signed) {
        if (bits < -2147483648) return -2147483648;
        if (bits >= 2147483648) return 2147483647;
        return Math.trunc(bits) | 0;
      }
      if (bits <= -1) return 0;
      if (bits >= 4294967296) return -1;
      return Math.trunc(bits) >>> 0;
    }
    if (Number.isNaN(bits)) return 0n;
    if (signed) {
      if (bits < -9223372036854775808) return -9223372036854775808n;
      if (bits >= 9223372036854775808) return 9223372036854775807n;
      return BigInt(Math.trunc(bits));
    }
    if (bits <= -1) return 0n;
    if (bits >= 18446744073709551616) return -1n;
    return BigInt.asIntN(64, BigInt(Math.trunc(bits)));
  }
  function take(stack, count) {
    if (stack.length < count) trap("stack underflow");
    return count ? stack.splice(stack.length - count, count) : [];
  }
  function fromJs(value, type) {
    if (type === I32) return Number(value) | 0;
    if (type === I64) {
      if (typeof value !== "bigint") throw new TypeError("WebAssembly i64 argument must be a BigInt");
      return BigInt.asIntN(64, value);
    }
    if (type === F32) return Math.fround(Number(value));
    return Number(value);
  }
  function toJs(value, type) {
    if (type === I32) return value | 0;
    if (type === I64) return BigInt.asIntN(64, value);
    if (type === F32) return Math.fround(value);
    return value;
  }
  function resultsToJs(values, types) {
    if (!types.length) return undefined;
    if (types.length === 1) return toJs(values[0], types[0]);
    const out = [];
    for (let i = 0; i < types.length; i++) out.push(toJs(values[i], types[i]));
    return out;
  }
  function callImport(func, args) {
    const jsArgs = [];
    for (let i = 0; i < func.type.params.length; i++) jsArgs.push(toJs(args[i], func.type.params[i]));
    const returned = func.fn.apply(undefined, jsArgs);
    if (!func.type.results.length) return [];
    if (func.type.results.length === 1) return [fromJs(returned, func.type.results[0])];
    if (!Array.isArray(returned) || returned.length < func.type.results.length) {
      throw new TypeError("imported function returned too few values");
    }
    const out = [];
    for (let i = 0; i < func.type.results.length; i++) out.push(fromJs(returned[i], func.type.results[i]));
    return out;
  }
  function interpret(instance, state, func, args) {
    const locals = args.slice();
    for (let i = args.length; i < func.localTypes.length; i++) locals.push(zero(func.localTypes[i]));
    const stack = [];
    const controls = [{ kind: "func", height: 0, params: 0, results: func.resultCount, end: func.code.length }];
    let pc = 0;
    const code = func.code;
    while (pc < code.length) {
      if (++state.steps > MAX_STEPS) trap("software WebAssembly step limit exceeded");
      const ins = code[pc++];
      const op = ins.op;
      if (op === 0x00) trap("unreachable");
      else if (op === 0x01) continue;
      else if (op === 0x02 || op === 0x03) {
        controls.push({ kind: op === 0x03 ? "loop" : "block", height: stack.length - ins.paramCount, params: ins.paramCount, results: ins.resultCount, start: pc, end: ins.end });
      } else if (op === 0x04) {
        const cond = stack.pop();
        controls.push({ kind: "if", height: stack.length - ins.paramCount, params: ins.paramCount, results: ins.resultCount, end: ins.end });
        if (!cond) {
          if (ins.elsePc == null) { controls.pop(); pc = ins.end + 1; }
          else pc = ins.elsePc;
        }
      } else if (op === 0x05) {
        const frame = controls.pop();
        const produced = take(stack, frame.results);
        stack.length = frame.height;
        for (let i = 0; i < produced.length; i++) stack.push(produced[i]);
        pc = ins.end + 1;
      } else if (op === 0x0b) controls.pop();
      else if (op === 0x0c) pc = branch(controls, stack, ins.label);
      else if (op === 0x0d) { if (stack.pop()) pc = branch(controls, stack, ins.label); }
      else if (op === 0x0e) {
        const index = stack.pop() >>> 0;
        const label = index < ins.labels.length ? ins.labels[index] : ins.defaultLabel;
        pc = branch(controls, stack, label);
      } else if (op === 0x0f) pc = branch(controls, stack, controls.length - 1);
      else if (op === 0x10) pushAll(stack, invoke(instance, state, ins.func, take(stack, instance.funcs[ins.func].type.params.length)));
      else if (op === 0x11) {
        const index = stack.pop() >>> 0;
        const table = instance.table;
        if (!table || index >= table.elements.length || !table.elements[index]) trap("undefined element");
        const entry = table.elements[index];
        if (entry.typeIndex !== ins.type) trap("indirect call type mismatch");
        const callee = instance.types[ins.type];
        pushAll(stack, invoke(instance, state, entry.index, take(stack, callee.params.length)));
      } else if (op === 0x1a) stack.pop();
      else if (op === 0x1b) {
        const cond = stack.pop();
        const right = stack.pop();
        const left = stack.pop();
        stack.push(cond ? left : right);
      } else if (op === 0x20) stack.push(locals[ins.index]);
      else if (op === 0x21) locals[ins.index] = stack.pop();
      else if (op === 0x22) locals[ins.index] = stack[stack.length - 1];
      else if (op === 0x23) stack.push(instance.globals[ins.index].value);
      else if (op === 0x24) instance.globals[ins.index].value = stack.pop();
      else if (op >= 0x28 && op <= 0x35) stack.push(loadValue(instance.memory, ins, stack.pop()));
      else if (op >= 0x36 && op <= 0x3e) {
        const value = stack.pop();
        storeValue(instance.memory, ins, stack.pop(), value);
      } else if (op === 0x3f) stack.push(pagesOf(instance.memory));
      else if (op === 0x40) stack.push(growRecord(instance.memory, stack.pop() | 0) | 0);
      else if (op >= 0x41 && op <= 0x44) stack.push(ins.value);
      else if (op === 0xfc && ins.sub <= 7) stack.push(ins.sub >= 4 ? saturate(ins.sub, stack.pop()) : saturate(ins.sub, stack.pop()));
      else if (op === 0xfc && ins.sub === 10) {
        const count = stack.pop() >>> 0;
        const src = stack.pop() >>> 0;
        const dest = stack.pop() >>> 0;
        const length = instance.memory.buffer.byteLength;
        rangeCheck(length, src, count);
        rangeCheck(length, dest, count);
        const bytes = new Uint8Array(instance.memory.buffer);
        const copy = bytes.slice(src, src + count);
        bytes.set(copy, dest);
      } else if (op === 0xfc && ins.sub === 11) {
        const count = stack.pop() >>> 0;
        const value = stack.pop() & 0xff;
        const dest = rangeCheck(instance.memory.buffer.byteLength, stack.pop(), count);
        new Uint8Array(instance.memory.buffer).fill(value, dest, dest + count);
      } else {
        const run = exec[op];
        if (!run) trap("unimplemented opcode 0x" + op.toString(16));
        run(stack);
      }
    }
    return stack;
  }
  function pushAll(stack, values) { for (let i = 0; i < values.length; i++) stack.push(values[i]); }
  function branch(controls, stack, depth) {
    const index = controls.length - 1 - depth;
    const frame = controls[index];
    const arity = frame.kind === "loop" ? frame.params : frame.results;
    const values = take(stack, arity);
    stack.length = frame.height;
    pushAll(stack, values);
    if (frame.kind === "loop") {
      controls.length = index + 1;
      return frame.start;
    }
    controls.length = index;
    return frame.end + 1;
  }
  function invoke(instance, state, index, args) {
    if (state.depth >= MAX_DEPTH) trap("software WebAssembly call stack limit exceeded");
    state.depth++;
    try {
      const func = instance.funcs[index];
      if (func.import) return callImport(func, args);
      return interpret(instance, state, func, args);
    } finally { state.depth--; }
  }

  function evalConst(expr, globals) {
    if (expr.op === "const") return expr.value;
    return globals[expr.index].value;
  }
  function makeRecord(initial, declaredMax) {
    if (initial > MAX_PAGES) {
      const error = new RangeError("memory initial " + initial + " pages exceeds the 1024-page (64 MiB) software limit");
      throw error;
    }
    const effective = Math.min(declaredMax == null ? MAX_PAGES : declaredMax, MAX_PAGES);
    const record = { buffer: new ArrayBuffer(initial * PAGE), declaredMax: declaredMax, effectiveMax: effective };
    record.view = new DataView(record.buffer);
    return record;
  }
  function limitsMatch(actualMin, actualMax, required) {
    if (actualMin < required.min) return false;
    if (required.max != null && (actualMax == null || actualMax > required.max)) return false;
    return true;
  }

