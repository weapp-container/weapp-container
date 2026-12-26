// Private to the shared AppService bootstrap. Neither browser ingress nor the
// route transaction is exposed as an application-writable global function.
let __preview_events = null;
function __preview_events_dispose(entry) {
  if (__preview_events) __preview_events.dispose(entry);
}
function __preview_events_policy(capabilities) {
  if (__preview_events) __preview_events.policy(capabilities);
}
function __preview_events_navigation(phase, entry) {
  if (__preview_events) __preview_events.navigation(phase, entry);
}
function __preview_events_route_done() {
  if (__preview_events) __preview_events.routeDone();
}
function __preview_events_batch(batch) {
  return function(moduleId, name, args) {
    const events = __preview_events;
    if (!events || moduleId != null || name !== '__container_invoke_page_instance' || args[2] !== 'onLoad') {
      return batch(moduleId, name, args);
    }
    const load = events.beforeLoad(args[0]);
    const result = batch(moduleId, name, args);
    if (load) events.afterLoad(load);
    return result;
  };
}

function __preview_events_install(fixtures) {
  if (__preview_events) throw new Error('preview events already installed');
  const scheduler = __container_turn_scheduler, capability = __container_capability;
  const apply = Reflect.apply, root = globalThis, own = __receiver_value;
  const get = Function.prototype.call.bind(Map.prototype.get);
  const set = Function.prototype.call.bind(Map.prototype.set);
  const remove = Function.prototype.call.bind(Map.prototype.delete);
  const clear = Function.prototype.call.bind(Map.prototype.clear);
  const each = Function.prototype.call.bind(Map.prototype.forEach);
  const size = Function.prototype.call.bind(__host_get_own(Map.prototype, 'size').get);
  const Invalid = TypeError, Limit = RangeError, Failure = Error;
  const states = __host_create(null), groups = [];
  let retired = false, route = null, pendingDone = null;
  let routeNotification = enabled(capability('wx.onAppRoute'));

  function enabled(value) { return value === 'partial' || value === 'full'; }
  function require(api, allowed) {
    if (!allowed) throw { api, code: 'ERR_UNSUPPORTED_CAPABILITY', errMsg: api + ':fail unsupported' };
  }
  function policy(capabilities) {
    // Only a retained host installation may change admission. The diagnostic
    // capability map is mutable after publication and is not an authority.
    routeNotification = enabled(own(capabilities, 'wx.onAppRoute'));
    for (let i = 0; i < groups.length; i++) {
      const state = groups[i];
      state.off = enabled(own(capabilities, state.offName));
      state.on = state.off && enabled(own(capabilities, state.onName));
      if (!state.on) {
        clear(state.listeners);
        if (state.onName === 'wx.onAppRouteDone') pendingDone = null;
      }
    }
  }
  function dispose(entry) {
    if (entry === undefined) { retired = true; route = pendingDone = null; }
    for (let i = 0; i < groups.length; i++) {
      const state = groups[i];
      if (!size(state.listeners)) continue;
      if (retired) clear(state.listeners);
      else each(state.listeners, function(record) {
        const owner = record.owner;
        if (owner === entry || owner && entry.scopeId === null && owner.pageToken === entry.token) remove(state.listeners, record.callback);
      });
    }
  }
  function pair(event, source) {
    const onName = 'wx.on' + event, offName = 'wx.off' + event;
    if (own(fixtures, onName) || own(fixtures, offName)) return;
    const off = enabled(capability(offName)), on = off && enabled(capability(onName));
    // Only a confirmed presenter can advertise optional Web interfaces. Install
    // the dormant methods before app.js, but never admit a listener in advance.
    if (!on && source !== 'optional') return;
    const state = { onName, offName, on, off, browser: source !== 'page', listeners: new Map() };
    groups.push(state);
    states[onName] = state;
    wx['on' + event] = function(callback) {
      require(onName, state.on);
      if (typeof callback !== 'function') throw new Invalid('listener must be a function');
      const owner = scheduler.captureOwner();
      if (retired || owner && owner.retired) throw new Failure('preview event owner retired');
      if (get(state.listeners, callback)) return;
      if (size(state.listeners) >= 256) throw new Limit('too many preview event listeners');
      set(state.listeners, callback, { callback, owner });
    };
    wx['off' + event] = function(callback) {
      require(offName, state.off);
      if (callback === undefined) { clear(state.listeners); return; }
      if (typeof callback !== 'function') throw new Invalid('listener must be a function');
      remove(state.listeners, callback);
    };
  }
  function emit(api, value, page) {
    const state = states[api];
    if (retired || !state || !state.on || !size(state.listeners)) return;
    const snapshot = __host_create(null);
    let count = 0;
    each(state.listeners, function(record) { snapshot[count++] = record; });
    const pages = __host_current_pages === null ? __receiver_current_pages : __host_current_pages;
    const current = pages && pages.length && scheduler.captureReceiverOwner(pages[pages.length - 1]);
    for (let index = 0; index < count; index++) {
      const record = snapshot[index], owner = record.owner;
      // Off/re-add has a new registration identity, even for the same function.
      if (get(state.listeners, record.callback) !== record) continue;
      if (owner && (owner.retired || state.browser && (!current || owner.pageToken !== current.token))) continue;
      __container_api_callback_attempt(function() {
        const copy = __host_plain_clone(value, []);
        if (page) __host_define(copy, 'page', __page_descriptor(page));
        scheduler.withCapturedOwner(owner, function() { apply(record.callback, root, [copy]); });
      });
    }
  }
  function receive(event) {
    const api = own(event, 'api'), value = own(event, 'value');
    if (typeof api !== 'string' || !states[api] || !states[api].browser || !value || typeof value !== 'object' || __host_is_array(value)) return;
    emit(api, value);
  }

  // Route data comes from the same validated transaction as navigation timing.
  // Only an actual Page.onLoad gets the load pair; a cached tab or back action
  // may commit a route without loading another instance.
  function routeDone() {
    if (!pendingDone) return;
    const event = pendingDone;
    pendingDone = null;
    emit('wx.onAppRouteDone', event);
  }
  function navigation(phase, entry) {
    if (retired) return;
    const id = own(entry, 'routeEventId');
    if (typeof id !== 'string' || !id) return;
    if (phase === 'begin') {
      pendingDone = null;
      route = { id, entry, loaded: false, previous: route };
      return;
    }
    if (!route || route.id !== id) return;
    route = route.previous;
    if (phase !== 'finish' || !states['wx.onAppRouteDone']?.on || own(entry, 'pageId') === undefined) return;
    pendingDone = {
      routeEventId: id, path: entry.path, query: entry.query, openType: entry.openType,
      timeStamp: entry.timeStamp, webviewId: entry.webviewId,
    };
    // The native route dispatcher is skipped entirely when wx.onAppRoute is
    // denied. Otherwise its retained after hook releases this completion.
    if (!routeNotification) routeDone();
  }
  function beforeLoad(id) {
    if (retired || !route || route.loaded) return;
    const owner = own(__receiver_pages, __host_string(id));
    if (!owner || owner.retired) return;
    route.loaded = true;
    const entry = route.entry;
    const value = { routeEventId: route.id, path: entry.path, query: entry.query, openType: entry.openType };
    const framework = own(own(entry, 'page'), 'componentFramework');
    if (framework === 'exparser' || framework === 'glass-easel') __host_define(value, 'componentFramework', __page_descriptor(framework));
    const load = { route, owner, value };
    emit('wx.onBeforePageLoad', value);
    return load;
  }
  function afterLoad(load) {
    if (route === load.route && !load.owner.retired) emit('wx.onAfterPageLoad', load.value, load.owner.receiver);
  }

  for (const name of ['KeyDown', 'KeyUp', 'BatteryInfoChange', 'LocationChangeError']) pair(name, 'browser');
  for (const name of ['WindowStateChange', 'ThemeChange', 'NetworkWeakChange', 'KeyboardHeightChange',
    'AudioInterruptionBegin', 'AudioInterruptionEnd']) pair(name, 'optional');
  for (const name of ['BeforePageLoad', 'AfterPageLoad', 'AppRouteDone']) pair(name, 'page');
  __preview_events = { dispose, policy, navigation, routeDone, beforeLoad, afterLoad };
  return receive;
}
