// Session page canvases use the same retained receiver boundary as selectors.
// No public event, options.owner or mutable receiver property authorizes paint.
const __container_owned_canvases = (function() {
  const captureCurrent = globalThis.__container_api_owner_for_observer;
  const domEnabled = globalThis.__container_dom_query_enabled;
  const PromiseCtor = Promise;
  const then = Function.prototype.call.bind(Promise.prototype.then);
  const errorCheckpoint = new PromiseCtor(function(resolve){resolve();});
  __host_define(errorCheckpoint,'constructor',{__proto__:null,value:undefined});
  const push = Function.prototype.call.bind(Array.prototype.push);
  const splice = Function.prototype.call.bind(Array.prototype.splice);
  const parse = JSON.parse;
  const integer = BigInt;
  const apply = Reflect.apply;
  const setPrototype = Object.setPrototypeOf;
  const pending = __host_create(null);
  const queued = setPrototype([], null);
  const dirty = setPrototype([], null);
  const nodes = new WeakMap();
  const nodeCacheLimit = 256;
  const delivered = __host_create(null), deliveredOrder = setPrototype([], null);
  let session = false, retired = false, sequence = 0n, contextSequence = 0n;
  let bytes = 0, items = 0, count = 0;
  const MAX_PENDING = 256, MAX_BYTES = 16 * 1024 * 1024, MAX_ITEMS = 1000000;
  const prefix = '{"requests":[';
  const suffix = ']}';
  function put(object, key, value) {
    __host_define(object, key, {__proto__:null,value:value,writable:true,enumerable:true,configurable:true});
  }
  function fail(message, code) {
    return {code:code || 'ERR_CANCELLED',api:'wx.canvas.draw',errMsg:'wx.canvas.draw:fail '+message};
  }
  function owner(receiver) {
    if (!receiver || typeof receiver !== 'object') return null;
    const identity = __receiver_get(__receiver_weak, receiver);
    if (!identity || identity.retired) return null;
    const page = __receiver_value(__receiver_pages, identity.pageId);
    if (!page || page.retired || page.scopeId !== null
        || __receiver_get(__receiver_weak, page.receiver) !== page) return null;
    if (identity.scopeId === null ? identity !== page
        : __receiver_value(__receiver_scopes, identity.scopeId) !== identity || identity.pageToken !== page.token) return null;
    return {__proto__:null,receiver:receiver,identity:identity,page:page};
  }
  function live(record) {
    const current = record && owner(record.receiver);
    return current && current.identity === record.identity && current.page === record.page;
  }
  function proof(record) {
    const scopes = __host_create(null);
    if (record.identity.scopeId !== null) put(scopes, record.identity.scopeId, record.identity.token);
    return {pageToken:record.page.token,scopes:scopes};
  }
  function prepareAppend(request, packed) {
    if (count >= MAX_PENDING || queued.length >= MAX_PENDING) throw fail('owned canvas pending request budget exceeded','ERR_RESOURCE_LIMIT');
    if (sequence >= 18446744073709551615n) throw fail('owned canvas request identity exhausted','ERR_RESOURCE_LIMIT');
    setPrototype(request, null);
    put(request, 'sequence', __host_string(sequence + 1n));
    // Keep the exact admitted wire fragment. Retries and partial ACKs must not
    // walk the commands again or consult any mutable guest serialization hooks.
    const charge = {__proto__:null,sequence:sequence + 1n};
    try { charge.json = __receiver_snapshot_json(request, MAX_ITEMS, charge, 2, packed); }
    catch { throw fail('owned canvas request snapshot budget exceeded','ERR_RESOURCE_LIMIT'); }
    charge.bytes = charge.json.length * 2;
    // Count the enclosing object and array, plus one comma per previous entry.
    if (items + charge.items + 2 > MAX_ITEMS) throw fail('owned canvas pending item budget exceeded','ERR_RESOURCE_LIMIT');
    if (bytes + charge.bytes + (prefix.length + suffix.length + queued.length) * 2 > MAX_BYTES) throw fail('owned canvas pending byte budget exceeded','ERR_RESOURCE_LIMIT');
    return charge;
  }
  function commitAppend(entry) {
    // Admission and all guest-independent Promise setup have completed. No
    // callback, accessor, constructor or job checkpoint occurs in this move.
    push(queued,entry);
    sequence += 1n;bytes += entry.bytes;items += entry.items;
  }

  // The simulator advances timers in host turns, not one callback per canvas.
  // Freeze one frame's ids so callbacks can cancel siblings or request the next frame.
  const scheduleImage = globalThis.setTimeout;
  const cancelFrameTimer = globalThis.__container_cancel_frame;
  const frameClock = globalThis.__container_canvas_frame_clock;
  delete globalThis.__container_canvas_frame_clock;
  const frames = __host_create(null);
  let frameTimer = null, frameCount = 0, frameSequence = 0, visible = true;
  let frameOrigin = null, lastFrameTime = 0, delivering = false;
  function frameTime(refreshTime) {
    const now = frameClock.now();
    if (now === null) {
      // Display-driven callbacks share the host's captured refresh timestamp.
      frameOrigin = null;
      if (refreshTime > lastFrameTime) lastFrameTime = refreshTime;
      return lastFrameTime;
    }
    // Align the first Unix-ms poll with the realm's elapsed clock. Subsequent
    // frames follow host cadence even when scripted polls run back-to-back.
    if (frameOrigin === null) frameOrigin = now - __host_scheduler_clock();
    const elapsed = now - frameOrigin;
    // Rebase a backwards host clock without rewinding or stalling later frames.
    if (elapsed < lastFrameTime) frameOrigin = now - lastFrameTime;
    else lastFrameTime = elapsed;
    return lastFrameTime;
  }
  // The native timer turn rearms the frame before invoking its callback.
  // Nested RAFs must not add the rendering cost to the display period.
  // Missed periods coalesce; idle canvases never keep the host clock running.
  function stopFrameTimer() {
    if (frameTimer !== null) {
      cancelFrameTimer(frameTimer);
      frameTimer = null;
    }
  }
  function scheduleFrame() {
    if (frameTimer === null && visible && frameCount && !retired) {
      frameTimer = frameClock.start(deliverFrame);
    }
  }
  function cancelFrame(canvas,id) {
    if (typeof id !== 'number' || !frames[id] || frames[id].canvas !== canvas) return;
    delete frames[id];
    if (--frameCount === 0 && !delivering) stopFrameTimer();
  }
  function deliverFrame(refreshTime) {
    if (!visible || retired) return;
    const ids = __host_keys(frames);
    const timestamp = frameTime(refreshTime);
    delivering = true;
    try {
      for (let i = 0; i < ids.length; i++) {
        const id = ids[i], entry = frames[id];
        if (!entry) continue;
        delete frames[id];
        frameCount--;
        if (!live(entry.owner) || !entry.current()) continue;
        try {
          __container_turn_scheduler.withOwner(entry.owner.receiver, function() {
            apply(entry.callback,entry.canvas,[timestamp]);
          });
        } catch (error) { __container_report_error(error); }
      }
    } finally {
      delivering = false;
      if (!frameCount) stopFrameTimer();
    }
  }
  function visibility(value) {
    visible = value;
    if (visible) scheduleFrame();
    else stopFrameTimer();
  }
  function context(canvasId, receiver, generation) {
    if (!session) return null;
    if (retired) return {__proto__:null,failure:fail('owned canvas realm was retired')};
    const requested = receiver === undefined ? captureCurrent() : receiver;
    let captured = owner(requested);
    if (receiver === undefined && requested == null && !captured) {
      const pages = __host_current_pages === null ? __receiver_current_pages : __host_current_pages;
      if (pages && pages.length) captured = owner(pages[pages.length - 1]);
      // Preserve the original pre-Page independent-surface extension. This
      // context never gains page authority when a Page later appears.
      else return null;
    }
    if (!captured) return {__proto__:null,failure:fail('owned canvas has no live captured Page receiver')};
    if (typeof canvasId !== 'string' || !canvasId || canvasId.length > 256) throw fail('invalid canvasId','ERR_INVALID_REQUEST');
    if (contextSequence >= 18446744073709551615n) throw fail('owned canvas context identity exhausted','ERR_RESOURCE_LIMIT');
    const id = __host_string(contextSequence + 1n);
    const registration = {kind:'context',context:id,canvasId:canvasId,
      owner:{pageId:captured.identity.pageId,scopeId:captured.identity.scopeId},receivers:proof(captured)};
    if (generation !== undefined) put(registration,'nodeGeneration',generation);
    const prepared = prepareAppend(registration);
    commitAppend(prepared);
    contextSequence += 1n;
    return {__proto__:null,id:id,owner:captured,generation:generation};
  }
  function node(descriptor, receiver) {
    const details = __receiver_value(descriptor,'canvas2d');
    if (!session || !details) return descriptor;
    delete descriptor.canvas2d;
    const captured = owner(receiver);
    if (!captured || captured.identity.scopeId !== details.scopeId) return descriptor;
    let cache = __receiver_get(nodes, receiver);
    if (!cache) {
      cache = {values:__host_create(null),keys:setPrototype([],null)};
      __receiver_set(nodes, receiver, cache);
    }
    const key = descriptor.id;
    const stored = __receiver_value(cache.values,key);
    if (stored && stored.generation === details.generation) return stored.canvas;
    const canvasId = '__page_canvas_' + details.generation;
    const size = {width:details.width,height:details.height};
    const declared = __receiver_value(details, 'kind') || '2d';
    const gpuLayer = (declared === 'webgl' || declared === 'webgl2')
      && __receiver_value(details, 'gpuLayer') === true && !domEnabled();
    let ctx = null, selected;
    function schedule(flush) {
      if (dirty.length >= MAX_PENDING) throw fail('dirty Canvas budget exceeded','ERR_RESOURCE_LIMIT');
      push(dirty,{owner:captured,flush:flush});
    }
    function webglPresentation(registration) {
      registration.layer = gpuLayer && !domEnabled();
      // Only bitmap replacements await a DOM permit. Native layer updates
      // must be captured on the current turn, even before the previous ACK.
      let inFlight = false, deferred;
      function settled() {
        inFlight = false;
        if (deferred) { schedule(deferred); deferred = undefined; }
      }
      return {__proto__:null,id:canvasId,context:registration.id,layer:registration.layer,size,
        schedule(flush) {
          if (inFlight) deferred = flush;
          else schedule(flush);
        },
        submit(frame) {
          if (registration.layer && __receiver_value(frame,'gpuLayer') === true) return draw(registration,frame);
          draw(registration,frame,undefined,settled);
          inFlight = true;
        }
      };
    }
    function resize(axis,value) {
      const number = Number(value);
      if (!Number.isInteger(number) || number < 0 || number > 16384) throw new RangeError('invalid Canvas ' + axis);
      if (ctx) ctx.__containerResizeGameCanvas();
      size[axis] = number;
    }
    function current() {
      const entry = __receiver_value(cache.values,key);
      return entry && entry.canvas === canvas;
    }
    const canvas = {
      get width() {return size.width;},
      set width(value) {resize('width',value);},
      get height() {return size.height;},
      set height(value) {resize('height',value);},
      createImage:function() {
        if (retired || !live(captured) || !current()) throw fail('retired Canvas');
        return __container_new_image(function(callback) {
          scheduleImage(function() {
            if (!retired && live(captured) && current()) {
              __container_turn_scheduler.withOwner(captured.receiver,callback);
            }
          },0);
        },function(){return !retired && live(captured) && current();});
      },
      requestAnimationFrame:function(callback) {
        if (typeof callback !== 'function') throw new TypeError('requestAnimationFrame requires a function');
        if (retired || !live(captured) || !current()) throw fail('retired Canvas');
        if (frameCount >= MAX_PENDING) throw fail('frame callback limit exceeded','ERR_RESOURCE_LIMIT');
        const id = ++frameSequence;
        frames[id] = {__proto__:null,canvas,callback,owner:captured,current};
        frameCount++;
        scheduleFrame();
        return id;
      },
      cancelAnimationFrame:function(id) { cancelFrame(canvas,id); },
      getContext:function(kind, attributes) {
        if (!live(captured)) return null;
        if (kind === 'experimental-webgl') kind = 'webgl';
        if (kind === 'experimental-webgl2') kind = 'webgl2';
        if (kind !== declared && !(declared === 'webgl' && kind === 'webgl2')) return null;
        if (selected) return selected === kind ? ctx : null;
        // Attribute getters can reenter getContext before registration finishes.
        selected = kind;
        try {
          // Resolve all user getters before committing an identity or acquiring
          // a GPU lease. A failed attempt must leave the node retryable.
          if (kind !== '2d') {
            if (attributes?.failIfMajorPerformanceCaveat) return null;
            attributes = {
              __proto__:null, premultipliedAlpha:attributes?.premultipliedAlpha,
              depth:attributes?.depth, stencil:attributes?.stencil, antialias:attributes?.antialias
            };
          }
          const registration = context(canvasId,receiver,details.generation);
          if (kind === '2d') {
            ctx = __container_canvas_context_impl(canvasId,size,registration,schedule);
            __host_define(ctx,'canvas',{__proto__:null,value:canvas,enumerable:true});
          } else {
            const presentation = webglPresentation(registration);
            ctx = kind === 'webgl2' ? __container_create_webgl2_context(canvas,attributes,presentation)
              : __container_create_webgl_context(canvas,presentation,false,attributes);
          }
          return ctx;
        } finally {
          if (!ctx) selected = undefined;
        }
      },
    };
    if (!stored) {
      if (cache.keys.length === nodeCacheLimit) {
        delete cache.values[cache.keys[0]];
        splice(cache.keys,0,1);
      }
      push(cache.keys,key);
    }
    put(cache.values,key,{generation:details.generation,canvas:canvas});
    return canvas;
  }
  function draw(context, options, callback, settle, packed) {
    if (retired || context.failure || !live(context.owner)) throw context.failure || fail('owned canvas receiver was retired');
    const ticket = 'canvas:' + __host_string(sequence + 1n);
    // All commands/options were already snapshotted by the common facade.
    // Callbacks stay inside this closure, outside request serialization.
    const request = {kind:'draw',context:context.id,ticket:ticket,
      owner:{pageId:context.owner.identity.pageId,scopeId:context.owner.identity.scopeId},
      receivers:proof(context.owner),options:{canvasId:options.canvasId,reserve:options.reserve,commands:options.commands}};
    if (context.generation !== undefined) {
      put(request.options,'width',options.width);
      put(request.options,'height',options.height);
      if (context.layer && __receiver_value(options,'gpuLayer') === true) put(request.options,'gpuLayer',true);
      const bitmaps = __receiver_value(options,'bitmaps');
      if (bitmaps) put(request.options,'bitmaps',bitmaps);
    }
    if (count >= MAX_PENDING) throw fail('owned canvas callback budget exceeded','ERR_RESOURCE_LIMIT');
    const prepared = prepareAppend(request, packed);
    let resolve, reject;
    const promise = new PromiseCtor(function(yes,no){resolve=yes;reject=no;});
    __host_define(promise,'constructor',{__proto__:null,value:undefined});
    // Legacy callback callers may ignore the compatibility Promise extension.
    // Both constructors are intrinsic: the own undefined constructor also
    // excludes mutable Promise species from the retained then operation.
    then(promise,undefined,function(){});
    put(pending,ticket,{__proto__:null,resolve:resolve,reject:reject,callback:callback,owner:context.owner,node:context.generation!==undefined,settle:settle});count += 1;
    commitAppend(prepared);
    return promise;
  }
  function capture(request) {
    const cursor = integer(__receiver_value(request,'after'));
    let acknowledged = 0;
    while (acknowledged < queued.length && queued[acknowledged].sequence <= cursor) {
      const entry = queued[acknowledged++];
      bytes -= entry.bytes;
      items -= entry.items;
    }
    if (acknowledged) splice(queued,0,acknowledged);
    // This capture runs after the engine has drained the turn's promise jobs.
    // Only retained recorder closures run here, never application callbacks.
    const ready = splice(dirty,0,dirty.length);
    let defer = false;
    for (let i=0;i<ready.length;i++) {
      const entry = ready[i];
      if (live(entry.owner)) {
        try { entry.flush(); }
        catch (error) {
          defer = true;
          then(errorCheckpoint,function(){__container_report_error(error);});
        }
      }
    }
    if (defer) return '{"requests":[],"defer":true}';
    let result = prefix;
    for (let i=0;i<queued.length;i++) result += (i ? ',' : '') + queued[i].json;
    return result + suffix;
  }

  function deliver(payload) {
    const ticket=__receiver_value(payload,'ticket'),record=__receiver_value(pending,ticket);
    if(retired)return false;
    if(!record)return __receiver_value(delivered,ticket) === true;
    delete pending[ticket];count -= 1;
    put(delivered,ticket,true);push(deliveredOrder,ticket);
    if(deliveredOrder.length>MAX_PENDING){delete delivered[deliveredOrder[0]];splice(deliveredOrder,0,1);}
    const error=__receiver_value(payload,'error');
    const alive=!!live(record.owner);
    if(record.settle && alive) record.settle(error==null);
    if(error!=null) {
      const failure=parse(__receiver_snapshot_json(error));
      record.reject(failure);
      if(record.node && alive && failure.code!=='ERR_CANCELLED') __container_report_error(failure);
    }
    else if(!alive)record.reject(fail('owned canvas receiver was retired before delivery'));
    else {
      const result=parse(__receiver_snapshot_json(__receiver_value(payload,'result')));
      record.resolve(result);
      if(typeof record.callback==='function')try{__container_turn_scheduler.withOwner(record.owner.receiver,function(){apply(record.callback,undefined,[result]);});}
      catch(error){try{__container_report_error(error);}catch(_){}}
    }
    return true;
  }
  function retire() {
    retired=true;splice(queued,0,queued.length);bytes=0;items=0;
    splice(dirty,0,dirty.length);
    visibility(false);
    const ids=__host_keys(frames);
    for(let i=0;i<ids.length;i++)delete frames[ids[i]];
    frameCount=0;
    const keys=__host_keys(pending);
    for(let i=0;i<keys.length;i++){const record=__receiver_value(pending,keys[i]);delete pending[keys[i]];record.reject(fail('owned canvas realm was retired'));}
    count=0;
    const receipts=__host_keys(delivered);
    for(let i=0;i<receipts.length;i++)delete delivered[receipts[i]];
    splice(deliveredOrder,0,deliveredOrder.length);
  }
  return {context:context,node:node,draw:draw,capture:capture,deliver:deliver,retire:retire,visibility:visibility,enable:function(){session=true;}};
})();
