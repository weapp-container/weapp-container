function __container_clone_component_instance(definition, metadata) {
  const instance = {};
  Object.keys(definition).forEach(function(name) {
    if (name === "data" || name === "properties" || name === "setData" || name.indexOf("__container_") === 0) return;
    const value = definition[name];
    // Definition hooks and method tables are immutable executable metadata.
    // Other enumerable values are registration-instance state written by
    // `created`/methods and must start empty for every occurrence.
    if (typeof value === "function" || name === "methods" || name === "lifetimes"
      || name === "pageLifetimes" || name === "observers") instance[name] = value;
  });
  instance.data = __container_clone(definition.__container_definition_data || definition.data || {});
  instance.properties = __container_clone(definition.__container_definition_properties || definition.properties || {});
  instance.__container_property_descriptors = Object.create(null);
  Object.keys(definition.__container_property_descriptors || {}).forEach(function(name) {
    instance.__container_property_descriptors[name] = definition.__container_property_descriptors[name];
  });
  instance.__container_is_component = true;
  instance.__container_is_component_instance = true;
  instance.__container_component_export = definition.__container_component_export;
  instance.__container_component_export_behavior = !!definition.__container_component_export_behavior;
  instance.__container_component_definition_index = definition.__container_component_index;
  instance.__container_lifecycle_hooks = Object.create(null);
  Object.keys(definition.__container_lifecycle_hooks || {}).forEach(function(name) {
    instance.__container_lifecycle_hooks[name] = (definition.__container_lifecycle_hooks[name] || []).slice();
  });
  instance.__container_lifecycle = [];
  __container_install_component_selection(instance, true);
  instance.setData = function(patch, callback) { return __container_set_data(instance, patch, callback); };
  __container_install_component_events(instance);
  __container_event_channels.install(instance);
  __container_install_component_relations(instance, definition);
  instance.createMediaQueryObserver = function() { return __container_media_query_observer(this); };
  instance.createIntersectionObserver = function(options) { return __container_intersection_observer(this, options || {}); };
  instance.__container_component_index = globalThis.__container_components.length;
  if (metadata) {
    instance.scopeId = metadata.scopeId;
    instance.__container_scope_id = metadata.scopeId;
    instance.__container_module_id = metadata.moduleId;
    instance.is = String(metadata.moduleId).replace(/^module:/, "").replace(/\.(?:js|mjs|cjs)$/, "");
    instance.__container_page_id = metadata.pageId;
    instance.__container_bound_properties = Object.create(null);
    instance.__container_parent_scope_id = metadata.parentScopeId == null ? null : metadata.parentScopeId;
    instance.__container_owner_scope_id = metadata.ownerScopeId == null ? null : metadata.ownerScopeId;
    __receiver_register(instance, __host_string(metadata.pageId), metadata.scopeId);
    instance.createSelectorQuery = function() { return __container_selector_queries.create(this).in(this); };
  }
  globalThis.__container_components.push(instance);
  // Publish occurrence identity before created: a synchronous custom event can
  // reach its already constructed declaration owner in this same frontier.
  if (metadata) __container_component_scopes[metadata.scopeId] = instance;
  __container_component_lifecycle(instance, "created");
  return instance;
}
globalThis.__container_create_component_instance = function(definitionIndex) {
  const definition = globalThis.__container_components[Number(definitionIndex)];
  if (!definition || !definition.__container_is_component_definition) throw new Error("component definition not found");
  const instance = __container_clone_component_instance(definition);
  return { index: instance.__container_component_index, snapshot: __container_component_snapshot_value(instance) };
};
globalThis.getApp = function() { return globalThis.__container_app; };
globalThis.__container_set_current_pages = function(indices, metadata) {
  const values = Array.isArray(indices) ? indices : [];
  globalThis.__container_current_page_indices = values
    .map(function(index) { return Number(index); })
    .filter(function(index) { return Number.isInteger(index) && index >= 0; });
  const records = Array.isArray(metadata) ? metadata : [];
  const instances = [];
  const created = [];
  records.forEach(function(record) {
    if (!record || typeof record !== "object") return;
    const index = Number(record.index);
    const page = globalThis.__container_pages[index];
    if (!page) return;
    const instanceId = record.instanceId == null ? null : String(record.instanceId);
    let instance = instanceId && globalThis.__container_page_instances[instanceId];
    if (!instance) {
      instance = Object.create(page);
      instance.data = __container_clone(page.data || {});
      // A host may supply explicit initial data for this new page. Merge it
      // once, before onLoad, so defaults remain available to JS and rendering.
      const overrides = record.data && typeof record.data === "object" ? record.data : {};
      Object.keys(overrides).forEach(function(name) { instance.data[name] = __container_clone(overrides[name]); });
      instance.__container_page_index = index;
      instance.__container_instance_id = instanceId;
      if (instanceId) __receiver_register(instance, instanceId, null);
      instance.setData = function(patch, callback) { return __container_set_data(this, patch, callback); };
      __container_event_channels.install(instance);
      if (instanceId) {
        globalThis.__container_page_instances[instanceId] = instance;
        created.push({ instanceId: Number(instanceId), data: __container_clone(instance.data) });
      }
    }
    instances.push(instanceId ? instance : page);
    if (typeof record.route === "string") instance.route = record.route;
    if (record.options && typeof record.options === "object") instance.options = __container_clone(record.options);
    if (typeof record.route === "string") page.route = record.route;
    if (record.options && typeof record.options === "object") page.options = __container_clone(record.options);
  });
  // Keep the actual stack independently of application-writable aliases.
  // The trusted navigation mirror has its own private publication path.
  __receiver_current_pages = __host_copy_page_array(instances);
  globalThis.__container_current_page_instances = instances;
  return { created: created };
};
globalThis.getCurrentPages = function() {
  if (__container_capability("getCurrentPages") === "unsupported") throw __container_error("getCurrentPages", "unsupported");
  if (__host_current_pages !== null) return __host_copy_page_array(__host_current_pages);
  if (globalThis.__container_current_page_instances.length) return globalThis.__container_current_page_instances.slice();
  return globalThis.__container_current_page_indices
    .map(function(index) { return globalThis.__container_pages[index]; })
    .filter(function(page) { return !!page; });
};
// RequestTask/UploadTask/DownloadTask share the asynchronous provider
// boundary while retaining the task methods exposed by WeChat.  The promise
// returned by __container_api_call is augmented in-place, so existing
// callback/promise consumers keep one bridge request and task consumers can
// abort or observe response headers without a second per-event call.
function __container_network_task(name, options) {
  const source = __container_options(options);
  const state = { aborted: false, settled: false, completed: false, headers: [] };
  const token = source.cancelToken || (name + "-" + (__container_api_id + 1));
  const callback = {
    success: typeof source.success === "function" ? source.success : null,
    fail: typeof source.fail === "function" ? source.fail : null,
    complete: typeof source.complete === "function" ? source.complete : null
  };
  const forwarded = {};
  Object.keys(source).forEach(function(key) { forwarded[key] = source[key]; });
  forwarded.cancelToken = token;
  if (name === "wx.request" && typeof ArrayBuffer !== "undefined" &&
      (forwarded.data instanceof ArrayBuffer || (ArrayBuffer.isView && ArrayBuffer.isView(forwarded.data)))) {
    forwarded.data = __container_sync_bytes(forwarded.data);
    forwarded.dataEncoding = "bytes";
  }
  forwarded.success = function(result) {
    if (state.aborted || state.settled) return;
    state.settled = true;
    const header = result && result.header ? { header: __container_clone(result.header) } : { header: {} };
    state.headers.slice().forEach(function(listener) {
      try { listener(header); } catch (error) { __container_report_error(error); }
    });
    if (callback.success) {
      try { callback.success(result); } catch (error) { __container_report_error(error); }
    }
  };
  forwarded.fail = function(error) {
    if (state.aborted || state.settled) return;
    state.settled = true;
    if (callback.fail) {
      try { callback.fail(error); } catch (callbackError) { __container_report_error(callbackError); }
    }
  };
  forwarded.complete = function(result) {
    if (state.aborted || state.completed) return;
    state.completed = true;
    if (callback.complete) {
      try { callback.complete(result); } catch (error) { __container_report_error(error); }
    }
  };
  let task;
  function attach(base) {
    task = base;
    task.abort = function() {
      if (state.aborted || state.completed) return;
      state.aborted = true;
      state.settled = true;
      const error = { errMsg: name + ":fail abort", code: "ERR_CANCELLED", api: name };
      __container_errors.push(error);
      __container_events.push({ type: "api.cancel", name: name, cancelToken: token });
      Promise.resolve().then(function() {
        try { if (callback.fail) callback.fail(error); } catch (failure) { __container_report_error(failure); }
        try { if (!state.completed && callback.complete) callback.complete(error); } catch (completion) { __container_report_error(completion); }
        state.completed = true;
      });
    };
    task.onHeadersReceived = function(listener) {
      if (typeof listener === "function" && state.headers.indexOf(listener) < 0) state.headers.push(listener);
      return task;
    };
    task.offHeadersReceived = function(listener) {
      if (typeof listener !== "function") state.headers.splice(0, state.headers.length);
      else {
        const index = state.headers.indexOf(listener);
        if (index >= 0) state.headers.splice(index, 1);
      }
      return task;
    };
    return task;
  }
  if (__container_capability(name) === "unsupported") {
    const error = __container_error(name, "unsupported");
    state.settled = true;
    state.completed = true;
    return attach(__container_async_result(source, null, error));
  }
  return attach(__container_api_call(name, forwarded));
}
const __container_native_worker_create = globalThis.__container_native_worker_create;
delete globalThis.__container_native_worker_create;
function __container_create_worker(scriptPath) {
  if (typeof __container_native_worker_create !== "function") {
    throw __container_error("wx.createWorker", "unsupported");
  }
  if (typeof scriptPath !== "string" || !scriptPath) {
    throw new TypeError("wx.createWorker scriptPath must be a non-empty string");
  }
  let messageListener = null;
  let errorListener = null;
  let terminated = false;
  const nativeHandle = __container_native_worker_create(scriptPath, function(kind, payload) {
    if (terminated) return;
    if (kind === "message" && typeof messageListener === "function") {
      messageListener(payload);
    } else if (kind === "error") {
      if (typeof errorListener === "function") errorListener({ message: String(payload) });
      else __container_report_error(new Error(String(payload)));
    }
  });
  return {
    postMessage: function(message) {
      if (terminated) throw new Error("worker is terminated");
      nativeHandle.post(message);
    },
    onMessage: function(listener) {
      messageListener = typeof listener === "function" ? listener : null;
    },
    onError: function(listener) {
      errorListener = typeof listener === "function" ? listener : null;
    },
    terminate: function() {
      if (terminated) return;
      terminated = true;
      messageListener = null;
      errorListener = null;
      nativeHandle.terminate();
    },
  };
}
globalThis.wx = {
  canIUse: function(name) { return __container_capability(String(name)) !== "unsupported"; },
  createWorker: __container_create_worker,
  createSelectorQuery: __container_selector_query,
  createIntersectionObserver: __container_intersection_observer,
  createMediaQueryObserver: __container_media_query_observer,
  createCanvasContext: __container_canvas_context,
  createInnerAudioContext: __container_create_inner_audio_context,
  createVideoContext: __container_create_video_context,
  createAudioContext: __container_create_audio_context,
  createCameraContext: __container_create_camera_context,
  connectSocket: __container_connect_socket,
  request: function(options) { return __container_network_task("wx.request", options); },
  uploadFile: function(options) { return __container_network_task("wx.uploadFile", options); },
  downloadFile: function(options) { return __container_network_task("wx.downloadFile", options); },
  createOffscreenCanvas: __container_create_offscreen_canvas,
  createAnimation: __container_create_animation,
  getSystemInfoSync: function() { return __container_sync_api("wx.getSystemInfoSync"); },
  getAppBaseInfo: function() { return __container_sync_api("wx.getAppBaseInfo"); },
  getDeviceInfo: function() { return __container_sync_api("wx.getDeviceInfo"); },
  getWindowInfo: function() { return __container_sync_api("wx.getWindowInfo"); },
  getSystemSetting: function() { return __container_sync_api("wx.getSystemSetting"); },
  getMenuButtonBoundingClientRect: function() { return __container_sync_api("wx.getMenuButtonBoundingClientRect"); },
  getAccountInfoSync: function() { return __container_sync_api("wx.getAccountInfoSync"); },
  arrayBufferToBase64: __container_array_buffer_to_base64,
  base64ToArrayBuffer: __container_base64_to_array_buffer,
  getExtConfigSync: function() { return __container_sync_api("wx.getExtConfigSync"); },
  getAppAuthorizeSetting: function() { return __container_sync_api("wx.getAppAuthorizeSetting"); },
  getLaunchOptionsSync: function() { return __container_sync_api("wx.getLaunchOptionsSync"); },
  getEnterOptionsSync: function() { return __container_sync_api("wx.getEnterOptionsSync"); },
  getBatteryInfoSync: function() { return __container_sync_api("wx.getBatteryInfoSync"); },
  getFileSystemManager: function() {
    const manager = {};
    ["readFile", "writeFile", "access", "unlink", "readdir", "removeSavedFile", "saveFile"].forEach(function(method) {
      manager[method] = function(options) {
        const name = method === "removeSavedFile" || method === "saveFile" ? "wx." + method : "wx.fs." + method;
        const capability = __container_capability(name);
        if (capability === "unsupported") {
          const error = __container_error(name, "unsupported");
          const callback = __container_options(options);
          Promise.resolve().then(function() {
            if (typeof callback.fail === "function") callback.fail(error);
            if (typeof callback.complete === "function") callback.complete(error);
          });
          return Promise.reject(error);
        }
        return __container_api_call(name, options);
      };
    });
    manager.readFileSync = function(filePath, encoding) {
      if (filePath && typeof filePath === "object") return __container_sync_file("wx.fs.readFileSync", filePath);
      return __container_sync_file("wx.fs.readFileSync", filePath, undefined, encoding);
    };
    manager.writeFileSync = function(filePath, data, encoding) {
      if (filePath && typeof filePath === "object") return __container_sync_file("wx.fs.writeFileSync", filePath);
      return __container_sync_file("wx.fs.writeFileSync", filePath, data, encoding);
    };
    manager.accessSync = function(filePath) {
      if (filePath && typeof filePath === "object") return __container_sync_file("wx.fs.accessSync", filePath);
      return __container_sync_file("wx.fs.accessSync", filePath);
    };
    manager.unlinkSync = function(filePath) {
      if (filePath && typeof filePath === "object") return __container_sync_file("wx.fs.unlinkSync", filePath);
      return __container_sync_file("wx.fs.unlinkSync", filePath);
    };
    manager.readdirSync = function(dirPath) {
      if (dirPath && typeof dirPath === "object") return __container_sync_file("wx.fs.readdirSync", dirPath);
      return __container_sync_file("wx.fs.readdirSync", { dirPath: dirPath });
    };
    return manager;
  },
  navigateTo: function(options) { return __container_navigation("wx.navigateTo", options); },
  redirectTo: function(options) { return __container_navigation("wx.redirectTo", options); },
  navigateBack: function(options) { return __container_navigation("wx.navigateBack", options); },
  reLaunch: function(options) { return __container_navigation("wx.reLaunch", options); },
  switchTab: function(options) { return __container_navigation("wx.switchTab", options); },
  preloadPage: function(options) { return __container_navigation("wx.preloadPage", options); },
  setNavigationBarTitle: function(options) { return __container_navigation("wx.setNavigationBarTitle", options); },
  onAppShow: function(callback) { return __container_add_app_listener("show", callback); },
  offAppShow: function(callback) { return __container_remove_app_listener("show", callback); },
  onAppHide: function(callback) { return __container_add_app_listener("hide", callback); },
  offAppHide: function(callback) { return __container_remove_app_listener("hide", callback); },
  // The shared private hub installs wx.onError/wx.offError after facade setup.
  onPageNotFound: function(callback) { return __container_page_not_found.add(callback); },
  offPageNotFound: function(callback) { return __container_page_not_found.remove(callback); },
  onNetworkStatusChange: function(callback) { return __container_add_network_status_listener(callback); },
  offNetworkStatusChange: function(callback) { return __container_remove_network_status_listener(callback); },
  onLocationChange: function(callback) { return __container_add_location_change_listener(callback); },
  offLocationChange: function(callback) { return __container_remove_location_change_listener(callback); },
  setTimeout: globalThis.setTimeout,
  setInterval: globalThis.setInterval,
  clearTimeout: globalThis.clearTimeout,
  clearInterval: globalThis.clearInterval,
  shareAppMessage: function(options) { return __container_share("wx.shareAppMessage", options); },
  shareTimeline: function(options) { return __container_share("wx.shareTimeline", options); }
};
[
  "saveFile", "removeSavedFile", "getFileInfo", "getSavedFileInfo", "getSavedFileList", "getSystemInfo", "getSystemInfoAsync", "getBatteryInfo", "getScreenBrightness", "setScreenBrightness", "getExtConfig", "getNetworkType", "setClipboardData", "getClipboardData",
  "showToast", "hideToast", "showLoading", "hideLoading", "showModal", "showActionSheet", "showShareMenu", "hideShareMenu", "hideHomeButton", "pageScrollTo", "setNavigationBarColor",
  "setKeepScreenOn", "vibrateShort", "vibrateLong", "chooseMedia", "chooseImage", "getLocation", "chooseLocation", "openLocation", "startLocationUpdate", "stopLocationUpdate", "scanCode",
  "login", "checkSession", "getUserProfile", "getUserInfo", "authorize", "openSetting", "getSetting", "redirectToMiniProgram"
].forEach(function(name) {
  wx[name] = function(options) {
    const capability = __container_capability("wx." + name);
    if (capability === "unsupported") {
      const error = __container_error("wx." + name, "unsupported");
      return __container_async_result(__container_options(options), null, error);
    }
    return __container_api_call("wx." + name, options);
  };
});
function __container_add_app_listener(name, callback) {
  if (typeof callback !== "function") throw new TypeError("callback must be a function");
  const list = globalThis.__container_app_listeners[name];
  if (list && list.indexOf(callback) < 0) list.push(callback);
}
function __container_remove_app_listener(name, callback) {
  const list = globalThis.__container_app_listeners[name] || [];
  if (typeof callback !== "function") { list.splice(0, list.length); return; }
  const index = list.indexOf(callback);
  if (index >= 0) list.splice(index, 1);
}
function __container_dispatch_app_listeners(name, args) {
  if (name === "pageNotFound") return __container_page_not_found.dispatch(args);
  const list = (globalThis.__container_app_listeners[name] || []).slice();
  const values = [];
  list.forEach(function(callback) {
    try { values.push(__container_clone(callback.apply(globalThis, args || []))); }
    catch (error) { __container_report_error(error); }
  });
  if (list.length) __container_events.push({ type: "app.listener", name: name, count: list.length });
  return values;
}
function __container_add_network_status_listener(callback) {
  if (typeof callback !== "function") throw new TypeError("callback must be a function");
  const list = globalThis.__container_network_status_listeners;
  if (list.indexOf(callback) < 0) list.push(callback);
}
function __container_remove_network_status_listener(callback) {
  const list = globalThis.__container_network_status_listeners || [];
  if (typeof callback !== "function") { list.splice(0, list.length); return; }
  const index = list.indexOf(callback);
  if (index >= 0) list.splice(index, 1);
}
globalThis.__container_dispatch_network_status = function(status) {
  const value = __container_clone(status || {});
  const list = (globalThis.__container_network_status_listeners || []).slice();
  const results = [];
  list.forEach(function(callback) {
    try { results.push(__container_clone(callback(value))); }
    catch (error) { __container_report_error(error); }
  });
  __container_events.push({ type: "network.status.change", status: value, count: list.length });
  return results;
};
function __container_add_location_change_listener(callback) {
  if (typeof callback !== "function") throw new TypeError("callback must be a function");
  const list = globalThis.__container_location_change_listeners;
  if (list.indexOf(callback) < 0) list.push(callback);
}
function __container_remove_location_change_listener(callback) {
  const list = globalThis.__container_location_change_listeners || [];
  if (typeof callback !== "function") { list.splice(0, list.length); return; }
  const index = list.indexOf(callback);
  if (index >= 0) list.splice(index, 1);
}
globalThis.__container_dispatch_location_change = function(location) {
  const value = __container_clone(location || {});
  const list = (globalThis.__container_location_change_listeners || []).slice();
  const results = [];
  list.forEach(function(callback) {
    try { results.push(__container_clone(callback(value))); }
    catch (error) { __container_report_error(error); }
  });
  __container_events.push({ type: "location.change", location: value, count: list.length });
  return results;
};
globalThis.__container_invoke_app = function(name, args) {
  const hook = globalThis.__container_app && globalThis.__container_app[name];
  if (typeof hook === "function") __container_log_manager.trace("lifecycle", "App." + name, args);
  const result = typeof hook === "function" ? hook.apply(globalThis.__container_app, args || []) : null;
  if (name === "onShow") __container_dispatch_app_listeners("show", args);
  if (name === "onHide") __container_dispatch_app_listeners("hide", args);
  return result;
};
globalThis.__container_invoke_page = function(index, name, args) {
  const page = __host_copy_page_array(__host_current_pages === null ? globalThis.__container_current_page_instances : __host_current_pages).reverse().find(function(candidate) {
    return candidate && candidate.__container_page_index === Number(index);
  }) || globalThis.__container_pages[index];
  if (name === "onUnload") __receiver_retire(page);
  try {
    const hook = page && page[name];
    if (typeof hook === "function") __container_log_manager.trace("lifecycle", "Page." + name, args);
    return typeof hook === "function" ? __container_turn_scheduler.invokeOwned(page, hook, args) : null;
  } catch (error) {
    if (name !== "onUnload") throw error;
    return __container_lifecycle_notifications.pageUnloadError(error);
  } finally { if (name === "onUnload") {
    try { __container_release_observers(page, __container_observer_identity(page)); }
    finally { __container_event_channels.retire(page); }
  } }
};
globalThis.__container_invoke_page_instance = function(instanceId, index, name, args) {
  const page = __container_lifecycle_notifications.pageForHook(instanceId, index);
  if (name === "onUnload") __receiver_retire(page);
  try {
    const hook = page && page[name];
    if (typeof hook === "function") __container_log_manager.trace("lifecycle", "Page." + name, args);
    return typeof hook === "function" ? __container_turn_scheduler.invokeOwned(page, hook, args) : null;
  } catch (error) {
    if (name !== "onUnload") throw error;
    return __container_lifecycle_notifications.pageUnloadError(error);
  } finally { if (name === "onUnload") {
    try { __container_release_observers(page, __container_observer_identity(page)); }
    finally { __container_event_channels.retire(page); }
  } }
};
globalThis.__container_invoke_page_event = function(index, event, rethrowHandlerError) {
  const page = __host_copy_page_array(__host_current_pages === null ? globalThis.__container_current_page_instances : __host_current_pages).reverse().find(function(candidate) {
    return candidate && candidate.__container_page_index === Number(index);
  }) || globalThis.__container_pages[index];
  return __container_dispatch_owned_event(page, event, false, rethrowHandlerError);
};
function __container_component_snapshot_value(component) {
  const value = __host_create(null);
  // Capture before any data clone/toJSON/getter. A later mutation, including
  // a call-return microtask, cannot be claimed by this snapshot's receipt.
  const inputIdentity = __receiver_component_input(component);
  const instanceToken = inputIdentity && inputIdentity.instanceToken;
  const mutationRevision = inputIdentity && inputIdentity.mutationRevision;
  value.inputIdentity = inputIdentity ? {__proto__:null,instanceToken:instanceToken,mutationRevision:mutationRevision} : null;
  value.data = __container_clone(component.data || {});
  value.properties = __container_clone(component.properties || {});
  value.created = !!component.__container_created_lifecycle;
  value.attached = !!component.__container_attached_lifecycle;
  value.ready = !!component.__container_ready_lifecycle;
  value.detached = !!component.__container_detached_lifecycle;
  value.mounted = !!component.__container_attached_lifecycle && !component.__container_detached_lifecycle;
  value.lifecycle = (component.__container_lifecycle || []).slice();
  value.observed = __container_clone(component.observed);
  return __receiver_record_component_snapshot(component, value, instanceToken, mutationRevision, inputIdentity && inputIdentity.writeSnapshot);
}
function __container_component_scope(value, nullable) {
  return nullable && value == null || typeof value === "string" && value.trim().length > 0;
}
globalThis.__container_reconcile_components = function(batch) {
  if (!batch || batch.version !== 1 || ["prepare", "attach", "ready", "dispose", "publish"].indexOf(batch.phase) < 0
      || !(typeof batch.pageId === "string" && batch.pageId.trim() || Number.isSafeInteger(batch.pageId) && batch.pageId >= 0)
      || !Array.isArray(batch.instances) || !Array.isArray(batch.remove || [])
      || batch.selectionNodes !== undefined && !Array.isArray(batch.selectionNodes)) {
    throw __container_component_protocol_error("invalid managed component batch");
  }
  const removals = batch.remove || [];
  if (removals.some(function(scopeId) { return !__container_component_scope(scopeId, false); })) {
    throw __container_component_protocol_error("invalid component removal scope");
  }
  const seen = Object.create(null);
  const selectionOrders = Object.create(null);
  const records = batch.instances.map(function(record) {
    if (!record || typeof record !== "object" || !__container_component_scope(record.scopeId, false) || seen[record.scopeId]) {
      throw __container_component_protocol_error("component scopes must be unique nonempty strings");
    }
    seen[record.scopeId] = true;
    if (batch.phase === "dispose") return { scopeId: record.scopeId };
    if (typeof record.moduleId !== "string" || !record.moduleId.trim()
        || !__container_component_scope(record.parentScopeId, true) || !__container_component_scope(record.ownerScopeId, true)
        || !record.properties || typeof record.properties !== "object" || Array.isArray(record.properties)) {
      throw __container_component_protocol_error("invalid managed component instance record");
    }
    const definitions = __container_component_module_definitions[record.moduleId];
    if (!__container_managed_component_modules[record.moduleId] || !Array.isArray(definitions) || definitions.length !== 1) {
      throw __container_component_protocol_error("component module must resolve exactly one definition: " + record.moduleId, "ERR_MODULE_LOAD");
    }
    const definition = __container_components[definitions[0]];
    if (!definition || !definition.__container_is_component_definition) {
      throw __container_component_protocol_error("component definition is unavailable: " + record.moduleId, "ERR_MODULE_LOAD");
    }
    const incoming = Object.create(null);
    const descriptors = definition.__container_property_descriptors || {};
    Object.keys(record.properties).forEach(function(name) {
      const normalized = Object.prototype.hasOwnProperty.call(descriptors, name) ? name
        : name.replace(/-([a-z])/g, function(_, character) { return character.toUpperCase(); });
      if (!Object.prototype.hasOwnProperty.call(descriptors, normalized)) return;
      if (!__container_path_parts(normalized)) throw __container_component_protocol_error("invalid component property name: " + name);
      if (Object.prototype.hasOwnProperty.call(incoming, normalized)) throw __container_component_protocol_error("duplicate component property binding: " + normalized);
      incoming[normalized] = __container_clone(record.properties[name]);
    });
    const existing = __container_component_scopes[record.scopeId];
    if (existing && removals.indexOf(record.scopeId) < 0
        && (existing.__container_module_id !== record.moduleId || String(existing.__container_page_id) !== String(batch.pageId))) {
      throw __container_component_protocol_error("component scope cannot change its module or page");
    }
    if (batch.phase !== "prepare" && (!existing || removals.indexOf(record.scopeId) >= 0)) {
      throw __container_component_protocol_error("component scope is unavailable: " + record.scopeId);
    }
    if (record.parentScopeId === record.scopeId || record.ownerScopeId === record.scopeId) {
      throw __container_component_protocol_error("component cannot be its own parent or owner");
    }
    const selection = __container_component_selection_metadata(record.selection);
    if (selection) {
      if (selectionOrders[selection.order]) throw __container_component_selection_error("component selection order must be unique");
      selectionOrders[selection.order] = true;
    }
    return { record: record, definition: definition, incoming: incoming, selection: selection };
  });
  if (batch.phase === "dispose") {
    const scopes = records.map(function(record) { return record.scopeId; }).concat(removals);
    return { instances: __container_dispose_component_scopes(scopes, batch.pageId),
      acknowledgedScopeIds: Array.from(new Set(scopes)) };
  }
  // Validate every mapping and property path before creating occurrences or
  // running any user hook. Child records may reference a parent in this batch.
  records.forEach(function(entry) {
    [entry.record.parentScopeId, entry.record.ownerScopeId].forEach(function(scopeId) {
      if (scopeId == null) return;
      const existing = __container_component_scopes[scopeId];
      if (!seen[scopeId] && (!existing || removals.indexOf(scopeId) >= 0 || String(existing.__container_page_id) !== String(batch.pageId))) {
        throw __container_component_protocol_error("component parent or owner scope is unavailable: " + scopeId);
      }
    });
  });
  __container_validate_component_relation_records(records, batch.pageId);
  let selectionNodes;
  if (batch.phase === "prepare" || batch.phase === "publish") {
    const selectionScopes = Object.create(null);
    const selectionOrders = Object.create(null);
    const recordsByScope = Object.create(null);
    records.forEach(function(entry) { recordsByScope[entry.record.scopeId] = entry; });
    if (batch.phase === "publish" && removals.length) throw __container_component_selection_error("selection publication cannot remove instances");
    const sourceNodes = batch.selectionNodes === undefined ? records.filter(function(entry) { return !!entry.selection; }).map(function(entry) {
      return { ownerScopeId: entry.record.ownerScopeId == null ? null : entry.record.ownerScopeId,
        componentScopeId: entry.record.scopeId, selection: entry.selection };
    }) : batch.selectionNodes;
    selectionNodes = sourceNodes.map(function(node) {
      if (!node || typeof node !== "object" || Array.isArray(node)
          || !__container_component_scope(node.ownerScopeId, true) || !__container_component_scope(node.componentScopeId, true)) {
        throw __container_component_selection_error("invalid component selection tree node");
      }
      const selection = __container_component_selection_metadata(node.selection);
      if (!selection || selectionOrders[selection.order]) throw __container_component_selection_error("selection tree orders must be unique");
      selectionOrders[selection.order] = true;
      const ownerScope = node.ownerScopeId == null ? null : node.ownerScopeId;
      const componentScope = node.componentScopeId == null ? null : node.componentScopeId;
      if (ownerScope !== null && !seen[ownerScope]) throw __container_component_selection_error("selection owner is outside the page frontier");
      if (componentScope !== null) {
        const entry = recordsByScope[componentScope];
        if (!entry || selectionScopes[componentScope] || ownerScope !== (entry.record.ownerScopeId == null ? null : entry.record.ownerScopeId)
            || JSON.stringify(entry.selection) !== JSON.stringify(selection)) {
          throw __container_component_selection_error("selection component must map exactly to one matching instance record");
        }
        selectionScopes[componentScope] = true;
      }
      return { ownerScopeId: ownerScope, componentScopeId: componentScope, selection: selection };
    });
    records.forEach(function(entry) {
      if (entry.selection && !selectionScopes[entry.record.scopeId]) throw __container_component_selection_error("component host is missing from selection tree");
    });
    selectionNodes.sort(function(left, right) { return left.selection.order - right.selection.order; });
  }
  const eventGraph = batch.phase === "prepare" || batch.phase === "publish"
    ? __container_prepare_component_event_batch(batch, records.map(function(entry) { return entry.record; })) : undefined;
  if (batch.phase === "prepare") __container_dispose_component_scopes(removals, batch.pageId);
  __container_publish_component_event_batch(batch, eventGraph);
  records.forEach(function(entry) {
    const record = entry.record;
    let instance = __container_component_scopes[record.scopeId];
    if (batch.phase === "prepare" || batch.phase === "publish") {
      if (!instance) {
        instance = __container_clone_component_instance(entry.definition, {
          scopeId: record.scopeId, moduleId: record.moduleId, pageId: batch.pageId,
          parentScopeId: record.parentScopeId, ownerScopeId: record.ownerScopeId
        });
        __container_component_scopes[record.scopeId] = instance;
      }
      instance.__container_parent_scope_id = record.parentScopeId == null ? null : record.parentScopeId;
      instance.__container_owner_scope_id = record.ownerScopeId == null ? null : record.ownerScopeId;
      instance.__container_selection = entry.selection;
      if (entry.selection) instance.id = entry.selection.id;
    }
    if (batch.phase === "prepare") {
      // Parent bindings and component-local data have different ownership.
      // Re-rendering the same binding must not overwrite a component setData.
      const previous = instance.__container_bound_properties || Object.create(null);
      const incoming = entry.incoming;
      const patch = Object.create(null);
      Object.keys(previous).forEach(function(name) {
        if (!Object.prototype.hasOwnProperty.call(incoming, name)) {
          patch[name] = __container_clone(entry.definition.__container_definition_properties[name]);
        }
      });
      Object.keys(incoming).forEach(function(name) {
        if (!Object.prototype.hasOwnProperty.call(previous, name) || !__container_component_equal(previous[name], incoming[name])) {
          patch[name] = __container_clone(incoming[name]);
        }
      });
      instance.__container_bound_properties = incoming;
      __container_component_apply_patch(instance, patch, "property.update");
    } else if (batch.phase !== "publish") {
      __container_component_lifecycle(instance, batch.phase === "attach" ? "attached" : "ready", []);
    }
  });
  if (batch.phase === "prepare" || batch.phase === "publish") {
    // Preserve per-occurrence created/property observer order. Node selection
    // is published only once the frontier is complete, before attached hooks.
    if (selectionNodes.length) __container_component_selection_pages[String(batch.pageId)] = selectionNodes;
    else delete __container_component_selection_pages[String(batch.pageId)];
  }
  return { instances: records.map(function(entry) {
    const instance = __container_component_scopes[entry.record.scopeId];
    return { scopeId: entry.record.scopeId, index: instance.__container_component_index, snapshot: __container_component_snapshot_value(instance) };
  }) };
};
globalThis.__container_invoke_component_page_lifetimes = function(batch) {
  if (!batch || batch.version !== 1 || ["show", "hide", "resize"].indexOf(batch.name) < 0
      || !(typeof batch.pageId === "string" && batch.pageId.trim() || Number.isSafeInteger(batch.pageId) && batch.pageId >= 0)
      || !Array.isArray(batch.args) || !Array.isArray(batch.scopeIds)) {
    throw __container_component_protocol_error("invalid component page lifetime batch");
  }
  const seen = Object.create(null);
  const instances = batch.scopeIds.map(function(scopeId) {
    if (!__container_component_scope(scopeId, false) || seen[scopeId]) {
      throw __container_component_protocol_error("component page lifetime scopes must be unique nonempty strings");
    }
    seen[scopeId] = true;
    const instance = __container_component_scopes[scopeId];
    if (instance && String(instance.__container_page_id) !== String(batch.pageId)) {
      throw __container_component_protocol_error("component page lifetime scope belongs to another page");
    }
    return instance;
  });
  // Validate the whole batch before invoking user code. Disposed scopes and
  // occurrences that have not attached cannot receive page notifications.
  const result = [];
  instances.forEach(function(instance) {
    if (!instance || instance.__container_disposed || !instance.__container_attached_lifecycle
        || instance.__container_detached_lifecycle) return;
    let invoke = true;
    if (batch.name === "show") {
      invoke = instance.__container_page_visible !== true;
      instance.__container_page_visible = true;
    } else if (batch.name === "hide") {
      invoke = instance.__container_page_visible === true;
      instance.__container_page_visible = false;
    }
    // Consume the transition before the callback, including throws/re-entry.
    // Ordinary methods named show/hide/resize are never lifecycle handlers.
    const hook = instance.pageLifetimes && instance.pageLifetimes[batch.name];
    if (invoke && typeof hook === "function") {
      try { hook.apply(instance, batch.args); }
      catch (error) { __container_report_error(error); }
    }
    result.push({ scopeId: instance.__container_scope_id, index: instance.__container_component_index,
      snapshot: __container_component_snapshot_value(instance) });
  });
  return { instances: result };
};
globalThis.__container_invoke_component = function(index, name, args) {
  const component = globalThis.__container_components[index];
  if (!component) return null;
  if (["created", "attached", "ready", "moved", "detached", "error"].indexOf(name) >= 0) {
    return __container_component_lifecycle(component, name, args || []);
  }
  const hook = component[name] || (component.methods && component.methods[name]);
  const pageHook = component.pageLifetimes && component.pageLifetimes[name];
  const selected = typeof hook === "function" ? hook : pageHook;
  return typeof selected === "function" ? __container_turn_scheduler.invokeOwned(component, selected, args) : null;
};
globalThis.__container_mount_component = function(index, properties) {
  const component = globalThis.__container_components[Number(index)];
  if (!component) throw new Error("component instance not found");
  const changes = __container_component_apply_patch(component, properties || {}, "mount");
  __container_component_lifecycle(component, "attached", []);
  __container_component_lifecycle(component, "ready", []);
  return { index: component.__container_component_index, changes: changes, snapshot: __container_component_snapshot_value(component) };
};
globalThis.__container_update_component = function(index, properties) {
  const component = globalThis.__container_components[Number(index)];
  if (!component) throw new Error("component instance not found");
  const changes = __container_component_apply_patch(component, properties || {}, "property.update");
  return { index: component.__container_component_index, changes: changes, snapshot: __container_component_snapshot_value(component) };
};
globalThis.__container_unmount_component = function(index) {
  const component = globalThis.__container_components[Number(index)];
  if (!component) throw new Error("component instance not found");
  const result = __container_component_lifecycle(component, "detached", []);
  return { index: component.__container_component_index, detached: result, snapshot: __container_component_snapshot_value(component) };
};
globalThis.__container_move_component = function(index) {
  const component = globalThis.__container_components[Number(index)];
  if (!component) throw new Error("component instance not found");
  const moved = __container_component_lifecycle(component, "moved", []);
  return { index: component.__container_component_index, moved: moved, snapshot: __container_component_snapshot_value(component) };
};
globalThis.__container_component_snapshot = function(index) {
  const component = globalThis.__container_components[Number(index)];
  return component ? __container_component_snapshot_value(component) : null;
};
globalThis.__container_registration_snapshot = function() {
  return { app: !!globalThis.__container_app,
    pages: globalThis.__container_pages.length,
    components: globalThis.__container_components.length };
};
globalThis.__container_capability_snapshot = function() { return __container_capabilities; };