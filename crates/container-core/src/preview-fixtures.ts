// Installed only by the retained preview transport. The admitted catalog rows,
// not the application's capability aliases or a factory's JSON, define the API.
let __preview_fixture_cleanup = null;
function __preview_dispose_fixtures(owner) {
  if (__preview_fixture_cleanup) __preview_fixture_cleanup(owner);
}
function __preview_install_fixtures(records) {
  if (__preview_fixture_cleanup) throw new Error('preview fixtures already installed');
  const create = Object.create, define = Object.defineProperty, keys = Object.keys;
  const own = Function.prototype.call.bind(Object.prototype.hasOwnProperty);
  const apply = Reflect.apply, has = Reflect.has, isArray = Array.isArray;
  const parse = JSON.parse, root = globalThis, scheduler = __container_turn_scheduler;
  const schedule = __container_schedule, cancel = __container_cancel_timer;
  const NativePromise = Promise, then = Function.prototype.call.bind(Promise.prototype.then);
  const checkpoint = Promise.resolve();
  define(checkpoint, 'constructor', { __proto__: null, value: undefined });
  const Failure = Error, Invalid = TypeError, Limit = RangeError;
  const members = create(null), methods = [];
  const streams = new Set();
  const add = Function.prototype.call.bind(Set.prototype.add);
  const remove = Function.prototype.call.bind(Set.prototype.delete);
  const each = Function.prototype.call.bind(Set.prototype.forEach);
  let retired = false, pendingTimers = 0, pendingCalls = 0;
  const maximumPending = 1024;

  function put(object, key, value) {
    define(object, key, { __proto__: null, value, configurable: true, writable: true, enumerable: true });
  }
  // Encode once before guest code can install toJSON hooks. Each observation
  // gets fresh data, including nested arrays and literal '__proto__' fields.
  function snapshot(value) {
    if (value === null || typeof value !== 'object') return function() { return value; };
    const text = JSON.stringify(value);
    return function() { return parse(text); };
  }
  function compile(name, row) {
    const key = name.slice(name.lastIndexOf('.') + 1);
    const fixture = row.fixture;
    const subscription = row.kind === 'subscription';
    const off = subscription && key.startsWith('off');
    const returns = row.returns;
    const mode = returns === 'void' || returns === 'undefined' ? 'void'
      : !returns || returns.startsWith('Promisify') ? 'optional'
      : returns.startsWith('Promise<') ? 'promise' : 'value';
    const events = [];
    if (subscription && !off && own(fixture, 'events')) {
      for (const event of fixture.events) {
        events.push({ read: snapshot(event.value), delay: event.delayMs || 0 });
        if (key === 'once') break;
      }
    } else if (!off && !own(fixture, 'resolve') && !own(fixture, 'reject')) {
      throw new Invalid('missing preview fixture outcome: ' + name);
    }
    return { __proto__: null, name, key, kind: row.kind, type: row.objectType,
      property: row.property, writable: row.writable, mode, events,
      named: key === 'on' || key === 'off' || key === 'once' || key === 'onCustomRendererEvent',
      on: off ? row.counterpart || name.slice(0, -key.length) + 'on' + key.slice(3) : null,
      rejection: fixture.reject, read: snapshot(fixture.resolve) };
  }
  for (const name of keys(records)) {
    const row = records[name];
    if (name === 'wx.canIUse' || !/^(?:wx|object:[A-Za-z_$][\w$]*)\.[A-Za-z_$][\w$]*$/.test(name)) continue;
    const api = compile(name, row);
    if (api.key === '__proto__' || api.key === 'constructor' || api.key === 'prototype' || api.key === 'then') continue;
    if (name.startsWith('wx.')) methods.push(api);
    else if (name === 'object:' + row.receiver + '.' + api.key) {
      (members[row.receiver] || (members[row.receiver] = [])).push(api);
    }
  }
  function failure(api, reason, cancelled) {
    const message = api.key + ':fail ' + reason;
    const error = new Failure(message);
    put(error, 'api', api.name);
    put(error, 'errMsg', message);
    if (cancelled) put(error, 'code', 'ERR_CANCELLED');
    return error;
  }
  function live(owner, state) {
    if (retired || owner && owner.retired) return false;
    for (let current = state; current; current = current.parent) {
      if (current.closed || current.owner && current.owner.retired) return false;
    }
    return true;
  }
  function requireLive(api, owner, state) {
    if (!live(owner, state)) throw failure(api, 'object retired', true);
  }
  function deliver(owner, receiver, callback, value) {
    if (typeof callback !== 'function' || !live(owner, null)) return;
    __container_api_callback_attempt(function() {
      scheduler.withCapturedOwner(owner, function() { apply(callback, receiver, [value]); });
    });
  }
  function release(stream) {
    if (!remove(streams, stream)) return;
    pendingTimers -= stream.remaining;
    stream.remaining = 0;
    for (let index = 0; index < stream.api.events.length; index++) {
      const id = stream.timers[index];
      if (id !== undefined) cancel(id);
    }
    if (stream.waiting && --stream.state.waiting === 0 && !stream.state.accepting) stream.state.resume();
  }
  function prune() {
    each(streams, function(stream) {
      if (!live(stream.owner, stream.state)) release(stream);
    });
  }
  function close(state) {
    state.closed = true;
    prune();
  }
  __preview_fixture_cleanup = function(owner) {
    if (owner === undefined) retired = true;
    // __receiver_retire marks the private incarnation retired before this call.
    prune();
  };

  function update(state, value) {
    if (!state || !value || typeof value !== 'object') return;
    const props = own(value, 'properties') ? value.properties : value;
    if (!props || typeof props !== 'object') return;
    for (const key in state.values) {
      if (own(props, key)) state.values[key] = props[key];
    }
  }
  function fire(stream, index) {
    if (!stream.remaining || stream.timers[index] === undefined) return;
    delete stream.timers[index];
    pendingTimers--;
    stream.remaining--;
    if (!live(stream.owner, stream.state)) { release(stream); return; }
    const value = stream.api.events[index].read();
    update(stream.state, value);
    deliver(stream.owner, root, stream.callback, value);
    if (!stream.remaining) release(stream);
  }
  function listen(api, state, owner, topic, callback) {
    if (typeof callback !== 'function' && !(api.on && callback === undefined)) {
      throw new Invalid(api.name + ' callback must be a function');
    }
    let duplicate = false;
    each(streams, function(stream) {
      if (stream.state !== state || stream.api.name !== (api.on || api.name)) return;
      if (topic !== undefined && stream.topic !== topic) return;
      if (callback !== undefined && stream.callback !== callback) return;
      if (api.on) release(stream);
      else if (topic === stream.topic) duplicate = true;
    });
    if (api.on || duplicate || api.events.length === 0) return;
    if (pendingTimers + api.events.length > maximumPending) throw new Limit('preview event budget exceeded');
    const waiting = state && state.accepting;
    const stream = { api, state, owner, topic, callback, timers: create(null), remaining: 0, waiting };
    if (waiting) state.waiting++;
    add(streams, stream);
    try {
      for (let index = 0; index < api.events.length; index++) {
        stream.timers[index] = schedule(function() { fire(stream, index); }, api.events[index].delay, false);
        stream.remaining++;
        pendingTimers++;
      }
    } catch (error) { release(stream); throw error; }
  }
  function property(api, target, state, initial) {
    const listener = api.kind === 'subscription';
    const key = api.key;
    if (!listener) state.values[key] = initial && own(initial, key) ? initial[key] : api.read();
    let handler = null;
    function check() {
      requireLive(api, null, state);
      if (api.rejection !== undefined) throw failure(api, api.rejection);
    }
    const descriptor = { __proto__: null, enumerable: true,
      get: function() { check(); return listener ? handler : state.values[key]; } };
    if (api.writable) descriptor.set = function(value) {
      check();
      if (!listener) { state.values[key] = value; return; }
      if (value != null && typeof value !== 'function') throw new Invalid('listener must be a function');
      each(streams, function(stream) { if (stream.state === state && stream.api === api) release(stream); });
      handler = value;
      if (handler) listen(api, state, scheduler.captureOwner(), undefined, handler);
    };
    define(target, key, descriptor);
  }
  function attach(type, target, state, result) {
    const rows = members[type];
    if (!rows) return target;
    const initial = result && own(result, 'properties') ? result.properties : null;
    for (let index = 0; index < rows.length; index++) {
      const api = rows[index];
      if (api.property) property(api, target, state, initial);
      else put(target, api.key, method(api, state));
    }
    return target;
  }
  function instance(owner, parent) {
    return { __proto__: null, owner, parent, closed: false, values: create(null) };
  }
  function callbacks(args) {
    const options = args[0];
    if (typeof options === 'function') return { __proto__: null, receiver: root, success: options };
    if (args.length > 1 && typeof args[1] === 'function') {
      return { __proto__: null, receiver: root, success: args[1], fail: args.length > 2 ? args[2] : undefined };
    }
    if (!options || typeof options !== 'object') return null;
    const success = options.success, fail = options.fail, complete = options.complete;
    if (success === undefined && fail === undefined && complete === undefined
        && !has(options, 'success') && !has(options, 'fail') && !has(options, 'complete')) return null;
    return { __proto__: null, receiver: options, success, fail, complete };
  }
  function terminal(api) {
    return api.key === 'destroy' || api.key === 'terminate' || api.key === 'abort'
      || api.name === 'object:VideoDecoder.remove' || api.name === 'object:WebAudioContext.close'
      || api.name === 'object:BLEPeripheralServer.close' || api.name === 'object:UDPSocket.close'
      || api.name === 'object:SocketTask.close';
  }
  // A finite task waits for progress handlers attached in the calling turn.
  // Later registrations cannot keep its completion alive indefinitely.
  function taskBarrier(state) {
    state.waiting = 0;
    state.accepting = true;
    return new NativePromise(function(resolve) {
      state.resume = resolve;
      then(checkpoint, function() {
        state.accepting = false;
        if (!state.waiting) resolve();
      });
    });
  }
  function asynchronous(api, state, owner, args) {
    const cb = callbacks(args);
    const task = api.kind === 'task' ? instance(owner, state) : null;
    const promiseMode = !!task || api.mode === 'promise' || api.mode === 'optional' && !cb;
    // An option getter may have disposed the receiver during callback capture.
    if (!live(owner, state)) {
      const error = failure(api, 'object retired', true);
      if (promiseMode && !task) return then(checkpoint, function() { throw error; });
      throw error;
    }
    const disposing = state && terminal(api) && api.rejection === undefined;
    if (pendingCalls >= maximumPending) throw new Limit('preview call budget exceeded');
    if (state && state.frame && api.rejection === undefined) {
      const frame = state.frame;
      if (api.key === 'start') listen(frame.api, state, state.owner, undefined, frame.callback);
      if (api.key === 'stop') each(streams, function(stream) { if (stream.state === state) release(stream); });
    }
    if (disposing) close(state);
    pendingCalls++;
    const finite = task && api.type !== 'SocketTask';
    const promise = then(finite ? taskBarrier(task) : checkpoint, function() {
      pendingCalls--;
      const active = live(owner, disposing ? state.parent : state);
      const aborted = task && task.closed;
      const failed = !active || aborted || api.rejection !== undefined;
      let value;
      if (failed) value = failure(api, !active ? 'owner retired' : aborted ? 'abort' : api.rejection, !active || aborted);
      else {
        value = api.read();
        if (value && typeof value === 'object' && !isArray(value)) {
          if (api.mode !== 'promise' && !own(value, 'errMsg')) put(value, 'errMsg', api.key + ':ok');
          if (api.name === 'wx.createBLEPeripheralServer' && own(value, 'server')
              && value.server && typeof value.server === 'object' && !isArray(value.server)) {
            value.server = attach('BLEPeripheralServer', create(null), instance(owner, state), value.server);
          }
        }
        if (!disposing) update(state, value);
      }
      if (task && (finite || failed)) close(task);
      if (active && cb) {
        deliver(owner, cb.receiver, failed ? cb.fail : cb.success, value);
        deliver(owner, cb.receiver, cb.complete, value);
      } else if (active && failed && !promiseMode) __container_report_error(value);
      if (promiseMode) {
        if (failed) throw value;
        return value;
      }
    });
    if (task) {
      // Task methods coexist with a Promise, even for callback-style callers.
      if (cb) then(promise, undefined, function() {});
      return attach(api.type, promise, task, null);
    }
    if (promiseMode) return promise;
  }
  function method(api, state) {
    return function(first, second) {
      const owner = scheduler.captureOwner();
      if (api.kind === 'task' || api.kind === 'async' && api.mode !== 'value') {
        return asynchronous(api, state, owner, arguments);
      }
      if (!api.on) requireLive(api, owner, state);
      if (api.rejection !== undefined) {
        const error = failure(api, api.rejection);
        if (api.name === 'object:WebAudioContext.decodeAudioData' && typeof arguments[2] === 'function') {
          const fail = arguments[2];
          then(checkpoint, function() { if (live(owner, state)) deliver(owner, root, fail, error); });
        }
        throw error;
      }
      if (api.kind === 'subscription') {
        // Camera frames have an explicit start/stop handle, not an ordinary
        // eager on/off pair. Only the separately admitted controls are exposed.
        if (api.type === 'CameraFrameListener') {
          if (typeof first !== 'function') throw new Invalid('camera frame callback must be a function');
          const listener = instance(owner, state);
          listener.frame = { api, callback: first };
          return attach(api.type, create(null), listener, null);
        }
        const named = api.named && typeof first === 'string';
        return listen(api, state, owner, named ? first : undefined, named ? second : first);
      }
      const value = api.read();
      if (api.kind === 'object') {
        const child = instance(owner, state);
        const object = attach(api.type, create(null), child, value);
        if (api.name === 'object:WebAudioContext.decodeAudioData' && typeof second === 'function') {
          then(checkpoint, function() { if (live(owner, child)) deliver(owner, root, second, object); });
        }
        return object;
      }
      if (api.name === 'wx.getExptInfoSync' && first !== undefined) {
        if (!isArray(first)) throw new Invalid('getExptInfoSync keys must be an array');
        const result = {};
        for (let index = 0; index < first.length; index++) {
          const key = first[index];
          if (typeof key !== 'string') throw new Invalid('getExptInfoSync keys must be strings');
          if (own(value, key)) put(result, key, value[key]);
        }
        return result;
      }
      if (api.mode !== 'void') return value;
    };
  }
  for (const api of methods) put(wx, api.key, method(api, null));
  return true;
}
