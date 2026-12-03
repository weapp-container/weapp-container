// Synchronous ECMAScript View profile. This realm deliberately keeps standard
// intrinsics mutable and never loads the WXS property ABI or its copy membrane.
// Only complete JSON batches cross the native boundary; this is not a security
// sandbox. Every transport operation below captures its intrinsic before code
// can run. Transport records/arrays have null prototypes, including replies, so
// inherited getters, iterators and toJSON hooks cannot corrupt later turns.
(function () {
  "use strict";
  const root = globalThis;
  // QuickJS ignores sourceURL comments in Function bodies. The engine supplies
  // a compiler during bootstrap only; capture it privately and remove the
  // global before any app unit can execute. It is used only for bundled units,
  // never for individual render nodes or value transport.
  const nativeModuleCompiler = root.__weappContainer_compileModernFactory;
  delete root.__weappContainer_compileModernFactory;
  const NativeFunction = Function,
    NativeProxy = Proxy,
    NativeMap = Map;
  const NativeWeakMap = WeakMap,
    NativeError = Error,
    NativeArray = Array;
  const apply = Reflect.apply,
    nativeDefine = Object.defineProperty;
  const create = Object.create,
    getPrototype = Object.getPrototypeOf;
  const setPrototype = Object.setPrototypeOf,
    descriptor = Object.getOwnPropertyDescriptor;
  const objectPrototype = Object.prototype,
    array = Array.isArray;
  const keys = Object.keys,
    stringify = JSON.stringify,
    finite = Number.isFinite;
  const NativeString = String,
    is = Object.is;
  const unscopables = Symbol.unscopables;
  const mathMax = Math.max,
    mathMin = Math.min;
  const identifier = /^[A-Za-z_$][A-Za-z0-9_$]*$/;
  const uncurry =
    (fn) =>
    (receiver, ...args) =>
      apply(fn, receiver, args);
  const own = uncurry(Object.prototype.hasOwnProperty);
  const mapGet = uncurry(Map.prototype.get),
    mapSet = uncurry(Map.prototype.set);
  const mapHas = uncurry(Map.prototype.has),
    mapDelete = uncurry(Map.prototype.delete);
  const mapSize = uncurry(descriptor(Map.prototype, "size").get);
  const mapIterator = uncurry(Map.prototype.keys);
  const iteratorNext = uncurry(getPrototype(new NativeMap().keys()).next);
  const weakHas = uncurry(WeakMap.prototype.has),
    weakGet = uncurry(WeakMap.prototype.get);
  const weakSet = uncurry(WeakMap.prototype.set),
    weakDelete = uncurry(WeakMap.prototype.delete);
  const stringSlice = uncurry(String.prototype.slice),
    stringIndexOf = uncurry(String.prototype.indexOf);
  const stringStartsWith = uncurry(String.prototype.startsWith),
    stringEndsWith = uncurry(String.prototype.endsWith);
  const stringTrim = uncurry(String.prototype.trim),
    stringCodePointAt = uncurry(String.prototype.codePointAt);
  const regexpExec = uncurry(RegExp.prototype.exec),
    nativeSort = uncurry(Array.prototype.sort);

  function define(target, name, fields) {
    // ToPropertyDescriptor consults inherited get/set/value fields as well.
    // This boundary accepts only trusted descriptor records, including native
    // getOwnPropertyDescriptor results, and removes their mutable prototype.
    return nativeDefine(target, name, setPrototype(fields, null));
  }
  function list(...values) {
    return setPrototype(values, null);
  }
  function recordOf(fields) {
    const result = create(null),
      names = keys(fields);
    for (let index = 0; index < names.length; index++) {
      const name = names[index];
      define(result, name, descriptor(fields, name));
    }
    return result;
  }
  function push(value, ...items) {
    for (let index = 0; index < items.length; index++)
      define(value, value.length, {
        value: items[index],
        writable: true,
        enumerable: true,
        configurable: true,
      });
    return value.length;
  }
  function append(value, items) {
    for (let index = 0; index < items.length; index++)
      push(value, items[index]);
    return value;
  }
  function appended(value, item) {
    const result = list();
    append(result, value);
    push(result, item);
    return result;
  }
  function pop(value) {
    if (!value.length) return undefined;
    const item = value[value.length - 1];
    value.length--;
    return item;
  }
  function map(value, callback) {
    const result = list();
    for (let index = 0; index < value.length; index++)
      push(result, callback(value[index], index, value));
    return result;
  }
  function some(value, callback) {
    for (let index = 0; index < value.length; index++)
      if (callback(value[index], index, value)) return true;
    return false;
  }
  function every(value, callback) {
    for (let index = 0; index < value.length; index++)
      if (!callback(value[index], index, value)) return false;
    return true;
  }
  function includes(value, item) {
    if (typeof value === "string") return stringIndexOf(value, item) >= 0;
    return some(value, (candidate) => candidate === item);
  }
  function slice(value, start, end) {
    if (typeof value === "string") return stringSlice(value, start, end);
    const result = list(),
      length = value.length;
    start =
      start === undefined
        ? 0
        : start < 0
          ? mathMax(0, length + start)
          : mathMin(length, start);
    end =
      end === undefined
        ? length
        : end < 0
          ? mathMax(0, length + end)
          : mathMin(length, end);
    for (let index = start; index < end; index++) push(result, value[index]);
    return result;
  }
  function split(value, separator) {
    const result = list();
    let start = 0,
      next;
    while ((next = stringIndexOf(value, separator, start)) >= 0) {
      push(result, stringSlice(value, start, next));
      start = next + separator.length;
    }
    push(result, stringSlice(value, start));
    return result;
  }
  function join(value, separator) {
    let result = "";
    for (let index = 0; index < value.length; index++)
      result += (index ? separator : "") + value[index];
    return result;
  }
  function sort(value, compare) {
    return nativeSort(value, compare);
  }
  function test(pattern, value) {
    return regexpExec(pattern, value) !== null;
  }
  function mapKeys(value) {
    const result = list(),
      iterator = mapIterator(value);
    let next;
    while (!(next = iteratorNext(iterator)).done) push(result, next.value);
    return result;
  }
  function replacePrefix(value) {
    if (stringStartsWith(value, "./")) value = stringSlice(value, 2);
    if (stringStartsWith(value, "/")) value = stringSlice(value, 1);
    return value;
  }
  // Input parsing stays native. Metadata removes prototype lookups left by the
  // parser while task.data keeps normal JS data in this realm. Replies are
  // encoded privately: QuickJS's native JSON writer uses a mutable Array stack
  // internally and can invoke an inherited index setter even for safe replies.
  function metadata(value, depth = 0) {
    if (depth > 256) invalid("maximum transport depth exceeded");
    if (value === null || typeof value !== "object") return value;
    if (array(value)) {
      const result = list();
      for (let index = 0; index < value.length; index++)
        push(result, metadata(value[index], depth + 1));
      return result;
    }
    const result = create(null),
      names = keys(value);
    const task =
      own(value, "taskId") && own(value, "scopeId") && own(value, "documentId");
    for (let index = 0; index < names.length; index++) {
      const key = names[index];
      define(result, key, {
        value:
          task && key === "data" ? value[key] : metadata(value[key], depth + 1),
        writable: true,
        enumerable: true,
        configurable: true,
      });
    }
    return result;
  }
  let modules = new NativeMap(),
    scopes = new NativeMap(),
    expressionCache = new NativeMap();
  const internalErrors = new NativeWeakMap(),
    MAX_EXPRESSIONS = 4096;
  let busy = false;
  function fail(code, message) {
    const error = new NativeError(message);
    weakSet(internalErrors, error, code);
    throw error;
  }
  function invalid(message) {
    fail("ERR_VIEW_INVALID_BATCH", message);
  }
  function unsupported(message) {
    fail("ERR_VIEW_UNSUPPORTED_VALUE", message);
  }
  // ECMAScript strings may contain unpaired UTF-16 surrogates internally, but
  // the Rust/JSON sink stores Unicode scalar values. Reject only at that sink;
  // do not silently replace user data or restrict ordinary JS computations.
  function scalarString(value) {
    for (let index = 0; index < value.length; index++) {
      const code = stringCodePointAt(value, index);
      if (code >= 0xd800 && code <= 0xdfff) return false;
      if (code >= 0x10000) index++;
    }
    return true;
  }
  function sinkString(value) {
    if (!scalarString(value))
      unsupported("unpaired UTF-16 surrogate cannot enter a View transport sink");
    return value;
  }
  function diagnosticString(value) {
    if (scalarString(value)) return value;
    const hex = "0123456789abcdef";
    let result = "";
    for (let index = 0; index < value.length; index++) {
      const code = stringCodePointAt(value, index);
      if (code >= 0xd800 && code <= 0xdfff)
        result +=
          "\\u" +
          hex[(code >> 12) & 15] +
          hex[(code >> 8) & 15] +
          hex[(code >> 4) & 15] +
          hex[code & 15];
      else {
        result += stringSlice(value, index, index + (code >= 0x10000 ? 2 : 1));
        if (code >= 0x10000) index++;
      }
    }
    return result;
  }
  function errorString(error, field) {
    try {
      const value = error === null || error === undefined ? undefined : error[field];
      return typeof value === "string" ? diagnosticString(value) : undefined;
    } catch (_) {
      return undefined;
    }
  }
  function replyError(error) {
    let message = errorString(error, "message");
    if (message === undefined) {
      try {
        message = diagnosticString(NativeString(error));
      } catch (_) {
        message = "View execution failed";
      }
    }
    return recordOf({
      ok: false,
      error: recordOf({
        code:
          error !== null &&
          (typeof error === "object" || typeof error === "function") &&
          weakHas(internalErrors, error)
            ? weakGet(internalErrors, error)
            : "ERR_VIEW_EXECUTION",
        message,
        stack: errorString(error, "stack"),
      }),
    });
  }
  function guarded(run, input, staticRegistration) {
    if (busy)
      return jsonText(
        recordOf({
          ok: false,
          error: recordOf({
            code: "ERR_VIEW_INVALID_BATCH",
            message: "reentrant View execution is forbidden",
          }),
        }),
      );
    busy = true;
    try {
      return jsonText(run(metadata(input)));
    } catch (error) {
      return jsonText(staticRegistration ? registrationError(error) : replyError(error));
    } finally {
      busy = false;
    }
  }
  function nonempty(value) {
    return typeof value === "string" && value.length > 0;
  }
  function validId(id) {
    if (!nonempty(id) || !stringStartsWith(id, "modern:")) return false;
    const path = stringSlice(id, 7);
    return (
      path.length > 0 &&
      !test(/[\\#?:\u0000-\u001f\u007f-\u009f]/, path) &&
      !stringStartsWith(path, "/") &&
      every(split(path, "/"), (part) => part && part !== "." && part !== "..")
    );
  }
  function load(input) {
    if (!array(input)) invalid("module batch must be an array");
    const candidate = new NativeMap();
    for (let index = 0; index < input.length; index++) {
      const item = input[index];
      if (
        !item ||
        !validId(item.id) ||
        typeof item.source !== "string" ||
        !array(item.dependencies) ||
        item.dependencies.length ||
        item.compilation !== undefined ||
        mapHas(candidate, item.id)
      )
        invalid("invalid or duplicate bundled modern View module");
      let factory;
      try {
        const filename = "weapp-view:///" + item.id + ".js";
        factory =
          typeof nativeModuleCompiler === "function"
            ? nativeModuleCompiler(
                '(function anonymous(module,exports\n) {\n"use strict";\n' +
                  item.source +
                  "\n})",
                filename,
              )
            : new NativeFunction(
                "module",
                "exports",
                '"use strict";\n' +
                  item.source +
                  "\n//# sourceURL=" +
                  filename +
                  "\n",
              );
      } catch (error) {
        fail(
          "ERR_VIEW_MODULE",
          "cannot compile " + item.id + ": " + error.message,
        );
      }
      mapSet(candidate, item.id, factory);
    }
    modules = candidate;
    registeredDocuments = null;
    scopes = new NativeMap();
    expressionCache = new NativeMap();
    return recordOf({ ok: true });
  }
  function compileExpression(source, _compilation, shorthand, document) {
    const key = jsonText(list(document, shorthand, source));
    if (mapHas(expressionCache, key)) return mapGet(expressionCache, key);
    let run;
    try {
      run = new NativeFunction(
        "scope",
        "with(scope){return (\n" +
          source +
          "\n);}\n" +
          "//# sourceURL=weapp-view:///expression/" +
          document +
          ".js\n",
      );
    } catch (error) {
      if (!shorthand) throw error;
      run = new NativeFunction(
        "scope",
        "with(scope){return ({\n" +
          source +
          "\n});}\n" +
          "//# sourceURL=weapp-view:///expression/" +
          document +
          ".js\n",
      );
    }
    if (mapSize(expressionCache) >= MAX_EXPRESSIONS)
      mapDelete(
        expressionCache,
        iteratorNext(mapIterator(expressionCache)).value,
      );
    mapSet(expressionCache, key, run);
    return run;
  }
  function newScope() {
    const cache = new NativeMap(),
      documents = new NativeMap();
    function requireUnit(id) {
      if (mapHas(cache, id)) return mapGet(cache, id).exports;
      if (!mapHas(modules, id))
        fail("ERR_VIEW_MODULE", "unknown modern View module " + id);
      const module = recordOf({ exports: create(null) });
      mapSet(cache, id, module);
      try {
        apply(mapGet(modules, id), undefined, list(module, module.exports));
      } catch (error) {
        mapDelete(cache, id);
        throw error;
      }
      return module.exports;
    }
    function raw(task, run) {
      const data = task.data;
      const lexical = new NativeProxy(create(null), {
        has() {
          return true;
        },
        get(_target, key) {
          if (key === unscopables) return undefined;
          if (own(task.bindings, key)) {
            if(task.onExternalRead) task.onExternalRead();
            const unit = requireUnit(task.bindings[key]);
            if (
              !unit ||
              !own(unit, task.documentId) ||
              !unit[task.documentId] ||
              !own(unit[task.documentId], key)
            )
              fail(
                "ERR_VIEW_MODULE",
                "modern namespace mapping does not match declaring document",
              );
            return unit[task.documentId][key];
          }
          if (own(data, key)) return data[key];
          if (
            typeof key === "string" &&
            stringStartsWith(key, "__weappContainer_")
          )
            return undefined;
          if(task.onExternalRead) task.onExternalRead();
          return root[key];
        },
      });
      return apply(run, undefined, list(lexical));
    }
    function encode(value, active) {
      switch (typeof value) {
        case "undefined":
          return recordOf({ type: "undefined" });
        case "boolean":
          return recordOf({ type: "bool", value });
        case "string":
          return recordOf({ type: "string", value: sinkString(value) });
        case "number":
          if (value !== value) return recordOf({ type: "nan" });
          if (value === Infinity) return recordOf({ type: "positiveInfinity" });
          if (value === -Infinity)
            return recordOf({ type: "negativeInfinity" });
          if (is(value, -0)) return recordOf({ type: "negativeZero" });
          return recordOf({ type: "number", value });
        case "object":
          break;
        default:
          unsupported("View result contains a function, symbol or bigint");
      }
      if (value === null) return recordOf({ type: "null" });
      // Inherited then/toJSON hooks on mutable standard prototypes are never
      // transport hooks. Explicit thenables and opaque native values fail.
      if (own(value, "then") && typeof value.then === "function")
        unsupported("async View results are unsupported");
      const proto = getPrototype(value);
      if (!array(value) && proto !== objectPrototype && proto !== null)
        unsupported("non-data View result");
      if (weakHas(active, value)) unsupported("cyclic View result");
      weakSet(active, value, true);
      let result;
      if (array(value)) {
        const values = list();
        for (let index = 0; index < value.length; index++)
          push(values, encode(value[index], active));
        result = recordOf({ type: "array", value: values });
      } else {
        const values = create(null),
          names = keys(value);
        for (let index = 0; index < names.length; index++)
          values[sinkString(names[index])] = encode(value[names[index]], active);
        result = recordOf({ type: "object", value: values });
      }
      weakDelete(active, value);
      return result;
    }
    function encoded(value) {
      return encode(value, new NativeWeakMap());
    }
    return recordOf({ documents, raw, encoded });
  }
