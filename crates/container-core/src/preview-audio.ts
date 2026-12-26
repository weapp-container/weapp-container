// Installed only by the opted-in developer preview. The browser owns playback;
// guest receivers keep synchronous property mirrors and callback identities.
function __preview_audio_install(call) {
  const contexts = new Map();
  const capability = __container_capability;
  const scheduler = __container_turn_scheduler;
  const deliver = __container_deliver_api_callback;
  const define = Object.defineProperty, own = Object.getOwnPropertyDescriptor;
  const finite = Number.isFinite, integer = Number.isSafeInteger;
  const events = ["Canplay", "Ended", "Error", "Pause", "Play", "Seeked", "Seeking", "Stop", "TimeUpdate", "Waiting"];
  const metadata = ["title", "coverImgUrl", "singer", "epname", "webUrl"];
  let nextId = 0, nextRevision = 0, lifetime = 0;

  function field(value, key) {
    if (!value || typeof value !== "object") return undefined;
    const entry = own(value, key);
    return entry && own(entry, "value") ? entry.value : undefined;
  }
  function allowed(name) {
    const grant = capability(name);
    return grant === "partial" || grant === "full";
  }
  function unavailable(api, reason) {
    return { api, code: "ERR_UNSUPPORTED_CAPABILITY", errMsg: api + ":fail " + reason };
  }
  function requireGrant(api) {
    if (!allowed(api)) throw unavailable(api, "unsupported");
  }
  function install(target, key, api, invoke) {
    if (allowed(api)) define(target, key, {
      __proto__: null, enumerable: true, writable: true, configurable: true, value: invoke,
    });
  }
  function ensure(record, api) {
    requireGrant(api);
    if (contexts.get(record.id) !== record) {
      throw { api, code: "ERR_CANCELLED", errMsg: api + ":fail audio context retired" };
    }
  }
  function retire(record) {
    contexts.delete(record.id);
    for (const group of record.listeners.values()) group.clear();
    record.listeners.clear();
  }
  function create(id) {
    const record = {
      id, revision: 0, intent: 0, listeners: new Map(), receiver: null,
      state: {
        __proto__: null, src: "", paused: true, currentTime: 0, duration: 0, buffered: 0,
        startTime: 0, playbackRate: 1, loop: false, autoplay: false, volume: 1,
      },
    };
    contexts.set(id, record);
    return record;
  }
  function background() {
    return contexts.get("background") || create("background");
  }
  function select(record, src) {
    if (typeof src !== "string") throw new TypeError("audio src must be a string");
    const state = record.state;
    state.src = src;
    state.currentTime = state.duration = state.buffered = 0;
    state.paused = true;
    record.revision = ++nextRevision;
    record.intent++;
  }

  function listen(record, api, callback) {
    ensure(record, api);
    if (typeof callback !== "function") throw new TypeError("listener must be a function");
    let group = record.listeners.get(api);
    if (!group) record.listeners.set(api, group = new Map());
    if (group.has(callback)) return;
    if (group.size >= 256) throw new RangeError("too many audio listeners");
    group.set(callback, { callback, owner: scheduler.captureOwner() });
  }
  function dispatch(record, api, data) {
    const group = record.listeners.get(api);
    if (!group) return;
    if (!allowed(api)) { group.clear(); return; }
    // The callback may remove/re-add another callback or destroy the receiver.
    for (const entry of Array.from(group.values())) {
      if (group.get(entry.callback) !== entry) continue;
      if (entry.owner?.retired) { group.delete(entry.callback); continue; }
      deliver({ event: entry.callback }, "event", data, entry.owner);
    }
  }
  function observe(record, target, prefix, event) {
    const on = prefix + "on" + event;
    install(target, "on" + event, on, function(callback) { listen(record, on, callback); });
    if (record.id === "background") return;
    const off = prefix + "off" + event;
    install(target, "off" + event, off, function(callback) {
      requireGrant(off);
      const group = record.listeners.get(on);
      if (callback === undefined) group?.clear();
      else {
        if (typeof callback !== "function") throw new TypeError("listener must be a function");
        group?.delete(callback);
      }
    });
  }

  function validateProperty(key, value) {
    if (key === "autoplay" || key === "loop") {
      if (typeof value !== "boolean") throw new TypeError(key + " must be boolean");
    } else if (key === "src" || metadata.includes(key)) {
      if (typeof value !== "string") throw new TypeError(key + " must be a string");
    } else if (!finite(value) || value < 0 || (key === "volume" && value > 1) ||
               (key === "playbackRate" && (value < 0.5 || value > 2))) {
      throw new RangeError("invalid " + key);
    }
  }
  function property(record, target, prefix, key, writable) {
    const api = prefix + key;
    if (!allowed(api)) return;
    const descriptor = {
      __proto__: null, enumerable: true,
      get() { ensure(record, api); return record.state[key]; },
    };
    if (writable) descriptor.set = function(value) {
      ensure(record, api);
      validateProperty(key, value);
      if (metadata.includes(key)) {
        // Metadata belongs to the shared manager, not the host OS media panel.
        record.state[key] = value;
        return;
      }
      if ((key === "src" && value && (record.id === "background" || record.state.autoplay)) ||
          (key === "autoplay" && value)) requireGrant(prefix + "play");
      if (key === "src") select(record, value);
      else record.state[key] = value;
      const request = { __proto__: null, api, contextId: record.id, command: key, value };
      if (key === "src") request.revision = record.revision;
      // Playback/decode errors arrive through the media event stream, never a
      // second synthetic onError generated from the same command rejection.
      call(request).catch(function(error) {
        if (contexts.get(record.id) !== record || (key === "src" && request.revision !== record.revision)) return;
        if (!record.listeners.get(prefix + "onError")?.size) __container_report_error(error);
      });
    };
    define(target, key, descriptor);
  }
  function receiver(record) {
    if (record.receiver) return record.receiver;
    const inner = record.id !== "background";
    const prefix = inner ? "object:InnerAudioContext." : "object:BackgroundAudioManager.";
    const target = {};
    for (const key of ["currentTime", "duration", "buffered", "paused"]) property(record, target, prefix, key, false);
    for (const key of ["src", "startTime", "playbackRate"]) property(record, target, prefix, key, true);
    if (inner) {
      for (const key of ["loop", "autoplay", "volume"]) property(record, target, prefix, key, true);
    } else {
      for (const key of metadata) {
        if (record.state[key] === undefined) record.state[key] = "";
        property(record, target, prefix, key, true);
      }
    }
    for (const event of events) observe(record, target, prefix, event);
    for (const command of ["play", "pause", "stop", "seek", "destroy"]) {
      if (command === "destroy" && !inner) continue;
      const api = prefix + command;
      install(target, command, api, function(position) {
        ensure(record, api);
        const request = { __proto__: null, api, contextId: record.id, command };
        if (command === "seek") {
          if (!finite(position) || position < 0) throw new RangeError("invalid seek position");
          request.position = position;
        }
        if (command === "destroy") retire(record);
        if (command === "pause" || command === "stop") record.intent++;
        const intent = record.intent;
        const pending = call(request);
        // The existing facade is awaitable, while wx callers commonly rely
        // solely on the observer callbacks and ignore the returned promise.
        pending.catch(function(error) {
          if (command === "destroy" || (contexts.get(record.id) === record && intent === record.intent && !record.listeners.get(prefix + "onError")?.size)) {
            __container_report_error(error);
          }
        });
        return pending;
      });
    }
    record.receiver = target;
    return target;
  }

  install(wx, "createInnerAudioContext", "wx.createInnerAudioContext", function(options) {
    const api = "wx.createInnerAudioContext";
    requireGrant(api);
    if (field(options, "useWebAudioImplement")) throw unavailable(api, "WebAudio mode is unavailable");
    if (contexts.size - Number(contexts.has("background")) >= 8) throw new RangeError("audio context limit exceeded");
    const record = create("audio-" + (++nextId));
    call({ __proto__: null, api, command: "create", contextId: record.id }).catch(function(error) {
      if (contexts.get(record.id) !== record) return;
      retire(record);
      __container_report_error(error);
    });
    return receiver(record);
  });
  install(wx, "getBackgroundAudioManager", "wx.getBackgroundAudioManager", function() {
    requireGrant("wx.getBackgroundAudioManager");
    return receiver(background());
  });
  for (const event of ["Play", "Pause", "Stop"]) {
    const method = "onBackgroundAudio" + event, api = "wx." + method;
    install(wx, method, api, function(listener) { listen(background(), api, listener); });
  }

  function publicRequest(api, contextId, command, options) {
    requireGrant(api);
    const request = { __proto__: null, api, contextId, command };
    if (command === "configure") {
      if (field(options, "speakerOn") !== undefined || field(options, "obeyMuteSwitch") !== undefined) {
        throw unavailable(api, "device audio routing and mute switch are unavailable");
      }
      request.mixWithOther = field(options, "mixWithOther");
      if (typeof request.mixWithOther !== "boolean") throw new TypeError("mixWithOther must be boolean");
    } else if (command === "seek") {
      request.position = field(options, "position");
      if (!finite(request.position) || request.position < 0) throw new RangeError("invalid seek position");
    } else if (command === "play") {
      const voice = contextId === "voice";
      request.value = field(options, voice ? "filePath" : "dataUrl");
      if (typeof request.value !== "string" || !request.value.trim()) throw new TypeError("audio source is required");
      if (voice) {
        const duration = field(options, "duration");
        if (duration !== undefined) {
          if (!finite(duration) || duration <= 0) throw new RangeError("invalid voice duration");
          request.duration = duration;
        }
      } else {
        const record = background();
        const title = field(options, "title"), cover = field(options, "coverImgUrl");
        if (title !== undefined) validateProperty("title", title);
        if (cover !== undefined) validateProperty("coverImgUrl", cover);
        select(record, request.value);
        if (title !== undefined) record.state.title = title;
        if (cover !== undefined) record.state.coverImgUrl = cover;
        request.revision = record.revision;
      }
    }
    return call(request);
  }
  function publicResult(method, result) {
    const value = { errMsg: method + ":ok" };
    if (method !== "getBackgroundAudioPlayerState") return value;
    const status = field(result, "status");
    if (status !== 0 && status !== 1 && status !== 2) throw new Error("invalid playback state");
    value.status = status;
    if (status !== 2) {
      value.dataUrl = field(result, "dataUrl");
      if (typeof value.dataUrl !== "string") throw new Error("invalid playback source");
      for (const key of ["duration", "currentPosition", "downloadPercent"]) {
        const number = field(result, key);
        if (!finite(number) || number < 0) throw new Error("invalid playback state");
        value[key] = number;
      }
    }
    return value;
  }
  function asyncMethod(method, contextId, command) {
    const api = "wx." + method;
    install(wx, method, api, function(options) {
      const owner = scheduler.captureOwner(), epoch = lifetime;
      const callbacks = { __proto__: null };
      let callbackMode = false;
      for (const key of ["success", "fail", "complete"]) {
        const fn = field(options, key);
        if (typeof fn === "function") { callbacks[key] = fn; callbackMode = true; }
      }
      let operation;
      try { operation = publicRequest(api, contextId, command, options); }
      catch (error) { operation = Promise.reject(error); }
      const pending = operation.then(result => publicResult(method, result)).catch(function(error) {
        const message = field(error, "errMsg") || field(error, "message");
        const detail = typeof message === "string" ? message.replace(/^[^:]*:fail\s*/, "") : "audio operation failed";
        const code = field(error, "code");
        throw { api, code: typeof code === "string" ? code : "ERR_INVALID_REQUEST", errMsg: method + ":fail " + detail };
      });
      if (!callbackMode) return pending;
      function complete(key, result) {
        if (epoch !== lifetime || owner?.retired) return;
        deliver(callbacks, key, result, owner);
        deliver(callbacks, "complete", result, owner);
      }
      pending.then(value => complete("success", value), error => complete("fail", error));
    });
  }
  asyncMethod("setInnerAudioOption", "inner", "configure");
  asyncMethod("getBackgroundAudioPlayerState", "background", "state");
  asyncMethod("playBackgroundAudio", "background", "play");
  asyncMethod("pauseBackgroundAudio", "background", "pause");
  asyncMethod("stopBackgroundAudio", "background", "stop");
  asyncMethod("seekBackgroundAudio", "background", "seek");
  asyncMethod("playVoice", "voice", "play");
  asyncMethod("pauseVoice", "voice", "pause");
  asyncMethod("stopVoice", "voice", "stop");

  return function(event) {
    if (field(event, "retired") === true) {
      lifetime++;
      for (const record of contexts.values()) retire(record);
      return;
    }
    const record = contexts.get(field(event, "contextId"));
    if (!record || field(event, "revision") !== record.revision) return;
    const kind = field(event, "event");
    if (kind !== "State" && !events.includes(kind)) return;
    const paused = field(event, "paused"), time = field(event, "currentTime");
    const duration = field(event, "duration"), buffered = field(event, "buffered");
    if (typeof paused !== "boolean" || !finite(time) || !finite(duration) || !finite(buffered) ||
        time < 0 || duration < 0 || buffered < 0) return;
    const data = kind === "State" ? null : { currentTime: time, duration };
    if (kind === "Error") {
      data.errCode = field(event, "errCode");
      data.errMsg = field(event, "errMsg");
      if (!integer(data.errCode) || typeof data.errMsg !== "string") return;
    }
    const state = record.state;
    state.currentTime = time;
    state.duration = duration;
    state.buffered = buffered;
    state.paused = paused;
    if (!data) return;
    const manager = record.id === "background";
    dispatch(record, (manager ? "object:BackgroundAudioManager.on" : "object:InnerAudioContext.on") + kind, data);
    if (manager && (kind === "Play" || kind === "Pause" || kind === "Stop" || kind === "Ended")) {
      dispatch(record, "wx.onBackgroundAudio" + (kind === "Ended" ? "Stop" : kind), data);
    }
  };
}
