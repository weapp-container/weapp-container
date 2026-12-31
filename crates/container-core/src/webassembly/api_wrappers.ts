  // Only the opt-in native QuickJS bootstrap installs this one-shot binding.
  const linkNumeric = globalThis.__container_link_numeric_wasm;
  delete globalThis.__container_link_numeric_wasm;
  const numericLoaders = new WeakMap();
  function createApi() {
    const ctx = {
      CompileError: makeError("CompileError"),
      LinkError: makeError("LinkError"),
      RuntimeError: makeError("RuntimeError"),
    };
    ctx.fail = function(message) { throw new ctx.CompileError(message); };
    ctx.link = function(message) { throw new ctx.LinkError(message); };
    ctx.trap = function(message) { throw new ctx.RuntimeError(message); };

    function Memory(descriptor) {
      if (!(this instanceof Memory)) throw new TypeError("WebAssembly.Memory must be called with new");
      if (!descriptor || typeof descriptor !== "object") throw new TypeError("memory descriptor");
      if (descriptor.shared) throw new TypeError("shared memories are not supported");
      const initial = descriptor.initial;
      if (typeof initial !== "number" || !Number.isInteger(initial) || initial < 0) throw new RangeError("memory initial");
      let declared = null;
      if (descriptor.maximum != null) {
        if (typeof descriptor.maximum !== "number" || !Number.isInteger(descriptor.maximum) || descriptor.maximum < initial) throw new RangeError("memory maximum");
        declared = descriptor.maximum;
      }
      let record;
      try { record = makeRecord(initial, declared); }
      catch (error) { if (error instanceof RangeError) throw error; throw error; }
      Object.defineProperty(this, "__memory", { value: record });
      Object.defineProperty(this, "buffer", { get: function() { return record.buffer; }, enumerable: true });
    }
    Memory.prototype.grow = function(delta) {
      const pages = typeof delta === "number" ? delta : Number(delta);
      return growRecord(this.__memory, pages);
    };
    function Table(descriptor) {
      if (!(this instanceof Table)) throw new TypeError("WebAssembly.Table must be called with new");
      if (!descriptor || (descriptor.element !== "funcref" && descriptor.element !== "anyfunc")) throw new TypeError("table element type");
      const initial = descriptor.initial;
      if (typeof initial !== "number" || !Number.isInteger(initial) || initial < 0 || initial > MAX_TABLE) throw new RangeError("table initial");
      let max = null;
      if (descriptor.maximum != null) {
        if (typeof descriptor.maximum !== "number" || !Number.isInteger(descriptor.maximum) || descriptor.maximum < initial || descriptor.maximum > 10000000) throw new RangeError("table maximum");
        max = descriptor.maximum;
      }
      const elements = new Array(initial).fill(null);
      Object.defineProperty(this, "__table", { value: { elements: elements, declaredMax: max, element: descriptor.element } });
      Object.defineProperty(this, "length", { get: function() { return elements.length; }, enumerable: true });
    }
    Table.prototype.get = function(index) {
      const elements = this.__table.elements;
      if (typeof index !== "number" || !Number.isInteger(index) || index < 0 || index >= elements.length) throw new RangeError("table.get");
      const entry = elements[index];
      return entry ? entry.wrapper : null;
    };
    Table.prototype.set = function(index, value) {
      const elements = this.__table.elements;
      if (typeof index !== "number" || !Number.isInteger(index) || index < 0 || index >= elements.length) throw new RangeError("table.set");
      if (value === null) { elements[index] = null; return; }
      if (typeof value !== "function") throw new TypeError("table.set expects a function");
      elements[index] = value.__wasmRef || { typeIndex: -1, index: -1, wrapper: value };
    };
    Table.prototype.grow = function(delta, value) {
      const table = this.__table;
      if (typeof delta !== "number" || !Number.isInteger(delta) || delta < 0) return -1;
      const next = table.elements.length + delta;
      const cap = table.declaredMax == null ? MAX_TABLE : Math.min(table.declaredMax, MAX_TABLE);
      if (next > cap) return -1;
      const fill = value == null ? null : (typeof value === "function" ? (value.__wasmRef || { typeIndex: -1, index: -1, wrapper: value }) : null);
      if (value != null && typeof value !== "function") throw new TypeError("table.grow");
      const previous = table.elements.length;
      for (let i = 0; i < delta; i++) table.elements.push(fill);
      return previous;
    };
    function Global(descriptor, value) {
      if (!(this instanceof Global)) throw new TypeError("WebAssembly.Global must be called with new");
      if (!descriptor || !Object.prototype.hasOwnProperty.call(NAME_TYPE, descriptor.value)) throw new TypeError("global descriptor");
      const type = NAME_TYPE[descriptor.value];
      const mutable = !!descriptor.mutable;
      const cell = { type: type, mutable: mutable, value: value === undefined ? zero(type) : fromJs(value, type) };
      Object.defineProperty(this, "__global", { value: cell });
      Object.defineProperty(this, "value", {
        get: function() { return toJs(cell.value, type); },
        set: function(next) {
          if (!mutable) throw new TypeError("immutable global");
          cell.value = fromJs(next, type);
        },
        enumerable: true,
      });
    }
    function Module(bytes) {
      if (!(this instanceof Module)) throw new TypeError("WebAssembly.Module must be called with new");
      let compiled;
      try { compiled = compileBytes(ctx, bytes); }
      catch (error) {
        if (error instanceof ctx.CompileError) throw error;
        if (error instanceof RangeError || error instanceof TypeError) throw error;
        ctx.fail(error && error.message ? error.message : "malformed module");
      }
      Object.defineProperty(this, "__module", { value: compiled });
    }
    function moduleOf(value) {
      if (!value || !value.__module) throw new TypeError("expected a WebAssembly.Module from this runtime");
      return value.__module;
    }
    Module.exports = function(moduleObject) {
      const compiled = moduleOf(moduleObject);
      return compiled.exports.map(function(item) { return { name: item.name, kind: item.kind }; });
    };
    Module.imports = function(moduleObject) {
      const compiled = moduleOf(moduleObject);
      return compiled.imports.map(function(item) { return { module: item.module, name: item.name, kind: item.kind }; });
    };
    Module.customSections = function(moduleObject, name) {
      const compiled = moduleOf(moduleObject);
      const out = [];
      for (let i = 0; i < compiled.custom.length; i++) {
        if (compiled.custom[i].name !== String(name)) continue;
        out.push(new Uint8Array(compiled.custom[i].bytes).slice().buffer);
      }
      return out;
    };
    function wrapperFor(instance, index) {
      if (instance.wrappers[index]) return instance.wrappers[index];
      const func = instance.funcs[index];
      const ref = { typeIndex: func.typeIndex, index: index, wrapper: null };
      function wrapper() {
        const args = [];
        for (let i = 0; i < func.type.params.length; i++) args.push(fromJs(arguments[i], func.type.params[i]));
        const values = withActive(ctx, function() {
          return invoke(instance, { steps: 0, depth: 0 }, index, args);
        });
        return resultsToJs(values, func.type.results);
      }
      ref.wrapper = wrapper;
      Object.defineProperty(wrapper, "__wasmRef", { value: ref });
      instance.wrappers[index] = wrapper;
      return wrapper;
    }
    function link(compiled, importObject) {
      const imports = importObject || {};
      const funcs = [];
      const globals = [];
      const memories = [];
      const tables = [];
      const importFuncCount = compiled.imports.filter(function(item) { return item.kind === "function"; }).length;
      for (let i = 0; i < compiled.imports.length; i++) {
        const wanted = compiled.imports[i];
        const namespace = imports[wanted.module];
        if (!namespace || typeof namespace !== "object") ctx.link("missing import " + wanted.module + "." + wanted.name);
        const value = namespace[wanted.name];
        if (wanted.kind === "function") {
          if (typeof value !== "function") ctx.link("function import " + wanted.name);
          funcs.push({ import: true, fn: value, typeIndex: wanted.typeIndex, type: compiled.types[wanted.typeIndex], resultCount: compiled.types[wanted.typeIndex].results.length });
        } else if (wanted.kind === "memory") {
          if (!(value instanceof Memory)) ctx.link("memory import " + wanted.name);
          const record = value.__memory;
          if (!limitsMatch(pagesOf(record), record.declaredMax, wanted.limits)) ctx.link("memory import limits");
          if (pagesOf(record) > MAX_PAGES) ctx.link("imported memory exceeds the 64 MiB software limit");
          memories.push(record);
        } else if (wanted.kind === "table") {
          if (!(value instanceof Table)) ctx.link("table import " + wanted.name);
          const table = value.__table;
          if (!limitsMatch(table.elements.length, table.declaredMax, wanted.limits)) ctx.link("table import limits");
          tables.push(table);
        } else if (!(value instanceof Global) || value.__global.type !== wanted.type || value.__global.mutable !== wanted.mutable) {
          ctx.link("global import " + wanted.name);
        } else globals.push(value.__global);
      }
      for (let i = 0; i < compiled.memories.length; i++) {
        const limits = compiled.memories[i];
        if (limits.min > MAX_PAGES) ctx.link("memory initial " + limits.min + " pages exceeds the 1024-page (64 MiB) software limit");
        memories.push(makeRecord(limits.min, limits.max));
      }
      for (let i = 0; i < compiled.tables.length; i++) {
        const limits = compiled.tables[i];
        if (limits.min > MAX_TABLE) ctx.link("table exceeds the software limit");
        tables.push({ elements: new Array(limits.min).fill(null), declaredMax: limits.max == null ? null : limits.max });
      }
      for (let i = 0; i < compiled.codes.length; i++) {
        const code = compiled.codes[i];
        const type = compiled.types[code.typeIndex];
        funcs.push({ import: false, typeIndex: code.typeIndex, type: type, localTypes: code.localTypes, code: code.code, resultCount: type.results.length });
      }
      for (let i = 0; i < compiled.globals.length; i++) {
        const global = compiled.globals[i];
        globals.push({ type: global.type, mutable: global.mutable, value: evalConst(global.init, globals) });
      }
      if (memories.length > 1 || tables.length > 1) ctx.link("multiple memories or tables are not supported");
      const instance = { types: compiled.types, funcs: funcs, globals: globals, memory: memories[0] || null, table: tables[0] || null, wrappers: [] };
      for (let i = 0; i < compiled.elements.length; i++) {
        const segment = compiled.elements[i];
        const offset = evalConst(segment.offset, globals) >>> 0;
        if (!instance.table || offset > instance.table.elements.length || segment.items.length > instance.table.elements.length - offset) ctx.link("element segment out of bounds");
        for (let n = 0; n < segment.items.length; n++) {
          const fn = segment.items[n];
          wrapperFor(instance, fn);
          instance.table.elements[offset + n] = instance.wrappers[fn].__wasmRef;
        }
      }
      for (let i = 0; i < compiled.datas.length; i++) {
        const segment = compiled.datas[i];
        const offset = evalConst(segment.offset, globals) >>> 0;
        if (!instance.memory || offset > instance.memory.buffer.byteLength || segment.bytes.length > instance.memory.buffer.byteLength - offset) ctx.link("data segment out of bounds");
        new Uint8Array(instance.memory.buffer).set(segment.bytes, offset);
      }
      if (compiled.start != null) {
        withActive(ctx, function() { invoke(instance, { steps: 0, depth: 0 }, compiled.start, []); });
      }
      const exported = {};
      for (let i = 0; i < compiled.exports.length; i++) {
        const item = compiled.exports[i];
        let value;
        if (item.kind === "function") value = wrapperFor(instance, item.index);
        else if (item.kind === "global") {
          const cell = instance.globals[item.index];
          value = Object.create(Global.prototype);
          Object.defineProperty(value, "__global", { value: cell });
          Object.defineProperty(value, "value", {
            get: function() { return toJs(cell.value, cell.type); },
            set: function(next) {
              if (!cell.mutable) throw new TypeError("immutable global");
              cell.value = fromJs(next, cell.type);
            },
            enumerable: true,
          });
        } else if (item.kind === "memory") {
          value = Object.create(Memory.prototype);
          Object.defineProperty(value, "__memory", { value: instance.memory });
          Object.defineProperty(value, "buffer", { get: function() { return instance.memory.buffer; }, enumerable: true });
        } else {
          value = Object.create(Table.prototype);
          Object.defineProperty(value, "__table", { value: instance.table });
          Object.defineProperty(value, "length", { get: function() { return instance.table.elements.length; }, enumerable: true });
        }
        exported[item.name] = value;
      }
      return { exports: exported, memoryObject: memories[0] ? null : null, importFuncCount: importFuncCount };
    }
    // Read section metadata, never expand the instruction stream into JS objects.
    // Wasmtime independently validates the complete binary before imports run.
    const nativeModules = new WeakMap();
    function numericPackage(bytes, imports) {
      if (!(bytes instanceof ArrayBuffer) || bytes.byteLength > 4 * 1024 * 1024) return null;
      const info = compileBytes(ctx, bytes, true);
      if (!info.imports.length || info.imports.length > 128 || info.start != null
          || info.memories.length !== 1 || info.memories[0].min > MAX_PAGES
          || info.exports.length > 256 || !info.exports.some(item => item.kind === "memory")
          || info.imports.some(item => item.kind !== "function")
          || info.exports.some(item => item.kind !== "function" && item.kind !== "memory")) return null;
      // Wasmtime checks the boundary signatures. Internal helpers do not cross the bridge.
      const module = Object.create(Module.prototype);
      const binary = bytes.slice(0);
      const invoke = linkNumeric(binary);
      if (!invoke) return null;
      // Keep the original bytes private. Module exports/imports/customSections
      // retain their public behaviour, including instantiating it a second time.
      Object.defineProperty(module, "__module", { value: info });
      nativeModules.set(module, binary);
      return { module, instance: numericInstance(info, imports, invoke) };
    }
    function numericInstance(info, imports, invoke) {
      const funcs = info.imports.map(item => {
        const namespace = imports && imports[item.module];
        const fn = namespace && namespace[item.name];
        if (typeof fn !== "function") ctx.link("function import " + item.module + "." + item.name);
        return { fn, type: info.types[item.typeIndex] };
      });
      const limits = info.memories[0];
      const memory = new Memory({ initial: limits.min, maximum: limits.max });
      const exports = Object.create(null);
      const wrappers = [];
      let active = false, needsDownload = false;
      function call(index, args) {
        if (active) ctx.trap("cannot re-enter the same native WebAssembly instance from an import");
        let failed = false, failure;
        function relay(i, values) {
          try {
            if (i === -1) {
              // After a failed grow the guest is authoritative, not the shorter
              // mirror. Retry at the next call, never on the same failing stack.
              if (failed && needsDownload) return null;
              const delta = values - memory.buffer.byteLength / PAGE;
              if (delta > 0 && memory.grow(delta) < 0) throw new RangeError("native WebAssembly memory growth failed");
              return memory.buffer;
            }
            return callImport(funcs[i], values)[0];
          } catch (error) {
            if (i === -1) needsDownload = true;
            if (!failed) failure = error;
            failed = true;
            return null;
          }
        }
        active = true;
        try {
          if (needsDownload) {
            const restored = invoke(-1, [], relay);
            if (failed) throw failure;
            if (restored === null) ctx.trap("native WebAssembly memory synchronization failed");
            needsDownload = false;
          }
          const result = invoke(index, args, relay);
          if (failed) throw failure;
          if (result === null) ctx.trap("native WebAssembly trap or execution limit exceeded");
          return result;
        } finally {
          active = false;
        }
      }
      call(-1, []);
      for (let i = 0; i < info.exports.length; i++) {
        const item = info.exports[i];
        if (item.kind === "memory") {
          exports[item.name] = memory;
          continue;
        }
        const type = info.types[info.funcTypes[item.index]];
        if (!wrappers[item.index]) wrappers[item.index] = function() {
          const args = [];
          for (let n = 0; n < type.params.length; n++) args.push(fromJs(arguments[n], type.params[n]));
          return call(i, args);
        };
        exports[item.name] = wrappers[item.index];
      }
      const instance = Object.create(Instance.prototype);
      Object.defineProperty(instance, "exports", { value: exports, enumerable: true });
      Object.defineProperty(instance, "nativeBackend", { value: "wasmtime" });
      return instance;
    }
    function Instance(moduleObject, importObject) {
      if (!(this instanceof Instance)) throw new TypeError("WebAssembly.Instance must be called with new");
      let compiled = moduleOf(moduleObject);
      const binary = nativeModules.get(moduleObject);
      if (binary) {
        const invoke = linkNumeric(binary);
        if (invoke) return numericInstance(compiled, importObject, invoke);
        // A busy native pool must behave like an ordinary package load. The
        // metadata-only module has no executable interpreter instructions.
        compiled = compileBytes(ctx, binary);
      }
      let linked;
      try { linked = link(compiled, importObject); }
      catch (error) {
        if (error instanceof ctx.LinkError || error instanceof ctx.RuntimeError || error instanceof TypeError || error instanceof RangeError) throw error;
        ctx.link(error && error.message ? error.message : "link failed");
      }
      Object.defineProperty(this, "exports", { value: linked.exports, enumerable: true });
    }
    function validate(bytes) {
      try { compileBytes(ctx, bytes); return true; }
      catch (error) {
        if (error instanceof ctx.CompileError) return false;
        throw error;
      }
    }
    function compile(bytes) {
      return Promise.resolve().then(function() { return new Module(bytes); });
    }
    function instantiate(source, importObject) {
      return Promise.resolve().then(function() {
        if (source instanceof Module) return new Instance(source, importObject);
        const module = new Module(source);
        return { module: module, instance: new Instance(module, importObject) };
      });
    }
    const api = {
      Module: Module,
      Instance: Instance,
      Memory: Memory,
      Table: Table,
      Global: Global,
      CompileError: ctx.CompileError,
      LinkError: ctx.LinkError,
      RuntimeError: ctx.RuntimeError,
      validate: validate,
      compile: compile,
      instantiate: instantiate,
    };
    if (typeof linkNumeric === "function") numericLoaders.set(api, numericPackage);
    return api;
  }

  function readPackage(path, api) {
    if (typeof path !== "string" || !path) throw new TypeError("WXWebAssembly.instantiate path must be a string");
    if (/\.wasm\.br$/i.test(path)) throw new api.CompileError("brotli-compressed wasm (.wasm.br) is not supported");
    if (/^[a-z]+:\/\//i.test(path)) throw new api.LinkError("WXWebAssembly.instantiate only reads a mini-game package path");
    if (typeof __container_wasm_asset === 'function') {
      const asset = __container_wasm_asset(path);
      if (asset) return asset;
    }
    const wx = globalThis.wx;
    if (!wx || !wx.getFileSystemManager) throw new api.LinkError("mini-game file system is unavailable");
    let data;
    try { data = wx.getFileSystemManager().readFileSync(path); }
    catch (error) { throw new api.LinkError("cannot read wasm " + path + ": " + (error && (error.errMsg || error.message) || error)); }
    if (data instanceof ArrayBuffer || ArrayBuffer.isView(data)) return data;
    throw new api.LinkError("wasm path did not return binary");
  }
  function createWx(api) {
    return {
      Module: api.Module,
      Instance: api.Instance,
      Memory: api.Memory,
      Table: api.Table,
      Global: api.Global,
      CompileError: api.CompileError,
      LinkError: api.LinkError,
      RuntimeError: api.RuntimeError,
      validate: function(source) { return typeof source === "string" ? false : api.validate(source); },
      compile: function(source) {
        return Promise.resolve().then(function() {
          return api.compile(typeof source === "string" ? readPackage(source, api) : source);
        });
      },
      instantiate: function(source, importObject) {
        return Promise.resolve().then(function() {
          const bytes = typeof source === "string" ? readPackage(source, api) : source;
          const numeric = typeof source === "string" && numericLoaders.get(api);
          if (numeric) {
            const linked = numeric(bytes, importObject);
            if (linked) return linked;
          }
          if (typeof __container_try_native_wasm === "function") {
            const native = __container_try_native_wasm(api, bytes, importObject);
            if (native) return native;
          }
          // 原生 WebAssembly 宿主优先在微任务内同步完成 Module/Instance 构造，避免后台编译错过当前微任务轮次；
          // 仅对 new api.Module 的同步编译体积限制（RangeError）回退到异步 api.instantiate，
          // 避免 imports getter 或 start 回调抛出的 RangeError 触发重试导致用户副作用执行两次。
          if (bytes instanceof ArrayBuffer || ArrayBuffer.isView(bytes)) {
            let module;
            try {
              module = new api.Module(bytes);
            } catch (error) {
              if (!(error instanceof RangeError)) throw error;
              return api.instantiate(bytes, importObject);
            }
            return { module: module, instance: new api.Instance(module, importObject) };
          }
          return api.instantiate(bytes, importObject);
        });
      },
    };
  }
  return function(target, options) {
    const root = target || globalThis;
    const force = !!(options && options.force);
    const existing = root.WebAssembly;
    const keep = !force && existing && typeof existing.Module === "function" && typeof existing.Instance === "function";
    if (keep) {
      if (!root.WXWebAssembly) root.WXWebAssembly = createWx(existing);
      return existing;
    }
    const api = createApi();
    root.WebAssembly = api;
    root.WXWebAssembly = createWx(api);
    return api;
  };
})();
__container_install_webassembly();
