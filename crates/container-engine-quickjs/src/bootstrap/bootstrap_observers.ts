function __container_create_camera_context() {
  const name = "wx.createCameraContext";
  if (__container_capability(name) === "unsupported") {
    throw __container_error(name, "unsupported");
  }
  const contextId = "camera-" + String(++globalThis.__container_camera_context_id);
  const state = { recording: false, frameStreaming: false, destroyed: false };
  function invoke(command, options) {
    const source = __container_options(options);
    const request = Object.assign({ contextId: contextId, command: command }, source);
    return __container_api_call("wx.cameraContext", request).then(function(result) {
      if (result && typeof result === "object") {
        ["recording", "frameStreaming", "destroyed"].forEach(function(key) {
          if (Object.prototype.hasOwnProperty.call(result, key)) state[key] = result[key];
        });
      }
      return result;
    });
  }
  const api = {
    takePhoto: function(options) {
      const source = __container_options(options);
      const request = { quality: source.quality === undefined ? "high" : source.quality };
      ["success", "fail", "complete"].forEach(function(key) {
        if (typeof source[key] === "function") request[key] = source[key];
      });
      return invoke("takePhoto", request);
    },
    startRecord: function(options) {
      const source = __container_options(options);
      const request = {};
      if (source.timeout !== undefined) request.timeout = source.timeout;
      ["success", "fail", "complete"].forEach(function(key) {
        if (typeof source[key] === "function") request[key] = source[key];
      });
      return invoke("startRecord", request);
    },
    stopRecord: function(options) {
      const source = __container_options(options);
      const request = {};
      ["success", "fail", "complete"].forEach(function(key) {
        if (typeof source[key] === "function") request[key] = source[key];
      });
      return invoke("stopRecord", request);
    },
    onCameraFrame: function(callback) {
      if (typeof callback !== "function") {
        const error = { errMsg: name + ":fail onCameraFrame callback must be a function", code: "ERR_INVALID_REQUEST", api: name };
        __container_errors.push(error);
        throw error;
      }
      const listener = {
        start: function() {
          return invoke("frameStart").then(function(result) {
            state.frameStreaming = true;
            return result;
          });
        },
        stop: function() {
          return invoke("frameStop").then(function(result) {
            state.frameStreaming = false;
            return result;
          });
        }
      };
      // A sandbox/native provider may emit frame events through the bridge;
      // no callback is invoked until a real provider supplies a frame.
      return listener;
    }
  };
  // Context creation only allocates a provider-owned lifetime record. It does
  // not request camera permission or claim that a device is present.
  invoke("create").catch(function(error) { __container_report_error(error); });
  return api;
}
// WebSocketTask keeps its event listeners and readyState in the isolate while
// the provider owns transport.  The sandbox provider opens a virtual socket
// and records sent/close commands, so callback and failure timing can be
// conformance-tested without contacting a network.
const __container_socket_tasks = Object.create(null);
function __container_deliver_socket_event(event) {
  const task = event && __container_socket_tasks[event.socketId];
  if (!task || typeof task.deliver !== "function") return false;
  task.deliver(event.kind, event.value || {});
  return true;
}
globalThis.__container_deliver_socket_event = __container_deliver_socket_event;
function __container_connect_socket(options) {
  const name = "wx.connectSocket";
  if (__container_capability(name) === "unsupported") {
    const error = __container_error(name, "unsupported");
    const callback = __container_options(options);
    __container_async_result(callback, null, error).catch(function() {});
    return { readyState: 3, onOpen: function() {}, onClose: function() {}, onError: function() {}, onMessage: function() {} };
  }
  const source = __container_options(options);
  const state = { socketId: null, readyState: 0 };
  const listeners = { open: [], close: [], error: [], message: [] };
  function add(kind, callback) {
    if (typeof callback === "function" && listeners[kind].indexOf(callback) < 0) listeners[kind].push(callback);
    return task;
  }
  function remove(kind, callback) {
    const list = listeners[kind];
    if (typeof callback !== "function") list.splice(0, list.length);
    else { const index = list.indexOf(callback); if (index >= 0) list.splice(index, 1); }
    return task;
  }
  function dispatch(kind, value) {
    listeners[kind].slice().forEach(function(callback) {
      try { callback(value); } catch (error) { __container_report_error(error); }
    });
  }
  function callbacks(callbacks, ok, result) {
    try {
      if (ok && typeof callbacks.success === "function") callbacks.success(result);
      if (!ok && typeof callbacks.fail === "function") callbacks.fail(result);
      if (typeof callbacks.complete === "function") callbacks.complete(result);
    } catch (error) { __container_report_error(error); }
  }
  function request(operation, payload, callbackOptions) {
    const promise = __container_api_call(operation, payload);
    promise.then(function(result) { callbacks(callbackOptions, true, result); return result; }, function(error) {
      callbacks(callbackOptions, false, error); dispatch("error", error); throw error;
    });
    return promise;
  }
  const task = {
    get socketId() { return state.socketId; },
    get readyState() { return state.readyState; },
    send: function(sendOptions) {
      const callback = __container_options(sendOptions);
      if (state.readyState !== 1 || !state.socketId) {
        const error = __container_error("wx.socketTask.send", "socket is not open");
        callbacks(callback, false, error);
        return Promise.reject(error);
      }
      const payload = { socketId: state.socketId, data: callback.data };
      return request("wx.socketTask.send", payload, callback);
    },
    close: function(closeOptions) {
      const callback = __container_options(closeOptions);
      if (state.readyState !== 1 || !state.socketId) {
        const error = __container_error("wx.socketTask.close", "socket is not open");
        callbacks(callback, false, error);
        return Promise.reject(error);
      }
      state.readyState = 2;
      const payload = { socketId: state.socketId };
      if (callback.code !== undefined) payload.code = callback.code;
      if (callback.reason !== undefined) payload.reason = callback.reason;
      return request("wx.socketTask.close", payload, callback).then(function(result) {
        state.readyState = 3;
        if (state.socketId) delete __container_socket_tasks[state.socketId];
        dispatch("close", { code: result.code, reason: result.reason });
        return result;
      }, function(error) { state.readyState = 1; throw error; });
    },
    deliver: function(kind, value) {
      if (state.readyState === 3) return;
      if (kind === "message") {
        if (state.readyState === 1) dispatch("message", value);
        return;
      }
      if (kind === "close" || kind === "error") {
        state.readyState = 3;
        if (state.socketId) delete __container_socket_tasks[state.socketId];
        dispatch(kind, value);
      }
    },
    onOpen: function(callback) { return add("open", callback); },
    offOpen: function(callback) { return remove("open", callback); },
    onClose: function(callback) { return add("close", callback); },
    offClose: function(callback) { return remove("close", callback); },
    onError: function(callback) { return add("error", callback); },
    offError: function(callback) { return remove("error", callback); },
    onMessage: function(callback) { return add("message", callback); },
    offMessage: function(callback) { return remove("message", callback); }
  };
  const connectPayload = {};
  ["url", "protocols", "tcpNoDelay", "perMessageDeflate", "timeout"].forEach(function(key) {
    if (Object.prototype.hasOwnProperty.call(source, key)) connectPayload[key] = __container_clone(source[key]);
  });
  __container_api_call(name, connectPayload).then(function(result) {
    state.socketId = result.socketId || null;
    state.readyState = 1;
    if (state.socketId) __container_socket_tasks[state.socketId] = task;
    dispatch("open", result);
    callbacks(source, true, result);
    return result;
  }, function(error) {
    state.readyState = 3;
    dispatch("error", error);
    callbacks(source, false, error);
    throw error;
  }).catch(function() {});
  return task;
}
// Pending compatibility records remain public; receiver authority is held only
// in this lexical WeakMap and captured before guest payload getters can reenter.
const __container_api_callback_owners = new WeakMap();
function __container_api_call(name, options, owner) {
  const callbackOwner = __container_turn_scheduler.captureOwner();
  const callback = __container_options(options);
  const requestId = ++__container_api_id;
  const event = { type: "api.call", id: requestId, name: name };
  if (name === "wx.navigateTo") {
    try {
      // Prepare the wire payload before allocating a channel or a pending
      // promise. The legacy clone's raw-object fallback cannot safely carry
      // cyclic options, throwing getters or toJSON into the effect queue.
      const prepared = __container_event_channels.prepare(callback, owner);
      event.options = prepared.options;
      if (owner !== undefined) event.owner = prepared.owner;
      __container_event_channels.start(requestId, callback);
    } catch (error) { return __container_async_result(callback, null, error); }
  } else {
    event.options = __container_clone(callback);
    if (owner !== undefined) event.owner = __container_clone(owner);
  }
  let promise;
  try {
    promise = new Promise(function(resolve, reject) {
      const pending = { resolve: resolve, reject: reject, options: callback, name: name };
      __receiver_set(__container_api_callback_owners, pending, callbackOwner);
      __container_api_pending[requestId] = pending;
    });
    __container_events.push(event);
  } catch (error) {
    delete __container_api_pending[requestId];
    if (name === "wx.navigateTo") __container_event_channels.discard(requestId);
    throw error;
  }
  return promise;
}
// Captured before application modules execute. A ticket is resolved by native
// authority at the actual callback microtask, never by guest-supplied JSON.
const __container_delivery_claim = globalThis.__container_host_api_delivery_claim;
const __container_delivery_parse = JSON.parse;
const __container_delivery_number = Number;
// Native then still performs SpeciesConstructor on its receiver. Keep the
// scheduler's own constructor private so guest prototype/@@species changes
// cannot throw after the API pending entry has been consumed.
const __container_delivery_promise = Promise.resolve();
Object.defineProperty(__container_delivery_promise, "constructor", {value:undefined,writable:false,configurable:false});
const __container_delivery_schedule = Function.call.bind(Promise.prototype.then, __container_delivery_promise);
function __container_resolve_api(requestId, result, error, deliveryTicket, deliveryDecoder) {
  const claimedDelivery = deliveryTicket !== undefined;
  const id = claimedDelivery ? __container_delivery_number(requestId) : Number(requestId);
  const pending = __container_api_pending[id];
  if (!pending) return false;
  delete __container_api_pending[id];
  const callbackOwner = __receiver_get(__container_api_callback_owners, pending) || null;
  let failed = !!error;
  const complete = function() {
    if (claimedDelivery) {
      try {
        if (typeof __container_delivery_claim !== "function") throw null;
        const outcome = __container_delivery_parse(__container_delivery_claim(id, deliveryTicket));
        if (outcome.status === "retired") return;
        if (outcome.status === "failure") {
          failed = true;
          error = outcome.error;
          result = null;
        } else if (outcome.status === "success") {
          failed = false;
          error = null;
          try { result = typeof deliveryDecoder === "function" ? deliveryDecoder(outcome.result, pending.name) : outcome.result; }
          catch (_) {
            failed = true;
            result = null;
            error = { code: "ERR_INVALID_RESPONSE", errMsg: pending.name + ":fail invalid native API result" };
          }
        } else throw null;
      } catch (_) {
        failed = true;
        result = null;
        error = { code: "ERR_API_DELIVERY", errMsg: pending.name + ":fail invalid native API delivery" };
      }
    }
    if (pending.name === "wx.navigateTo") {
      const navigation = __container_event_channels.settle(id, failed, failed ? error : result);
      failed = navigation.failed;
      if (failed) error = navigation.value; else result = navigation.value;
    }
    const value = failed ? error : result;
    __container_deliver_api_callback(pending.options, failed ? "fail" : "success", value, callbackOwner);
    __container_deliver_api_callback(pending.options, "complete", value, callbackOwner);
    if (failed) pending.reject(error);
    else pending.resolve(result);
  };
  if (claimedDelivery) __container_delivery_schedule(complete);
  else Promise.resolve().then(complete);
  return true;
}
// Keep this grammar aligned with container_core::DataPatch::path_tokens:
// dotted object keys and bracketed non-negative array indices. Host patches
// carry the already parsed tokens, so the bridge has one authoritative parse.
function __container_path_parts(path) {
  const source = String(path);
  const parts = [];
  let offset = 0;
  while (offset < source.length) {
    if (source[offset] === "[") {
      const end = source.indexOf("]", offset + 1);
      if (end < 0 || !/^[0-9]+$/.test(source.slice(offset + 1, end))) return null;
      const index = Number(source.slice(offset + 1, end));
      if (!Number.isSafeInteger(index) || index >= 1048576) return null;
      parts.push(index);
      offset = end + 1;
    } else {
      const start = offset;
      while (offset < source.length && !/[.\[\]]/.test(source[offset])) offset += 1;
      if (offset === start) return null;
      parts.push(source.slice(start, offset));
    }
    if (source[offset] === ".") {
      offset += 1;
      if (offset === source.length || /[.\[\]]/.test(source[offset])) return null;
    } else if (offset < source.length && source[offset] !== "[") return null;
  }
  return parts;
}
function __container_apply_data_path(target, parts, value, deleting, index) {
  if (index === parts.length) return deleting ? null : __container_clone(value);
  const part = parts[index];
  const array = typeof part === "number";
  const matching = array ? Array.isArray(target)
    : target !== null && typeof target === "object" && !Array.isArray(target);
  if (!matching) {
    if (deleting) return target;
    target = array ? [] : {};
  }
  const owned = Object.prototype.hasOwnProperty.call(target, part);
  if (deleting && !owned) return target;
  if (deleting && index === parts.length - 1) {
    if (array) target[part] = null;
    else delete target[part];
    return target;
  }
  const next = __container_apply_data_path(owned ? target[part] : null, parts, value, deleting, index + 1);
  // Own data properties also keep __proto__/constructor paths from walking
  // or mutating JavaScript's prototypes through a portable JSON data key.
  Object.defineProperty(target, part, { value: next, enumerable: true, writable: true, configurable: true });
  return target;
}
function __container_get_path(target, path) {
  const parts = __container_path_parts(path);
  if (!parts) return undefined;
  return __container_get_path_parts(target, parts);
}
const __container_get_path_parts = function(target, parts) {
  return parts.reduce(function(value, part) {
    return value == null || !Object.prototype.hasOwnProperty.call(Object(value), part) ? undefined : value[part];
  }, target);
};
function __container_set_path(target, path, value) {
  const parts = __container_path_parts(path);
  if (!parts) throw new TypeError("setData:fail invalid data path " + String(path));
  return __container_apply_data_path(target, parts, value, value === undefined, 0);
}
function __container_apply_set_data(page, patch) {
  if (!patch || typeof patch !== "object" || Array.isArray(patch)) {
    throw new TypeError("setData:fail data must be an object");
  }
  if (!page.data || typeof page.data !== "object") page.data = {};
  const changes = [];
  const paths = Object.keys(patch);
  const pathParts = paths.map(function(path) {
    const parts = __container_path_parts(path);
    if (!parts) throw new TypeError("setData:fail invalid data path " + String(path));
    return parts;
  });
  const write = __receiver_write_begin(page, paths, true, pathParts);
  let writeCompleted = false;
  try {
  paths.forEach(function(path, index) {
    const value = patch[path];
    page.data = __container_apply_data_path(page.data, pathParts[index], value, value === undefined, 0);
    changes.push({ path: path, op: value === undefined ? "delete" : "set", value: __container_clone(value) });
  });
  if (page.observers && typeof page.observers === "object") {
    Object.keys(page.observers).forEach(function(paths) {
      const observer = page.observers[paths];
      if (typeof observer !== "function") return;
      const values = paths.split(",").map(function(path) { return __container_get_path(page.data, path.trim()); });
      try { __container_turn_scheduler.invokeOwned(page, observer, values); } catch (error) { __container_report_error(error); }
    });
  }
  if (changes.length) {
    const event = { type: "data.patch.batch", pageIndex: page.__container_page_index, patches: changes };
    if (page.__container_instance_id != null) event.pageId = Number(page.__container_instance_id);
    __container_events.push(event);
  }
  writeCompleted = true;
  return changes;
  } finally { __receiver_write_finish(write, writeCompleted); }
}
function __container_component_equal(left, right) {
  if (left === right) return true;
  try { return JSON.stringify(left) === JSON.stringify(right); } catch (_) { return false; }
}
function __container_component_path_parts(path) {
  return __container_path_parts(path) || [];
}
function __container_component_path_changed(changed, path) {
  const observed = __container_path_parts(path);
  if (!observed) return false;
  return changed.some(function(entry) {
    const parts = __container_path_parts(entry);
    if (!parts) return false;
    return parts.slice(0, Math.min(parts.length, observed.length)).every(function(part, index) {
      return part === observed[index];
    });
  });
}
function __container_component_observe(component, changedPaths) {
  const observers = component.observers && typeof component.observers === "object" ? component.observers : {};
  Object.keys(observers).forEach(function(paths) {
    const observer = observers[paths];
    if (typeof observer !== "function") return;
    const normalized = String(paths).split(",").map(function(path) { return path.trim(); }).filter(function(path) { return path.length > 0; });
    if (!normalized.length) return;
    if (normalized[0] !== "**" && !normalized.some(function(path) { return __container_component_path_changed(changedPaths, path); })) return;
    const values = normalized[0] === "**"
      ? [__container_clone(component.data || {})]
      : normalized.map(function(path) { return __container_clone(__container_get_path(component.data, path)); });
    try { __container_turn_scheduler.invokeOwned(component, observer, values); } catch (error) { __container_report_error(error); }
  });
}
function __container_component_apply_patch(component, patch, source) {
  if (component.__container_disposed) return [];
  if (!patch || typeof patch !== "object" || Array.isArray(patch)) {
    throw new TypeError("component property patch must be an object");
  }
  const changes = [];
  const changedPaths = [];
  const changedRoots = [];
  const oldValues = Object.create(null);
  const paths = Object.keys(patch);
  const pathParts = paths.map(function(path) {
    const parts = __container_path_parts(path);
    if (!parts) throw new TypeError("setData:fail invalid data path " + String(path));
    return parts;
  });
  // Reserve before any component write or observer. Exhaustion and exceptions
  // cannot leave changed data carrying the previously accepted input stamp.
  const write = __receiver_write_begin(component, paths, source === "setData", pathParts);
  let mutation = null;
  let completed = false;
  try {
  mutation = paths.length ? __receiver_component_begin(component) : null;
  if (!component.data || typeof component.data !== "object") component.data = {};
  if (!component.properties || typeof component.properties !== "object") component.properties = {};
  paths.forEach(function(path, index) {
    const parts = pathParts[index];
    if (!parts.length) return;
    const root = parts[0];
    const value = patch[path];
    const descriptor = component.__container_property_descriptors && component.__container_property_descriptors[root];
    const oldValue = __container_clone(__container_get_path_parts(component.data, parts));
    if (!Object.prototype.hasOwnProperty.call(oldValues, root)) oldValues[root] = __container_clone(__container_get_path_parts(component.data, [root]));
    oldValues[path] = oldValue;
    component.data = __container_apply_data_path(component.data, parts, value, value === undefined, 0);
    // `setData` updates the component's internal data. External properties are
    // owned by the parent and change only through mount/property.update;
    // keeping the two stores separate matches the observable Component API.
    if (descriptor && source !== "setData") component.properties = __container_apply_data_path(component.properties, parts, value, value === undefined, 0);
    const nextValue = __container_clone(__container_get_path_parts(component.data, parts));
    if (__container_component_equal(oldValue, nextValue)) return;
    changedPaths.push(path);
    changedRoots.push(root);
    changes.push({ path: path, op: nextValue === undefined ? "delete" : "set", value: nextValue, oldValue: oldValue });
  });
  if (!changes.length) { completed = true; return changes; }
  const descriptors = component.__container_property_descriptors || {};
  const seenRoots = Object.create(null);
  changedRoots.forEach(function(root) {
    if (seenRoots[root]) return;
    seenRoots[root] = true;
    const descriptor = descriptors[root];
    const observer = source === "setData" ? null : descriptor && descriptor.observer;
    if (typeof observer === "function") {
      const value = __container_clone(__container_get_path(component.properties, root));
      const previous = __container_clone(oldValues[root]);
      try { __container_turn_scheduler.invokeOwned(component, observer, [value, previous, root]); } catch (error) { __container_report_error(error); }
    }
  });
  __container_component_observe(component, changedPaths);
  const event = { type: "component.property.patch", componentIndex: component.__container_component_index, source: source || "setData", patches: changes };
  event.inputIdentity = mutation ? mutation.identity : null;
  if (component.__container_scope_id != null) event.scopeId = component.__container_scope_id;
  if (component.__container_page_id != null) event.pageId = component.__container_page_id;
  __container_events.push(event);
  completed = true;
  return changes;
  } finally {
    __receiver_component_finish(mutation, !completed || changes.length > 0);
    __receiver_write_finish(write, completed);
    __receiver_record_component_data(mutation);
  }
}
function __container_set_data(page, patch, callback) {
  // A framework completion belongs to the actual setData receiver, even when
  // another Page called it or the receiver retires before the microtask runs.
  const completionOwner = __container_turn_scheduler.captureReceiverOwner(page);
  const changes = page && page.__container_is_component
    ? __container_component_apply_patch(page, patch, "setData")
    : __container_apply_set_data(page, patch);
  if (typeof callback === "function") Promise.resolve().then(function() {
    __container_turn_scheduler.withCapturedOwner(completionOwner, function() { callback(); });
  });
  return changes;
}
function __container_component_lifecycle(component, name, args) {
  if (name === "detached") __receiver_retire(component);
  component.__container_lifecycle = component.__container_lifecycle || [];
  if (name === "created" && component.__container_created_lifecycle) return null;
  if (name === "attached" && component.__container_attached_lifecycle) return null;
  if (name === "ready" && component.__container_ready_lifecycle) return null;
  if (name === "detached" && component.__container_detached_lifecycle) return null;
  // These hooks are one-shot attempts, including hooks that throw or
  // re-enter reconciliation. Retrying a caught hook would repeat user side
  // effects and prevent the runtime graph from reaching a stable snapshot.
  if (name === "created") component.__container_created_lifecycle = true;
  if (name === "attached") component.__container_attached_lifecycle = true;
  if (name === "ready") component.__container_ready_lifecycle = true;
  if (name === "detached") component.__container_detached_lifecycle = true;
  const hooks = component.__container_lifecycle_hooks && component.__container_lifecycle_hooks[name];
  const fallback = component.lifetimes && typeof component.lifetimes[name] === "function"
    ? component.lifetimes[name] : component[name];
  const handlers = Array.isArray(hooks) && hooks.length > 0 ? hooks : (typeof fallback === "function" ? [fallback] : []);
  if (!handlers.length) {
    component.__container_lifecycle.push(name);
    if (name === "detached") __container_release_observers(component, __container_observer_identity(component));
    return null;
  }
  try {
    let result;
    handlers.forEach(function(hook) { result = __container_turn_scheduler.invokeOwned(component, hook, args); });
    component.__container_lifecycle.push(name);
    return result === undefined ? null : __container_clone(result);
  } catch (error) {
    __container_report_error(error);
    component.__container_lifecycle.push(name + ":error");
    return null;
  } finally {
    if (name === "detached") __container_release_observers(component, __container_observer_identity(component));
  }
}
function __container_drain_events() {
  // Keep the exact batch until native JSON conversion succeeds. Serializing
  // application values may throw, be interrupted, or enqueue more effects.
  // Later effects use fresh queues and never enlarge this batch's prefix.
  if (__host_drain_pending) return __host_drain_pending.batch;
  if (__host_drain_id >= 9007199254740991) throw new Error("effect drain identity exhausted");
  const pending = __host_create(null);
  const batch = __host_create(null);
  pending.id = ++__host_drain_id;
  pending.tail = __host_storage_tail;
  pending.componentTail = __receiver_component_tail;
  pending.writeTail = __receiver_write_tail;
  pending.batch = batch;
  batch.__containerDrainId = pending.id;
  batch.events = __container_events;
  batch.errors = __container_errors;
  batch.console = __dev_console();
  __container_events = [];
  __container_errors = [];
  __host_drain_pending = pending;
  return batch;
}
globalThis.App = function(options) {
  const app = options || {};
  globalThis.__container_app = app;
  __container_unhandled_rejections.bindApp(app);
  if (!app.globalData) app.globalData = {};
  return app;
};
globalThis.Page = function(options) {
  const page = options || {};
  // `getCurrentPages()` returns the registered page object itself.  Route and
  // query metadata are filled by the runtime when the page enters the stack;
  // keeping the object identity here preserves setData and page methods.
  if (!Object.prototype.hasOwnProperty.call(page, "route")) page.route = "";
  if (!Object.prototype.hasOwnProperty.call(page, "options")) page.options = {};
  page.data = __container_clone(page.data || {});
  page.__container_page_index = globalThis.__container_pages.length;
  if (__container_registration_module_id != null) {
    const moduleId = __container_registration_module_id;
    page.__container_module_id = moduleId;
    const definitions = globalThis.__container_page_module_definitions;
    (definitions[moduleId] || (definitions[moduleId] = [])).push(page.__container_page_index);
  }
  page.setData = function(patch, callback) { return __container_set_data(this, patch, callback); };
  __container_install_component_selection(page, false);
  __container_event_channels.install(page);
  page.createMediaQueryObserver = function() { return __container_media_query_observer(this); };
  page.createIntersectionObserver = function(options) { return __container_intersection_observer(this, options || {}); };
  globalThis.__container_pages.push(page);
  return page;
};
function __container_component_protocol_error(message, code) {
  const error = new Error(message);
  error.code = code || "ERR_INVALID_REQUEST";
  return error;
}
// Component selection uses declaration ownership rather than composed render
// ancestry. A projected slot can be physically inside a different component.
// The runtime publishes the entire page selection frontier before any attached
// hook, and every result is a live occurrence rather than a registration object.
function __container_component_selection_error(message, unsupported) {
  return __container_component_protocol_error(message, unsupported ? "ERR_UNSUPPORTED_CAPABILITY" : "ERR_INVALID_REQUEST");
}
function __container_component_selection_node(node) {
  if (!node || typeof node !== "object" || Array.isArray(node)
      || typeof node.id !== "string" || typeof node.tag !== "string" || !node.tag.trim()
      || !Array.isArray(node.classes) || node.classes.some(function(name) { return typeof name !== "string" || !name || /\s/.test(name); })) {
    throw __container_component_selection_error("invalid component selection node");
  }
  return { id: node.id, tag: node.tag, classes: node.classes.slice() };
}
function __container_component_selection_metadata(value) {
  if (value == null) return null; // Legacy explicit component helpers have no host node.
  const result = __container_component_selection_node(value);
  if (!Array.isArray(value.ancestors) || !Number.isSafeInteger(value.order) || value.order < 0) {
    throw __container_component_selection_error("invalid component selection metadata");
  }
  result.ancestors = value.ancestors.map(__container_component_selection_node);
  result.order = value.order;
  return result;
}
function __container_component_selection_parse(selector) {
  if (typeof selector !== "string" || !selector.trim()) {
    throw __container_component_selection_error("component selector must be a nonempty string");
  }
  function unsupported() {
    throw __container_component_selection_error("component selector syntax is not supported: " + selector, true);
  }
  return selector.split(",").map(function(source) {
    const text = source.trim();
    if (!text) return unsupported();
    const parts = [];
    const combinators = [];
    let position = 0;
    while (position < text.length) {
      const part = { id: null, classes: [] };
      let count = 0;
      while (position < text.length && (text[position] === "#" || text[position] === ".")) {
        const prefix = text[position++];
        const start = position;
        while (position < text.length && /[A-Za-z0-9_\-\u0080-\uFFFF]/.test(text[position])) position++;
        if (start === position) return unsupported();
        const name = text.slice(start, position);
        if (prefix === "#") {
          if (part.id !== null) return unsupported();
          part.id = name;
        } else part.classes.push(name);
        count++;
      }
      if (!count) return unsupported();
      parts.push(part);
      const beforeWhitespace = position;
      while (position < text.length && /\s/.test(text[position])) position++;
      if (position === text.length) break;
      if (text[position] === ">") {
        position++;
        while (position < text.length && /\s/.test(text[position])) position++;
        if (position === text.length || text[position] === ">") return unsupported();
        combinators.push(">");
      } else if (position !== beforeWhitespace) combinators.push(" ");
      else return unsupported();
    }
    if (combinators.length !== parts.length - 1) return unsupported();
    return { parts: parts, combinators: combinators };
  });
}
function __container_component_selection_matches(metadata, selector) {
  const nodes = metadata.ancestors.concat([metadata]);
  function matches(node, part) {
    return (part.id === null || part.id === node.id) && part.classes.every(function(name) { return node.classes.indexOf(name) >= 0; });
  }
  let partIndex = selector.parts.length - 1;
  if (!matches(nodes[nodes.length - 1], selector.parts[partIndex])) return false;
  let candidates = [nodes.length - 1];
  while (partIndex > 0) {
    const combinator = selector.combinators[partIndex - 1];
    partIndex--;
    const next = [];
    const seen = Object.create(null);
    candidates.forEach(function(nodeIndex) {
      for (let ancestor = nodeIndex - 1; ancestor >= 0; ancestor--) {
        if (!seen[ancestor] && matches(nodes[ancestor], selector.parts[partIndex])) {
          seen[ancestor] = true;
          next.push(ancestor);
        }
        if (combinator === ">") break;
      }
    });
    if (!next.length) return false;
    candidates = next;
  }
  return true;
}
function __container_component_selection_context(receiver) {
  if (!receiver || typeof receiver !== "object") return null;
  if (receiver.__container_is_component_instance) {
    const scope = receiver.__container_scope_id;
    if (typeof scope !== "string" || __container_component_scopes[scope] !== receiver
        || receiver.__container_disposed || receiver.__container_detached_lifecycle) return null;
    return { pageId: String(receiver.__container_page_id), ownerScopeId: scope };
  }
  const pageId = receiver.__container_instance_id;
  if (pageId == null || __host_page_lookup(String(pageId)) !== receiver) return null;
  return { pageId: String(pageId), ownerScopeId: null };
}
function __container_component_selection_public_reference(instance) {
  if (typeof instance.__container_component_export === "function") {
    throw __container_component_selection_error("component export selection is not supported", true);
  }
  return instance;
}
function __container_select_components(receiver, selector, all) {
  const groups = __container_component_selection_parse(selector);
  const context = __container_component_selection_context(receiver);
  if (!context) return all ? [] : null;
  const nodes = __container_component_selection_pages[context.pageId] || [];
  const selected = [];
  for (let index = 0; index < nodes.length; index++) {
    const node = nodes[index];
    if (node.ownerScopeId !== context.ownerScopeId
        || !groups.some(function(group) { return __container_component_selection_matches(node.selection, group); })) continue;
    const component = node.componentScopeId == null ? null : __container_component_scopes[node.componentScopeId];
    if (!component || !component.__container_is_component_instance || component.__container_disposed
        || component.__container_detached_lifecycle || String(component.__container_page_id) !== context.pageId) {
      // selectComponent first matches a node and then converts it to an
      // instance. A native first match must not skip to a later custom node.
      if (!all) return null;
      continue;
    }
    const reference = __container_component_selection_public_reference(component);
    if (!all) return reference;
    selected.push(reference);
  }
  return all ? selected : null;
}
function __container_select_owner_component(receiver) {
  if (!receiver || !receiver.__container_is_component_instance || !__container_component_selection_context(receiver)) return null;
  const ownerScope = receiver.__container_owner_scope_id;
  if (ownerScope == null) return null;
  const owner = __container_component_scopes[ownerScope];
  if (!owner || !owner.__container_is_component_instance || owner.__container_disposed || owner.__container_detached_lifecycle
      || String(owner.__container_page_id) !== String(receiver.__container_page_id)) return null;
  return __container_component_selection_public_reference(owner);
}
function __container_install_component_selection(instance, component) {
  const prefix = component ? "Component." : "Page.";
  function requireCapability(method) {
    const name = prefix + method;
    if (__container_capability(name) === "unsupported") throw __container_error(name, "unsupported");
  }
  instance.selectComponent = function(selector) {
    requireCapability("selectComponent");
    return __container_select_components(this, selector, false);
  };
  instance.selectAllComponents = function(selector) {
    requireCapability("selectAllComponents");
    return __container_select_components(this, selector, true);
  };
  if (component) instance.selectOwnerComponent = function() {
    requireCapability("selectOwnerComponent");
    return __container_select_owner_component(this);
  };
}
globalThis.__container_configure_component_modules = function(moduleIds) {
  if (!Array.isArray(moduleIds) || moduleIds.some(function(id) { return typeof id !== "string" || !id.trim(); })) {
    throw __container_component_protocol_error("component module IDs must be nonempty strings");
  }
  moduleIds.forEach(function(id) { __container_managed_component_modules[id] = true; });
  return { moduleIds: moduleIds.slice() };
};
globalThis.__container_evaluate_named_module = function(moduleId, evaluate, cacheOwned) {
  const previous = __container_registration_module_id;
  const managed = __container_managed_component_modules[moduleId] === true;
  const componentCount = __container_components.length;
  const pageCount = __container_pages.length;
  const pageDefinitions = globalThis.__container_page_module_definitions;
  const previousPages = Object.prototype.hasOwnProperty.call(pageDefinitions, moduleId)
    ? pageDefinitions[moduleId].slice() : null;
  const previousDefinitions = Object.prototype.hasOwnProperty.call(__container_component_module_definitions, moduleId)
    ? __container_component_module_definitions[moduleId].slice() : null;
  // The legacy eager API is one atomic registration transaction, including
  // explicitly nested helper calls. Real cached require modules own separate
  // registrations, so a failed importer cannot undo a successful dependency.
  const transactionDefinitions = cacheOwned === true ? null : Object.create(null);
  const transactionPages = cacheOwned === true ? null : Object.create(null);
  if (transactionDefinitions !== null) {
    Object.keys(__container_component_module_definitions).forEach(function(id) {
      transactionDefinitions[id] = __container_component_module_definitions[id].slice();
    });
    Object.keys(pageDefinitions).forEach(function(id) { transactionPages[id] = pageDefinitions[id].slice(); });
  }
  __container_registration_module_id = moduleId;
  if (cacheOwned !== true) globalThis.__container_legacy_registration_depth++;
  if (managed) __container_component_module_definitions[moduleId] = [];
  try {
    const result = evaluate();
    if (managed && __container_component_module_definitions[moduleId].length !== 1) {
      throw __container_component_protocol_error("managed component module must register exactly one definition: " + moduleId, "ERR_MODULE_LOAD");
    }
    return result;
  } catch (error) {
    if (transactionPages !== null) {
      __container_pages.splice(pageCount);
      Object.keys(pageDefinitions).forEach(function(id) { delete pageDefinitions[id]; });
      Object.keys(transactionPages).forEach(function(id) { pageDefinitions[id] = transactionPages[id]; });
    } else {
      (pageDefinitions[moduleId] || []).forEach(function(index) {
        if (index >= pageCount) __container_pages[index] = null;
      });
      while (__container_pages.length > pageCount && __container_pages[__container_pages.length - 1] === null) __container_pages.pop();
      if (previousPages === null) delete pageDefinitions[moduleId];
      else pageDefinitions[moduleId] = previousPages;
    }
    if (managed) {
      if (transactionDefinitions !== null) {
        __container_components.splice(componentCount);
        Object.keys(__container_component_module_definitions).forEach(function(id) { delete __container_component_module_definitions[id]; });
        Object.keys(transactionDefinitions).forEach(function(id) { __container_component_module_definitions[id] = transactionDefinitions[id]; });
      } else {
        // Retain stable definition indices for successful cached dependencies.
        (__container_component_module_definitions[moduleId] || []).forEach(function(index) {
          if (index >= componentCount) __container_components[index] = null;
        });
        while (__container_components.length > componentCount
            && __container_components[__container_components.length - 1] === null) __container_components.pop();
        if (previousDefinitions === null) delete __container_component_module_definitions[moduleId];
        else __container_component_module_definitions[moduleId] = previousDefinitions;
      }
    }
    throw error;
  } finally {
    if (cacheOwned !== true) globalThis.__container_legacy_registration_depth--;
    __container_registration_module_id = previous;
  }
};
globalThis.Component = function(options) {
  const component = {};
  __container_merge_component_options(component, options || {});
  component.data = __container_clone(component.data || {});
  component.properties = component.properties || {};
  component.__container_property_descriptors = Object.create(null);
  component.__container_is_component = true;
  component.__container_is_component_definition = true;
  component.__container_lifecycle = [];
  component.createMediaQueryObserver = function() { return __container_media_query_observer(this); };
  component.createIntersectionObserver = function(options) { return __container_intersection_observer(this, options || {}); };
  Object.keys(component.properties).forEach(function(name) {
    const descriptor = component.properties[name];
    component.__container_property_descriptors[name] = descriptor && typeof descriptor === "object" && !Array.isArray(descriptor)
      ? descriptor : { type: descriptor };
    const defaultValue = descriptor && typeof descriptor === "object" && !Array.isArray(descriptor)
      && Object.prototype.hasOwnProperty.call(descriptor, "value") ? descriptor.value : undefined;
    component.properties[name] = __container_clone(defaultValue);
    if (!Object.prototype.hasOwnProperty.call(component.data, name)) component.data[name] = __container_clone(defaultValue);
  });
  // Keep an immutable registration baseline.  A Component() call registers a
  // definition; each rendered occurrence must start from that baseline rather
  // than inheriting state from a previous occurrence.
  component.__container_definition_data = __container_clone(component.data);
  component.__container_definition_properties = __container_clone(component.properties);
  component.setData = function(patch, callback) { return __container_set_data(component, patch, callback); };
  __container_install_component_events(component);
  __container_event_channels.install(component);
  __container_install_component_relations(component);
  component.__container_component_index = globalThis.__container_components.length;
  globalThis.__container_components.push(component);
  // Registration creates the definition object. We retain this observable
  // hook for compatibility with existing bundles; attached/ready/detached
  // are driven by the host's explicit component mount operations below.
  const moduleId = __container_registration_module_id;
  if (moduleId != null && __container_managed_component_modules[moduleId] === true) {
    component.__container_module_id = moduleId;
    (__container_component_module_definitions[moduleId] || (__container_component_module_definitions[moduleId] = [])).push(component.__container_component_index);
  } else {
    __container_component_lifecycle(component, "created");
  }
  return component;
};