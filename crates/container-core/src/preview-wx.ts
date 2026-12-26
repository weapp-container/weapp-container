// Only the trusted development session calls this installer, before app.js.
// The runtime still admits each command independently of this guest facade.
function __container_install_preview_wx(config) {
  const allowed = name => __container_capability(name) !== 'unsupported';
  const call = (name, options) => allowed(name)
    ? __container_api_call(name, options)
    : __container_async_result(options, null, __container_error(name, 'unsupported'));
  for (const name of config.commands) {
    wx[name.slice(3)] = function(options) { return call(name, options); };
  }
  if (config.audio) {
    const audio = __preview_audio_install(options => call('wx.innerAudioContext', options));
    globalThis.__container_preview_audio_event = function(event) { audio(event); return true; };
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
