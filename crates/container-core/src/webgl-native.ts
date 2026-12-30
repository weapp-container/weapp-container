// Bootstrap runs before guest code. Only the private context closure retains the bridge.
const __container_native_webgl = globalThis.__container_host_webgl;
const __container_native_encode = globalThis.__container_host_encode;
delete globalThis.__container_host_webgl;
delete globalThis.__container_host_encode;

const __container_open_native_gl = (function() {
  const Bytes = Uint8Array;
  const BufCtor = ArrayBuffer;
  const ViewCtor = DataView;
  const parse = JSON.parse;
  const MapCtor = WeakMap;
  const NativeMap = Map;
  const get = Function.call.bind(WeakMap.prototype.get);
  const set = Function.call.bind(WeakMap.prototype.set);
  const mapGet = Function.call.bind(Map.prototype.get);
  const mapSet = Function.call.bind(Map.prototype.set);
  const mapDelete = Function.call.bind(Map.prototype.delete);
  const black = { id: 0, allocVersion: 1, dataVersion: 1, type: 5121, width: 1, height: 1,
    data: new Bytes([0, 0, 0, 255]), minFilter: 9728, magFilter: 9728, wrapS: 33071, wrapT: 33071 };

  return function(presentation, premultiplied) {
    if (typeof __container_native_webgl !== 'function') return null;
    const host = __container_native_webgl(presentation.context, presentation.layer === true, premultiplied);
    if (!host || typeof host.invoke !== 'function' || typeof host.invokeBin !== 'function') return null;
    const invoke = host.invoke;
    const invokeBin = host.invokeBin;
    const push = __container_canvas_intrinsics.append;
    // Reusable scratch buffer for zero-JSON binary command encoding (clear / draw).
    let cmdBuf = new BufCtor(4096);
    let cmdView = new ViewCtor(cmdBuf);
    function ensureCmd(needed) {
      if (needed <= cmdBuf.byteLength) return true;
      if (needed > 262144) return false;
      let next = cmdBuf.byteLength;
      while (next < needed) next *= 2;
      // Sizing precedes encoding, so no bytes from the previous packet are live.
      cmdBuf = new BufCtor(next);
      cmdView = new ViewCtor(cmdBuf);
      return true;
    }
    function writeU64(off, value) {
      const lo = value >>> 0;
      const hi = ((value - lo) / 4294967296) >>> 0;
      cmdView.setUint32(off, lo, true);
      cmdView.setUint32(off + 4, hi, true);
    }
    // Each context maps opaque guest handles to its own private records.
    const { expose, lookup } = __container_webgl_handles();
    const sources = new MapCtor();
    const uploadedBuffers = new NativeMap();
    const uploadedTextures = new NativeMap();
    function uploaded(texture) {
      const cached = mapGet(uploadedTextures, texture.id);
      return cached && cached.allocVersion === texture.allocVersion && cached.dataVersion === texture.dataVersion;
    }
    function compile(stage, source, es300 = false) {
      try {
        const prepared = __webgl_preprocess(source);
        if (prepared.error) return { ok: false, log: prepared.error };
        if (!es300 && /\bgl_(?:InstanceID|VertexID)\b/.test(prepared.text)) {
          return { ok: false, log: 'vertex and instance IDs require GLSL ES 3.00' };
        }
        const compiled = parse(invoke(__receiver_snapshot_json({ op:'compile', vertex:stage==='vertex', source:prepared.text }), []));
        if (compiled.ok) set(sources, compiled, prepared.text);
        return compiled;
      } catch (error) {
        return { ok: false, log: error?.message || 'GLSL compilation failed' };
      }
    }
    function link(vertex, fragment, bindings) {
      if (!vertex.ok || !fragment.ok) return {ok:false, log:'Cannot link an uncompiled shader'};
      return parse(invoke(__receiver_snapshot_json({ op:'link', vertex:get(sources,vertex), fragment:get(sources,fragment), bindings }), []));
    }
    // Targets are local to this native context, just like texture handles.
    function installTargets(gl, fail, bind) {
      let next = 1, current = null, renderbuffer = null;
      function record(handle, kind) {
        const item = lookup(handle);
        return item && item.__kind === kind && !item.deleted ? item : null;
      }
      function invalidate(fbo) {
        if (fbo.ready) invoke(__receiver_snapshot_json({op:'deletetarget', id:fbo.id}), []);
        fbo.ready = false;
      }
      function status() {
        if (!current) return gl.FRAMEBUFFER_COMPLETE;
        const color = current.color, depth = current.depth;
        if (!color || color.deleted) return depth && !depth.deleted ? gl.FRAMEBUFFER_UNSUPPORTED : gl.FRAMEBUFFER_INCOMPLETE_MISSING_ATTACHMENT;
        if (!color.width || !color.height || (depth && (depth.deleted || !depth.width || !depth.height))) return gl.FRAMEBUFFER_INCOMPLETE_ATTACHMENT;
        if (color.type !== gl.UNSIGNED_BYTE || color.format !== gl.RGBA) return gl.FRAMEBUFFER_UNSUPPORTED;
        if (depth && (color.width !== depth.width || color.height !== depth.height)) return gl.FRAMEBUFFER_INCOMPLETE_DIMENSIONS;
        const depthVersion = depth ? depth.version : 0;
        if (current.ready && current.allocation === color.allocVersion && current.depthVersion === depthVersion && color.resident) return gl.FRAMEBUFFER_COMPLETE;
        const upload = !uploaded(color);
        const spec = {op:'target', id:current.id, depth:depth ? depth.id : null, color:{
          id:color.id, unit:0, allocVersion:color.allocVersion, dataVersion:color.dataVersion,
          width:color.width, height:color.height, min:gl.NEAREST, mag:gl.NEAREST,
          wrapS:gl.CLAMP_TO_EDGE, wrapT:gl.CLAMP_TO_EDGE, upload:upload ? 0 : null
        }};
        if ((upload && !color.data) || !invoke(__receiver_snapshot_json(spec), upload ? [color.data.buffer] : [])) return gl.FRAMEBUFFER_UNSUPPORTED;
        mapSet(uploadedTextures, color.id, {allocVersion:color.allocVersion, dataVersion:color.dataVersion});
        // After attachment only the GPU owns the complete image.
        color.resident = true;
        color.data = null;
        current.ready = true;
        current.allocation = color.allocVersion;
        current.depthVersion = depthVersion;
        return gl.FRAMEBUFFER_COMPLETE;
      }
      gl.createFramebuffer = () => expose({__kind:'framebuffer', id:next++, color:null, depth:null, ready:false, deleted:false});
      gl.createRenderbuffer = () => expose({__kind:'renderbuffer', id:next++, width:0, height:0, version:0, deleted:false});
      gl.bindFramebuffer = function(target, handle) {
        if (target !== gl.FRAMEBUFFER) return fail(gl.INVALID_ENUM);
        const fbo = record(handle, 'framebuffer');
        if (handle != null && !fbo) return fail(gl.INVALID_OPERATION);
        current = fbo;
        bind(fbo);
      };
      gl.bindRenderbuffer = function(target, handle) {
        if (target !== gl.RENDERBUFFER) return fail(gl.INVALID_ENUM);
        const rb = record(handle, 'renderbuffer');
        if (handle != null && !rb) return fail(gl.INVALID_OPERATION);
        renderbuffer = rb;
      };
      gl.renderbufferStorage = function(target, format, width, height) {
        if (target !== gl.RENDERBUFFER || format !== gl.DEPTH_COMPONENT16) return fail(gl.INVALID_ENUM);
        if (!renderbuffer) return fail(gl.INVALID_OPERATION);
        width |= 0; height |= 0;
        if (width < 0 || height < 0 || width > 2048 || height > 2048) return fail(gl.INVALID_VALUE);
        if (!invoke(__receiver_snapshot_json({op:'depth', id:renderbuffer.id, width, height}), [])) return fail(gl.OUT_OF_MEMORY);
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
          case gl.RENDERBUFFER_INTERNAL_FORMAT: return gl.DEPTH_COMPONENT16;
          case gl.RENDERBUFFER_DEPTH_SIZE: return renderbuffer.width && renderbuffer.height ? 16 : 0;
          default: return fail(gl.INVALID_ENUM);
        }
      };
      gl.framebufferTexture2D = function(target, attachment, textarget, handle, level) {
        if (target !== gl.FRAMEBUFFER || attachment !== gl.COLOR_ATTACHMENT0 || textarget !== gl.TEXTURE_2D) return fail(gl.INVALID_ENUM);
        if ((level | 0) !== 0) return fail(gl.INVALID_VALUE);
        const texture = record(handle, 'texture');
        if (!current || (handle != null && !texture)) return fail(gl.INVALID_OPERATION);
        if (current.color !== texture) {
          invalidate(current);
          current.color = texture;
        }
      };
      gl.framebufferRenderbuffer = function(target, attachment, rbTarget, handle) {
        if (target !== gl.FRAMEBUFFER || attachment !== gl.DEPTH_ATTACHMENT || rbTarget !== gl.RENDERBUFFER) return fail(gl.INVALID_ENUM);
        const rb = record(handle, 'renderbuffer');
        if (!current || (handle != null && !rb)) return fail(gl.INVALID_OPERATION);
        if (current.depth !== rb) {
          invalidate(current);
          current.depth = rb;
        }
      };
      gl.getFramebufferAttachmentParameter = function(target, attachment, name) {
        if (target !== gl.FRAMEBUFFER || (attachment !== gl.COLOR_ATTACHMENT0 && attachment !== gl.DEPTH_ATTACHMENT)) return fail(gl.INVALID_ENUM);
        if (!current) return fail(gl.INVALID_OPERATION);
        const texture = attachment === gl.COLOR_ATTACHMENT0;
        const item = texture ? current.color : current.depth;
        const linked = item && !item.deleted;
        switch (name) {
          case gl.FRAMEBUFFER_ATTACHMENT_OBJECT_TYPE: return linked ? (texture ? gl.TEXTURE : gl.RENDERBUFFER) : gl.NONE;
          case gl.FRAMEBUFFER_ATTACHMENT_OBJECT_NAME: return linked ? expose(item) : null;
          case gl.FRAMEBUFFER_ATTACHMENT_TEXTURE_LEVEL:
          case gl.FRAMEBUFFER_ATTACHMENT_TEXTURE_CUBE_MAP_FACE:
            if (!linked || !texture) return fail(gl.INVALID_ENUM);
            return 0;
          default: return fail(gl.INVALID_ENUM);
        }
      };
      gl.checkFramebufferStatus = function(target) {
        if (target !== gl.FRAMEBUFFER) { fail(gl.INVALID_ENUM); return 0; }
        return status();
      };
      gl.deleteFramebuffer = function(handle) {
        if (handle == null) return;
        const fbo = lookup(handle);
        if (fbo?.__kind !== 'framebuffer') return fail(gl.INVALID_OPERATION);
        if (fbo.deleted) return;
        if (fbo === current) { current = null; bind(null); }
        invalidate(fbo);
        fbo.color = fbo.depth = null;
        fbo.deleted = true;
      };
      gl.deleteRenderbuffer = function(handle) {
        if (handle == null) return;
        const rb = lookup(handle);
        if (rb?.__kind !== 'renderbuffer') return fail(gl.INVALID_OPERATION);
        if (rb.deleted) return;
        if (rb === renderbuffer) renderbuffer = null;
        if (current && current.depth === rb) { current.depth = null; current.ready = false; }
        rb.deleted = true;
        invoke(__receiver_snapshot_json({op:'deletedepth', id:rb.id}), []);
      };
      gl.isFramebuffer = handle => !!record(handle, 'framebuffer');
      gl.isRenderbuffer = handle => !!record(handle, 'renderbuffer');
      return {
        status,
        depth() { return expose(renderbuffer); },
        uploaded,
        patch(texture, x, y, w, h, data) {
          const version = texture.dataVersion + 1;
          cmdView.setUint32(0, 0x00030157, true); // W, version 1, patch, no FBO
          cmdView.setUint32(4, texture.id, true);
          writeU64(8, texture.allocVersion);
          writeU64(16, version);
          cmdView.setInt32(24, x, true);
          cmdView.setInt32(28, y, true);
          cmdView.setInt32(32, w, true);
          cmdView.setInt32(36, h, true);
          if (!invokeBin(cmdBuf, 40, [data.buffer])) return false;
          // The confirmed GPU image now owns the untouched texels. A stale
          // CPU image must never overwrite them on the next draw or attach.
          texture.data = null;
          texture.resident = true;
          texture.dataVersion = version;
          mapGet(uploadedTextures, texture.id).dataVersion = version;
          return true;
        }
      };
    }
    function draw(state, instances) {
      const buffers = [];
      const pendingBuffers = [];
      const pendingTextures = [];
      function upload(bytes) {
        const raw = bytes.buffer;
        for (let i = 0; i < buffers.length; i++) if (buffers[i] === raw) return i;
        // Buffer and texture uploads are owned full-size copies in the facade.
        push(buffers, raw);
        return buffers.length - 1;
      }
      // Emit a buffer reference in place. Only successful draws make uploads
      // reusable, and interleaved attributes share a single upload slot.
      function writeBuffer(offset, buf) {
        const slot = mapGet(uploadedBuffers, buf.id) === buf.version ? -1 : upload(buf.data);
        if (slot >= 0) push(pendingBuffers, buf);
        cmdView.setUint32(offset, buf.id, true);
        writeU64(offset + 4, buf.version);
        cmdView.setInt32(offset + 12, slot, true);
      }
      const attrCount = state.linked.attributes.length;
      const uniformCount = state.linked.uniforms.length;
      const textures = [];
      let units = 0;
      let uniformFloats = 0;
      for (let i = 0; i < uniformCount; i++) {
        const input = state.linked.uniforms[i];
        const entry = state.uniforms[input.name];
        uniformFloats += entry.data.length;
        if (input.type !== 'sampler2D' || (units & (1 << entry.unit))) continue;
        units |= 1 << entry.unit;
        const bound = state.textures[entry.unit];
        if (bound && state.target?.color === bound) return false;
        const isFloat = bound?.type === 5126;
        // Resident FBO textures have no CPU byte array for the software sampler.
        const complete = bound?.resident
          ? (bound.mipmap || bound.minFilter <= 9729) &&
            ((__webgl_pot(bound.width) && __webgl_pot(bound.height)) ||
             (bound.minFilter <= 9729 && bound.wrapS === 33071 && bound.wrapT === 33071))
          : __webgl_texture_complete(bound) && (!isFloat || (bound.minFilter === 9728 && bound.magFilter === 9728));
        const texture = complete ? bound : black;
        const floatTex = texture.type === 5126;
        let uploadSlot = -1;
        if (!uploaded(texture)) {
          if (!texture.data) return false;
          uploadSlot = upload(texture.data);
          push(pendingTextures, [texture.id, texture.allocVersion, texture.dataVersion]);
        }
        push(textures, { unit: entry.unit, id: texture.id, allocVersion: texture.allocVersion, dataVersion: texture.dataVersion,
          upload: uploadSlot, float: floatTex, width: texture.width, height: texture.height,
          min: floatTex ? 9728 : 9728 + (texture.minFilter & 1), mag: floatTex ? 9728 : texture.magFilter,
          wrapS: texture.wrapS, wrapT: texture.wrapT });
      }
      const index = state.indices;
      if (index && !index.buffer.data) return false;
      const estimated = 160 + attrCount * 40 + textures.length * 56 + uniformCount * 4 + uniformFloats * 4;
      if (!ensureCmd(estimated)) return false;
      let o = 0;
      cmdView.setUint8(o++, 0x57); // 'W'
      cmdView.setUint8(o++, 1);    // version
      cmdView.setUint8(o++, 2);    // OP_DRAW
      cmdView.setUint8(o++, state.target ? 1 : 0);
      if (state.target) { cmdView.setUint32(o, state.target.id, true); o += 4; }
      cmdView.setUint32(o, state.linked.id, true); o += 4;
      cmdView.setUint32(o, state.mode, true); o += 4;
      cmdView.setInt32(o, state.first, true); o += 4;
      cmdView.setInt32(o, state.count, true); o += 4;
      cmdView.setInt32(o, instances, true); o += 4;
      cmdView.setFloat64(o, state.depthRange[0], true); o += 8;
      cmdView.setFloat64(o, state.depthRange[1], true); o += 8;
      cmdView.setInt32(o, state.viewport[0], true); o += 4;
      cmdView.setInt32(o, state.viewport[1], true); o += 4;
      cmdView.setInt32(o, state.viewport[2], true); o += 4;
      cmdView.setInt32(o, state.viewport[3], true); o += 4;
      const flags = (index ? 1 : 0)
        | (state.scissorEnabled ? 2 : 0)
        | (state.depthFunc != null ? 4 : 0)
        | (state.depthMask ? 8 : 0)
        | (state.cullEnabled ? 16 : 0)
        | (state.blendEnabled ? 32 : 0);
      const cm = state.colorMask;
      const cmBits = (cm[0] ? 1 : 0) | (cm[1] ? 2 : 0) | (cm[2] ? 4 : 0) | (cm[3] ? 8 : 0);
      cmdView.setUint8(o++, flags);
      cmdView.setUint8(o++, cmBits);
      cmdView.setUint8(o++, attrCount);
      cmdView.setUint8(o++, textures.length);
      cmdView.setUint16(o, uniformCount, true); o += 2;
      cmdView.setUint16(o, 0, true); o += 2;
      cmdView.setUint32(o, state.frontFace, true); o += 4;
      if (index) {
        writeBuffer(o, index.buffer); o += 16;
        cmdView.setInt32(o, index.offset, true); o += 4;
        cmdView.setUint32(o, index.type, true); o += 4;
      }
      if (state.scissorEnabled) {
        cmdView.setInt32(o, state.scissor[0], true); o += 4;
        cmdView.setInt32(o, state.scissor[1], true); o += 4;
        cmdView.setInt32(o, state.scissor[2], true); o += 4;
        cmdView.setInt32(o, state.scissor[3], true); o += 4;
      }
      if (state.depthFunc != null) { cmdView.setUint32(o, state.depthFunc, true); o += 4; }
      if (state.cullEnabled) { cmdView.setUint32(o, state.cullFace, true); o += 4; }
      if (state.blendEnabled) {
        cmdView.setUint32(o, state.blendSrcRgb, true); o += 4;
        cmdView.setUint32(o, state.blendDstRgb, true); o += 4;
        cmdView.setUint32(o, state.blendSrcA, true); o += 4;
        cmdView.setUint32(o, state.blendDstA, true); o += 4;
      }
      for (let i = 0; i < attrCount; i++) {
        const location = state.linked.attributes[i].location;
        const a = state.attribs[location];
        if (a.enabled && !a.buffer?.data) return false;
        cmdView.setUint32(o, location, true); o += 4;
        cmdView.setUint8(o++, a.enabled ? 1 : 0);
        cmdView.setUint8(o++, a.size);
        cmdView.setUint8(o++, a.normalized ? 1 : 0);
        cmdView.setUint8(o++, 0);
        cmdView.setUint32(o, a.type, true); o += 4;
        cmdView.setInt32(o, a.stride, true); o += 4;
        cmdView.setInt32(o, a.offset, true); o += 4;
        cmdView.setUint32(o, a.divisor || 0, true); o += 4;
        if (a.enabled) {
          writeBuffer(o, a.buffer); o += 16;
        } else {
          cmdView.setFloat32(o, a.value[0], true); o += 4;
          cmdView.setFloat32(o, a.value[1], true); o += 4;
          cmdView.setFloat32(o, a.value[2], true); o += 4;
          cmdView.setFloat32(o, a.value[3], true); o += 4;
        }
      }
      for (let i = 0; i < textures.length; i++) {
        const t = textures[i];
        cmdView.setUint32(o, t.unit, true); o += 4;
        cmdView.setUint32(o, t.id, true); o += 4;
        writeU64(o, t.allocVersion); o += 8;
        writeU64(o, t.dataVersion); o += 8;
        cmdView.setInt32(o, t.upload, true); o += 4;
        cmdView.setUint8(o++, t.float ? 1 : 0);
        cmdView.setUint8(o++, 0); cmdView.setUint8(o++, 0); cmdView.setUint8(o++, 0);
        cmdView.setInt32(o, t.width, true); o += 4;
        cmdView.setInt32(o, t.height, true); o += 4;
        cmdView.setUint32(o, t.min, true); o += 4;
        cmdView.setUint32(o, t.mag, true); o += 4;
        cmdView.setUint32(o, t.wrapS, true); o += 4;
        cmdView.setUint32(o, t.wrapT, true); o += 4;
      }
      for (let i = 0; i < uniformCount; i++) {
        const input = state.linked.uniforms[i];
        const { data, unit } = state.uniforms[input.name];
        const len = data.length;
        cmdView.setUint16(o, len, true); o += 2;
        cmdView.setUint8(o++, unit);
        cmdView.setUint8(o++, 0);
        for (let j = 0; j < len; j++) { cmdView.setFloat32(o, data[j], true); o += 4; }
      }
      const ok = invokeBin(cmdBuf, o, buffers);
      if (ok) {
        for (let i = 0; i < pendingBuffers.length; i++) mapSet(uploadedBuffers, pendingBuffers[i].id, pendingBuffers[i].version);
        for (let i = 0; i < pendingTextures.length; i++) {
          mapSet(uploadedTextures, pendingTextures[i][0], { allocVersion: pendingTextures[i][1], dataVersion: pendingTextures[i][2] });
        }
      }
      return ok;
    }
    return {
      renderer: host.renderer, layer: host.layer === true,
      present: host.present,
      maxVertexTextureImageUnits: host.maxVertexTextureImageUnits | 0,
      maxTextureSize: host.maxTextureSize | 0 || 2048,
      expose, lookup, compile, link, draw, installTargets,
      remove(program) { invoke(__receiver_snapshot_json({op:'delete',program}), []); },
      deleteBuffer(id) { mapDelete(uploadedBuffers, id); invoke(__receiver_snapshot_json({op:'deletebuffer',id}), []); },
      deleteTexture(id) { mapDelete(uploadedTextures, id); invoke(__receiver_snapshot_json({op:'deletetexture',id}), []); },
      finish() { invoke('{"op":"finish"}', []); },
      flush() { invoke('{"op":"flush"}', []); },
      resize(width, height) { return invoke(__receiver_snapshot_json({ op: 'resize', width, height }), []); },
      clear(mask, color, depth, depthMask, colorMask, scissor, target) {
        let o = 0;
        cmdView.setUint8(o++, 0x57);
        cmdView.setUint8(o++, 1);
        cmdView.setUint8(o++, 1); // OP_CLEAR
        cmdView.setUint8(o++, target ? 1 : 0);
        if (target) { cmdView.setUint32(o, target.id, true); o += 4; }
        cmdView.setUint32(o, mask >>> 0, true); o += 4;
        cmdView.setFloat32(o, color[0], true); o += 4;
        cmdView.setFloat32(o, color[1], true); o += 4;
        cmdView.setFloat32(o, color[2], true); o += 4;
        cmdView.setFloat32(o, color[3], true); o += 4;
        cmdView.setFloat32(o, depth, true); o += 4;
        cmdView.setUint8(o++, depthMask ? 1 : 0);
        cmdView.setUint8(o++, colorMask[0] ? 1 : 0);
        cmdView.setUint8(o++, colorMask[1] ? 1 : 0);
        cmdView.setUint8(o++, colorMask[2] ? 1 : 0);
        cmdView.setUint8(o++, colorMask[3] ? 1 : 0);
        cmdView.setUint8(o++, scissor ? 1 : 0);
        cmdView.setUint16(o, 0, true); o += 2;
        if (scissor) {
          cmdView.setInt32(o, scissor[0], true); o += 4;
          cmdView.setInt32(o, scissor[1], true); o += 4;
          cmdView.setInt32(o, scissor[2], true); o += 4;
          cmdView.setInt32(o, scissor[3], true); o += 4;
        }
        return invokeBin(cmdBuf, o, []);
      },
      read(target, rect) {
        const bytes = invoke(rect ? __receiver_snapshot_json({op:'readtarget', id:target ? target.id : 0, rect}) : '{"op":"read"}', []);
        return bytes ? new Bytes(bytes) : null;
      }
    };
  };
})();
