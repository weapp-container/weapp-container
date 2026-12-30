// WebGL 2 subset on the shared native or software context.
//
// Supported on this context only (WebGL 1 objects are unchanged):
// - A drawing buffer with a 24-bit depth buffer. Stencil is 8-bit when the
//   context attribute `stencil` is true (the default is false).
// - createVertexArray / bindVertexArray / deleteVertexArray / isVertexArray.
//   A VAO stores attrib enables, pointers, divisors, generic values, and the
//   element-array binding. ARRAY_BUFFER stays global.
// - drawArraysInstanced / drawElementsInstanced and vertexAttribDivisor.
//   CGL draws one instanced packet. Software uses a private instance uniform.
// - UNIFORM_BUFFER, bindBufferBase, bindBufferRange (offset multiple of 256),
//   getUniformBlockIndex, uniformBlockBinding, and std140 blocks lowered to
//   ordinary uniforms. A bound block overwrites those uniforms on each draw.
//   No block instance name, array, or struct.
// - texImage2D / texSubImage2D level 0 for UNSIGNED_BYTE RGBA, RGB, RG, RED,
//   LUMINANCE, ALPHA, LUMINANCE_ALPHA and the sized forms RGBA8, RGB8, RG8,
//   R8, plus RGB565, RGBA4, and RGB5_A1. UNPACK_ROW_LENGTH, SKIP_ROWS, and
//   SKIP_PIXELS apply to those uploads. Sub-image writes the existing level-0
//   RGBA image.
// - GLSL ES 3.00 as lowered by webgl-glsl300.ts: in/out, one fragment out
//   vec4, texture(), layout(location) on vertex inputs, std140 blocks.
// - clearBufferfv / clearBufferfi for color, depth, and stencil.
// - UNSIGNED_INT element indices.
//
// Native additionally supports RGBA framebuffers with optional depth16.
// Neither backend supports MRT, multisampling, 3D/array textures, transform
// feedback, queries or sync objects. Software keeps its smaller GLSL subset.
function __container_create_webgl2_context(canvas, attributes, presentation) {
  const options = attributes && typeof attributes === "object" ? attributes : {};
  if (options.failIfMajorPerformanceCaveat) return null;
  return __container_create_webgl_context(canvas, presentation, true, {
    depth: options.depth !== false, stencil: !!options.stencil, premultipliedAlpha: options.premultipliedAlpha
  });
}

// Check stage compatibility before creating a host program. Block binding and
// upload caches belong to the link, not to the (possibly shared) shader.
function __container_webgl2_layout(vertex, fragment, savedBindings) {
  if (vertex.error || fragment.error) return { log: "cannot link an uncompiled shader" };
  const bindings = vertex.attribLocations
    ? { __proto__: null, ...savedBindings, ...vertex.attribLocations } : savedBindings;
  const blocks = [];
  const owners = { __proto__: null };
  for (const stage of [vertex, fragment]) {
    for (const block of stage.blocks) {
      let existing = null;
      for (let i = 0; i < blocks.length; i++) if (blocks[i].name === block.name) existing = blocks[i];
      if (!existing) {
        for (const member of block.members) {
          if (owners[member.name]) return { log: "ambiguous uniform block member " + member.name };
          owners[member.name] = true;
        }
        blocks.push({ ...block, cachedId: 0, cachedOffset: 0, cachedVersion: -1 });
        continue;
      }
      let same = existing.members.length === block.members.length && existing.dataSize === block.dataSize;
      for (let i = 0; same && i < existing.members.length; i++) {
        const a = existing.members[i], b = block.members[i];
        same = a.name === b.name && a.type === b.type && a.offset === b.offset;
      }
      if (!same) return { log: "uniform block " + block.name + " is declared differently in the two stages" };
    }
  }
  return { bindings, blocks, log: "" };
}

function __container_install_webgl2(gl, options, core) {
  const { native, fail, lookup, expose, angle, currentVAO, defaultVAO } = core;
  const depthRequested = options.depth;
  const stencilRequested = options.stencil;
  const compare = {};
  [gl.NEVER, gl.LESS, gl.EQUAL, gl.LEQUAL, gl.GREATER, gl.NOTEQUAL, gl.GEQUAL, gl.ALWAYS].forEach(function(value) { compare[value] = true; });
  const extra = {
    RGBA8: 32856, RGB8: 32849, RG8: 33322, R8: 33321, RGB565: 36194, RGBA4: 32854, RGB5_A1: 32855,
    RG: 33319, RED: 6403, RED_INTEGER: 36244,
    UNSIGNED_SHORT_5_6_5: 33635, UNSIGNED_SHORT_4_4_4_4: 32819, UNSIGNED_SHORT_5_5_5_1: 32820,
    UNIFORM_BUFFER: 35345, UNIFORM_BUFFER_BINDING: 35340, UNIFORM_BUFFER_START: 35341, UNIFORM_BUFFER_SIZE: 35342,
    UNIFORM_BLOCK_BINDING: 35367, UNIFORM_BLOCK_DATA_SIZE: 35368, UNIFORM_BLOCK_ACTIVE_UNIFORMS: 35370,
    ACTIVE_UNIFORM_BLOCKS: 35382, UNIFORM_BUFFER_OFFSET_ALIGNMENT: 35380, MAX_UNIFORM_BUFFER_BINDINGS: 35375,
    MAX_UNIFORM_BLOCK_SIZE: 35376, MAX_VERTEX_UNIFORM_BLOCKS: 35371, MAX_FRAGMENT_UNIFORM_BLOCKS: 35373,
    MAX_COMBINED_UNIFORM_BLOCKS: 35374, INVALID_INDEX: 4294967295, VERTEX_ARRAY_BINDING: 34229,
    MAX_DRAW_BUFFERS: 34852, MAX_COLOR_ATTACHMENTS: 36063, MAX_SAMPLES: 36183, DRAW_BUFFER0: 34853,
    MAX_3D_TEXTURE_SIZE: 32883, MAX_ARRAY_TEXTURE_LAYERS: 35071, MAX_ELEMENT_INDEX: 36203,
    COLOR: 6144, DEPTH: 6145, STENCIL: 6146, DEPTH_STENCIL: 34041, VERTEX_ATTRIB_ARRAY_DIVISOR: 0x88fe,
    UNPACK_ROW_LENGTH: 3314, UNPACK_SKIP_ROWS: 3315, UNPACK_SKIP_PIXELS: 3316,
    KEEP: 7680, REPLACE: 7681, INCR: 7682, DECR: 7683, INVERT: 5386, INCR_WRAP: 34055, DECR_WRAP: 34056,
    TEXTURE_3D: 32879, TEXTURE_2D_ARRAY: 35866, HALF_FLOAT: 5131
  };
  Object.keys(extra).forEach(function(name) {
    if (native) __container_canvas_intrinsics.define(gl, name, { __proto__: null, value: extra[name], enumerable: true });
    else gl[name] = extra[name];
  });
  let depthBuffer = null;
  let stencilBuffer = null;
  let bufferWidth = -1;
  let bufferHeight = -1;
  let stencilFunc = gl.ALWAYS;
  let stencilRef = 0;
  let stencilCompareMask = 255;
  let stencilWriteMask = 255;
  let stencilClear = 0;
  let stencilFail = gl.KEEP;
  let stencilDepthFail = gl.KEEP;
  let stencilPass = gl.KEEP;
  let unpackRowLength = 0;
  let unpackSkipRows = 0;
  let unpackSkipPixels = 0;
  const uniformBindings = { __proto__: null };
  const bindingCount = 24;
  function syncTargets() {
    const width = gl.drawingBufferWidth;
    const height = gl.drawingBufferHeight;
    if (width === bufferWidth && height === bufferHeight && (!depthRequested || depthBuffer) && (!stencilRequested || stencilBuffer)) return;
    bufferWidth = width;
    bufferHeight = height;
    const count = width * height;
    if (depthRequested) {
      depthBuffer = new Float32Array(count);
      depthBuffer.fill(1);
    }
    if (stencilRequested) {
      stencilBuffer = new Uint8Array(count);
    }
  }
  function clearSoftwareTargets(mask, depthClear, depthMask) {
    if (!(mask & (gl.DEPTH_BUFFER_BIT | gl.STENCIL_BUFFER_BIT))) return;
    syncTargets();
    if (depthMask && depthBuffer && (mask & gl.DEPTH_BUFFER_BIT)) depthBuffer.fill(__webgl_depth_quantize(depthClear));
    if (stencilBuffer && (mask & gl.STENCIL_BUFFER_BIT)) stencilBuffer.fill(stencilClear & 255);
  }
  function softwareTargets(state) {
    syncTargets();
    state.depthBuffer = depthBuffer;
    state.stencilBuffer = stencilBuffer;
    state.stencilFunc = stencilFunc;
    state.stencilRef = stencilRef;
    state.stencilCompareMask = stencilCompareMask;
    state.stencilWriteMask = stencilWriteMask;
    state.stencilFail = stencilFail;
    state.stencilDepthFail = stencilDepthFail;
    state.stencilPass = stencilPass;
  }
  const originalGetContextAttributes = gl.getContextAttributes;
  gl.getContextAttributes = function() {
    const attributes = originalGetContextAttributes();
    attributes.depth = depthRequested;
    attributes.stencil = stencilRequested;
    return attributes;
  };
  const originalGetParameter = gl.getParameter;
  gl.getParameter = function(name) {
    switch (name) {
      case gl.VERSION: return native ? "WebGL 2.0 (weapp-container native)" : "WebGL 2.0 (weapp-container software)";
      case gl.SHADING_LANGUAGE_VERSION: return native ? "WebGL GLSL ES 3.00 (weapp-container native subset)" : "WebGL GLSL ES 3.00 (weapp-container software subset)";
      case gl.DEPTH_BITS: return native ? originalGetParameter(name) : depthRequested ? 24 : 0;
      case gl.STENCIL_BITS: return stencilRequested ? 8 : 0;
      case gl.STENCIL_CLEAR_VALUE: return stencilClear;
      case gl.STENCIL_FUNC: return stencilFunc;
      case gl.STENCIL_REF: return stencilRef;
      case gl.STENCIL_VALUE_MASK: return stencilCompareMask;
      case gl.STENCIL_WRITEMASK: return stencilWriteMask;
      case gl.STENCIL_FAIL: return stencilFail;
      case gl.STENCIL_PASS_DEPTH_FAIL: return stencilDepthFail;
      case gl.STENCIL_PASS_DEPTH_PASS: return stencilPass;
      case gl.MAX_UNIFORM_BUFFER_BINDINGS: return bindingCount;
      case gl.MAX_VERTEX_UNIFORM_BLOCKS: return 12;
      case gl.MAX_FRAGMENT_UNIFORM_BLOCKS: return 12;
      case gl.MAX_COMBINED_UNIFORM_BLOCKS: return 24;
      case gl.MAX_UNIFORM_BLOCK_SIZE: return 16384;
      case gl.UNIFORM_BUFFER_OFFSET_ALIGNMENT: return 256;
      case gl.UNIFORM_BUFFER_BINDING: return expose(hooks.uniformTarget);
      case gl.VERTEX_ARRAY_BINDING: return currentVAO() === defaultVAO ? null : expose(currentVAO());
      case gl.UNPACK_ROW_LENGTH: return unpackRowLength;
      case gl.UNPACK_SKIP_ROWS: return unpackSkipRows;
      case gl.UNPACK_SKIP_PIXELS: return unpackSkipPixels;
      case gl.MAX_DRAW_BUFFERS: return 4;
      case gl.MAX_COLOR_ATTACHMENTS: return 4;
      case gl.MAX_SAMPLES: return 4;
      case gl.MAX_3D_TEXTURE_SIZE: return 256;
      case gl.MAX_ARRAY_TEXTURE_LAYERS: return 256;
      case gl.MAX_ELEMENT_INDEX: return 4294967295;
      default: return originalGetParameter(name);
    }
  };
  function stencilOpValue(op) {
    return op === gl.KEEP || op === 0 || op === gl.REPLACE || op === gl.INCR || op === gl.DECR || op === gl.INVERT || op === gl.INCR_WRAP || op === gl.DECR_WRAP;
  }
  gl.stencilFunc = function(func, ref, mask) {
    if (!compare[func]) { fail(gl.INVALID_ENUM); return; }
    stencilFunc = func;
    stencilRef = ref | 0;
    stencilCompareMask = mask | 0;
  };
  gl.stencilOp = function(failOp, zFail, zPass) {
    if (!stencilOpValue(failOp) || !stencilOpValue(zFail) || !stencilOpValue(zPass)) { fail(gl.INVALID_ENUM); return; }
    stencilFail = failOp;
    stencilDepthFail = zFail;
    stencilPass = zPass;
  };
  gl.stencilMask = function(mask) { stencilWriteMask = mask | 0; };
  gl.clearStencil = function(value) { stencilClear = value | 0; };
  function faceOk(face) { return face === gl.FRONT || face === gl.BACK || face === gl.FRONT_AND_BACK; }
  gl.stencilFuncSeparate = function(face, func, ref, mask) {
    if (!faceOk(face)) { fail(gl.INVALID_ENUM); return; }
    gl.stencilFunc(func, ref, mask);
  };
  gl.stencilOpSeparate = function(face, failOp, zFail, zPass) {
    if (!faceOk(face)) { fail(gl.INVALID_ENUM); return; }
    gl.stencilOp(failOp, zFail, zPass);
  };
  gl.clearBufferfv = function(buffer, drawbuffer, values) {
    if (!values || values.length < 1) { fail(gl.INVALID_VALUE); return; }
    if (buffer === gl.COLOR && (drawbuffer | 0) === 0 && values.length >= 4) {
      const previous = originalGetParameter(gl.COLOR_CLEAR_VALUE);
      gl.clearColor(values[0], values[1], values[2], values[3]);
      gl.clear(gl.COLOR_BUFFER_BIT);
      gl.clearColor(previous[0], previous[1], previous[2], previous[3]);
      return;
    }
    if (buffer === gl.DEPTH && (drawbuffer | 0) === 0) {
      const previous = originalGetParameter(gl.DEPTH_CLEAR_VALUE);
      gl.clearDepth(values[0]);
      gl.clear(gl.DEPTH_BUFFER_BIT);
      gl.clearDepth(previous);
      return;
    }
    fail(gl.INVALID_ENUM);
  };
  gl.clearBufferfi = function(buffer, drawbuffer, depth, stencil) {
    if (buffer !== gl.DEPTH_STENCIL || (drawbuffer | 0) !== 0) { fail(gl.INVALID_ENUM); return; }
    const previous = originalGetParameter(gl.DEPTH_CLEAR_VALUE), previousStencil = stencilClear;
    gl.clearDepth(depth);
    gl.clearStencil(stencil);
    gl.clear(gl.DEPTH_BUFFER_BIT | gl.STENCIL_BUFFER_BIT);
    gl.clearDepth(previous);
    gl.clearStencil(previousStencil);
  };
  gl.drawArraysInstanced = angle.drawArraysInstancedANGLE;
  gl.drawElementsInstanced = angle.drawElementsInstancedANGLE;
  gl.vertexAttribDivisor = function(index, divisor) {
    if ((divisor | 0) < 0) return fail(gl.INVALID_VALUE);
    angle.vertexAttribDivisorANGLE(index, divisor);
  };
  gl.createVertexArray = function() { return expose(core.vertexArray()); };
  function bindVAO(vao) {
    // Deleted attributes already have null storage, so the draw validator
    // rejects them. Only the queryable element binding needs to be cleared.
    if (vao.elementBuffer?.deleted) vao.elementBuffer = null;
    core.bindVAO(vao);
  }
  gl.bindVertexArray = function(handle) {
    const vao = handle == null ? defaultVAO : lookup(handle);
    if (vao?.__kind !== "vertex-array" || vao.deleted) return fail(gl.INVALID_OPERATION);
    if (vao !== currentVAO()) bindVAO(vao);
  };
  gl.deleteVertexArray = function(handle) {
    if (handle == null) return;
    const vao = lookup(handle);
    if (vao?.__kind !== "vertex-array") return fail(gl.INVALID_OPERATION);
    if (vao === currentVAO()) bindVAO(defaultVAO);
    vao.deleted = true;
    vao.attribs = null;
    vao.elementBuffer = null;
  };
  gl.isVertexArray = function(handle) {
    const vao = lookup(handle);
    return vao?.__kind === "vertex-array" && !vao.deleted;
  };

  function extraUsage(usage) {
    return usage === 35041 || usage === 35042 || usage === 35045 || usage === 35046 || usage === 35049 || usage === 35050;
  }
  function unbindUniform(buffer) {
    if (hooks.uniformTarget === buffer) hooks.uniformTarget = null;
    for (let i = 0; i < bindingCount; i++) if (uniformBindings[i]?.buffer === buffer) uniformBindings[i] = null;
  }
  function bindUniform(target, index, handle, offset, size) {
    if (target !== gl.UNIFORM_BUFFER) return fail(gl.INVALID_ENUM);
    const slot = index >>> 0;
    if (slot >= bindingCount) return fail(gl.INVALID_VALUE);
    const buffer = handle == null ? null : lookup(handle);
    if (handle != null && (buffer?.__kind !== "buffer" || buffer.deleted)) return fail(gl.INVALID_OPERATION);
    if (buffer && size != null && (!Number.isSafeInteger(offset) || offset < 0 || offset % 256 ||
        !Number.isSafeInteger(size) || size <= 0 || offset + size > (buffer.data?.length ?? 0))) return fail(gl.INVALID_VALUE);
    uniformBindings[slot] = buffer ? { buffer, offset, size } : null;
    hooks.uniformTarget = buffer;
  }
  gl.bindBufferBase = function(target, index, handle) { bindUniform(target, index, handle, 0, null); };
  gl.bindBufferRange = function(target, index, handle, offset, size) {
    bindUniform(target, index, handle, Number(offset), Number(size));
  };
  gl.getIndexedParameter = function(target, index) {
    const slot = index >>> 0;
    if (slot >= bindingCount) { fail(gl.INVALID_VALUE); return null; }
    const binding = uniformBindings[slot];
    if (target === gl.UNIFORM_BUFFER_BINDING) return expose(binding?.buffer ?? null);
    if (target === gl.UNIFORM_BUFFER_START) return binding?.offset ?? 0;
    if (target === gl.UNIFORM_BUFFER_SIZE) return binding?.size ?? binding?.buffer.data?.length ?? 0;
    fail(gl.INVALID_ENUM);
    return null;
  };
  function blocksOf(handle) {
    const program = lookup(handle);
    if (program?.__kind !== "program" || !program.linked || program.deleteStatus) {
      fail(gl.INVALID_OPERATION);
      return null;
    }
    return program.uniformBlocks;
  }
  const originalGetProgramParameter = gl.getProgramParameter;
  gl.getProgramParameter = function(handle, name) {
    if (name === gl.ACTIVE_UNIFORM_BLOCKS) return blocksOf(handle)?.length ?? 0;
    const result = originalGetProgramParameter(handle, name);
    if (!native && name === gl.ACTIVE_UNIFORMS && result && lookup(handle).uniforms.__container_instance_id) return result - 1;
    return result;
  };
  if (!native) {
    // The software lowerer prepends the private instance uniform to the vertex
    // shader. The software linker enumerates vertex uniforms first.
    const getActiveUniform = gl.getActiveUniform;
    gl.getActiveUniform = function(handle, index) {
      const hidden = lookup(handle)?.uniforms?.__container_instance_id;
      return getActiveUniform(handle, hidden && (index | 0) >= 0 ? (index | 0) + 1 : index);
    };
  }
  gl.getUniformBlockIndex = function(handle, name) {
    const blocks = blocksOf(handle);
    if (blocks) for (let i = 0; i < blocks.length; i++) if (blocks[i].name === name) return i;
    return gl.INVALID_INDEX;
  };
  function blockAt(handle, index) {
    const block = blocksOf(handle)?.[index >>> 0];
    if (!block) fail(gl.INVALID_VALUE);
    return block;
  }
  gl.getActiveUniformBlockName = function(handle, index) { return blockAt(handle, index)?.name ?? null; };
  gl.getActiveUniformBlockParameter = function(handle, index, pname) {
    const block = blockAt(handle, index);
    if (!block) return null;
    if (pname === gl.UNIFORM_BLOCK_BINDING) return block.binding;
    if (pname === gl.UNIFORM_BLOCK_DATA_SIZE) return block.dataSize;
    if (pname === gl.UNIFORM_BLOCK_ACTIVE_UNIFORMS) return block.members.length;
    fail(gl.INVALID_ENUM);
    return null;
  };
  gl.uniformBlockBinding = function(handle, index, binding) {
    const block = blockAt(handle, index);
    if (!block) return;
    if ((binding >>> 0) >= bindingCount) return fail(gl.INVALID_VALUE);
    block.binding = binding >>> 0;
  };
  function hiddenUniform(program, name) {
    if (name === "__container_instance_id") return true;
    const blocks = program.uniformBlocks;
    for (let i = 0; i < blocks.length; i++) {
      const members = blocks[i].members;
      for (let j = 0; j < members.length; j++) if (members[j].name === name) return true;
    }
    return false;
  }
  function prepareDraw(program) {
    if (!program?.linked) return false;
    const blocks = program.uniformBlocks;
    for (let i = 0; i < blocks.length; i++) {
      const block = blocks[i], binding = uniformBindings[block.binding];
      if (!binding) return false;
      const { buffer, offset, size } = binding;
      const bytes = buffer.data;
      if (!bytes || offset + block.dataSize > bytes.length || (size != null && block.dataSize > size)) return false;
      if (block.cachedId === buffer.id && block.cachedVersion === buffer.version && block.cachedOffset === offset) continue;
      for (let j = 0; j < block.members.length; j++) {
        const member = block.members[j], slot = program.uniforms[member.name];
        if (!slot) continue; // Optimized out by the native compiler.
        const start = offset + member.offset;
        if (member.type === "int") {
          slot.data[0] = bytes[start] | (bytes[start + 1] << 8) | (bytes[start + 2] << 16) | (bytes[start + 3] << 24);
        } else {
          for (let k = 0; k < slot.width; k++) slot.data[k] = __webgl_f32(bytes, start + k * 4);
        }
      }
      block.cachedId = buffer.id;
      block.cachedVersion = buffer.version;
      block.cachedOffset = offset;
    }
    return true;
  }
  const originalPixelStore = gl.pixelStorei;
  gl.pixelStorei = function(pname, param) {
    if (pname === gl.UNPACK_ROW_LENGTH || pname === gl.UNPACK_SKIP_ROWS || pname === gl.UNPACK_SKIP_PIXELS) {
      if ((param | 0) < 0) { fail(gl.INVALID_VALUE); return; }
      if (pname === gl.UNPACK_ROW_LENGTH) unpackRowLength = param | 0;
      else if (pname === gl.UNPACK_SKIP_ROWS) unpackSkipRows = param | 0;
      else unpackSkipPixels = param | 0;
      return;
    }
    originalPixelStore(pname, param);
  };
  function baseFormat(format) {
    if (format === gl.RGBA8 || format === gl.RGBA4 || format === gl.RGB5_A1 || format === gl.RGBA) return gl.RGBA;
    if (format === gl.RGB8 || format === gl.RGB565 || format === gl.RGB) return gl.RGB;
    if (format === gl.RG8 || format === gl.RG) return gl.RG;
    if (format === gl.R8 || format === gl.RED) return gl.RED;
    if (format === gl.LUMINANCE || format === gl.ALPHA || format === gl.LUMINANCE_ALPHA) return format;
    return 0;
  }
  function texelBytes(format, type) {
    const channels = format === gl.RGBA ? 4 : format === gl.RGB ? 3 : format === gl.RG || format === gl.LUMINANCE_ALPHA ? 2 : format === gl.RED || format === gl.LUMINANCE || format === gl.ALPHA ? 1 : 0;
    if (type === gl.UNSIGNED_BYTE && channels) return channels;
    if ((type === gl.UNSIGNED_SHORT_5_6_5 && format === gl.RGB) || (type === gl.UNSIGNED_SHORT_4_4_4_4 && format === gl.RGBA) || (type === gl.UNSIGNED_SHORT_5_5_5_1 && format === gl.RGBA)) return 2;
    return 0;
  }
  function validFormat(internalFormat, format, type) {
    return baseFormat(internalFormat) === format && !!texelBytes(format, type);
  }
  function viewBytes(data) {
    if (ArrayBuffer.isView(data)) return new Uint8Array(data.buffer, data.byteOffset, data.byteLength);
    if (data instanceof ArrayBuffer) return new Uint8Array(data);
    return core.copyBytes(data);
  }
  function unpack(format, type, width, height, bytes, unpackAlignment, unpackFlipY, unpackPremultiply, ownedSnapshot) {
    const bpp = texelBytes(format, type);
    if (!bpp) return fail(gl.INVALID_OPERATION);
    if (!bytes) return new Uint8Array(width * height * 4);
    const rowPixels = unpackRowLength || width;
    const rowBytes = Math.ceil(rowPixels * bpp / unpackAlignment) * unpackAlignment;
    const needed = (unpackSkipRows + height - 1) * rowBytes + (unpackSkipPixels + width) * bpp;
    if (unpackSkipPixels + width > rowPixels || bytes.length < needed) return fail(gl.INVALID_OPERATION);
    // Only imageBytes() has taken a private copy. BufferSource overloads
    // still snapshot caller-owned storage, including offset views.
    if (ownedSnapshot && format === gl.RGBA && type === gl.UNSIGNED_BYTE &&
        !unpackFlipY && !unpackPremultiply && rowBytes === width * 4 &&
        !unpackSkipRows && bytes.length === needed) return bytes;
    const rgba = new Uint8Array(width * height * 4);
    if (format === gl.RGBA && type === gl.UNSIGNED_BYTE && !unpackPremultiply) {
      if (!unpackFlipY && rowBytes === width * 4) {
        rgba.set(bytes.subarray(unpackSkipRows * rowBytes, needed));
      } else for (let y = 0; y < height; y++) {
        const start = (unpackSkipRows + (unpackFlipY ? height - 1 - y : y)) * rowBytes + unpackSkipPixels * 4;
        rgba.set(bytes.subarray(start, start + width * 4), y * width * 4);
      }
      return rgba;
    }
    for (let y = 0; y < height; y += 1) {
      const input = (unpackSkipRows + (unpackFlipY ? height - 1 - y : y)) * rowBytes + unpackSkipPixels * bpp;
      for (let x = 0; x < width; x += 1) {
        const src = input + x * bpp;
        const dst = (y * width + x) * 4;
        let pixel = [0, 0, 0, 255];
        if (type === gl.UNSIGNED_SHORT_5_6_5) {
          const value = bytes[src] | (bytes[src + 1] << 8);
          pixel = [Math.round(((value >> 11) & 31) * 255 / 31), Math.round(((value >> 5) & 63) * 255 / 63), Math.round((value & 31) * 255 / 31), 255];
        } else if (type === gl.UNSIGNED_SHORT_4_4_4_4) {
          const value = bytes[src] | (bytes[src + 1] << 8);
          pixel = [Math.round(((value >> 12) & 15) * 255 / 15), Math.round(((value >> 8) & 15) * 255 / 15), Math.round(((value >> 4) & 15) * 255 / 15), Math.round((value & 15) * 255 / 15)];
        } else if (type === gl.UNSIGNED_SHORT_5_5_5_1) {
          const value = bytes[src] | (bytes[src + 1] << 8);
          pixel = [Math.round(((value >> 11) & 31) * 255 / 31), Math.round(((value >> 6) & 31) * 255 / 31), Math.round(((value >> 1) & 31) * 255 / 31), (value & 1) ? 255 : 0];
        } else if (format === gl.RGBA) pixel = [bytes[src], bytes[src + 1], bytes[src + 2], bytes[src + 3]];
        else if (format === gl.RGB) pixel = [bytes[src], bytes[src + 1], bytes[src + 2], 255];
        else if (format === gl.RG) pixel = [bytes[src], bytes[src + 1], 0, 255];
        else if (format === gl.RED) pixel = [bytes[src], 0, 0, 255];
        else if (format === gl.LUMINANCE) pixel = [bytes[src], bytes[src], bytes[src], 255];
        else if (format === gl.ALPHA) pixel = [0, 0, 0, bytes[src]];
        else pixel = [bytes[src], bytes[src], bytes[src], bytes[src + 1]];
        if (unpackPremultiply && pixel[3] !== 255) {
          const alpha = pixel[3] / 255;
          pixel[0] = Math.round(pixel[0] * alpha);
          pixel[1] = Math.round(pixel[1] * alpha);
          pixel[2] = Math.round(pixel[2] * alpha);
        }
        rgba[dst] = pixel[0]; rgba[dst + 1] = pixel[1]; rgba[dst + 2] = pixel[2]; rgba[dst + 3] = pixel[3];
      }
    }
    return rgba;
  }
  gl.drawBuffers = function(buffers) {
    if (!buffers || buffers.length !== 1) { fail(gl.INVALID_VALUE); return; }
    const buffer = buffers[0];
    if (buffer !== gl.NONE && buffer !== gl.BACK && buffer !== gl.COLOR_ATTACHMENT0) fail(gl.INVALID_OPERATION);
  };
  gl.readBuffer = function(src) {
    if (src !== gl.BACK && src !== gl.COLOR_ATTACHMENT0 && src !== gl.NONE) fail(gl.INVALID_OPERATION);
  };
  ["texImage3D", "texSubImage3D", "texStorage2D", "texStorage3D", "compressedTexImage3D", "compressedTexSubImage3D", "copyTexSubImage3D", "copyBufferSubData", "blitFramebuffer", "framebufferTextureLayer", "invalidateFramebuffer", "invalidateSubFramebuffer", "renderbufferStorageMultisample", "vertexAttribIPointer", "vertexAttribI4i", "vertexAttribI4ui", "createQuery", "beginQuery", "endQuery", "deleteQuery", "createSampler", "bindSampler", "deleteSampler", "createTransformFeedback", "bindTransformFeedback", "beginTransformFeedback", "endTransformFeedback", "transformFeedbackVaryings", "fenceSync", "deleteSync", "clientWaitSync", "waitSync"].forEach(function(name) {
    gl[name] = function() { fail(gl.INVALID_OPERATION); };
  });
  const hooks = {
    uniformTarget: null, unbindUniform, extraUsage, prepareDraw, hiddenUniform,
    defaultRows: () => !unpackRowLength && !unpackSkipPixels && !unpackSkipRows,
    validFormat, viewBytes, unpack, softwareTargets, clearSoftwareTargets
  };
  return hooks;
}
