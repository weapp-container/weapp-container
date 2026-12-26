// Executed only inside the dedicated runtime. The three host functions are
// lexical; no guest can acquire a filesystem or an AppService binding.
(function(post, resolve, read, entry, limit) {
  'use strict';
  const compile = Function, apply = Reflect.apply;
  const parse = JSON.parse, stringify = JSON.stringify;
  const endsWith = Function.call.bind(String.prototype.endsWith);
  const modules = Object.create(null), listeners = new Set();
  // Independent runtimes exchange only bounded JSON, never shared memory or
  // blocking waits that could disable cancellation by the owner thread.
  delete globalThis.Atomics;
  delete globalThis.SharedArrayBuffer;
  Object.defineProperty(globalThis, 'worker', {value: Object.freeze({
    onMessage(listener) {
      if (typeof listener !== 'function') throw new TypeError('worker listener must be a function');
      if (listeners.size >= 128 && !listeners.has(listener)) throw new RangeError('too many worker listeners');
      listeners.add(listener);
    },
    postMessage(message) {
      const text = stringify(message);
      if (typeof text !== 'string') throw new TypeError('worker message must be JSON');
      if (text.length > limit || !post(text)) throw new RangeError('worker message exceeds limits');
    }
  })});
  function load(path) {
    if (modules[path]) return modules[path].exports;
    const source = read(path);
    const module = {id: path, exports: {}};
    modules[path] = module;
    try {
      if (endsWith(path, '.json')) {
        module.exports = parse(source);
      } else {
        const require = name => {
          if (typeof name !== 'string') throw new TypeError('invalid worker module name');
          const target = resolve(path, name);
          if (!target) throw new Error('worker require not in package');
          return load(target);
        };
        const factory = compile('require', 'module', 'exports', source);
        apply(factory, module.exports, [require, module, module.exports]);
      }
      return module.exports;
    } catch (error) {
      delete modules[path];
      throw error;
    }
  }
  if (entry) load(entry);
  return message => {
    const event = {message};
    for (const listener of Array.from(listeners)) listener(event);
  };
})
