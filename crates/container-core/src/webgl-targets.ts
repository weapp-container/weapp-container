// Framebuffer and attachment state is local to a context. The hardware path
// owns its GPU allocations; the rasterizer draws into the texture's base image.
const __container_webgl_targets = (function() {
  const Registry = WeakMap;
  const get = Function.call.bind(Registry.prototype.get);
  const set = Function.call.bind(Registry.prototype.set);
  const Depth = Uint16Array, PackedDepth = Uint32Array, Stencil = Uint8Array;
  return function(gl, fail, bind, version2, native) {
    const handles = native ? null : new Registry();
    const records = native ? null : new Registry();
    const lookup = native ? native.lookup : handle => get(records, handle);
    const expose = native ? native.expose : function(record) {
      if (!record) return null;
      let handle = get(handles, record);
      if (!handle) {
        handle = {};
        set(handles, record, handle);
        set(records, handle, record);
      }
      return handle;
    };
    let next = 1, current = null, reader = null, renderbuffer = null;
    function validTarget(target) {
      return target === gl.FRAMEBUFFER || (version2 && (target === gl.READ_FRAMEBUFFER || target === gl.DRAW_FRAMEBUFFER));
    }
    function bound(target) {
      return version2 && target === gl.READ_FRAMEBUFFER ? reader : current;
    }
    function record(handle, kind) {
      const item = lookup(handle);
      return item && item.__kind === kind && !item.deleted ? item : null;
    }
    function invalidate(fbo) {
      if (fbo.ready && native) native.deleteTarget(fbo.id);
      fbo.ready = false;
    }
    // WebGL 1 exposes three independent logical binding points. While more
    // than one is populated the framebuffer is unsupported and the last
    // unambiguous binding still determines bit queries. In 2, packed is
    // shorthand for setting both bindings to the same image.
    function conflict(fbo) {
      return version2
        ? fbo.depth && fbo.stencil && fbo.depth !== fbo.stencil
        : (fbo.depth && fbo.stencil) || (fbo.packed && (fbo.depth || fbo.stencil));
    }
    function depthBits(fbo) {
      if (!version2 && conflict(fbo)) return fbo.lastDepth;
      return fbo.packed?.depthBits || fbo.depth?.depthBits || 0;
    }
    function stencilBits(fbo) {
      if (!version2 && conflict(fbo)) return fbo.lastStencil;
      return fbo.packed?.stencilBits || fbo.stencil?.stencilBits || 0;
    }
    function binding(glPoint) {
      if (glPoint === gl.DEPTH_ATTACHMENT) return 'depth';
      if (glPoint === gl.STENCIL_ATTACHMENT) return 'stencil';
      if (glPoint === gl.DEPTH_STENCIL_ATTACHMENT) return 'packed';
      return null;
    }
    function status(target = current) {
      if (!target) return gl.FRAMEBUFFER_COMPLETE;
      if (conflict(target)) return gl.FRAMEBUFFER_UNSUPPORTED;
      const color = target.color, depth = target.packed || target.depth || target.stencil;
      if ((target.packed && (!depth.depthBits || !depth.stencilBits))
        || (target.depth && (!depth.depthBits || (!version2 && depth.stencilBits)))
        || (target.stencil && (!depth.stencilBits || (!version2 && depth.depthBits)))) return gl.FRAMEBUFFER_INCOMPLETE_ATTACHMENT;
      if (!color) return depth ? gl.FRAMEBUFFER_UNSUPPORTED : gl.FRAMEBUFFER_INCOMPLETE_MISSING_ATTACHMENT;
      if (!color.width || !color.height || (depth && (!depth.width || !depth.height))) return gl.FRAMEBUFFER_INCOMPLETE_ATTACHMENT;
      if (color.type !== gl.UNSIGNED_BYTE || color.format !== gl.RGBA) return gl.FRAMEBUFFER_UNSUPPORTED;
      if (depth && (color.width !== depth.width || color.height !== depth.height)) return gl.FRAMEBUFFER_INCOMPLETE_DIMENSIONS;
      if (!native) return gl.FRAMEBUFFER_COMPLETE;
      const depthVersion = depth ? depth.version : 0;
      if (target.ready && target.allocation === color.allocVersion && target.depthVersion === depthVersion && color.resident) return gl.FRAMEBUFFER_COMPLETE;
      if (!native.syncColor(gl, color, target, depth)) return gl.FRAMEBUFFER_UNSUPPORTED;
      // 此后只有 GPU 拥有完整像素。上传新的图像会清除此标记，局部修改只提交变化矩形。
      color.resident = true;
      color.data = null;
      target.ready = true;
      target.allocation = color.allocVersion;
      target.depthVersion = depthVersion;
      return gl.FRAMEBUFFER_COMPLETE;
    }
    gl.createFramebuffer = () => expose({__kind:'framebuffer', id:next++, color:null, depth:null, stencil:null, packed:null, lastDepth:0, lastStencil:0, ready:false, deleted:false});
    gl.createRenderbuffer = () => expose({__kind:'renderbuffer', id:next++, width:0, height:0, format:gl.RGBA4, depthBits:0, stencilBits:0, version:0, attachments:0, deleted:false});
    gl.bindFramebuffer = function(target, handle) {
      if (!validTarget(target)) return fail(gl.INVALID_ENUM);
      const fbo = record(handle, 'framebuffer');
      if (handle != null && !fbo) return fail(gl.INVALID_OPERATION);
      if (!version2 || target !== gl.DRAW_FRAMEBUFFER) reader = fbo;
      if (!version2 || target !== gl.READ_FRAMEBUFFER) {
        current = fbo;
        bind(fbo);
      }
    };
    gl.bindRenderbuffer = function(target, handle) {
      if (target !== gl.RENDERBUFFER) return fail(gl.INVALID_ENUM);
      const rb = record(handle, 'renderbuffer');
      if (handle != null && !rb) return fail(gl.INVALID_OPERATION);
      renderbuffer = rb;
    };
    gl.renderbufferStorage = function(target, format, width, height) {
      const packed = format === gl.DEPTH_STENCIL || (version2 && format === gl.DEPTH24_STENCIL8);
      const depthBits = packed ? 24 : format === gl.DEPTH_COMPONENT16 ? 16 : 0;
      const stencilBits = packed || format === gl.STENCIL_INDEX8 ? 8 : 0;
      if (target !== gl.RENDERBUFFER || (!depthBits && !stencilBits)) return fail(gl.INVALID_ENUM);
      if (!renderbuffer) return fail(gl.INVALID_OPERATION);
      width |= 0; height |= 0;
      if (width < 0 || height < 0 || width > 2048 || height > 2048) return fail(gl.INVALID_VALUE);
      if (native) {
        if (!native.allocateDepth(renderbuffer.id, width, height, packed ? "packed" : stencilBits ? "stencil8" : "depth16")) return fail(gl.OUT_OF_MEMORY);
      } else {
        // Reallocation replaces the image shared by all attached framebuffers.
        const count = width * height;
        const Type = packed ? PackedDepth : Depth;
        if (!depthBits) renderbuffer.data = null;
        else {
          if (renderbuffer.data?.length !== count || renderbuffer.depthBits !== depthBits) renderbuffer.data = new Type(count);
          renderbuffer.data.fill(packed ? 16777215 : 65535);
        }
        if (!stencilBits) renderbuffer.stencil = null;
        else if (renderbuffer.stencil?.length !== count) renderbuffer.stencil = new Stencil(count);
        else renderbuffer.stencil.fill(0);
      }
      renderbuffer.format = format;
      renderbuffer.depthBits = depthBits;
      renderbuffer.stencilBits = stencilBits;
      renderbuffer.width = width;
      renderbuffer.height = height;
      renderbuffer.version++;
    };
    gl.getRenderbufferParameter = function(target, name) {
      if (target !== gl.RENDERBUFFER) return fail(gl.INVALID_ENUM);
      if (!renderbuffer) return fail(gl.INVALID_OPERATION);
      switch (name) {
        case gl.RENDERBUFFER_WIDTH: return renderbuffer.width;
        case gl.RENDERBUFFER_HEIGHT: return renderbuffer.height;
        case gl.RENDERBUFFER_INTERNAL_FORMAT: return renderbuffer.format;
        case gl.RENDERBUFFER_DEPTH_SIZE: return renderbuffer.width && renderbuffer.height ? renderbuffer.depthBits : 0;
        case gl.RENDERBUFFER_STENCIL_SIZE: return renderbuffer.width && renderbuffer.height ? renderbuffer.stencilBits : 0;
        default: return fail(gl.INVALID_ENUM);
      }
    };
    gl.framebufferTexture2D = function(target, attachment, textarget, handle, level) {
      const fbo = bound(target);
      if (!validTarget(target) || attachment !== gl.COLOR_ATTACHMENT0 || textarget !== gl.TEXTURE_2D) return fail(gl.INVALID_ENUM);
      if ((level | 0) !== 0) return fail(gl.INVALID_VALUE);
      const texture = record(handle, 'texture');
      if (!fbo || (handle != null && !texture)) return fail(gl.INVALID_OPERATION);
      attach(fbo, 'color', texture);
    };
    gl.framebufferRenderbuffer = function(target, attachment, rbTarget, handle) {
      const fbo = bound(target);
      const slot = binding(attachment);
      if (!validTarget(target) || !slot || rbTarget !== gl.RENDERBUFFER) return fail(gl.INVALID_ENUM);
      const rb = record(handle, 'renderbuffer');
      if (!fbo || (handle != null && !rb)) return fail(gl.INVALID_OPERATION);
      if (version2 && slot === 'packed') {
        attach(fbo, 'depth', rb);
        attach(fbo, 'stencil', rb);
      } else attach(fbo, slot, rb);
    };
    gl.getFramebufferAttachmentParameter = function(target, attachment, name) {
      const fbo = bound(target);
      const slot = attachment === gl.COLOR_ATTACHMENT0 ? 'color' : binding(attachment);
      if (!validTarget(target) || !slot) return fail(gl.INVALID_ENUM);
      if (!fbo) return fail(gl.INVALID_OPERATION);
      const texture = attachment === gl.COLOR_ATTACHMENT0;
      const combined = version2 && slot === 'packed';
      if (combined && fbo.depth !== fbo.stencil) { fail(gl.INVALID_OPERATION); return null; }
      const item = combined ? fbo.depth : fbo[slot];
      if (!item && !version2 && name !== gl.FRAMEBUFFER_ATTACHMENT_OBJECT_TYPE) {
        fail(gl.INVALID_ENUM);
        return null;
      }
      switch (name) {
        case gl.FRAMEBUFFER_ATTACHMENT_OBJECT_TYPE: return item ? (texture ? gl.TEXTURE : gl.RENDERBUFFER) : gl.NONE;
        case gl.FRAMEBUFFER_ATTACHMENT_OBJECT_NAME: return expose(item);
        case gl.FRAMEBUFFER_ATTACHMENT_TEXTURE_LEVEL:
        case gl.FRAMEBUFFER_ATTACHMENT_TEXTURE_CUBE_MAP_FACE:
          if (!item || !texture) return fail(gl.INVALID_ENUM);
          return 0;
        default: return fail(gl.INVALID_ENUM);
      }
    };
    gl.checkFramebufferStatus = function(target) {
      if (!validTarget(target)) { fail(gl.INVALID_ENUM); return 0; }
      return status(bound(target));
    };
    gl.deleteFramebuffer = function(handle) {
      if (handle == null) return;
      const fbo = lookup(handle);
      if (fbo?.__kind !== 'framebuffer') return fail(gl.INVALID_OPERATION);
      if (fbo.deleted) return;
      if (fbo === current) { current = null; bind(null); }
      if (fbo === reader) reader = null;
      attach(fbo, 'color', null);
      attach(fbo, 'depth', null);
      attach(fbo, 'stencil', null);
      attach(fbo, 'packed', null);
      fbo.deleted = true;
    };
    gl.deleteRenderbuffer = function(handle) {
      if (handle == null) return;
      const rb = lookup(handle);
      if (rb?.__kind !== 'renderbuffer') return fail(gl.INVALID_OPERATION);
      if (rb.deleted) return;
      if (rb === renderbuffer) renderbuffer = null;
      retire(rb, bufferSlots);
    };
    // Deletion retires a handle immediately. An unbound framebuffer still
    // owns the image, including its pixels, until it replaces or drops it.
    function releaseImage(slot, image) {
      if (native) {
        if (slot === 'color') native.deleteTexture(image.id);
        else native.deleteDepth(image.id);
      }
      image.data = null;
      if (slot === 'color') image.mipmap = false;
      else image.stencil = null;
    }
    function attach(fbo, slot, image) {
      const old = fbo[slot];
      if (old === image) return;
      if (!version2 && !conflict(fbo)) {
        fbo.lastDepth = depthBits(fbo);
        fbo.lastStencil = stencilBits(fbo);
      }
      invalidate(fbo);
      if (old && --old.attachments === 0 && old.deleted) releaseImage(slot, old);
      fbo[slot] = image;
      if (image) image.attachments++;
    }
    const colorSlots = ['color'], bufferSlots = ['depth', 'stencil', 'packed'];
    function retire(image, slots) {
      for (const slot of slots) {
        if (current && current[slot] === image) attach(current, slot, null);
        if (reader && reader[slot] === image) attach(reader, slot, null);
      }
      image.deleted = true;
      if (!image.attachments) releaseImage(slots[0], image);
    }
    gl.isFramebuffer = handle => !!record(handle, 'framebuffer');
    gl.isRenderbuffer = handle => !!record(handle, 'renderbuffer');
    return {
      expose, lookup, status, depthBits, stencilBits,
      reader() { return reader; },
      deleteTexture(texture) { retire(texture, colorSlots); },
      depth() { return expose(renderbuffer); }
    };
  };
})();
