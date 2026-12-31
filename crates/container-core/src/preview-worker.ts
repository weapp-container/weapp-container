// Listener ownership stays in the AppService. Only JSON commands and events
// cross the boundary to the simulator's session-scoped QuickJS worker.
let __preview_worker_cleanup = null;
function __preview_dispose_worker(owner) {
  if (__preview_worker_cleanup) __preview_worker_cleanup(owner);
}

function __preview_worker_install(call) {
  const scheduler = __container_turn_scheduler, deliver = __container_deliver_api_callback;
  const capability = __container_capability, report = __container_report_error;
  const define = Object.defineProperty, stringify = JSON.stringify, parse = JSON.parse;
  const then = Function.call.bind(Promise.prototype.then);
  const create = 'wx.createWorker', prefix = 'object:Worker.';
  let active = null, nextId = 0;

  function allowed(name) {
    const grant = capability(name);
    return grant === 'partial' || grant === 'full';
  }
  function requireGrant(name) {
    if (!allowed(name)) throw __container_error(name, 'unsupported');
  }
  function install(receiver, key, name, fn) {
    if (allowed(name)) define(receiver, key, {
      __proto__: null, value: fn, writable: true, enumerable: true, configurable: true,
    });
  }
  function live(record) {
    return active === record && !record.owner?.retired;
  }
  function retire(record) {
    if (active === record) active = null;
    record.message.clear();
    record.error.clear();
  }
  function terminate(record) {
    if (record !== active) return;
    retire(record);
    then(call({__proto__: null, command: 'terminate', workerId: record.id}), undefined, report);
  }
  function dispatch(record, kind, value, terminal) {
    if (!live(record)) return;
    const group = record[kind];
    if (terminal) active = null;
    let notified = false;
    if (allowed(prefix + (kind === 'message' ? 'onMessage' : 'onError'))) {
      for (const entry of Array.from(group.values())) {
        if (group.get(entry.callback) !== entry || entry.owner?.retired) continue;
        notified = true;
        deliver({event: entry.callback}, 'event', value, entry.owner);
      }
    }
    if (terminal) retire(record);
    if (!notified && kind === 'error') report(value.error);
  }
  function send(record, command, options) {
    const request = {__proto__: null, workerId: record.id, command, ...options};
    then(call(request), undefined, failure => {
      if (!live(record)) return;
      const error = {
        code: failure?.code || 'ERR_WORKER_REQUEST',
        message: failure?.message || failure?.errMsg || 'worker request failed',
      };
      dispatch(record, 'error', {error}, command === 'create');
    });
  }
  function observe(record, receiver, kind, event) {
    const group = record[kind], on = 'on' + event, off = 'off' + event;
    install(receiver, on, prefix + on, function(callback) {
      requireGrant(prefix + on);
      if (!live(record)) throw new Error('worker is no longer active');
      if (typeof callback !== 'function') throw new TypeError('worker listener must be a function');
      if (group.has(callback)) return;
      if (group.size >= 128) throw new RangeError('too many worker listeners');
      group.set(callback, {callback, owner: scheduler.captureOwner()});
    });
    install(receiver, off, prefix + off, function(callback) {
      requireGrant(prefix + off);
      if (callback === undefined) group.clear();
      else if (typeof callback === 'function') group.delete(callback);
      else throw new TypeError('worker listener must be a function');
    });
  }

  install(wx, 'createWorker', create, function(scriptPath, options) {
    requireGrant(create);
    if (typeof scriptPath !== 'string' || !scriptPath || scriptPath.length > 512) {
      throw new TypeError('createWorker:fail invalid script path');
    }
    if (options?.useExperimentalWorker) throw __container_error(create, 'experimental workers unavailable');
    if (active) throw new Error('createWorker:fail terminate the active worker first');
    const record = {
      id: ++nextId, owner: scheduler.captureOwner(), message: new Map(), error: new Map(),
    };
    const receiver = {};
    observe(record, receiver, 'message', 'Message');
    observe(record, receiver, 'error', 'Error');
    install(receiver, 'postMessage', prefix + 'postMessage', function(message) {
      requireGrant(prefix + 'postMessage');
      if (!live(record)) throw new Error('worker is no longer active');
      // Snapshot before entering the compatibility RPC clone. A cycle or
      // throwing getter must not insert an unserializable event in its queue.
      const text = stringify(message);
      if (typeof text !== 'string') throw new TypeError('worker message must be JSON');
      if (text.length > 65536) throw new RangeError('worker message exceeds 64 KiB');
      if (live(record)) send(record, 'postMessage', {message: parse(text)});
    });
    install(receiver, 'terminate', prefix + 'terminate', function() {
      requireGrant(prefix + 'terminate');
      terminate(record);
    });
    active = record;
    try { send(record, 'create', {scriptPath}); }
    catch (error) { retire(record); throw error; }
    return receiver;
  });

  __preview_worker_cleanup = function(owner) {
    if (!active) return;
    if (!owner || active.owner === owner || active.owner?.retired) {
      terminate(active);
      return;
    }
    for (const group of [active.message, active.error]) {
      for (const [callback, entry] of group) {
        if (entry.owner === owner || entry.owner?.retired) group.delete(callback);
      }
    }
  };
  return function(event) {
    if (!active || event?.workerId !== active.id) return;
    if (event.kind === 'message' || event.kind === 'error') {
      dispatch(active, event.kind, event.value, event.kind === 'error');
    }
  };
}
