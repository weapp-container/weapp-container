// The provider owns the transport. The legacy wx methods address the latest
// connect *request*, even if older tasks finish opening out of order. Replacing
// that selection never closes a task or redirects its own listeners.
function __container_connect_socket(options) {
  return __container_legacy_socket.connect(options);
}
const __container_legacy_socket = (function() {
  const apply = Reflect.apply;
  const slice = Function.call.bind(Array.prototype.slice);
  const indexOf = Function.call.bind(Array.prototype.indexOf);
  const splice = Function.call.bind(Array.prototype.splice);
  const setPrototype = Object.setPrototypeOf;
  const ArrayBufferValue = ArrayBuffer, Bytes = Uint8Array;
  const isView = ArrayBuffer.isView;
  const isInteger = Number.isInteger;
  const connectApi = 'wx.connectSocket';
  const send = { api: 'wx.sendSocketMessage', operation: 'wx.socketTask.send' };
  const close = { api: 'wx.closeSocket', operation: 'wx.socketTask.close' };
  const notifications = __host_create(null);
  const events = ['Open', 'Message', 'Error', 'Close'];
  let live = __host_create(null);
  let current = null;
  let canConnect = false;
  let retired = false;

  function enabled(grade) { return grade === 'partial' || grade === 'full'; }
  function install(policy) {
    canConnect = enabled(policy[connectApi]);
    if (!canConnect) current = null;
    send.allowed = enabled(policy[send.api]);
    close.allowed = enabled(policy[close.api]);
    send.taskAllowed = canConnect && (policy[send.operation] === undefined || enabled(policy[send.operation]));
    close.taskAllowed = canConnect && (policy[close.operation] === undefined || enabled(policy[close.operation]));
    for (let i = 0; i < events.length; i++) {
      const entry = notifications[events[i]];
      entry.allowed = enabled(policy[entry.api]);
      if (!entry.allowed || !canConnect) entry.listeners = null;
    }
  }
  function retire() {
    retired = true;
    current = null;
    live = __host_create(null);
    for (let i = 0; i < events.length; i++) notifications[events[i]].listeners = null;
  }
  function failure(api, message, code) {
    return { api: api, code: code || 'ERR_INVALID_REQUEST', errMsg: api.slice(3) + ':fail ' + message };
  }
  function register(entry, callback) {
    if (retired) throw new Error('socket notifications are retired');
    if (!canConnect || !entry.allowed) throw failure(entry.api, 'unsupported', 'ERR_UNSUPPORTED_CAPABILITY');
    if (typeof callback !== 'function') throw new TypeError('listener must be a function');
    if (!entry.listeners) entry.listeners = setPrototype([], null);
    const list = entry.listeners;
    if (indexOf(list, callback) < 0) list[list.length] = callback;
  }
  function notify(callback, value) {
    try {
      __container_turn_scheduler.withCapturedOwner(null, function() { apply(callback, __receiver_global, [value]); });
    } catch (error) { __container_report_error(error); }
  }
  function dispatch(socket, kind, value) {
    const entry = notifications[kind];
    const observers = current === socket && entry.listeners;
    // Legacy registrations are append-only. A count snapshots additions, and
    // replacing the list on host revocation or retirement cancels its tail.
    const count = observers ? observers.length : 0;
    if (socket.readyState === 3) {
      if (current === socket) current = null;
      if (socket.id) delete live[socket.id];
    }
    const listeners = socket.listeners[kind];
    if (!listeners.length && !count) return;
    if (kind === 'Message' && __host_is_array(value.data)) value = { data: new Bytes(value.data).buffer };
    let event;
    if (count) {
      if (kind === 'Open') event = { header: value.header || {} };
      else if (kind === 'Message') event = { data: value.data };
      else if (kind === 'Close') event = { code: value.code, reason: value.reason };
      else event = { errMsg: value.errMsg };
    }
    if (listeners.length) {
      const snapshot = slice(listeners);
      for (let i = 0; !retired && i < snapshot.length; i++) notify(snapshot[i], value);
    }
    for (let i = 0; i < count && observers === entry.listeners; i++) notify(observers[i], event);
  }
  function deliver(socket, kind, value) {
    if (retired || socket.readyState === 3) return;
    if (kind === 'message') {
      if (socket.readyState === 1) dispatch(socket, 'Message', value);
    } else if (kind === 'close' || kind === 'error') {
      socket.readyState = 3;
      dispatch(socket, kind === 'close' ? 'Close' : 'Error', value);
    }
  }
  globalThis.__container_deliver_socket_event = function(event) {
    const socket = event && live[event.socketId];
    if (!socket) return false;
    deliver(socket, event.kind, event.value || {});
    return true;
  };
  function callbacks(options, owner, ok, result) {
    __container_deliver_api_callback(options, ok ? 'success' : 'fail', result, owner);
    __container_deliver_api_callback(options, 'complete', result, owner);
  }
  function command(socket, method, options, legacy) {
    const source = __container_options(options);
    const owner = __container_turn_scheduler.captureOwner();
    const api = legacy ? method.api : method.operation;
    const callbackMode = legacy && (typeof source.success === 'function' || typeof source.fail === 'function' || typeof source.complete === 'function');
    function unavailable() {
      if (retired) return failure(api, 'socket session retired', 'ERR_CANCELLED');
      if (!method.taskAllowed || (legacy && !method.allowed)) return failure(api, 'unsupported', 'ERR_UNSUPPORTED_CAPABILITY');
      if (!socket || socket.readyState !== 1 || (legacy && socket !== current)) return failure(api, 'socket is not open');
    }
    let error = unavailable(), payload;
    if (!error && method === send) {
      const data = source.data;
      if (data instanceof ArrayBufferValue || (!legacy && isView(data))) {
        payload = { socketId: socket.id, data: __container_sync_bytes(data) };
      } else if (legacy && typeof data !== 'string') {
        error = failure(api, 'data must be a string or ArrayBuffer');
      } else payload = { socketId: socket.id, data: data };
    } else if (!error) {
      const code = source.code, reason = source.reason;
      if (code !== undefined && (!isInteger(code) || code < 1000 || code > 4999)) {
        error = failure(api, 'invalid close code');
      } else if (reason !== undefined && (typeof reason !== 'string' || __container_utf8_size(reason) > 123)) {
        error = failure(api, 'reason must be a string of at most 123 UTF-8 bytes');
      } else {
        payload = { socketId: socket.id };
        if (code !== undefined) payload.code = code;
        if (reason !== undefined) payload.reason = reason;
      }
    }
    // Option getters may synchronously close or replace the selected socket.
    if (!error) error = unavailable();
    if (!error && method === close) socket.readyState = 2;
    const pending = error ? Promise.reject(error) : __container_api_call(method.operation, payload);
    pending.then(function(result) {
      callbacks(source, owner, true, result);
      if (method === close) deliver(socket, 'close', { code: result.code, reason: result.reason });
    }, function(reason) {
      if (!error && method === close && socket.readyState === 2) socket.readyState = 1;
      callbacks(source, owner, false, reason);
      if (!error && socket.readyState !== 3) dispatch(socket, 'Error', reason);
    });
    if (!callbackMode) return pending;
  }
  function connect(options) {
    const source = __container_options(options);
    const owner = __container_turn_scheduler.captureOwner();
    const socket = { id: null, readyState: 0, listeners: __host_create(null) };
    const task = {
      get socketId() { return socket.id; },
      get readyState() { return retired ? 3 : socket.readyState; },
      send: function(options) { return command(socket, send, options, false); },
      close: function(options) { return command(socket, close, options, false); },
      deliver: function(kind, value) { deliver(socket, kind, value); }
    };
    for (let i = 0; i < events.length; i++) {
      const kind = events[i];
      const list = socket.listeners[kind] = setPrototype([], null);
      task['on' + kind] = function(callback) {
        if (typeof callback === 'function' && indexOf(list, callback) < 0) list[list.length] = callback;
        return task;
      };
      task['off' + kind] = function(callback) {
        if (typeof callback !== 'function') list.length = 0;
        else { const index = indexOf(list, callback); if (index >= 0) splice(list, index, 1); }
        return task;
      };
    }
    function failed(error) {
      deliver(socket, 'error', error);
      callbacks(source, owner, false, error);
    }
    if (retired || !canConnect) {
      socket.readyState = 3;
      const error = retired ? failure(connectApi, 'socket session retired', 'ERR_CANCELLED') : __container_error(connectApi, 'unsupported');
      Promise.resolve().then(function() { callbacks(source, owner, false, error); });
      return task;
    }
    const payload = {};
    for (const key of ['url', 'protocols', 'tcpNoDelay', 'perMessageDeflate', 'timeout']) {
      if (Object.prototype.hasOwnProperty.call(source, key)) payload[key] = source[key];
    }
    current = socket;
    __container_api_call(connectApi, payload).then(function(result) {
      if (retired || socket.readyState !== 0) return;
      if (!result || !result.socketId) return failed(failure(connectApi, 'missing socket id', 'ERR_INVALID_RESPONSE'));
      socket.id = result.socketId;
      socket.readyState = 1;
      live[socket.id] = socket;
      dispatch(socket, 'Open', result);
      callbacks(source, owner, true, result);
    }, failed);
    return task;
  }

  // Standalone engines have no manifest. Session installation replaces these
  // defaults (including absent keys) with the negotiated capability snapshot.
  for (const kind of events) {
    const method = 'onSocket' + kind;
    const entry = notifications[kind] = { api: 'wx.' + method, listeners: null };
    __container_capabilities[entry.api] = 'partial';
    wx[method] = function(callback) { register(entry, callback); };
  }
  __container_capabilities[send.api] = __container_capabilities[close.api] = 'partial';
  wx.sendSocketMessage = function(options) { return command(current, send, options, true); };
  wx.closeSocket = function(options) { return command(current, close, options, true); };
  install(__container_capabilities);
  return { connect: connect, install: install, retire: retire };
})();
