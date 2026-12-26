// Shared QuickJS/V8 facade. The page target is captured here, before the
// effect queue can process a navigation from the same guest turn.
(function() {
  const apply = Reflect.apply, then = Promise.prototype.then;
  const call = __container_api_call, complete = __container_async_result;
  const capability = __container_capability;
  const colors = ["backgroundColor", "backgroundColorTop", "backgroundColorBottom"];
  const style = ["textStyle"];
  const callbacks = ["success", "fail", "complete"];

  function install(method, fields) {
    const name = "wx." + method;
    function invoke(options) {
      const pages = __host_current_pages === null ? __receiver_current_pages : __host_current_pages;
      const page = pages && pages.length && __container_turn_scheduler.captureReceiverOwner(pages[pages.length - 1]);
      const owner = __container_turn_scheduler.captureOwner();
      const request = __host_create(null);
      const object = options !== null && typeof options === "object" && !__host_is_array(options);
      let callbackMode = false;
      if (object) {
        for (const key of callbacks) {
          const descriptor = __host_get_own(options, key);
          if (!descriptor) continue;
          callbackMode = true;
          const callback = __receiver_value(descriptor, "value");
          // Keep callbacks, their receiver and any custom toJSON off the wire.
          if (typeof callback === "function") __host_define(request, key, {__proto__: null, value: function(value) {
            return apply(callback, options, [value]);
          }});
        }
      }
      function finish(promise) {
        if (!callbackMode) return promise;
        // Callback-style calls return void, including failure. The bridge's
        // internal Promise must not emit a second, unhandled rejection.
        __host_define(promise, "constructor", {__proto__: null, value: undefined});
        apply(then, promise, [undefined, function() {}]);
      }
      function fail(message, code) {
        return finish(complete(request, null, {__proto__: null, api: name,
          code: code || "ERR_INVALID_REQUEST", errMsg: method + ":fail " + message}));
      }
      if (capability(name) === "unsupported") return fail("unsupported", "ERR_UNSUPPORTED_CAPABILITY");
      if (!object && (fields || options !== undefined)) return fail("options must be an object");
      if (!page) return fail("no current page");
      if (page.retired || (owner && (owner.retired || owner.pageToken !== page.token)))
        return fail("page is no longer current", "ERR_CANCELLED");
      request.pageId = page.pageId;
      if (fields) {
        for (const key of fields) {
          const descriptor = __host_get_own(options, key);
          if (!descriptor) continue;
          if (!__host_get_own(descriptor, "value")) return fail(key + " must be an own data value");
          const value = descriptor.value;
          if (value === undefined) continue;
          if (typeof value !== "string") return fail(key + " must be a string");
          request[key] = value;
        }
      }
      // An app-level caller has no synchronous Page owner. Its callbacks still
      // belong to the page captured by this request, not a later replacement.
      return finish(owner ? call(name, request) : __container_turn_scheduler.withCapturedOwner(page, function() {
        return call(name, request);
      }));
    }
    __host_define(wx, method, {__proto__: null, enumerable: true, writable: true, configurable: true, value: invoke});
  }

  install("showNavigationBarLoading");
  install("hideNavigationBarLoading");
  install("setBackgroundColor", colors);
  install("setBackgroundTextStyle", style);
  install("startPullDownRefresh");
  install("stopPullDownRefresh");
})();
