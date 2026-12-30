globalThis.__container_app = null;
globalThis.__container_pages = [];
globalThis.__container_current_page_indices = [];
globalThis.__container_current_page_instances = [];
globalThis.__container_page_instances = Object.create(null);
globalThis.__container_components = [];
globalThis.__container_managed_component_modules = Object.create(null);
globalThis.__container_component_module_definitions = Object.create(null);
globalThis.__container_component_scopes = Object.create(null);
globalThis.__container_component_selection_pages = Object.create(null);
globalThis.__container_registration_module_id = null;
globalThis.__container_events = [];
globalThis.__container_errors = [];
globalThis.__container_app_listeners = {
  show: [], hide: [], error: [], pageNotFound: []
};
globalThis.__container_network_status_listeners = [];
globalThis.__container_location_change_listeners = [];
let __container_storage = Object.create(null);
globalThis.__container_api_id = 0;
globalThis.__container_audio_context_id = 0;
globalThis.__container_video_context_id = 0;
globalThis.__container_camera_context_id = 0;
globalThis.__container_offscreen_canvas_id = 0;
globalThis.__container_api_pending = Object.create(null);
// Values for synchronous host APIs are installed by the runtime before a
// module is evaluated. Keeping them in the isolate makes calls such as
// getSystemInfoSync genuinely synchronous while the provider still owns the
// platform-specific source of truth.
let __container_sync_api_values = Object.create(null);
let __container_sync_api_errors = Object.create(null);
let __container_sync_files = Object.create(null);
let __container_sync_files_available = false;
let __container_capabilities = {
  "Page.selectComponent": "partial", "Page.selectAllComponents": "partial",
  "Component.selectComponent": "partial", "Component.selectAllComponents": "partial",
  "Component.selectOwnerComponent": "partial",
  "Component.relations": "partial", "Component.getRelationNodes": "partial", "Component.hasBehavior": "partial",
  "wx.canIUse": "full",
  "wx.getPerformance": "partial",
  "getCurrentPages": "partial",
  "wx.onAppShow": "partial", "wx.onAppHide": "partial",
  "wx.onBeforeAppRoute": "partial", "wx.offBeforeAppRoute": "partial",
  "wx.onAppRoute": "partial", "wx.offAppRoute": "partial", "wx.rewriteRoute": "partial",
  "wx.onError": "partial", "wx.offError": "partial", "wx.onPageNotFound": "partial",
  "wx.onNetworkStatusChange": "partial",
  "wx.createSelectorQuery": "full",
  "wx.createIntersectionObserver": "partial",
  "wx.createMediaQueryObserver": "partial",
  "wx.createCanvasContext": "partial", "wx.canvas.draw": "partial",
  "wx.createOffscreenCanvas": "partial",
  "wx.createAnimation": "partial",
  "wx.getMenuButtonBoundingClientRect": "partial",
  "wx.getEnterOptionsSync": "partial",
  "wx.getAccountInfoSync": "full",
  "wx.arrayBufferToBase64": "full", "wx.base64ToArrayBuffer": "full",
  "wx.getRandomValues": "full",
  "wx.getExtConfigSync": "partial",
  "wx.getExtConfig": "partial",
  "wx.getAppAuthorizeSetting": "partial",
  "wx.getBatteryInfo": "partial",
  "wx.getBatteryInfoSync": "partial",
  "wx.getScreenBrightness": "partial",
  "wx.setScreenBrightness": "partial",
  "wx.getSystemSetting": "partial",
  "wx.getNetworkType": "partial",
  "wx.connectSocket": "partial",
  "wx.shareAppMessage": "partial", "wx.shareTimeline": "partial",
  "wx.setStorage": "partial", "wx.setStorageSync": "partial",
  "wx.batchSetStorage": "partial", "wx.batchSetStorageSync": "partial",
  "wx.getStorage": "partial", "wx.getStorageSync": "full",
  "wx.getStorageInfo": "full", "wx.getStorageInfoSync": "full",
  "wx.removeStorage": "full", "wx.removeStorageSync": "full",
  "wx.clearStorage": "full", "wx.clearStorageSync": "full",
  "wx.navigateTo": "partial", "wx.redirectTo": "partial",
  "wx.navigateBack": "partial", "wx.reLaunch": "partial",
  "wx.switchTab": "partial", "wx.preloadPage": "partial",
  "wx.setNavigationBarTitle": "partial",
  "wx.redirectToMiniProgram": "partial",
  "wx.showToast": "partial", "wx.hideToast": "partial",
  "wx.showLoading": "partial", "wx.hideLoading": "partial",
  "wx.showModal": "partial", "wx.showActionSheet": "partial",
  "wx.pageScrollTo": "partial", "wx.setNavigationBarColor": "partial",
  "wx.getLocation": "partial", "wx.chooseLocation": "partial", "wx.openLocation": "partial",
  "wx.startLocationUpdate": "partial", "wx.onLocationChange": "partial", "wx.offLocationChange": "partial",
  "wx.createInnerAudioContext": "partial", "wx.innerAudioContext": "partial",
  "wx.createVideoContext": "partial", "wx.videoContext": "partial",
  "wx.createAudioContext": "partial", "wx.audioContext": "partial",
  "wx.createCameraContext": "partial", "wx.cameraContext": "partial",
  "wx.stopLocationUpdate": "partial", "wx.scanCode": "partial",
  "setData": "partial", "setTimeout": "partial", "setInterval": "partial",
  "clearTimeout": "partial", "clearInterval": "partial"
};
function __container_clone(value) {
  if (value === undefined) return undefined;
  try { return JSON.parse(JSON.stringify(value)); } catch (_) { return value; }
}
function __container_error(name, message) {
  const error = { errMsg: name + ":fail " + message, code: "ERR_UNSUPPORTED_CAPABILITY", api: name };
  __container_errors.push(error);
  return error;
}
function __container_report_error(error) {
  return __container_error_notifications.report(error);
}
function __container_capability(name) {
  const raw = String(name);
  // wx.canIUse accepts both fully-qualified names ("wx.request") and the
  // public short form ("request"). Keep component capability strings such as
  // "button.open-type.getUserInfo" untouched because they are not API names.
  const canonical = raw.indexOf(".") < 0 && raw !== "getCurrentPages" ? "wx." + raw : raw;
  return __container_capabilities[raw]
    || __container_capabilities[canonical]
    || (raw === "createOffscreenCanvas.object.type" || raw === "wx.createOffscreenCanvas.object.type"
      ? (__container_capabilities["wx.createOffscreenCanvas"] || "unsupported") : null)
    || (canonical === "wx.innerAudioContext" ? (__container_capabilities["wx.createInnerAudioContext"] || "unsupported") : null)
    || (canonical === "wx.audioContext" ? (__container_capabilities["wx.createAudioContext"] || "unsupported") : null)
    || (canonical === "wx.cameraContext" ? (__container_capabilities["wx.createCameraContext"] || "unsupported") : null)
    || (canonical === "wx.socketTask.send" || canonical === "wx.socketTask.close" ? (__container_capabilities["wx.connectSocket"] || "unsupported") : null)
    || (raw === "canvas.type.2d"
      ? (__container_capabilities["wx.createSelectorQuery"] !== "unsupported"
        && __container_capabilities["wx.createCanvasContext"] !== "unsupported"
        && __container_capabilities["wx.canvas.draw"] !== "unsupported"
        ? "partial" : "unsupported")
      : null)
    || (canonical === "wx.createWorker" && typeof __container_native_worker_create === "function" ? "partial" : null)
    || (canonical.indexOf("wx.fs.") === 0 || canonical === "wx.saveFile" || canonical === "wx.removeSavedFile"
      || canonical === "wx.getFileInfo" || canonical === "wx.getSavedFileInfo" || canonical === "wx.getSavedFileList"
      ? (__container_capabilities["wx.getFileSystemManager"] || "unsupported")
      : "unsupported");
}
function __container_set_sync_api_values(values, errors) {
  __container_sync_api_values = Object.assign(Object.create(null), values || {});
  __container_sync_api_errors = Object.assign(Object.create(null), errors || {});
  return true;
}
function __container_set_sync_files(files) {
  __container_sync_files = Object.assign(Object.create(null), files || {});
  __container_sync_files_available = true;
  return true;
}
function __container_sync_api(name) {
  const capability = __container_capability(name);
  if (capability === "unsupported") throw __container_error(name, "unsupported");
  const failure = __container_sync_api_errors[name];
  if (failure) {
    __container_errors.push(__container_clone(failure));
    throw failure;
  }
  if (!Object.prototype.hasOwnProperty.call(__container_sync_api_values, name)) {
    throw __container_error(name, "synchronous provider value is unavailable");
  }
  return __container_clone(__container_sync_api_values[name]);
}
function __container_file_path(value, name) {
  const path = String(value == null ? "" : value).replace(/\\/g, "/").replace(/^wxfile:\/\//, "").replace(/^\/+/, "");
  if (!path) throw __container_sync_file_error(name, "filePath is required", "ERR_INVALID_REQUEST");
  return path;
}
function __container_sync_utf8_bytes(text) {
  const bytes = [];
  for (let index = 0; index < text.length; index += 1) {
    let code = text.charCodeAt(index);
    if (code >= 0xD800 && code <= 0xDBFF && index + 1 < text.length) {
      const low = text.charCodeAt(index + 1);
      if (low >= 0xDC00 && low <= 0xDFFF) { code = 0x10000 + ((code - 0xD800) * 0x400) + low - 0xDC00; index += 1; }
    }
    if (code <= 0x7F) bytes.push(code);
    else if (code <= 0x7FF) bytes.push(0xC0 | (code >> 6), 0x80 | (code & 0x3F));
    else if (code <= 0xFFFF) bytes.push(0xE0 | (code >> 12), 0x80 | ((code >> 6) & 0x3F), 0x80 | (code & 0x3F));
    else bytes.push(0xF0 | (code >> 18), 0x80 | ((code >> 12) & 0x3F), 0x80 | ((code >> 6) & 0x3F), 0x80 | (code & 0x3F));
  }
  return bytes;
}
function __container_sync_base64(bytes) {
  const table = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
  let result = "";
  for (let index = 0; index < bytes.length; index += 3) {
    const a = bytes[index] || 0, b = index + 1 < bytes.length ? bytes[index + 1] : 0, c = index + 2 < bytes.length ? bytes[index + 2] : 0;
    const value = (a << 16) | (b << 8) | c;
    result += table[(value >> 18) & 63] + table[(value >> 12) & 63] + (index + 1 < bytes.length ? table[(value >> 6) & 63] : "=") + (index + 2 < bytes.length ? table[value & 63] : "=");
  }
  return result;
}
// New facade helpers stay lexical. Function declarations are reserved for the
// legacy global bootstrap aliases explicitly retained by the environment owner.
const __container_base64_error = function(name, message) {
  const error = { errMsg: name + ":fail " + message, code: "ERR_INVALID_REQUEST", api: name };
  __container_errors.push(error);
  throw error;
};
const __container_base64_decode = function(value) {
  if (typeof value !== "string") __container_base64_error("wx.base64ToArrayBuffer", "base64 must be a string");
  if (!/^(?:[A-Za-z0-9+/]{4})*(?:[A-Za-z0-9+/]{2}(?:==)?|[A-Za-z0-9+/]{3}=?)?$/.test(value)) {
    __container_base64_error("wx.base64ToArrayBuffer", "base64 is invalid");
  }
  const padded = value + "=".repeat((4 - value.length % 4) % 4);
  const table = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
  const bytes = [];
  for (let index = 0; index < padded.length; index += 4) {
    const a = table.indexOf(padded[index]), b = table.indexOf(padded[index + 1]);
    const c = padded[index + 2] === "=" ? 0 : table.indexOf(padded[index + 2]);
    const d = padded[index + 3] === "=" ? 0 : table.indexOf(padded[index + 3]);
    if (a < 0 || b < 0 || c < 0 || d < 0) __container_base64_error("wx.base64ToArrayBuffer", "base64 is invalid");
    const value24 = (a << 18) | (b << 12) | (c << 6) | d;
    bytes.push((value24 >> 16) & 255);
    if (padded[index + 2] !== "=") bytes.push((value24 >> 8) & 255);
    if (padded[index + 3] !== "=") bytes.push(value24 & 255);
  }
  return new Uint8Array(bytes).buffer;
};
const __container_array_buffer_to_base64 = function(value) {
  if (__container_capability("wx.arrayBufferToBase64") === "unsupported") throw __container_error("wx.arrayBufferToBase64", "unsupported");
  if (!(value instanceof ArrayBuffer)) __container_base64_error("wx.arrayBufferToBase64", "arrayBuffer must be an ArrayBuffer");
  return __container_sync_base64(new Uint8Array(value));
};
const __container_base64_to_array_buffer = function(value) {
  if (__container_capability("wx.base64ToArrayBuffer") === "unsupported") throw __container_error("wx.base64ToArrayBuffer", "unsupported");
  return __container_base64_decode(value);
};
function __container_sync_bytes(value) {
  if (typeof value === "string") return __container_sync_utf8_bytes(value);
  if (typeof ArrayBuffer !== "undefined" && value instanceof ArrayBuffer) return Array.prototype.slice.call(new Uint8Array(value));
  if (typeof ArrayBuffer !== "undefined" && ArrayBuffer.isView && ArrayBuffer.isView(value)) return Array.prototype.slice.call(new Uint8Array(value.buffer, value.byteOffset, value.byteLength));
  return null;
}
function __container_sync_file_error(name, message, code) {
  const error = { errMsg: name + ":fail " + message, code: code || "ERR_INVALID_REQUEST", api: name };
  __container_errors.push(error);
  return error;
}
function __container_sync_file(name, filePath, data, encoding) {
  const capability = __container_capability(name);
  if (capability === "unsupported") throw __container_error(name, "unsupported");
  if (!__container_sync_files_available) throw __container_error(name, "synchronous filesystem provider is unavailable");
  const options = filePath && typeof filePath === "object" ? filePath : { filePath: filePath, data: data, encoding: encoding };
  if (name === "wx.fs.readdirSync") {
    const rawDir = options.dirPath;
    if (typeof rawDir !== "string") throw __container_sync_file_error(name, "dirPath is required", "ERR_INVALID_REQUEST");
    const dir = String(rawDir).replace(/\\/g, "/").replace(/^wxfile:\/\//, "").replace(/^\/+/, "");
    const prefix = dir.length ? dir + "/" : "";
    const entries = Object.keys(__container_sync_files).reduce(function(result, filePath) {
      if (filePath.indexOf(prefix) !== 0) return result;
      const relative = filePath.slice(prefix.length);
      if (!relative) return result;
      const entry = relative.split("/")[0];
      if (result.indexOf(entry) < 0) result.push(entry);
      return result;
    }, []);
    entries.sort();
    return entries;
  }
  const path = __container_file_path(options.filePath || options.path, name);
  const entry = __container_sync_files[path];
  if (name === "wx.fs.readFileSync") {
    if (!entry) throw __container_sync_file_error(name, "no such file or directory, open '" + path + "'");
    const requested = options.encoding == null ? "" : String(options.encoding).toLowerCase();
    if (requested === "base64") return String(entry.base64 || "");
    if (requested === "utf8" || requested === "utf-8" || requested === "ucs2" || requested === "ucs-2" || requested === "ascii" || requested === "latin1" || requested === "binary") {
      if (entry.text !== null && entry.text !== undefined) return String(entry.text);
    }
    if (typeof Uint8Array === "function") return new Uint8Array(entry.bytes || []).buffer;
    return __container_clone(entry.bytes || []);
  }
  if (name === "wx.fs.accessSync") {
    if (!entry) throw __container_sync_file_error(name, "no such file or directory, access '" + path + "'");
    return undefined;
  }
  if (name === "wx.fs.unlinkSync") {
    if (!entry) throw __container_sync_file_error(name, "no such file or directory, unlink '" + path + "'");
    delete __container_sync_files[path];
    __container_events.push({ type: "api.sync", name: name, options: { filePath: path } });
    return undefined;
  }
  if (name === "wx.fs.writeFileSync") {
    const bytes = __container_sync_bytes(options.data);
    if (!bytes) throw __container_sync_file_error(name, "data must be a string or ArrayBuffer");
    const text = typeof options.data === "string" ? String(options.data) : null;
    __container_sync_files[path] = { bytes: bytes, text: text, base64: __container_sync_base64(bytes) };
    const eventOptions = text === null ? { filePath: path, data: __container_sync_base64(bytes), encoding: "base64" } : __container_clone(options);
    __container_events.push({ type: "api.sync", name: name, options: eventOptions });
    return undefined;
  }
  throw __container_sync_file_error(name, "unsupported");
}
const __container_api_callback_error_push = Function.call.bind(Array.prototype.push);
function __container_api_callback_attempt(invoke) {
  try {
    invoke();
  } catch (callbackError) {
    // Only this compatibility diagnostic projection reads guest getters. The
    // private hub still notifies once before any legacy reporting failure is
    // returned here; neither path may skip complete or Promise settlement.
    try { __container_error_notifications.reportApiCallback(callbackError); }
    catch (_) {
      // Even the error queue may be frozen or replaced by the guest. Reporting
      // is best-effort; it must never interrupt the terminal delivery sequence.
      try { __container_api_callback_error_push(__container_errors, { name: "Error", message: "API callback threw an unreportable value" }); }
      catch (_) {}
    }
  }
}
function __container_invoke_api_callback(options, name, value) {
  __container_api_callback_attempt(function() {
    if (typeof options[name] === "function") options[name](value);
  });
}
// Only lexical framework delivery accepts a private incarnation snapshot.
// Keep the public compatibility callback helper's three-argument contract.
function __container_deliver_api_callback(options, name, value, callbackOwner) {
  __container_api_callback_attempt(function() {
    __container_turn_scheduler.withCapturedOwner(callbackOwner, function() {
      if (typeof options[name] === "function") options[name](value);
    });
  });
}
function __container_async_result(options, value, error) {
  const callback = options || {};
  const ok = !error, result = error || value;
  const callbackOwner = __container_turn_scheduler.captureOwner();
  Promise.resolve().then(function() {
    __container_deliver_api_callback(callback, ok ? "success" : "fail", result, callbackOwner);
    __container_deliver_api_callback(callback, "complete", result, callbackOwner);
  });
  return ok ? Promise.resolve(result) : Promise.reject(result);
}
function __container_options(value) {
  return value && typeof value === "object" ? value : {};
}
function __container_require_key(options, name) {
  const key = options && options.key;
  if (typeof key !== "string" || key.trim().length === 0) {
    throw new TypeError(name + ":fail key must be a non-empty string");
  }
  return key;
}
function __container_navigation(name, options) {
  const callback = __container_options(options);
  const publicName = name.replace(/^wx\./, "");
  if (__container_capability(name) === "unsupported") {
    const error = { errMsg: publicName + ":fail unsupported", code: "ERR_UNSUPPORTED_CAPABILITY", api: name };
    return __container_async_result(callback, null, error);
  }
  let invalid = null;
  if (!(options === undefined && name === "wx.navigateBack")
    && (!options || typeof options !== "object" || Array.isArray(options))) {
    invalid = "options must be an object";
  } else if (name === "wx.setNavigationBarTitle") {
    if (typeof callback.title !== "string") invalid = "title must be a string";
  } else if (name !== "wx.navigateBack"
    && (typeof callback.url !== "string" || !callback.url.trim())) {
    invalid = "url must be a non-empty string";
  }
  if (invalid) {
    const error = { errMsg: publicName + ":fail " + invalid, code: "ERR_INVALID_REQUEST", api: name };
    return __container_async_result(callback, null, error);
  }
  return __container_api_call(name, callback);
}
function __container_share(name, options) {
  const callback = __container_options(options);
  if (__container_capability(name) === "unsupported") {
    const error = __container_error(name, "unsupported");
    return __container_async_result(callback, null, error);
  }
  if (options === null || typeof options !== "object" || Array.isArray(options)) {
    const error = { errMsg: name + ":fail options must be an object", code: "ERR_INVALID_REQUEST", api: name };
    __container_errors.push(error);
    return __container_async_result(callback, null, error);
  }
  return __container_api_call(name, options);
}
function __container_selector_query() { return __container_selector_queries.create(); }
// Observers keep callbacks in this isolate. Registration requests only
// acknowledge subscriptions; committed host frames deliver one result batch.
globalThis.__container_observer_id = 0;
globalThis.__container_observer_subscription_id = 0;
globalThis.__container_observers = Object.create(null);
function __container_observer_error(name, message) {
  const error = { errMsg: name + ":fail " + message, code: "ERR_INVALID_REQUEST", api: name };
  __container_errors.push(error);
  return error;
}
function __container_observer_owner(component) {
  if (component && typeof component === "object") return component;
  const owner = __container_api_owner_for_observer();
  if (owner) return owner;
  const pages = __host_current_pages === null ? (globalThis.__container_current_page_instances || []) : __host_current_pages;
  return pages.length ? pages[pages.length - 1] : null;
}
function __container_observer_identity(owner) {
  const scope = owner && (owner.scopeId != null ? owner.scopeId
    : (owner.__scopeId != null ? owner.__scopeId : owner.__container_scope_id));
  const page = owner && (owner.__container_page_id != null ? owner.__container_page_id : owner.__container_instance_id);
  return {
    scopeId: scope != null && String(scope).trim().length ? String(scope) : null,
    pageId: page != null && String(page).trim().length ? String(page) : null
  };
}
function __container_new_observer(name, component) {
  const owner = __container_observer_owner(component);
  const identity = __container_observer_identity(owner);
  // A lifecycle owner is also a cleanup boundary, but only the explicit
  // component overload/method narrows selector matching to that component.
  const scope = component && typeof component === "object"
    ? __container_observer_identity(component).scopeId : null;
  const record = {
    id: "observer-" + (++__container_observer_id), name: name, owner: owner,
    pageId: identity.pageId, scopeId: scope,
    active: true, subscriptions: Object.create(null)
  };
  __container_observers[record.id] = record;
  return record;
}
function __container_observer_request(record, request) {
  request.observerId = record.id;
  if (record.pageId !== null) request.pageId = record.pageId;
  if (record.scopeId !== null) request.scopeId = record.scopeId;
  return request;
}
function __container_observer_subscribe(record, request, callback) {
  if (typeof callback !== "function") throw __container_observer_error(record.name, "callback must be a function");
  const id = "subscription-" + (++__container_observer_subscription_id);
  record.subscriptions[id] = callback;
  request.subscriptionId = id;
  return __container_api_call(record.name, __container_observer_request(record, request)).then(function(result) {
    // The acknowledgement is deliberately not an observation. Geometry may
    // not exist until the first frame is committed after this request.
    return result;
  }, function(error) {
    delete record.subscriptions[id];
    throw error;
  });
}
function __container_observer_disconnect(record) {
  if (!record.active) return Promise.resolve({ errMsg: record.name + ":disconnect:ok" });
  // Revoke before crossing the bridge, including results already queued in
  // the host. A delayed acknowledgement can never resurrect a subscription.
  record.active = false;
  record.subscriptions = Object.create(null);
  delete __container_observers[record.id];
  return __container_api_call(record.name, __container_observer_request(record, { action: "disconnect" }));
}
function __container_observer_report(error) {
  try {
    if (error && error.code) __container_errors.push(__container_clone(error));
    else __container_report_error(error);
  } catch (_) {
    __container_errors.push({ name: "Error", message: "Observer callback threw an unreportable value" });
  }
}
function __container_release_observers(owner, filter) {
  const released = [];
  Object.keys(__container_observers).forEach(function(id) {
    const record = __container_observers[id];
    const matchesOwner = owner && record.owner === owner;
    const hasFilter = filter && (filter.pageId != null || filter.scopeId != null);
    const matchesFilter = hasFilter
      && (filter.pageId == null || record.pageId === String(filter.pageId))
      && (filter.scopeId == null || record.scopeId === String(filter.scopeId));
    if (!matchesOwner && !matchesFilter) return;
    released.push(id);
    __container_observer_disconnect(record).catch(__container_observer_report);
  });
  return released;
}
globalThis.__container_disconnect_observers = function(filter) {
  return __container_release_observers(null, filter);
};
globalThis.__container_notify_observers = function(batch) {
  let delivered = 0, ignored = 0;
  (Array.isArray(batch) ? batch : []).forEach(function(notification) {
    const record = notification && __container_observers[notification.observerId];
    const callback = record && record.active && record.subscriptions[notification.subscriptionId];
    if (typeof callback !== "function") { ignored++; return; }
    delivered++;
    try {
      // Carry scope through callbacks without changing the public callback's
      // ordinary unbound receiver (strict callbacks must still see undefined).
      __container_turn_scheduler.withOwner(record.owner, function() {
        callback(__container_clone(notification.value));
      });
    } catch (error) { __container_observer_report(error); }
  });
  return { delivered: delivered, ignored: ignored };
};
function __container_intersection_observer(componentOrOptions, maybeOptions) {
  const name = "wx.createIntersectionObserver";
  if (__container_capability(name) === "unsupported") throw __container_error(name, "unsupported");
  // WeChat accepts both createIntersectionObserver(options) and the
  // component-scoped overload createIntersectionObserver(component, options).
  // Preserve the component scope in the single provider request so selector
  // matching remains component-local without a second bridge round trip.
  const scoped = maybeOptions !== undefined || !!(componentOrOptions && typeof componentOrOptions === "object"
    && (componentOrOptions.__container_is_component || componentOrOptions.__container_page_index != null));
  const component = scoped && componentOrOptions && typeof componentOrOptions === "object"
    ? componentOrOptions : null;
  const rawOptions = scoped ? maybeOptions : componentOrOptions;
  const config = __container_clone(rawOptions && typeof rawOptions === "object" ? rawOptions : {});
  if (scoped && component) {
    const scopeId = component.scopeId || component.__scopeId || component.__container_scope_id;
    if (scopeId != null && String(scopeId).trim().length > 0) config.scopeId = String(scopeId);
  }
  if (Object.prototype.hasOwnProperty.call(config, "thresholds")) {
    if (!Array.isArray(config.thresholds) || config.thresholds.some(function(value) {
      return typeof value !== "number" || !isFinite(value) || value < 0 || value > 1;
    })) throw __container_observer_error(name, "thresholds must be numbers between 0 and 1");
  }
  if (Object.prototype.hasOwnProperty.call(config, "initialRatio") &&
      (typeof config.initialRatio !== "number" || !isFinite(config.initialRatio) || config.initialRatio < 0 || config.initialRatio > 1)) {
    throw __container_observer_error(name, "initialRatio must be a number between 0 and 1");
  }
  if (Object.prototype.hasOwnProperty.call(config, "observeAll") && typeof config.observeAll !== "boolean") {
    throw __container_observer_error(name, "observeAll must be a boolean");
  }
  if (Object.prototype.hasOwnProperty.call(config, "nativeMode") && typeof config.nativeMode !== "boolean") {
    throw __container_observer_error(name, "nativeMode must be a boolean");
  }
  // Public relative calls accumulate intersection roots. nativeMode only
  // permits a single root; validation precedes mutation of the builder.
  config.relativeRoots = [];
  function addRoot(root) {
    if (config.nativeMode === true && config.relativeRoots.length) {
      throw __container_observer_error(name, "nativeMode permits only one relative root");
    }
    config.relativeRoots.push(root);
  }
  const record = __container_new_observer(name, component);
  const api = {
    relativeTo: function(selector, margins) {
      if (!record.active) return api;
      if (typeof selector !== "string" || selector.trim().length === 0) throw __container_observer_error(name, "relative selector is required");
      const normalizedMargins = margins == null ? {} : margins;
      if (!normalizedMargins || typeof normalizedMargins !== "object" || Array.isArray(normalizedMargins)) {
        throw __container_observer_error(name, "margins must be an object");
      }
      ["top", "right", "bottom", "left"].forEach(function(edge) {
        if (Object.prototype.hasOwnProperty.call(normalizedMargins, edge) &&
            (typeof normalizedMargins[edge] !== "number" || !isFinite(normalizedMargins[edge]))) {
          throw __container_observer_error(name, "margin " + edge + " must be a number");
        }
      });
      const root = { kind: "node", selector: String(selector), margins: __container_clone(normalizedMargins) };
      addRoot(root);
      config.relativeTo = { selector: root.selector, margins: __container_clone(root.margins) };
      return api;
    },
    relativeToViewport: function(margins) {
      if (!record.active) return api;
      const normalizedMargins = margins == null ? {} : margins;
      if (!normalizedMargins || typeof normalizedMargins !== "object" || Array.isArray(normalizedMargins)) {
        throw __container_observer_error(name, "margins must be an object");
      }
      ["top", "right", "bottom", "left"].forEach(function(edge) {
        if (Object.prototype.hasOwnProperty.call(normalizedMargins, edge) &&
            (typeof normalizedMargins[edge] !== "number" || !isFinite(normalizedMargins[edge]))) {
          throw __container_observer_error(name, "margin " + edge + " must be a number");
        }
      });
      addRoot({ kind: "viewport", margins: __container_clone(normalizedMargins) });
      config.relativeToViewport = __container_clone(normalizedMargins);
      return api;
    },
    observe: function(selector, callback) {
      if (!record.active) return Promise.reject(__container_observer_error(name, "observer has been disconnected"));
      if (typeof selector !== "string" || selector.trim().length === 0) {
        return Promise.reject(__container_observer_error(name, "selector is required"));
      }
      const request = { action: "observe", selector: selector, options: __container_clone(config) };
      return __container_observer_subscribe(record, request, callback);
    },
    disconnect: function() {
      return __container_observer_disconnect(record);
    }
  };
  return api;
}
function __container_media_query_observer(component) {
  const name = "wx.createMediaQueryObserver";
  if (__container_capability(name) === "unsupported") throw __container_error(name, "unsupported");
  const owner = __container_observer_owner(component);
  // Real receivers carry a private incarnation. Public page/scope aliases
  // cannot move a subscription to a replacement with the same textual id.
  const identity = owner && typeof owner === "object" ? __receiver_get(__receiver_weak, owner) : null;
  const pageIdentity = identity ? __receiver_value(__receiver_pages, identity.pageId) : null;
  function requireOwner() {
    // Standalone engine diagnostics can create Page() without a host mirror.
    // Once native receivers exist, an unregistered object cannot borrow a
    // public method or forge aliases to become a lifecycle owner.
    if (owner && !identity && __receiver_sequence > 0n) {
      throw __container_observer_error(name, "observer owner is not a registered receiver");
    }
    if (identity) {
      if (identity.retired || __receiver_get(__receiver_weak, owner) !== identity
          || !pageIdentity || pageIdentity.retired
          || __receiver_value(__receiver_pages, identity.pageId) !== pageIdentity
          || (identity.scopeId !== null && identity.pageToken !== pageIdentity.token)) {
        throw __container_observer_error(name, "observer owner has been disposed");
      }
    } else if (owner && (owner.__container_disposed || owner.__container_detached_lifecycle)) {
      throw __container_observer_error(name, "observer owner has been disposed");
    }
  }
  requireOwner();
  const record = identity ? {
    id: "observer-" + (++__container_observer_id), name: name, owner: owner,
    pageId: identity.pageId,
    scopeId: component && typeof component === "object" ? identity.scopeId : null,
    active: true, subscriptions: Object.create(null)
  } : __container_new_observer(name, component);
  if (identity) __container_observers[record.id] = record;
  const api = {
    observe: function(descriptor, callback) {
      if (!record.active) {
        throw __container_observer_error(name, "observer has been disconnected");
      }
      requireOwner();
      if (!descriptor || typeof descriptor !== "object" || Array.isArray(descriptor)) {
        const error = __container_observer_error(name, "descriptor must be an object");
        throw error;
      }
      if (typeof callback !== "function") throw __container_observer_error(name, "callback must be a function");
      // The locked descriptor contains only seven primitive fields. Project
      // them once instead of JSON-cloning an application object: toJSON,
      // unknown cycles and clone's legacy raw-object fallback cannot enter
      // the native effect queue or change a field between validation/send.
      const normalized = Object.create(null);
      try {
        ["width", "minWidth", "maxWidth", "height", "minHeight", "maxHeight", "orientation"].forEach(function(key) {
          if (Object.prototype.hasOwnProperty.call(descriptor, key)) normalized[key] = descriptor[key];
        });
      } catch (_) {
        throw __container_observer_error(name, "descriptor fields could not be read");
      }
      ["width", "minWidth", "maxWidth", "height", "minHeight", "maxHeight"].forEach(function(key) {
        if (Object.prototype.hasOwnProperty.call(normalized, key) &&
            (typeof normalized[key] !== "number" || !isFinite(normalized[key]) || normalized[key] < 0)) {
          throw __container_observer_error(name, key + " must be a finite non-negative number");
        }
      });
      if (Object.prototype.hasOwnProperty.call(normalized, "orientation") &&
          (normalized.orientation !== "portrait" && normalized.orientation !== "landscape")) {
        throw __container_observer_error(name, "orientation must be portrait or landscape");
      }
      // A field getter can disconnect this observer or dispose its owner.
      // Recheck both fences before installing an owned subscription.
      if (!record.active) throw __container_observer_error(name, "observer has been disconnected");
      requireOwner();
      const request = { action: "observe", descriptor: normalized };
      __container_observer_subscribe(record, request, function(value) {
        // Disposal in an earlier callback fences later notifications already
        // collected in the same native batch, before a cleanup ACK arrives.
        requireOwner();
        callback(value);
      }).catch(__container_observer_report);
    },
    disconnect: function() {
      __container_observer_disconnect(record).catch(__container_observer_report);
    }
  };
  return api;
}
// Animation is installed from the shared AppService environment.
// Inner audio is a stateful host resource. The JS object keeps property
// semantics local and sends one batched command per transport operation;
// native providers can replace the sandbox state machine with a decoder and
// output device without changing the public object contract.
function __container_create_inner_audio_context() {
  if (__container_capability("wx.createInnerAudioContext") === "unsupported") {
    throw __container_error("wx.createInnerAudioContext", "unsupported");
  }
  const contextId = "audio-" + String(++globalThis.__container_audio_context_id);
  const state = {
    src: "", startTime: 0, autoplay: false, loop: false, volume: 1,
    playbackRate: 1, obeyMuteSwitch: true, currentTime: 0, duration: 0,
    paused: true, buffered: 0, destroyed: false
  };
  const listeners = Object.create(null);
  ["canplay", "play", "pause", "stop", "ended", "timeUpdate", "error",
    "waiting", "seeking", "seeked"].forEach(function(name) { listeners[name] = []; });
  function dispatch(name, value) {
    (listeners[name] || []).slice().forEach(function(callback) {
      try { callback(value); } catch (error) { __container_report_error(error); }
    });
  }
  function update(result) {
    if (!result || typeof result !== "object") return result;
    ["src", "startTime", "autoplay", "loop", "volume", "playbackRate",
      "obeyMuteSwitch", "currentTime", "duration", "paused", "buffered",
      "destroyed"].forEach(function(key) {
      if (Object.prototype.hasOwnProperty.call(result, key)) state[key] = result[key];
    });
    if (result.event) dispatch(String(result.event), result);
    return result;
  }
  function invoke(command, extra) {
    const request = Object.assign({
      contextId: contextId, command: command, src: state.src,
      startTime: state.startTime, autoplay: state.autoplay, loop: state.loop,
      volume: state.volume, playbackRate: state.playbackRate,
      obeyMuteSwitch: state.obeyMuteSwitch
    }, extra || {});
    return __container_api_call("wx.innerAudioContext", request).then(update);
  }
  const api = {};
  api.play = function() { return invoke("play"); };
  api.pause = function() { return invoke("pause"); };
  api.stop = function() { return invoke("stop"); };
  api.seek = function(position) { return invoke("seek", { position: Number(position) }); };
  api.destroy = function() { state.destroyed = true; return invoke("destroy"); };
  ["onCanplay", "onPlay", "onPause", "onStop", "onEnded", "onTimeUpdate",
    "onError", "onWaiting", "onSeeking", "onSeeked"].forEach(function(method) {
    const event = method.slice(2);
    const key = event.charAt(0).toLowerCase() + event.slice(1);
    api[method] = function(callback) {
      if (typeof callback === "function" && listeners[key].indexOf(callback) < 0) listeners[key].push(callback);
      return api;
    };
    api["off" + event.charAt(0).toUpperCase() + event.slice(1)] = function(callback) {
      const list = listeners[key];
      if (typeof callback !== "function") list.splice(0, list.length);
      else { const index = list.indexOf(callback); if (index >= 0) list.splice(index, 1); }
      return api;
    };
  });
  ["src", "startTime", "autoplay", "loop", "volume", "playbackRate", "obeyMuteSwitch"].forEach(function(key) {
    Object.defineProperty(api, key, {
      enumerable: true, configurable: false,
      get: function() { return state[key]; },
      set: function(value) {
        state[key] = value;
        const update = {}; update[key] = value;
        invoke("set", update).catch(function(error) { dispatch("error", error); });
      }
    });
  });
  ["currentTime", "duration", "paused", "buffered"].forEach(function(key) {
    Object.defineProperty(api, key, { enumerable: true, get: function() { return state[key]; } });
  });
  // Registration is observable by the provider and creates the lifetime
  // record. It does not claim that audio is available until `play` succeeds.
  invoke("create").catch(function(error) { dispatch("error", error); });
  return api;
}
// AudioContext controls an <audio> component.  It shares the provider's
// deterministic transport state machine with InnerAudioContext while keeping
// the component-scoped API (audio id and setSrc) explicit at the JS boundary.
function __container_create_audio_context(audioId, component) {
  const name = "wx.createAudioContext";
  if (__container_capability(name) === "unsupported") {
    throw __container_error(name, "unsupported");
  }
  const id = String(audioId == null ? "" : audioId);
  if (!id) {
    const error = { errMsg: name + ":fail audioId is required", code: "ERR_INVALID_REQUEST", api: name };
    __container_errors.push(error);
    throw error;
  }
  const contextId = "component-audio-" + id;
  const state = { src: "", currentTime: 0, paused: true, destroyed: false };
  function invoke(command, extra) {
    const request = Object.assign({ contextId: contextId, command: command, src: state.src }, extra || {});
    return __container_api_call("wx.audioContext", request).then(function(result) {
      if (result && typeof result === "object") {
        if (Object.prototype.hasOwnProperty.call(result, "src")) state.src = result.src;
        if (Object.prototype.hasOwnProperty.call(result, "currentTime")) state.currentTime = result.currentTime;
        if (Object.prototype.hasOwnProperty.call(result, "paused")) state.paused = result.paused;
        if (Object.prototype.hasOwnProperty.call(result, "destroyed")) state.destroyed = result.destroyed;
      }
      return result;
    });
  }
  const api = {
    setSrc: function(value) {
      state.src = String(value == null ? "" : value);
      return invoke("set", { src: state.src });
    },
    play: function() { return invoke("play"); },
    pause: function() { return invoke("pause"); },
    seek: function(position) { return invoke("seek", { position: Number(position) }); }
  };
  invoke("create").catch(function(error) { __container_report_error(error); });
  return api;
}
// VideoContext controls a page video component by id. Commands are kept in a
// single provider boundary so sandbox and native hosts share validation and
// lifetime semantics without exposing platform surfaces to JavaScript.
function __container_create_video_context(videoId, component) {
  const name = "wx.createVideoContext";
  if (__container_capability(name) === "unsupported") {
    throw __container_error(name, "unsupported");
  }
  if (typeof videoId !== "string" || videoId.trim().length === 0) {
    const error = { errMsg: name + ":fail videoId is required", code: "ERR_INVALID_REQUEST", api: name };
    __container_errors.push(error);
    throw error;
  }
  const value = videoId;
  const contextId = "video-" + String(++globalThis.__container_video_context_id);
  const state = { playing: false, position: 0, playbackRate: 1, fullscreen: false, statusBarVisible: true };
  function invoke(command, extra) {
    const request = Object.assign({ contextId: contextId, videoId: value, command: command }, extra || {});
    return __container_api_call("wx.videoContext", request).then(function(result) {
      if (result && typeof result === "object") {
        if (Object.prototype.hasOwnProperty.call(result, "playing")) state.playing = result.playing;
        if (Object.prototype.hasOwnProperty.call(result, "position")) state.position = result.position;
        if (Object.prototype.hasOwnProperty.call(result, "playbackRate")) state.playbackRate = result.playbackRate;
        if (Object.prototype.hasOwnProperty.call(result, "fullscreen")) state.fullscreen = result.fullscreen;
        if (Object.prototype.hasOwnProperty.call(result, "statusBarVisible")) state.statusBarVisible = result.statusBarVisible;
      }
      return result;
    });
  }
  const api = {
    play: function() { return invoke("play"); },
    pause: function() { return invoke("pause"); },
    stop: function() { return invoke("stop"); },
    seek: function(position) { return invoke("seek", { position: Number(position) }); },
    sendDanmu: function(options) {
      const item = __container_options(options);
      return invoke("sendDanmu", { text: item.text, color: item.color });
    },
    playbackRate: function(rate) { return invoke("playbackRate", { rate: Number(rate) }); },
    requestFullScreen: function(options) {
      const item = __container_options(options);
      return invoke("requestFullScreen", { direction: item.direction });
    },
    exitFullScreen: function() { return invoke("exitFullScreen"); },
    showStatusBar: function() { return invoke("showStatusBar"); },
    hideStatusBar: function() { return invoke("hideStatusBar"); }
  };
  invoke("create").catch(function(error) { __container_report_error(error); });
  return api;
}
// CameraContext keeps the component command surface available while leaving
// camera acquisition to the host provider. The sandbox validates the public
// options and returns ERR_PERMISSION_DENIED or ERR_UNSUPPORTED_CAPABILITY;
// it never invents an image/video path or a camera frame.