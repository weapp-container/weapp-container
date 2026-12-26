// Installed only by a browser-enabled developer session. The normal owned
// CanvasFrame recorder remains authoritative on Skia routes and in other hosts.
function __preview_canvas_install(call) {
  const scheduler = __container_turn_scheduler;
  const dom = globalThis.__container_dom_query_enabled, revision = globalThis.__container_dom_query_revision;
  const current = globalThis.__container_api_owner_for_observer;
  const apply = Reflect.apply, clamped = Uint8ClampedArray;
  const chunkBytes = 384 * 1024;
  let tail = null, count = 0, queuedBytes = 0;

  function page() {
    const pages = __host_current_pages === null ? __receiver_current_pages : __host_current_pages;
    return pages && pages.length ? scheduler.captureReceiverOwner(pages[pages.length - 1]) : null;
  }
  function capture(component) {
    const receiver = component === undefined ? current() : component;
    const owner = receiver == null && component === undefined ? page() : scheduler.captureReceiverOwner(receiver);
    return {owner, revision: revision()};
  }
  function live(target) {
    const owner = target.owner, top = page();
    return dom() && target.revision === revision() && owner && !owner.retired && top && !top.retired
      && top.token === owner.pageToken && (owner.scopeId === null ? owner === top : __receiver_value(__receiver_scopes, owner.scopeId) === owner);
  }
  function failure(method, message, code) {
    return {api: 'wx.' + method, code: code || 'ERR_INVALID_REQUEST', errMsg: method + ':fail ' + message};
  }
  function requireLive(target, method) {
    if (!live(target)) throw failure(method, 'canvas receiver is not current', 'ERR_CANCELLED');
  }
  function address(method, target, canvasId) {
    if (typeof canvasId !== 'string' || !canvasId || canvasId.length > 256) throw failure(method, 'invalid canvasId');
    requireLive(target, method);
    return {__proto__: null, canvasId, pageId: target.owner.pageId, scopeId: target.owner.scopeId};
  }
  async function send(method, target, request) {
    requireLive(target, method);
    const api = method === 'canvas.draw' ? 'wx.previewCanvasDraw' : 'wx.' + method;
    const value = await scheduler.withCapturedOwner(target.owner, () => call(api, request));
    requireLive(target, method);
    return value;
  }

  // Serialize draw, readback and export, including every chunk of a multi-call
  // transfer. An image decode must not be overtaken by a following readback.
  function enqueue(method, target, bytes, run, input) {
    requireLive(target, method);
    if (count >= 64 || queuedBytes + bytes > 16 * 1024 * 1024) {
      throw failure(method, 'canvas queue budget exceeded', 'ERR_RESOURCE_LIMIT');
    }
    // The first, immediate chunk is encoded synchronously. Own bytes retained
    // beyond this turn only after the entire transfer has passed admission.
    if (input && (tail || bytes > chunkBytes)) input = new clamped(input);
    count++;
    queuedBytes += bytes;
    const result = tail ? tail.then(() => run(input)) : run(input);
    function finish() {
      queuedBytes -= bytes;
      if (--count === 0) tail = null;
    }
    tail = result.then(finish, finish);
    return result;
  }

  function encode(data, offset, end) {
    // Use the guest codec on bounded, triplet-aligned views, not JSON numeric
    // arrays or a whole ArrayBuffer (the caller may have supplied a subview).
    const parts = [];
    for (let i = offset; i < end; i += 12288) parts.push(__container_sync_base64(data.subarray(i, Math.min(end, i + 12288))));
    return parts.join('');
  }
  function decode(method, data, offset, end, text) {
    if (typeof text !== 'string' || text.length !== Math.ceil((end - offset) / 3) * 4) {
      throw failure(method, 'bad canvas response size', 'ERR_INVALID_RESPONSE');
    }
    for (let i = 0; i < text.length; i += 16384) {
      const part = new Uint8Array(__container_base64_decode(text.slice(i, i + 16384)));
      if (part.length !== Math.min(end - offset, 12288)) throw failure(method, 'invalid canvas pixels', 'ERR_INVALID_RESPONSE');
      data.set(part, offset);
      offset += part.length;
    }
  }
  async function pixels(method, target, request, input) {
    const { width, height } = request;
    const data = input || new clamped(width * height * 4);
    let offset = 0;
    while (offset < data.length) {
      const end = Math.min(offset + chunkBytes, data.length);
      request.offset = offset;
      if (input) request.data = encode(input, offset, end);
      const value = await send(method, target, request);
      if (!value || value.offset !== end || (!input && (value.width !== width || value.height !== height))
        || (end < data.length && (typeof value.transferId !== 'string' || !value.transferId || value.transferId.length > 32))) {
        throw failure(method, 'invalid canvas transfer', 'ERR_INVALID_RESPONSE');
      }
      if (!input) decode(method, data, offset, end, value.data);
      request.transferId = value.transferId;
      offset = end;
    }
    return input ? {errMsg: method + ':ok'} : {errMsg: method + ':ok', width, height, data};
  }
  function submit(method, target, options) {
    if (__container_capability('wx.' + method) === 'unsupported') throw failure(method, 'unsupported', 'ERR_UNSUPPORTED_CAPABILITY');
    const request = address(method, target, __receiver_value(options, 'canvasId'));
    const exporting = method === 'canvasToTempFilePath';
    const fields = exporting ? ['x', 'y', 'width', 'height', 'destWidth', 'destHeight', 'quality'] : ['x', 'y', 'width', 'height'];
    for (const key of fields) {
      const n = __receiver_value(options, key);
      if (n === undefined && exporting) continue;
      if (key === 'quality' ? !Number.isFinite(n) : !Number.isSafeInteger(n) || n < (key === 'x' || key === 'y' ? 0 : 1) || n > 4096) {
        throw failure(method, 'invalid ' + key);
      }
      request[key] = n;
    }
    if (exporting) {
      const type = __receiver_value(options, 'fileType');
      if (type !== undefined) {
        if (type !== 'png' && type !== 'jpg') throw failure(method, 'invalid fileType');
        request.fileType = type;
      }
      return enqueue(method, target, 0, async () => {
        const value = await send(method, target, request);
        if (typeof value?.tempFilePath !== 'string' || !value.tempFilePath.startsWith('wxfile://tmp/')) {
          throw failure(method, 'invalid canvas file', 'ERR_INVALID_RESPONSE');
        }
        return {errMsg: method + ':ok', tempFilePath: value.tempFilePath};
      });
    }
    const bytes = request.width * request.height * 4;
    let input;
    if (method === 'canvasPutImageData') {
      input = __receiver_value(options, 'data');
      if (!(input instanceof clamped) || !ArrayBuffer.isView(input) || input.length !== bytes) throw failure(method, 'expected width * height * 4 RGBA bytes');
    }
    return enqueue(method, target, bytes, snapshot => pixels(method, target, request, snapshot), input);
  }

  function normalize(method, error) {
    if (error?.api === 'wx.' + method && error.errMsg) return error;
    return failure(method, error?.message || error?.errMsg || 'canvas operation failed', error?.code);
  }
  for (const method of ['canvasGetImageData', 'canvasPutImageData', 'canvasToTempFilePath']) {
    wx[method] = function(options, component) {
      const target = capture(component);
      const callbacks = __host_create(null);
      let callbackMode = false;
      for (const key of ['success', 'fail', 'complete']) {
        const callback = __receiver_value(options, key);
        if (typeof callback === 'function') {
          callbackMode = true;
          callbacks[key] = value => apply(callback, options, [value]);
        }
      }
      let result;
      try { result = submit(method, target, options); }
      catch (error) { result = Promise.reject(error); }
      if (!callbackMode) return result.catch(error => { throw normalize(method, error); });
      const owner = scheduler.captureOwner() || target.owner;
      function deliver(kind, value) {
        if (owner?.retired || target.owner?.retired) return;
        __container_deliver_api_callback(callbacks, kind, value, owner);
        __container_deliver_api_callback(callbacks, 'complete', value, owner);
      }
      result.then(value => deliver('success', value), error => deliver('fail', normalize(method, error)));
    };
  }

  wx.createCanvasContext = function(canvasId, component) {
    if (!dom()) return __container_canvas_context(canvasId, component);
    const method = 'canvas.draw';
    const target = capture(component);
    const request = address(method, target, canvasId);
    return __container_canvas_context_impl(canvasId, null, null, null, function(options, callback, bytes) {
      if (options.commands.length > 4096 || bytes > 131072) throw failure(method, 'canvas batch budget exceeded', 'ERR_RESOURCE_LIMIT');
      const result = enqueue(method, target, bytes + options.commands.length * 64, async () => {
        try {
          const value = await send(method, target, {__proto__: null, ...request, reserve: options.reserve, commands: options.commands});
          if (value?.canvasId !== canvasId || !(value.width > 0 && value.height > 0)) throw failure(method, 'invalid canvas receipt', 'ERR_INVALID_RESPONSE');
          return {errMsg: method + ':ok', canvasId, width: value.width, height: value.height};
        } catch (error) { throw normalize(method, error); }
      });
      if (typeof callback === 'function') result.then(value => {
        if (live(target)) __container_deliver_api_callback({success: value => apply(callback, undefined, [value])}, 'success', value, target.owner);
      }, error => { if (live(target)) __container_report_error(error); });
      return result;
    });
  };
}
