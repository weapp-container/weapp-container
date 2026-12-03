// A standalone View realm bootstrap. Deliberately does not import modules.js,
// AppService globals, providers, timers or a microtask runner. This is an
// execution boundary, not a claim of WeChat's complete WXS language dialect.
(function () {
  'use strict';
  const root = globalThis;
  const Object = root.Object;
  const Reflect = root.Reflect;
  const Symbol = root.Symbol;
  const String = root.String;
  const apply = Reflect.apply;
  const keys = Object.keys;
  const own = Function.prototype.call.bind(Object.prototype.hasOwnProperty);
  const define = Object.defineProperty;
  const create = Object.create;
  const getPrototype = Object.getPrototypeOf;
  const array = Array.isArray;
  const NativeFunction = Function;
  const NativeProxy = Proxy;
  const NativeMap = Map;
  const NativeWeakMap = WeakMap;
  const NativeArray = Array;
  const NativeError = Error;
  const NativeDate = Date;
  const NativeRegExp = RegExp;
  const stringify = JSON.stringify;
  const is = Object.is;
  const finite = Number.isFinite;
  const functionCall = Function.prototype.call;
  const functionApply = Function.prototype.apply;
  const functionBind = Function.prototype.bind;
  const objectPrototype = Object.prototype;
  const mapGet = Function.prototype.call.bind(Map.prototype.get);
  const mapSet = Function.prototype.call.bind(Map.prototype.set);
  const mapHas = Function.prototype.call.bind(Map.prototype.has);
  const mapDelete = Function.prototype.call.bind(Map.prototype.delete);
  const weakGet = Function.prototype.call.bind(WeakMap.prototype.get);
  const weakSet = Function.prototype.call.bind(WeakMap.prototype.set);
  const weakHas = Function.prototype.call.bind(WeakMap.prototype.has);
  const wrapperOrigins = new NativeWeakMap();
  const identifier = /^[A-Za-z_$][A-Za-z0-9_$]*$/;

  // The compiler changes property observations, never native prototypes.
  // Array species and native methods must keep their real constructors.
  const constructorTypes = new NativeMap([
    [Number.prototype, [Number, 'Number']], [String.prototype, [String, 'String']],
    [Boolean.prototype, [Boolean, 'Boolean']], [Object.prototype, [Object, 'Object']],
    [NativeFunction.prototype, [NativeFunction, 'Function']], [NativeArray.prototype, [NativeArray, 'Array']],
    [NativeDate.prototype, [NativeDate, 'Date']], [NativeRegExp.prototype, [NativeRegExp, 'RegExp']],
  ]);
  const descriptor = Object.getOwnPropertyDescriptor;
  const reflectKeys = Reflect.ownKeys;
  const extensible = Object.isExtensible;
  const writableIntrinsicProperties = new NativeWeakMap();
  for (const intrinsic of [Object, NativeArray, NativeMap, NativeWeakMap, String,
    Number, Boolean, NativeDate, NativeRegExp, NativeError]) {
    const prototype = intrinsic.prototype;
    if (!prototype) continue;
    const writable = new NativeMap();
    for (const key of reflectKeys(prototype)) {
      const property = descriptor(prototype, key);
      if (property && own(property, 'value') && property.writable) mapSet(writable, key, true);
    }
    weakSet(writableIntrinsicProperties, prototype, writable);
  }
  const setSloppy = new NativeFunction('base', 'key', 'value', 'base[key] = value; return value;');
  const setStrict = new NativeFunction('base', 'key', 'value', '"use strict"; base[key] = value; return value;');
  const removeSloppy = new NativeFunction('base', 'key', 'return delete base[key];');
  const removeStrict = new NativeFunction('base', 'key', '"use strict"; return delete base[key];');
  function propertyKey(base, key) {
    // Native property access rejects nullish bases before coercing the key.
    if (base === null || base === undefined) return base[key];
    return reflectKeys({[key]: null})[0];
  }
  function unwrapped(value) {
    return value !== null && (typeof value === 'object' || typeof value === 'function')
      && weakHas(wrapperOrigins, value) ? weakGet(wrapperOrigins, value) : value;
  }
  function propertyOwner(base, key) {
    let current = Object(unwrapped(base));
    while (current !== null) {
      const ownDescriptor = descriptor(current, key);
      if (ownDescriptor) return {owner: current, descriptor: ownDescriptor};
      current = getPrototype(current);
    }
    return null;
  }
  function dialectRead(base, rawKey) {
    const key = propertyKey(base, rawKey);
    const value = base[key];
    if (key !== 'constructor') return value;
    const raw = unwrapped(value);
    // Most overrides can be returned without any prototype walk. Getters and
    // own/inherited user properties remain authoritative, even if they return
    // one of the built-in constructor functions.
    if (![Number, String, Boolean, Object, NativeFunction, NativeArray, NativeDate, NativeRegExp].includes(raw)) return value;
    const found = propertyOwner(base, key);
    const type = found && mapGet(constructorTypes, found.owner);
    return type && found.descriptor.value === type[0] && raw === type[0] ? type[1] : value;
  }
  function dialectSet(reference, value, strict) {
    const base = reference.base, key = propertyKey(base, reference.key);
    // Intrinsics are frozen below to protect the transport. Ordinary objects
    // can still acquire own overrides of originally writable inherited data
    // properties (constructor, toString, push, etc.). Custom readonly
    // descriptors and accessors retain their native assignment behavior.
    if (base !== null
        && (typeof base === 'object' || typeof base === 'function')
        && !weakHas(wrapperOrigins, base) && !descriptor(base, key) && extensible(base)) {
      const found = propertyOwner(base, key);
      const writable = found && weakGet(writableIntrinsicProperties, found.owner);
      if (writable && mapHas(writable, key) && found.descriptor.writable === false) {
        define(base, key, {value, writable: true, enumerable: true, configurable: true});
        return value;
      }
    }
    return (strict ? setStrict : setSloppy)(base, key, value);
  }
  const dialectHelper = Object.freeze({
    read: dialectRead,
    callee(base, key) { return {fn: dialectRead(base, key), receiver: base}; },
    invoke(record, args) { return apply(record.fn, record.receiver, args); },
    // A reference retains the raw key. Native assignment coerces it after the
    // RHS; compound/update coerce independently on the read and write paths.
    reference(base, key) { return {base, key}; },
    get(reference) { return dialectRead(reference.base, reference.key); },
    set: dialectSet,
    update(reference, delta, prefix, strict) {
      let value = dialectRead(reference.base, reference.key);
      const previous = delta > 0 ? value++ : value--;
      dialectSet(reference, value, strict);
      return prefix ? value : previous;
    },
    remove(base, key, strict) { return (strict ? removeStrict : removeSloppy)(base, key); },
  });

  function compiledSource(value) {
    if (!value || value.abi !== '1.0' || typeof value.code !== 'string'
        || !identifier.test(value.helper) || !/^__wc/.test(value.helper)) invalid('invalid compiled View source or helper ABI');
    return value;
  }
  // Cache executable functions, never their stateful results. Registry reload
  // invalidates the cache; native dispose/reset replaces this entire closure.
  let expressionPrograms = new NativeMap();
  let expressionProgramCount = 0;
  function compileExpression(source, compilation, shorthand, documentId) {
    const key = stringify([documentId, source, !!shorthand, compilation]);
    if (mapHas(expressionPrograms, key)) return mapGet(expressionPrograms, key);
    const program = createExpression(source, compilation, shorthand);
    // Clear as a group instead of consulting user-visible iterator prototypes.
    if (expressionProgramCount >= 4096) {
      expressionPrograms = new NativeMap(); expressionProgramCount = 0;
    }
    mapSet(expressionPrograms, key, program); expressionProgramCount++;
    return program;
  }
  function createExpression(source, compilation, shorthand) {
    if (compilation !== undefined) {
      const compiled = compiledSource(compilation);
      // An inner lexical parameter beats the WXML `with` object's has trap.
      // The outer factory receives the helper without exposing a global name.
      const outer = new NativeFunction('scope',
        'with(scope){return ((' + compiled.helper + ') => (\n' + compiled.code + '\n));}');
      return function(scope) { return apply(apply(outer, undefined, [scope]), undefined, [dialectHelper]); };
    }
    try { return new NativeFunction('scope', 'with(scope){return (\n' + source + '\n);}'); }
    catch (error) {
      if (!shorthand) throw error;
      return new NativeFunction('scope', 'with(scope){return ({\n' + source + '\n});}');
    }
  }

  // WXS exposes these constructors through helper functions. Keeping the
  // helpers in the isolated realm makes their Date/RegExp objects available
  // to WXS code while the ordinary render sink still rejects opaque native
  // objects. This preserves the batched membrane boundary: callers must turn
  // the result into data (for example, a formatted string or a boolean match)
  // before it crosses back to Rust.
  function getDate(...args) { return new NativeDate(...args); }
  function getRegExp(pattern, flags) {
    // WXS documents only the ES5 g/i/m flags. Reject newer host-specific
    // flags instead of allowing QuickJS and V8 to diverge silently.
    if (flags !== undefined && (typeof flags !== 'string' || /[^gim]/.test(flags))) {
      throw new NativeError('WXS getRegExp flags must contain only g, i or m');
    }
    const expression = new NativeRegExp(pattern, flags);
    // Native RegExp can inherit flags from a RegExp-valued pattern when the
    // second argument is omitted. Check that effective value as well.
    if (/[^gim]/.test(expression.flags)) {
      throw new NativeError('WXS getRegExp flags must contain only g, i or m');
    }
    return expression;
  }
  // Module factories execute in the realm global rather than inside the WXML
  // expression `with` proxy. Install the helpers as immutable, non-enumerable
  // globals so both module code and expressions observe the same functions;
  // user modules cannot replace the host-provided capability.
  define(root, 'getDate', {value: getDate, writable: false, enumerable: false, configurable: false});
  define(root, 'getRegExp', {value: getRegExp, writable: false, enumerable: false, configurable: false});
  // The View transport relies on these intrinsics. This execution subset
  // deliberately freezes them instead of allowing modules to rewrite the
  // bridge's validation/serialization behavior. Global names remain separate
  // from AppService and no capabilities are installed here.
  for (const intrinsic of [Object, Function, Array, Map, WeakMap, String,
    Number, Boolean, NativeDate, NativeRegExp, Error, Reflect, JSON]) {
    // Function.prototype is not used for transport after the bound methods
    // above are captured. Leave it writable so functions can own customary
    // call/apply/bind properties without inherited non-writable interference.
    if (intrinsic.prototype && intrinsic !== NativeFunction) Object.freeze(intrinsic.prototype);
    Object.freeze(intrinsic);
  }
  let modules = new NativeMap();
  let scopes = new NativeMap();
  const internalErrors = new NativeWeakMap();
  let busy = false;

  function guarded(run, input, staticRegistration) {
    if (busy) return {ok: false, error: {
      code: 'ERR_VIEW_INVALID_BATCH', message: 'reentrant View execution is forbidden',
    }};
    busy = true;
    try { return run(input); }
    catch (error) { if (staticRegistration) return registrationError(error); throw error; }
    finally { busy = false; }
  }

  function fail(code, message) {
    const error = new NativeError(message);
    error.code = code;
    weakSet(internalErrors, error, code);
    throw error;
  }
  function invalid(message) { fail('ERR_VIEW_INVALID_BATCH', message); }
  function unsupported(message) { fail('ERR_VIEW_UNSUPPORTED_VALUE', message); }
  function replyError(error) {
    // Access may execute user getters. The native deadline remains armed until
    // this entire reply has been converted back to Rust.
    return {ok: false, error: {
      code: error !== null && (typeof error === 'object' || typeof error === 'function')
        && weakHas(internalErrors, error) ? weakGet(internalErrors, error) : 'ERR_VIEW_EXECUTION',
      message: typeof error?.message === 'string' ? error.message : String(error),
      stack: typeof error?.stack === 'string' ? error.stack : undefined,
    }};
  }
  function nonempty(value) { return typeof value === 'string' && value.length > 0; }
  function validId(id) {
    if (!nonempty(id) || !id.startsWith('wxs:') || /[\\\u0000-\u001f]/.test(id)) return false;
    const pieces = id.slice(4).split('#');
    if (pieces.length > 2 || (pieces.length === 2 && !identifier.test(pieces[1]))) return false;
    const path = pieces[0];
    if (!path || path.startsWith('/') || path.split('/').some(p => !p || p === '.' || p === '..')) return false;
    return pieces.length === 2 ? path.endsWith('.wxml') : path.endsWith('.wxs');
  }
  function resolve(from, request) {
    if (typeof request !== 'string' || !/^(\.\/|\.\.\/)/.test(request)
        || !request.endsWith('.wxs') || /[\\#?\u0000-\u001f]/.test(request)) {
      fail('ERR_VIEW_MODULE', 'require accepts declared relative .wxs dependencies only');
    }
    const path = from.slice(4).split('#')[0].split('/');
    path.pop();
    for (const part of request.split('/')) {
      if (part === '.') continue;
      if (part === '..') {
        if (!path.length) fail('ERR_VIEW_MODULE', 'require escapes the package root');
        path.pop();
      } else if (!part) {
        fail('ERR_VIEW_MODULE', 'empty require path segment');
      } else path.push(part);
    }
    const id = 'wxs:' + path.join('/');
    if (!validId(id)) fail('ERR_VIEW_MODULE', 'invalid require target');
    return id;
  }
  function load(input) {
    try {
      if (!array(input)) invalid('module batch must be an array');
      const candidate = new NativeMap();
      // Compile all factories before publishing, but initialize none of them.
      for (const item of input) {
        if (!item || !validId(item.id) || typeof item.source !== 'string'
            || !array(item.dependencies) || mapHas(candidate, item.id)) {
          invalid('invalid or duplicate View module');
        }
        const dependencies = new NativeMap();
        for (const dependency of item.dependencies) {
          if (!validId(dependency) || dependency.includes('#') || mapHas(dependencies, dependency)) {
            invalid('invalid or duplicate View module dependency');
          }
          mapSet(dependencies, dependency, true);
        }
        let factory;
        try {
          if (item.compilation !== undefined) {
            const compiled = compiledSource(item.compilation);
            factory = new NativeFunction('module', 'exports', 'require', compiled.helper, compiled.code + '\n');
          } else factory = new NativeFunction('module', 'exports', 'require', item.source + '\n');
        }
        catch (error) { fail('ERR_VIEW_MODULE', 'cannot compile ' + item.id + ': ' + error.message); }
        mapSet(candidate, item.id, {factory, dependencies, source: item.source, compiled: item.compilation !== undefined});
      }
      for (const item of input) {
        for (const dependency of item.dependencies) {
          if (!mapHas(candidate, dependency)) fail('ERR_VIEW_MODULE', 'missing dependency ' + dependency);
        }
      }
      modules = candidate;
      registeredDocuments = null;
      scopes = new NativeMap();
      expressionPrograms = new NativeMap(); expressionProgramCount = 0;
      return {ok: true};
    } catch (error) { return replyError(error); }
  }

  function newScope() {
    const cache = new NativeMap();
    const documents = new NativeMap();
    const wrapped = new NativeWeakMap();
    const original = new NativeWeakMap();
    function unwrap(value) {
      return value !== null && (typeof value === 'object' || typeof value === 'function')
        && weakHas(original, value) ? weakGet(original, value) : value;
    }
    // Clone the whole argument list at each invocation: repeated references
    // within one call survive; writes cannot leak into a later call or data.
    function clone(value, seen) {
      value = unwrap(value);
      if (value === null || ['undefined', 'string', 'boolean', 'number'].includes(typeof value)) return value;
      if (typeof value !== 'object') unsupported('View call arguments must contain data values only');
      if (weakHas(seen, value)) return weakGet(seen, value);
      if (typeof value.then === 'function') unsupported('async View values are unsupported');
      const proto = getPrototype(value);
      if (!array(value) && proto !== objectPrototype && proto !== null) unsupported('non-data View call argument');
      const copy = array(value) ? new NativeArray(value.length) : create(proto);
      weakSet(seen, value, copy);
      for (const key of keys(value)) define(copy, key, {
        value: clone(value[key], seen), enumerable: true, writable: true, configurable: true,
      });
      return copy;
    }
    function wrap(value) {
      if (value === null || (typeof value !== 'object' && typeof value !== 'function')) return value;
      if (weakHas(original, value)) return value;
      if (weakHas(wrapped, value)) return weakGet(wrapped, value);
      // Creating a membrane/inspecting a descriptor must not read object
      // properties. Thenables are checked when copied or finally encoded.
      // A separate extensible facade avoids violating Proxy invariants for
      // frozen exports, including frozen function-valued properties.
      const target = typeof value === 'function' ? (() => {}) : array(value) ? [] : create(null);
      const invoke = (receiver, args) => {
        const seen = new NativeWeakMap();
        // Only WXS-owned receivers retain identity. An explicit data receiver
        // (fn.call(payload, payload)) belongs to the same copied argument graph.
        const ownedReceiver = receiver !== null && (typeof receiver === 'object' || typeof receiver === 'function')
          && weakHas(original, receiver);
        const copiedReceiver = ownedReceiver ? unwrap(receiver) : clone(receiver, seen);
        return wrap(apply(value, copiedReceiver, clone(args, seen)));
      };
      let callFacade, applyFacade, bindFacade;
      const handler = {
        get(_target, key) {
          const property = Reflect.get(value, key, value);
          // Reflection must preserve the receiver's module identity. Treating
          // it as an ordinary data argument would copy or reject its methods.
          if (typeof value === 'function') {
            if (key === 'call' && property === functionCall) return callFacade || (callFacade = (receiver, ...args) => invoke(receiver, args));
            if (key === 'apply' && property === functionApply) return applyFacade || (applyFacade = (receiver, args) => invoke(receiver, args == null ? [] : args));
            if (key === 'bind' && property === functionBind) return bindFacade || (bindFacade = (receiver, ...bound) =>
              (...args) => invoke(receiver, [...bound, ...args]));
          }
          return wrap(property);
        },
        has(_target, key) { return key in value; },
        ownKeys() { return Reflect.ownKeys(value); },
        getOwnPropertyDescriptor(_target, key) {
          if (array(value) && key === 'length') return {value: value.length, writable: true, enumerable: false, configurable: false};
          const descriptor = Object.getOwnPropertyDescriptor(value, key);
          if (!descriptor) return undefined;
          // Descriptor inspection (Object.keys, getOwnPropertyDescriptors)
          // must never execute an exported accessor.
          if (own(descriptor, 'value')) return {value: wrap(descriptor.value),
            writable: descriptor.writable, enumerable: descriptor.enumerable, configurable: true};
          return {get: wrap(descriptor.get), set: wrap(descriptor.set),
            enumerable: descriptor.enumerable, configurable: true};
        },
        set() { unsupported('View expressions cannot write module exports'); },
        defineProperty() { unsupported('View expressions cannot redefine module exports'); },
        deleteProperty() { unsupported('View expressions cannot delete module exports'); },
        preventExtensions() { return false; },
      };
      if (typeof value === 'function') handler.apply = (_target, receiver, args) => invoke(receiver, args);
      const proxy = new NativeProxy(target, handler);
      weakSet(wrapped, value, proxy);
      weakSet(original, proxy, value);
      weakSet(wrapperOrigins, proxy, value);
      return proxy;
    }
    function requireModule(id) {
      if (mapHas(cache, id)) return mapGet(cache, id).exports;
      const definition = mapGet(modules, id);
      if (!definition) fail('ERR_VIEW_MODULE', 'unknown View module ' + id);
      const record = {exports: {}};
      mapSet(cache, id, record);
      const require = request => {
        const dependency = resolve(id, request);
        if (!mapHas(definition.dependencies, dependency)) fail('ERR_VIEW_MODULE', 'undeclared dependency ' + dependency);
        return requireModule(dependency);
      };
      try { apply(definition.factory, record.exports, definition.compiled
        ? [record, record.exports, require, dialectHelper] : [record, record.exports, require]); }
      catch (error) { mapDelete(cache, id); throw error; }
      return record.exports;
    }
    function encode(value, active) {
      value = unwrap(value);
      switch (typeof value) {
        case 'undefined': return {type: 'undefined'};
        case 'boolean': return {type: 'bool', value};
        case 'string': return {type: 'string', value};
        case 'number':
          if (value !== value) return {type: 'nan'};
          if (value === Infinity) return {type: 'positiveInfinity'};
          if (value === -Infinity) return {type: 'negativeInfinity'};
          if (is(value, -0)) return {type: 'negativeZero'};
          return {type: 'number', value};
        case 'object': break;
        default: unsupported('View result contains a function, symbol or bigint');
      }
      if (value === null) return {type: 'null'};
      if (typeof value.then === 'function') unsupported('async View results are unsupported');
      const proto = getPrototype(value);
      if (!array(value) && proto !== objectPrototype && proto !== null) unsupported('non-data View result');
      if (weakHas(active, value)) unsupported('cyclic View result');
      weakSet(active, value, true);
      let result;
      if (array(value)) {
        const values = [];
        for (let index = 0; index < value.length; index++) values.push(encode(value[index], active));
        result = {type: 'array', value: values};
      } else {
        const values = create(null);
        for (const key of keys(value)) values[key] = encode(value[key], active);
        result = {type: 'object', value: values};
      }
      active.delete(value);
      return result;
    }
    function raw(task, run) {
      const data = task.data;
      const lexical = new NativeProxy(create(null), {
        has() { return true; },
        get(_target, key) {
          if (key === Symbol.unscopables) return undefined;
          if (own(task.bindings, key)) { if (task.onExternalRead) task.onExternalRead(); return wrap(requireModule(task.bindings[key])); }
          if (own(data, key)) return data[key];
          if (typeof key === 'string' && key.startsWith('__weappContainer_')) return undefined;
          if (key === 'getDate') return getDate;
          if (key === 'getRegExp') return getRegExp;
          if (task.onExternalRead) task.onExternalRead();
          return root[key];
        },
      });
      return apply(run, undefined, [lexical]);
    }
    function encoded(value) { return encode(value, new NativeWeakMap()); }
    function evaluate(task, run) { return encoded(raw(task, run)); }
    return {documents, evaluate, raw, encoded};
  }

