// Keep these recipients in the retained engine transport, not on globalThis.
const __preview_receivers = __host_create(null);
function __preview_batch(batch) {
  return function(moduleId,name,args) {
    const receiver = moduleId == null && __preview_receivers[name];
    if (!receiver) return batch(moduleId,name,args);
    receiver(args[0]);
    return 'true';
  };
}
function __preview_after_route(payload) {
  const accepted = __container_routes.after(payload);
  __preview_events_route_done();
  return accepted;
}

function __preview_preload_worker(bytes, options) {
  const owner = __container_turn_scheduler.captureOwner(), listeners = new Set();
  const input = __container_options(options);
  const valid = input.packageType === 'workers' && __container_capability('wx.preDownloadSubpackage') !== 'unsupported';
  const result = {errMsg:valid ? 'preDownloadSubpackage:ok' : 'preDownloadSubpackage:fail workers package required'};
  const task = {onProgressUpdate(fn) { if (typeof fn === 'function') listeners.add(fn); }};
  // The package verifier has already acquired the exact declared bytes.
  Promise.resolve().then(() => {
    if (valid) for (const listener of listeners) __container_deliver_api_callback({success:listener}, 'success',
      {progress:100,totalBytesWritten:bytes,totalBytesExpectedToWrite:bytes},owner);
    __container_deliver_api_callback(input,valid ? 'success':'fail',result,owner);
    __container_deliver_api_callback(input,'complete',result,owner);
  });
  return task;
}

// Only the trusted development session calls this installer, before app.js.
// The runtime still admits each command independently of this guest facade.
function __container_install_preview_wx(config) {
  const allowed = name => __container_capability(name) !== 'unsupported';
  const call = (name, options) => allowed(name === 'wx.previewCanvasDraw' ? 'wx.createCanvasContext'
    : name === 'wx.previewRecorder' ? 'wx.getRecorderManager' : name)
    ? __container_api_call(name, options)
    : __container_async_result(options, null, __container_error(name, 'unsupported'));
  for (const name of config.commands) {
    wx[name.slice(3)] = function(options) { return call(name, options); };
  }
  __preview_local_install(config);
  if (config.browser) {
    const receive = __preview_events_install(config.fixtures);
    const weakNetwork = __preview_cache_install();
    __preview_receivers.__container_preview_events_event = event => {
      if (weakNetwork && event.api === 'wx.onNetworkWeakChange') weakNetwork(event.value.weakNet);
      receive(event);
    };
    __preview_canvas_install(call);
    wx.getFuzzyLocation = options => call('wx.getFuzzyLocation',options);
    __preview_receivers.__container_preview_device_event = __preview_device_install(call, config.fixtures);
    if (config.workerBytes) {
      __preview_receivers.__container_preview_worker_event = __preview_worker_install(options => call('wx.createWorker',options));
      if (allowed('wx.preDownloadSubpackage')) wx.preDownloadSubpackage = options => __preview_preload_worker(config.workerBytes,options);
    }
  }
  if (config.audio) {
    __preview_receivers.__container_preview_audio_event = __preview_audio_install(options => call('wx.innerAudioContext', options));
  }
  if (allowed('wx.chooseVideo')) {
    wx.chooseVideo = function(options) {
      const callback = __container_options(options);
      const owner = __container_turn_scheduler.captureOwner();
      const request = {count:1,mediaType:['video']};
      for (const key of ['sourceType','camera','maxDuration','sizeType']) {
        if (callback[key] !== undefined) request[key] = callback[key];
      }
      const promise = call('wx.chooseMedia', request).then(value => {
        const file = value.tempFiles[0];
        return call('wx.getVideoInfo', {src:file.tempFilePath}).then(info => ({...info, ...file, errMsg:'chooseVideo:ok'}));
      });
      function finish(kind, value) {
        __container_deliver_api_callback(callback,kind,value,owner);
        __container_deliver_api_callback(callback,'complete',value,owner);
      }
      return promise.then(value => {finish('success',value); return value;}, failure => {
        const error = {...failure,errMsg:'chooseVideo:fail '+(failure.message||failure.errMsg||'unavailable')};
        finish('fail',error); throw error;
      });
    };
  }
  __preview_install_fixtures(config.fixtures);
  const base = wx.canIUse;
  wx.canIUse = function(name) {
    if (typeof name === 'string' && !name.startsWith('wx.') && name.includes('.') && allowed('object:' + name)) return true;
    return base(name);
  };
  return true;
}
