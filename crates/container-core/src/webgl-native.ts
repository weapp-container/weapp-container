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
  const min = Math.min, max = Math.max;
  const black = { id: 0, allocVersion: 1, dataVersion: 1, type: 5121, width: 1, height: 1,
    data: new Bytes([0, 0, 0, 255]), minFilter: 9728, magFilter: 9728, wrapS: 33071, wrapT: 33071 };

  return function(presentation, premultiplied) {
    const size = presentation.size;
    const host = __container_native_webgl(presentation.context, presentation.layer, !!premultiplied);
    if (!host) return null;
    const invoke = host.invoke;
    const invokeBin = host.invokeBin;
    const push = __container_canvas_intrinsics.append;
    // 私有绑定表和 uniform 数据不得经过客体安装的原型 setter。
    const textureUnits = [];
    const limit = host.maxTextureImageUnits | 0 || 8;
    for (let i = 0; i < limit; i++) push(textureUnits, null);
    // Reusable scratch buffer for zero-JSON binary command encoding (clear / draw).
    let cmdBuf = new BufCtor(65536);
    let cmdView = new ViewCtor(cmdBuf);
    function ensureCmd(needed) {
      if (needed <= cmdBuf.byteLength) return true;
      if (needed > 262144) return false;
      let next = cmdBuf.byteLength;
      while (next < needed) next *= 2;
      if (next > 262144) next = 262144;
      const grown = new BufCtor(next);
      new Bytes(grown).set(new Bytes(cmdBuf));
      cmdBuf = grown;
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
    const handles = new MapCtor(), records = new MapCtor();
    const sources = new MapCtor();
    const uploadedBuffers = new NativeMap();
    const uploadedTextures = new NativeMap();
    function expose(record) {
      if (!record) return null;
      let handle = get(handles, record);
      if (!handle) {
        handle = {};
        set(handles, record, handle);
        set(records, handle, record);
      }
      return handle;
    }
    function compile(stage, source, modern) {
      try {
        const prepared = __webgl_preprocess(source, true);
        if (prepared.error) return { ok: false, log: prepared.error };
        if (!modern && /\bgl_InstanceID\b/.test(prepared.text)) return { ok:false, log:"gl_InstanceID requires GLSL ES 3.00" };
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
    // 绑定离屏目标与生成 mip 链都使用调用当时的基级。已驻留的颜色附件不读回。
    function syncColor(gl, color, attachment, plane) {
      const cached = mapGet(uploadedTextures, color.id);
      const upload = !cached || cached.allocVersion !== color.allocVersion || cached.dataVersion !== color.dataVersion;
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
      function bufferRef(buf) {
        if (!buf?.data || !buf.id || !buf.version) return null;
        if (mapGet(uploadedBuffers, buf.id) === buf.version) {
          return { id: buf.id, version: buf.version, upload: -1 };
        }
        const slot = upload(buf.data);
        push(pendingBuffers, [buf.id, buf.version]);
        return { id: buf.id, version: buf.version, upload: slot };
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
        if (input.type !== 'sampler2D') continue;
        for (let j = 0; j < entry.data.length; j++) {
          const unit = entry.data[j];
          if (units & (1 << unit)) continue;
          units |= 1 << unit;
          const bound = state.textures[unit];
          if (bound && state.target?.color === bound) return false;
          const isFloat = bound?.type === 5126;
          const complete = __webgl_texture_complete(bound) && (!isFloat || (bound.minFilter === 9728 && bound.magFilter === 9728));
          const texture = complete ? bound : black;
          const floatTex = texture.type === 5126;
          const cached = mapGet(uploadedTextures, texture.id);
          const ready = cached && cached.allocVersion === texture.allocVersion && cached.dataVersion === texture.dataVersion;
          let uploadSlot = -1;
          if (!ready) {
            uploadSlot = upload(texture.data);
            push(pendingTextures, [texture.id, texture.allocVersion, texture.dataVersion]);
          }
          push(textures, { unit, id: texture.id, allocVersion: texture.allocVersion, dataVersion: texture.dataVersion,
            upload: uploadSlot, float: floatTex, width: texture.width, height: texture.height,
            min: texture.minFilter, mag: texture.magFilter,
            wrapS: texture.wrapS, wrapT: texture.wrapT });
        }
      }
      const index = state.indices;
      let indexRef = null;
      if (index) {
        const ref = bufferRef(index.buffer);
        if (!ref) return false;
        indexRef = ref;
      }
      const attrRefs = [];
      for (let i = 0; i < attrCount; i++) {
        const input = state.linked.attributes[i];
        const a = state.attribs[input.location];
        let ref = null;
        if (a.enabled) {
          ref = bufferRef(a.buffer);
          if (!ref) return false;
        }
        push(attrRefs, [input.location, a, ref]);
      }
      const estimated = 160 + (state.front ? 19 : 0) + attrCount * 40 + textures.length * 56 + uniformCount * 4 + uniformFloats * 4;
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
      const flags = (indexRef ? 1 : 0)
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
      cmdView.setUint8(o++, textures.length);
      cmdView.setUint16(o, uniformCount, true); o += 2;
      cmdView.setUint16(o, 0, true); o += 2;
      cmdView.setUint32(o, state.frontFace, true); o += 4;
      if (indexRef) {
        cmdView.setUint32(o, indexRef.id, true); o += 4;
        writeU64(o, indexRef.version); o += 8;
        cmdView.setInt32(o, indexRef.upload, true); o += 4;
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
        const [location, a, ref] = attrRefs[i];
        cmdView.setUint32(o, location, true); o += 4;
        cmdView.setUint8(o++, ref ? 1 : 0);
        cmdView.setUint8(o++, a.size);
        cmdView.setUint8(o++, a.normalized ? 1 : 0);
        cmdView.setUint8(o++, 0);
        cmdView.setUint32(o, a.type, true); o += 4;
        cmdView.setInt32(o, a.stride, true); o += 4;
        cmdView.setInt32(o, a.offset, true); o += 4;
        cmdView.setUint32(o, a.divisor || 0, true); o += 4;
        if (ref) {
          cmdView.setUint32(o, ref.id, true); o += 4;
          writeU64(o, ref.version); o += 8;
          cmdView.setInt32(o, ref.upload, true); o += 4;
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
        for (let i = 0; i < pendingBuffers.length; i++) mapSet(uploadedBuffers, pendingBuffers[i][0], pendingBuffers[i][1]);
        for (let i = 0; i < pendingTextures.length; i++) {
          mapSet(uploadedTextures, pendingTextures[i][0], { allocVersion: pendingTextures[i][1], dataVersion: pendingTextures[i][2] });
        }
      }
      return ok;
    }
    return {
      renderer: host.renderer, layer: host.layer,
      maxVertexTextureImageUnits: host.maxVertexTextureImageUnits | 0,
      textureUnits,
      zeroes: n => new Values(n),
      maxTextureSize: host.maxTextureSize | 0 || 2048,
      expose, compile, link, draw, syncColor,
      allocateDepth(id, width, height, format) { return invoke(__receiver_snapshot_json({op:'depth', id, width, height, format}), []); },
      deleteDepth(id) { invoke(__receiver_snapshot_json({op:'deletedepth', id}), []); },
      deleteTarget(id) { invoke(__receiver_snapshot_json({op:'deletetarget', id}), []); },
      patch(texture, x, y, w, h, data) {
        const version = texture.dataVersion + 1;
        if (!invoke(__receiver_snapshot_json({op:'patchtexture', id:texture.id, version, rect:[x,y,w,h]}), [data.buffer])) return false;
        texture.dataVersion = version;
        mapSet(uploadedTextures, texture.id, {allocVersion:texture.allocVersion, dataVersion:version});
        return true;
      },
      remove(program) { invoke(__receiver_snapshot_json({op:'delete',program}), []); },
      deleteBuffer(id) { mapDelete(uploadedBuffers, id); invoke(__receiver_snapshot_json({op:'deletebuffer',id}), []); },
      deleteTexture(id) { mapDelete(uploadedTextures, id); invoke(__receiver_snapshot_json({op:'deletetexture',id}), []); },
      finish() { invoke('{"op":"finish"}', []); },
      flush() { invoke('{"op":"flush"}', []); },
      lookup(handle) { return get(records, handle); },
      // Capture reads private node dimensions, never guest canvas accessors.
      width() { return max(0, min(2048, size.width | 0)); },
      height() { return max(0, min(2048, size.height | 0)); },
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
