const __container_native_worker_create = globalThis.__container_native_worker_create;
delete globalThis.__container_native_worker_create;
function __container_worker_available() {
  return typeof __container_native_worker_create === "function"
    && __container_capabilities["wx.createWorker"] !== "unsupported"
    && __container_capabilities.createWorker !== "unsupported";
}
function __container_create_worker(scriptPath) {
  if (!__container_worker_available()) {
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
      if (!__container_worker_available()) throw __container_error("wx.createWorker", "unsupported");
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
