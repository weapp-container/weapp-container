// Installed once by the trusted simulator, before app.js. Nothing here calls
// a host service: reports are explicit, local dev-console writes, and the
// background token belongs only to this AppService session.
function __preview_local_install(config) {
  const read = __receiver_value, own = __host_get_own, array = __host_is_array;
  const apply = Reflect.apply, parse = JSON.parse, finite = Number.isFinite;
  const Invalid = TypeError, Failure = Error, Limit = RangeError;
  const scheduler = __container_turn_scheduler;
  const slice = Function.prototype.call.bind(String.prototype.slice);
  const indexOf = Function.prototype.call.bind(String.prototype.indexOf);
  const levels = { __proto__: null, info: console.info, warn: console.warn, error: console.error };
  function put(target, key, value) {
    __host_define(target, key, { __proto__: null, enumerable: true, writable: true, configurable: true, value });
  }
  function record(value) { return value !== null && typeof value === 'object' && !array(value); }
  function admitted(api) {
    const grade = read(__container_capabilities, api);
    return grade === 'partial' || grade === 'full';
  }
  function failure(method, reason) {
    const message = method + ':fail ' + reason;
    const error = new Failure(message);
    put(error, 'errMsg', message);
    put(error, 'api', 'wx.' + method);
    return error;
  }
  function sync(target, prefix, key, action) {
    const api = prefix + key;
    if (!admitted(api)) return;
    put(target, key, function() {
      if (!admitted(api) || (prefix !== 'wx.' && !admitted('wx.getRealtimeLogManager'))) {
        throw __container_error(api, 'unsupported');
      }
      return apply(action, undefined, arguments);
    });
  }

  const category = read(config, 'apiCategory');
  if (category === 'default' || category === 'nativeFunctionalized' || category === 'browseOnly'
      || category === 'embedded' || category === 'chatTool') {
    sync(wx, 'wx.', 'getApiCategory', function() { return category; });
  }

  // Capture the console functions before guest replacement. Its descriptor-only
  // formatter and its existing per-batch budget apply to these calls as well.
  function identifier(value) {
    if (typeof value !== 'string' || !value.length) throw new Invalid('expected a non-empty identifier');
  }
  sync(wx, 'wx.', 'reportAnalytics', function(eventName, data) {
    identifier(eventName);
    if (!record(data)) throw new Invalid('reportAnalytics data must be an object');
    levels.info('wx.reportAnalytics', eventName, data);
  });
  sync(wx, 'wx.', 'reportEvent', function(eventId, data) {
    identifier(eventId);
    if (data === undefined) levels.info('wx.reportEvent', eventId);
    else {
      if (!record(data)) throw new Invalid('reportEvent data must be an object');
      levels.info('wx.reportEvent', eventId, data);
    }
  });
  sync(wx, 'wx.', 'reportMonitor', function(name, value) {
    identifier(name);
    if (!finite(value)) throw new Invalid('reportMonitor value must be finite');
    levels.info('wx.reportMonitor', name, value);
  });
  sync(wx, 'wx.', 'reportPerformance', function(id, value, dimensions) {
    if (!finite(id) || !finite(value)) throw new Invalid('reportPerformance id and value must be finite');
    if (dimensions === undefined) levels.info('wx.reportPerformance', id, value);
    else {
      if (typeof dimensions !== 'string' && !array(dimensions)) throw new Invalid('invalid reportPerformance dimensions');
      levels.info('wx.reportPerformance', id, value, dimensions);
    }
  });

  function logger(tag) {
    const target = __host_create(null);
    const prefix = tag ? 'object:RealtimeTagLogManager.' : 'object:RealtimeLogManager.';
    let filter = '', route = '';
    function setFilter(text, append) {
      if (typeof text !== 'string' || text.length > 1024) throw new Invalid('invalid filter message');
      const next = append && filter ? filter + ' ' + text : text;
      if (__container_utf8_size(next) > 1024) throw new Limit('filter exceeds 1 KiB');
      filter = next;
    }
    sync(target, prefix, 'setFilterMsg', function(msg) { setFilter(msg, false); });
    sync(target, prefix, 'addFilterMsg', function(msg) { setFilter(msg, true); });
    for (const level in levels) {
      sync(target, prefix, level, function() {
        if (tag) identifier(arguments[0]);
        const fields = __host_create(null);
        fields[0] = tag ? 'RealtimeTagLogManager [' + tag + ']' : 'RealtimeLogManager';
        let count = 1;
        if (route) fields[count++] = route;
        if (filter) fields[count++] = filter;
        for (let i = 0; i < arguments.length && count < 16; i++) fields[count++] = arguments[i];
        fields.length = count;
        apply(levels[level], undefined, fields);
      });
    }
    if (!tag) {
      sync(target, prefix, 'getCurrentState', __dev_console.state);
      sync(target, prefix, 'in', function(page) {
        // Keep only a route label; never retain the page, its data or query.
        const path = read(page, 'route');
        if (typeof path !== 'string' || path.length > 1024 || indexOf(path, '?') >= 0 || indexOf(path, '#') >= 0) {
          throw new Invalid('invalid page route');
        }
        route = path;
      });
      sync(target, prefix, 'tag', function(name) {
        identifier(name);
        return logger(slice(name, 0, 1024));
      });
    }
    return target;
  }
  if (admitted('wx.getRealtimeLogManager')) {
    const manager = logger('');
    sync(wx, 'wx.', 'getRealtimeLogManager', function() { return manager; });
  }

  // Promisified calls return void when a callback field was supplied. Snapshot
  // own data descriptors once, preserving `this` without reading accessors.
  let pending = 0;
  const callbackNames = ['success', 'fail', 'complete'];
  function asyncMethod(method, action, callbackOnly) {
    const api = 'wx.' + method;
    if (!admitted(api)) return;
    put(wx, method, function(options) {
      if (pending >= 1024) throw new Limit('preview call budget exceeded');
      const owner = scheduler.captureOwner();
      const callbacks = __host_create(null);
      let callbackMode = callbackOnly;
      if (record(options)) {
        for (let i = 0; i < callbackNames.length; i++) {
          const key = callbackNames[i], descriptor = own(options, key);
          if (!descriptor) continue;
          callbackMode = true;
          const callback = read(descriptor, 'value');
          if (typeof callback === 'function') callbacks[key] = function(value) { apply(callback, options, [value]); };
        }
      }
      const result = !admitted(api) ? 'unsupported' : owner && owner.retired ? 'owner retired'
        : options !== undefined && !record(options) ? 'invalid options' : action(options);
      const failed = typeof result === 'string';
      const value = failed ? failure(method, result) : result;
      if (!failed) put(value, 'errMsg', method + ':ok');
      pending++;
      const promise = __container_delivery_schedule(function() {
        pending--;
        if (owner && owner.retired) {
          if (!callbackMode) throw failure(method, 'owner retired');
          return;
        }
        if (!callbackMode) {
          if (failed) throw value;
          return value;
        }
        __container_deliver_api_callback(callbacks, failed ? 'fail' : 'success', value, owner);
        __container_deliver_api_callback(callbacks, 'complete', value, owner);
      });
      if (!callbackMode) return promise;
    });
  }
  let token;
  asyncMethod('setBackgroundFetchToken', function(options) {
    const value = read(options, 'token');
    if (typeof value !== 'string' || !value.length || value.length > 1024) return 'invalid token';
    token = value;
    return __host_create(null);
  });
  asyncMethod('getBackgroundFetchToken', function() {
    return token === undefined ? 'token not set' : { __proto__: null, token };
  });

  // These admitted rows contain app-specific host input rather than a canned
  // answer for every request. Remove them from the generic fixture installer.
  function configured(name) {
    const row = read(config.fixtures, name);
    if (!row) return;
    delete config.fixtures[name];
    if (admitted(name)) return row.fixture;
  }
  const background = configured('wx.getBackgroundFetchData');
  if (background) {
    const cache = __host_create(null);
    const source = background.resolve;
    for (const type of ['periodic', 'pre']) {
      const item = read(source, 'fetchType') === type ? source : read(source, type);
      if (!record(item) || (item.fetchType !== undefined && item.fetchType !== type)) continue;
      const { fetchedData, path, query, scene, timeStamp } = item;
      if (typeof fetchedData === 'string' && typeof path === 'string' && typeof query === 'string'
          && finite(scene) && finite(timeStamp) && timeStamp >= 0) {
        cache[type] = { fetchedData, path, query, scene, timeStamp };
      }
    }
    const rejection = background.reject;
    asyncMethod('getBackgroundFetchData', function(options) {
      if (rejection !== undefined) return rejection;
      const type = read(options, 'fetchType');
      if (type !== 'periodic' && type !== 'pre') return 'invalid fetchType';
      const item = cache[type];
      return item ? { __proto__: null, ...item } : 'no cached data';
    });
  }

  function select(data, keys) {
    if (keys === undefined) return data;
    if (!array(keys)) return 'keys must be an array';
    const count = read(keys, 'length');
    if (count > 4096) return 'too many keys';
    const selected = {};
    for (let i = 0; i < count; i++) {
      const key = read(keys, i);
      if (typeof key !== 'string') return 'keys must be strings';
      if (own(data, key)) put(selected, key, data[key]);
    }
    return selected;
  }
  const experiment = configured('wx.getExptInfoSync');
  const experimentJSON = record(read(experiment, 'resolve')) ? JSON.stringify(experiment.resolve) : null;
  const experimentError = read(experiment, 'reject');
  function experiments(keys) {
    if (experimentError !== undefined) return experimentError;
    if (!experimentJSON || !admitted('wx.getExptInfoSync')) return 'experiments unavailable';
    return select(parse(experimentJSON), keys);
  }
  if (experiment) {
    sync(wx, 'wx.', 'getExptInfoSync', function(keys) {
      const value = experiments(keys);
      if (typeof value === 'string') throw failure('getExptInfoSync', value);
      return value;
    });
  }

  const common = configured('wx.getCommonConfig');
  if (common || experimentJSON) {
    const payload = read(common, 'resolve'), rejection = read(common, 'reject');
    const conf = read(payload, 'conf'), type = read(payload, 'conf_type');
    const errcode = read(payload, 'errcode'), errmsg = read(payload, 'errmsg'), expiry = read(payload, 'expire_sec');
    let values;
    if (typeof conf === 'string' && errcode === 0 && typeof errmsg === 'string' && finite(expiry) && expiry >= 0) {
      try { values = parse(conf); } catch { values = undefined; }
    }
    asyncMethod('getCommonConfig', function(options) {
      if (rejection !== undefined) return rejection;
      const mode = read(options, 'mode');
      const descriptor = options && own(options, 'keys');
      if (descriptor && !own(descriptor, 'value')) return 'invalid keys';
      const keys = read(descriptor, 'value');
      if (mode === 1) return experiments(keys);
      if (mode !== 0) return 'invalid mode';
      if (!values) return 'common config unavailable';
      let text = conf;
      if (type === 2 && record(values)) {
        if (keys !== undefined) {
          const selected = select(values, keys);
          if (typeof selected === 'string') return selected;
          text = __host_page_json(selected);
        }
      } else if (type === 1 && array(values)) {
        if (keys !== undefined) return 'table config does not support key selection';
      } else return 'invalid common config';
      return { __proto__: null, conf: text, conf_type: type, errcode, errmsg, expire_sec: expiry };
    }, true);
  }
}
