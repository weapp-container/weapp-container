// Bootstrap runs before guest code. Only the private context closure retains the bridge.
const __container_native_webgl = globalThis.__container_host_webgl;
const __container_native_encode = globalThis.__container_host_encode;
delete globalThis.__container_host_webgl;
delete globalThis.__container_host_encode;

const __container_open_native_gl = (function() {
  const Bytes = Uint8Array;
  const Values = Float64Array;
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
    // 私有绑定表和 uniform 数据不得经过客体安装的原型 setter。
    const textureUnits = [];
    const limit = host.maxTextureImageUnits | 0 || 8;
    for (let i = 0; i < limit; i++) push(textureUnits, null);
    // Reusable scratch buffer for binary clear, draw and texture patch commands.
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
        const prepared = __webgl_preprocess(source, true);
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
    // Attaching a target and generating mipmaps share the same base image.
    function syncColor(gl, color, attachment, plane) {
      const upload = !uploaded(color);
      const image = {
        id:color.id, unit:0, allocVersion:color.allocVersion, dataVersion:color.dataVersion,
        width:color.width, height:color.height, min:gl.NEAREST, mag:gl.NEAREST,
        wrapS:gl.CLAMP_TO_EDGE, wrapT:gl.CLAMP_TO_EDGE, upload:upload ? 0 : null
      };
      const command = attachment
        ? {op:'target', id:attachment.id, depth:plane ? plane.id : null, color:image}
        : {op:'mipmap', color:image};
      if ((upload && !color.data) || !invoke(__receiver_snapshot_json(command), upload ? [color.data.buffer] : [])) return false;
      if (upload) mapSet(uploadedTextures, color.id, {allocVersion:color.allocVersion, dataVersion:color.dataVersion});
      return true;
    }
    function writeFace(o, face) {
      cmdView.setUint16(o, face.func, true);
      cmdView.setUint16(o + 2, face.fail, true);
      cmdView.setUint16(o + 4, face.depthFail, true);
      cmdView.setUint16(o + 6, face.pass, true);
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
      let units = 0, textureCount = 0, uniformFloats = 0;
      for (let i = 0; i < uniformCount; i++) {
        const input = state.linked.uniforms[i];
        const entry = state.uniforms[input.name];
        uniformFloats += entry.data.length;
        if (input.type !== 'sampler2D') continue;
        for (let j = 0; j < entry.data.length; j++) {
          const unit = entry.data[j];
          if (units & (1 << unit)) continue;
          units |= 1 << unit;
          textureCount++;
        }
      }
      const index = state.indices;
      if (index && !index.buffer.data) return false;
      const estimated = 160 + (state.front ? 19 : 0) + attrCount * 40 + textureCount * 56 + uniformCount * 4 + uniformFloats * 4;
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
        | (state.blendEnabled ? 32 : 0)
        | (state.front ? 64 : 0);
      const cm = state.colorMask;
      const cmBits = (cm[0] ? 1 : 0) | (cm[1] ? 2 : 0) | (cm[2] ? 4 : 0) | (cm[3] ? 8 : 0);
      cmdView.setUint8(o++, flags);
      cmdView.setUint8(o++, cmBits);
      cmdView.setUint8(o++, attrCount);
      cmdView.setUint8(o++, textureCount);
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
      if (state.front) {
        cmdView.setUint8(o++, state.front.ref);
        cmdView.setUint8(o++, state.front.compareMask);
        cmdView.setUint8(o++, state.front.writeMask);
        writeFace(o, state.front);
        writeFace(o + 8, state.back);
        o += 16;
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
      // Scalar and array samplers can alias a unit. Emit one descriptor per
      // referenced unit, directly from the context's private bindings.
      for (let unit = 0; units; unit++, units >>>= 1) {
        if (!(units & 1)) continue;
        const bound = state.textures[unit];
        if (bound && state.target?.color === bound) return false;
        const complete = __webgl_texture_complete(bound) &&
          (bound.type !== 5126 || (bound.minFilter === 9728 && bound.magFilter === 9728));
        const t = complete ? bound : black;
        let slot = -1;
        if (!uploaded(t)) {
          if (!t.data) return false;
          slot = upload(t.data);
          push(pendingTextures, { id: t.id, allocVersion: t.allocVersion, dataVersion: t.dataVersion });
        }
        cmdView.setUint32(o, unit, true); o += 4;
        cmdView.setUint32(o, t.id, true); o += 4;
        writeU64(o, t.allocVersion); o += 8;
        writeU64(o, t.dataVersion); o += 8;
        cmdView.setInt32(o, slot, true); o += 4;
        cmdView.setUint8(o++, t.type === 5126 ? 1 : 0);
        cmdView.setUint8(o++, 0); cmdView.setUint8(o++, 0); cmdView.setUint8(o++, 0);
        cmdView.setInt32(o, t.width, true); o += 4;
        cmdView.setInt32(o, t.height, true); o += 4;
        cmdView.setUint32(o, t.minFilter, true); o += 4;
        cmdView.setUint32(o, t.magFilter, true); o += 4;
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
          const version = pendingTextures[i];
          mapSet(uploadedTextures, version.id, version);
        }
      }
      return ok;
    }
    return {
      renderer: host.renderer, layer: host.layer === true,
      present: host.present,
      maxVertexTextureImageUnits: host.maxVertexTextureImageUnits | 0,
      textureUnits,
      zeroes: n => new Values(n),
      maxTextureSize: host.maxTextureSize | 0 || 2048,
      expose, lookup, compile, link, draw, uploaded, syncColor,
      allocateDepth(id, width, height, format) { return invoke(__receiver_snapshot_json({op:'depth', id, width, height, format}), []); },
      deleteDepth(id) { invoke(__receiver_snapshot_json({op:'deletedepth', id}), []); },
      deleteTarget(id) { invoke(__receiver_snapshot_json({op:'deletetarget', id}), []); },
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
        // Only a confirmed patch transfers ownership of untouched texels to
        // the GPU. Never replay a stale CPU image on a later draw or attach.
        texture.data = null;
        texture.resident = true;
        texture.dataVersion = version;
        mapGet(uploadedTextures, texture.id).dataVersion = version;
        return true;
      },
      remove(program) { invoke(__receiver_snapshot_json({op:'delete',program}), []); },
      deleteBuffer(id) { mapDelete(uploadedBuffers, id); invoke(__receiver_snapshot_json({op:'deletebuffer',id}), []); },
      deleteTexture(id) { mapDelete(uploadedTextures, id); invoke(__receiver_snapshot_json({op:'deletetexture',id}), []); },
      finish() { invoke('{"op":"finish"}', []); },
      flush() { invoke('{"op":"flush"}', []); },
      resize(width, height, antialias, stencil) { return invoke(__receiver_snapshot_json({ op: 'resize', width, height, antialias, stencil }), []); },
      clear(mask, color, depth, depthMask, colorMask, scissor, target, stencil, writeMask) {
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
        cmdView.setUint8(o++, stencil);
        cmdView.setUint8(o++, writeMask);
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
