// Software WebGL 2 context on the WebGL 1 rasterizer.
//
// Supported on this context only (WebGL 1 objects are unchanged):
// - A drawing buffer with a 24-bit depth buffer. Stencil is 8-bit when the
//   context attribute `stencil` is true (the default is false).
// - createVertexArray / bindVertexArray / deleteVertexArray / isVertexArray.
//   A VAO stores attrib enables, pointers, divisors, generic values, and the
//   element-array binding. ARRAY_BUFFER stays global.
// - drawArraysInstanced / drawElementsInstanced and vertexAttribDivisor.
//   Each instance is drawn in order. gl_InstanceID is the reserved uniform
//   __container_instance_id.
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
// Not supported, even though a few limit queries return WebGL 2 minimums so
// a startup check can proceed: user framebuffers, renderbuffers as
// attachments, multisample, blitFramebuffer, 3D and array textures, texStorage,
// float and integer textures, compressed textures, PBOs, transform feedback,
// queries, samplers, sync objects, MRT, gl_FragDepth, discard, and any shader
// the 1.00 subset already rejects (if, loops, arrays, user functions).
// texImage3D and the other stubs set INVALID_OPERATION.
// This is not a GPU and not Cocos Creator or Unity parity.
function __container_create_webgl2_context(canvas, attributes, presentation) {
  const options = attributes && typeof attributes === "object" ? attributes : {};
  if (options.failIfMajorPerformanceCaveat) return null;
  const gl = __container_create_webgl_context(canvas, presentation, true, options);
  const depthRequested = options.depth !== false;
  const stencilRequested = options.stencil === true;
  const fail = gl.__webgl2Fail;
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
    COLOR: 6144, DEPTH: 6145, STENCIL: 6146, DEPTH_STENCIL: 34041, BACK: 1029, NONE: 0, COLOR_ATTACHMENT0: 36064,
    UNPACK_ROW_LENGTH: 3314, UNPACK_SKIP_ROWS: 3315, UNPACK_SKIP_PIXELS: 3316,
    KEEP: 7680, REPLACE: 7681, INCR: 7682, DECR: 7683, INVERT: 5386, INCR_WRAP: 34055, DECR_WRAP: 34056,
    TEXTURE_3D: 32879, TEXTURE_2D_ARRAY: 35866, HALF_FLOAT: 5131, FLOAT: 5126
  };
  Object.keys(extra).forEach(function(name) { gl[name] = extra[name]; });
  gl.__webgl2UintIndices = true;
  let depthBuffer = null;
  let stencilBuffer = null;
  let bufferWidth = -1;
  let bufferHeight = -1;
  let depthTest = false;
  let depthFunc = gl.LESS;
  let depthMask = true;
  let depthClear = 1;
  let depthNear = 0;
  let depthFar = 1;
  let stencilTest = false;
  let stencilFunc = gl.ALWAYS;
  let stencilRef = 0;
  let stencilCompareMask = 255;
  let stencilWriteMask = 255;
  let stencilClear = 0;
  let stencilFail = gl.KEEP;
  let stencilDepthFail = gl.KEEP;
  let stencilPass = gl.KEEP;
  let unpackAlignment = 4;
  let unpackFlipY = false;
  let unpackPremultiply = false;
  let unpackRowLength = 0;
  let unpackSkipRows = 0;
  let unpackSkipPixels = 0;
  let uniformTarget = null;
  const uniformBindings = [];
  for (let i = 0; i < 24; i += 1) uniformBindings.push(null);
  function blankAttrib() {
    return { enabled: false, buffer: null, size: 4, type: gl.FLOAT, normalized: false, stride: 0, offset: 0, divisor: 0, value: [0, 0, 0, 1] };
  }
  function blankVertexArray() {
    const attribs = [];
    for (let i = 0; i < 16; i += 1) attribs.push(blankAttrib());
    return { __kind: "vertex-array", elementBuffer: null, attribs: attribs, deleted: false };
  }
  const defaultVertexArray = blankVertexArray();
  let boundVertexArray = defaultVertexArray;
  function syncTargets() {
    const width = gl.drawingBufferWidth;
    const height = gl.drawingBufferHeight;
    if (width === bufferWidth && height === bufferHeight && (!depthRequested || depthBuffer) && (!stencilRequested || stencilBuffer)) return;
    bufferWidth = width;
    bufferHeight = height;
    const count = width * height;
    if (depthRequested) {
      depthBuffer = new Float32Array(count);
      const clear = __webgl_depth_quantize(depthClear);
      for (let i = 0; i < count; i += 1) depthBuffer[i] = clear;
    }
    if (stencilRequested) {
      stencilBuffer = new Uint8Array(count);
      const clear = stencilClear & 255;
      for (let i = 0; i < count; i += 1) stencilBuffer[i] = clear;
    }
  }
  function fillDepth(value) {
    if (!depthBuffer) return;
    const sample = __webgl_depth_quantize(value);
    for (let i = 0; i < depthBuffer.length; i += 1) depthBuffer[i] = sample;
  }
  function fillStencil(value) {
    if (!stencilBuffer) return;
    const sample = value & 255;
    for (let i = 0; i < stencilBuffer.length; i += 1) stencilBuffer[i] = sample;
  }
  function readF32(bytes, offset) {
    if (offset < 0 || offset + 4 > bytes.length) return 0;
    return __webgl_f32(bytes, offset);
  }
  function readI32(bytes, offset) {
    if (offset < 0 || offset + 4 > bytes.length) return 0;
    return (bytes[offset] | (bytes[offset + 1] << 8) | (bytes[offset + 2] << 16) | (bytes[offset + 3] << 24)) | 0;
  }
  function unpackMember(bytes, base, member) {
    const offset = base + member.offset;
    if (member.type === "float") return [readF32(bytes, offset)];
    if (member.type === "int") return [readI32(bytes, offset)];
    const count = member.type === "vec2" ? 2 : member.type === "vec3" ? 3 : member.type === "vec4" ? 4 : 16;
    const data = [];
    for (let i = 0; i < count; i += 1) data.push(readF32(bytes, offset + i * 4));
    return data;
  }
  function unpackBlocks(state) {
    const program = gl.getParameter(gl.CURRENT_PROGRAM);
    const blocks = program && program.linked && program.linked.uniformBlocks;
    if (!blocks || !state.uniforms) return;
    for (let i = 0; i < blocks.length; i += 1) {
      const binding = program.blockBindings && program.blockBindings[i] != null ? program.blockBindings[i] : blocks[i].binding;
      const buffer = binding >= 0 && binding < uniformBindings.length ? uniformBindings[binding] : null;
      if (!buffer || !buffer.data) continue;
      const base = buffer.rangeOffset | 0;
      for (let m = 0; m < blocks[i].members.length; m += 1) {
        const member = blocks[i].members[m];
        const slot = state.uniforms[member.name];
        if (slot) slot.data = unpackMember(buffer.data, base, member);
      }
    }
  }
  gl.__webgl2Annotate = function(state) {
    syncTargets();
    state.depthBuffer = depthBuffer;
    state.stencilBuffer = stencilBuffer;
    state.depthTest = depthTest;
    state.depthFunc = depthFunc;
    state.depthMask = depthMask;
    state.depthNear = depthNear;
    state.depthFar = depthFar;
    state.stencilTest = stencilTest;
    state.stencilFunc = stencilFunc;
    state.stencilRef = stencilRef;
    state.stencilCompareMask = stencilCompareMask;
    state.stencilWriteMask = stencilWriteMask;
    state.stencilFail = stencilFail;
    state.stencilDepthFail = stencilDepthFail;
    state.stencilPass = stencilPass;
    for (let i = 0; i < state.attribs.length; i += 1) {
      const attrib = boundVertexArray.attribs[i];
      state.attribs[i].divisor = attrib ? attrib.divisor | 0 : 0;
    }
    unpackBlocks(state);
    const slot = state.uniforms && state.uniforms.__container_instance_id;
    if (slot) slot.data = [state.instanceId | 0];
  };
  const originalCompile = gl.compileShader;
  gl.compileShader = function(shader) {
    if (!shader || shader.__kind !== "shader") return originalCompile(shader);
    const stage = shader.type === gl.VERTEX_SHADER ? "vertex" : "fragment";
    const lowered = __container_webgl_lower_glsl300(stage, shader.source);
    if (lowered.error) {
      shader.compiled = { ok: false, log: lowered.error, kind: stage, attributes: [], uniforms: [], varyings: [], statements: [] };
      shader.log = lowered.error;
      return;
    }
    const authored = shader.source;
    shader.source = lowered.source;
    originalCompile(shader);
    shader.source = authored;
    if (shader.compiled && shader.compiled.ok) {
      shader.compiled.attribLocations = lowered.attribLocations;
      shader.compiled.uniformBlocks = lowered.blocks;
    }
  };
  const originalLink = gl.linkProgram;
  gl.linkProgram = function(prog) {
    if (!prog || prog.__kind !== "program") return originalLink(prog);
    const saved = prog.attribBindings;
    const merged = Object.create(null);
    const savedNames = Object.keys(saved);
    for (let i = 0; i < savedNames.length; i += 1) merged[savedNames[i]] = saved[savedNames[i]];
    for (let i = 0; i < prog.shaders.length; i += 1) {
      const compiled = prog.shaders[i].compiled;
      const locations = compiled && compiled.attribLocations;
      if (!locations) continue;
      const names = Object.keys(locations);
      for (let n = 0; n < names.length; n += 1) if (!Object.prototype.hasOwnProperty.call(merged, names[n])) merged[names[n]] = locations[names[n]];
    }
    prog.attribBindings = merged;
    originalLink(prog);
    prog.attribBindings = saved;
    if (!prog.linked) return;
    const blocks = [];
    let failed = "";
    for (let i = 0; i < prog.shaders.length && !failed; i += 1) {
      const list = prog.shaders[i].compiled && prog.shaders[i].compiled.uniformBlocks;
      if (!list) continue;
      for (let b = 0; b < list.length; b += 1) {
        const block = list[b];
        let existing = null;
        for (let f = 0; f < blocks.length; f += 1) if (blocks[f].name === block.name) existing = blocks[f];
        if (!existing) { blocks.push(block); continue; }
        let same = existing.members.length === block.members.length && existing.dataSize === block.dataSize;
        for (let m = 0; same && m < existing.members.length; m += 1) {
          same = existing.members[m].name === block.members[m].name && existing.members[m].type === block.members[m].type && existing.members[m].offset === block.members[m].offset;
        }
        if (!same) failed = "uniform block " + block.name + " is declared differently in the two stages";
      }
    }
    if (failed) { prog.linked = null; prog.uniforms = Object.create(null); prog.log = failed; return; }
    if (blocks.length) prog.linked.uniformBlocks = blocks;
  };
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
      case gl.VERSION: return "WebGL 2.0 (weapp-container software)";
      case gl.SHADING_LANGUAGE_VERSION: return "WebGL GLSL ES 3.00 (weapp-container software subset)";
      case gl.DEPTH_BITS: return depthRequested ? 24 : 0;
      case gl.STENCIL_BITS: return stencilRequested ? 8 : 0;
      case gl.DEPTH_CLEAR_VALUE: return depthClear;
      case gl.DEPTH_FUNC: return depthFunc;
      case gl.DEPTH_WRITEMASK: return depthMask;
      case gl.DEPTH_RANGE: return new Float32Array([depthNear, depthFar]);
      case gl.STENCIL_CLEAR_VALUE: return stencilClear;
      case gl.STENCIL_FUNC: return stencilFunc;
      case gl.STENCIL_REF: return stencilRef;
      case gl.STENCIL_VALUE_MASK: return stencilCompareMask;
      case gl.STENCIL_WRITEMASK: return stencilWriteMask;
      case gl.STENCIL_FAIL: return stencilFail;
      case gl.STENCIL_PASS_DEPTH_FAIL: return stencilDepthFail;
      case gl.STENCIL_PASS_DEPTH_PASS: return stencilPass;
      case gl.MAX_UNIFORM_BUFFER_BINDINGS: return 24;
      case gl.MAX_VERTEX_UNIFORM_BLOCKS: return 12;
      case gl.MAX_FRAGMENT_UNIFORM_BLOCKS: return 12;
      case gl.MAX_COMBINED_UNIFORM_BLOCKS: return 24;
      case gl.MAX_UNIFORM_BLOCK_SIZE: return 16384;
      case gl.UNIFORM_BUFFER_OFFSET_ALIGNMENT: return 256;
      case gl.UNIFORM_BUFFER_BINDING: return uniformTarget;
      case gl.VERTEX_ARRAY_BINDING: return boundVertexArray === defaultVertexArray ? null : boundVertexArray;
      case gl.MAX_DRAW_BUFFERS: return 4;
      case gl.MAX_COLOR_ATTACHMENTS: return 4;
      case gl.MAX_SAMPLES: return 4;
      case gl.MAX_3D_TEXTURE_SIZE: return 256;
      case gl.MAX_ARRAY_TEXTURE_LAYERS: return 256;
      case gl.MAX_ELEMENT_INDEX: return 4294967295;
      default: return originalGetParameter(name);
    }
  };
  gl.getIndexedParameter = function(target, index) {
    const slot = index | 0;
    if (slot < 0 || slot >= uniformBindings.length) { fail(gl.INVALID_VALUE); return null; }
    const buffer = uniformBindings[slot];
    if (target === gl.UNIFORM_BUFFER_BINDING) return buffer;
    if (target === gl.UNIFORM_BUFFER_START) return buffer ? buffer.rangeOffset | 0 : 0;
    if (target === gl.UNIFORM_BUFFER_SIZE) return buffer && buffer.data ? buffer.data.length - (buffer.rangeOffset | 0) : 0;
    fail(gl.INVALID_ENUM);
    return null;
  };
  const originalEnable = gl.enable;
  const originalDisable = gl.disable;
  gl.enable = function(cap) {
    originalEnable(cap);
    if (cap === gl.DEPTH_TEST) depthTest = true;
    else if (cap === gl.STENCIL_TEST) stencilTest = true;
  };
  gl.disable = function(cap) {
    originalDisable(cap);
    if (cap === gl.DEPTH_TEST) depthTest = false;
    else if (cap === gl.STENCIL_TEST) stencilTest = false;
  };
  gl.depthFunc = function(func) {
    if (!compare[func]) { fail(gl.INVALID_ENUM); return; }
    depthFunc = func;
  };
  gl.depthMask = function(flag) { depthMask = !!flag; };
  gl.depthRange = function(near, far) {
    const zNear = Number(near);
    const zFar = Number(far);
    if (!isFinite(zNear) || !isFinite(zFar) || zNear > zFar) { fail(gl.INVALID_OPERATION); return; }
    depthNear = zNear;
    depthFar = zFar;
  };
  gl.clearDepth = function(value) { depthClear = Number(value); if (!isFinite(depthClear)) depthClear = 0; };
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
  const originalClear = gl.clear;
  gl.clear = function(mask) {
    if (mask & gl.COLOR_BUFFER_BIT) originalClear(mask);
    syncTargets();
    if ((mask & gl.DEPTH_BUFFER_BIT) && depthBuffer) fillDepth(depthClear);
    if ((mask & gl.STENCIL_BUFFER_BIT) && stencilBuffer) fillStencil(stencilClear);
  };
  gl.clearBufferfv = function(buffer, drawbuffer, values) {
    if (!values || values.length < 1) { fail(gl.INVALID_VALUE); return; }
    if (buffer === gl.COLOR && (drawbuffer | 0) === 0 && values.length >= 4) {
      gl.clearColor(values[0], values[1], values[2], values[3]);
      gl.clear(gl.COLOR_BUFFER_BIT);
      return;
    }
    if (buffer === gl.DEPTH && (drawbuffer | 0) === 0) {
      gl.clearDepth(values[0]);
      gl.clear(gl.DEPTH_BUFFER_BIT);
      return;
    }
    fail(gl.INVALID_ENUM);
  };
  gl.clearBufferfi = function(buffer, drawbuffer, depth, stencil) {
    if (buffer !== gl.DEPTH_STENCIL || (drawbuffer | 0) !== 0) { fail(gl.INVALID_ENUM); return; }
    gl.clearDepth(depth);
    gl.clearStencil(stencil);
    gl.clear(gl.DEPTH_BUFFER_BIT | gl.STENCIL_BUFFER_BIT);
  };
  function drawMany(mode, first, count, instanceCount, type, offset) {
    const instances = instanceCount | 0;
    if (instances < 0 || (first | 0) < 0 || (count | 0) < 0) { fail(gl.INVALID_VALUE); return; }
    if (!(count | 0) || !instances) return;
    if ((count | 0) * instances > 4194304) return fail(gl.INVALID_OPERATION);
    for (let i = 0; i < instances; i += 1) {
      gl.__webgl2InstanceId = i;
      if (type == null) gl.drawArrays(mode, first, count);
      else gl.drawElements(mode, count, type, offset);
    }
    gl.__webgl2InstanceId = 0;
  }
  gl.drawArraysInstanced = function(mode, first, count, instanceCount) { drawMany(mode, first, count, instanceCount, null, 0); };
  gl.drawElementsInstanced = function(mode, count, type, offset, instanceCount) { drawMany(mode, 0, count, instanceCount, type, offset); };
  gl.vertexAttribDivisor = function(index, divisor) {
    const slot = index | 0;
    const step = divisor | 0;
    if (slot < 0 || slot >= 16 || step < 0) { fail(gl.INVALID_VALUE); return; }
    boundVertexArray.attribs[slot].divisor = step;
  };
  function applyVertexArray(vao) {
    const arrayBuffer = gl.getParameter(gl.ARRAY_BUFFER_BINDING);
    gl.bindBuffer(gl.ELEMENT_ARRAY_BUFFER, vao.elementBuffer);
    for (let i = 0; i < 16; i += 1) {
      const attrib = vao.attribs[i];
      gl.vertexAttrib4f(i, attrib.value[0], attrib.value[1], attrib.value[2], attrib.value[3]);
      if (attrib.enabled && attrib.buffer) {
        gl.bindBuffer(gl.ARRAY_BUFFER, attrib.buffer);
        gl.vertexAttribPointer(i, attrib.size, attrib.type, attrib.normalized, attrib.stride, attrib.offset);
        gl.enableVertexAttribArray(i);
      } else gl.disableVertexAttribArray(i);
    }
    gl.bindBuffer(gl.ARRAY_BUFFER, arrayBuffer);
  }
  const originalBindBuffer = gl.bindBuffer;
  gl.bindBuffer = function(target, buffer) {
    if (target === gl.UNIFORM_BUFFER) {
      if (buffer && buffer.__kind !== "buffer") { fail(gl.INVALID_OPERATION); return; }
      uniformTarget = buffer && buffer.__kind === "buffer" ? buffer : null;
      return;
    }
    if (target === gl.ELEMENT_ARRAY_BUFFER) boundVertexArray.elementBuffer = buffer && buffer.__kind === "buffer" ? buffer : null;
    originalBindBuffer(target, buffer);
  };
  const originalPointer = gl.vertexAttribPointer;
  gl.vertexAttribPointer = function(index, size, type, normalized, stride, offset) {
    originalPointer(index, size, type, normalized, stride, offset);
    const slot = index | 0;
    if (slot < 0 || slot >= 16) return;
    const attrib = boundVertexArray.attribs[slot];
    attrib.buffer = gl.getParameter(gl.ARRAY_BUFFER_BINDING);
    attrib.size = size | 0;
    attrib.type = type;
    attrib.normalized = !!normalized;
    attrib.stride = stride | 0;
    attrib.offset = offset | 0;
  };
  const originalEnableAttrib = gl.enableVertexAttribArray;
  const originalDisableAttrib = gl.disableVertexAttribArray;
  gl.enableVertexAttribArray = function(index) {
    originalEnableAttrib(index);
    if ((index | 0) >= 0 && (index | 0) < 16) boundVertexArray.attribs[index | 0].enabled = true;
  };
  gl.disableVertexAttribArray = function(index) {
    originalDisableAttrib(index);
    if ((index | 0) >= 0 && (index | 0) < 16) boundVertexArray.attribs[index | 0].enabled = false;
  };
  function rememberValue(index, values) {
    const slot = index | 0;
    if (slot < 0 || slot >= 16) return;
    const current = boundVertexArray.attribs[slot].value;
    for (let i = 0; i < 4; i += 1) current[i] = i < values.length ? Number(values[i]) : i === 3 ? 1 : 0;
  }
  const originalAttrib4 = gl.vertexAttrib4f;
  gl.vertexAttrib4f = function(index, x, y, z, w) { originalAttrib4(index, x, y, z, w); rememberValue(index, [x, y, z, w]); };
  gl.vertexAttrib1f = function(index, x) { originalAttrib4(index, x, 0, 0, 1); rememberValue(index, [x]); };
  gl.vertexAttrib2f = function(index, x, y) { originalAttrib4(index, x, y, 0, 1); rememberValue(index, [x, y]); };
  gl.vertexAttrib3f = function(index, x, y, z) { originalAttrib4(index, x, y, z, 1); rememberValue(index, [x, y, z]); };
  gl.createVertexArray = function() { return blankVertexArray(); };
  gl.bindVertexArray = function(vao) {
    if (vao && (vao.__kind !== "vertex-array" || vao.deleted)) { fail(gl.INVALID_OPERATION); return; }
    boundVertexArray = vao || defaultVertexArray;
    applyVertexArray(boundVertexArray);
  };
  gl.deleteVertexArray = function(vao) {
    if (!vao || vao.__kind !== "vertex-array") return;
    vao.deleted = true;
    if (boundVertexArray === vao) gl.bindVertexArray(null);
  };
  gl.isVertexArray = function(vao) { return !!(vao && vao.__kind === "vertex-array" && !vao.deleted); };
  function usageOk(usage) {
    return usage === gl.STATIC_DRAW || usage === gl.DYNAMIC_DRAW || usage === gl.STREAM_DRAW || usage === 35041 || usage === 35042 || usage === 35045 || usage === 35046 || usage === 35049 || usage === 35050;
  }
  function copyBytes(data) {
    if (data == null) return null;
    if (typeof ArrayBuffer === "function" && data instanceof ArrayBuffer) {
      const view = new Uint8Array(data);
      const copy = new Uint8Array(view.length);
      for (let i = 0; i < view.length; i += 1) copy[i] = view[i];
      return copy;
    }
    if (typeof data.byteLength === "number" && data.buffer && typeof data.byteOffset === "number") {
      const view = new Uint8Array(data.buffer, data.byteOffset, data.byteLength);
      const copy = new Uint8Array(view.length);
      for (let i = 0; i < view.length; i += 1) copy[i] = view[i];
      return copy;
    }
    if (typeof data.length === "number") {
      const copy = new Uint8Array(data.length);
      for (let i = 0; i < data.length; i += 1) copy[i] = data[i] & 255;
      return copy;
    }
    return null;
  }
  const originalBufferData = gl.bufferData;
  const originalBufferSubData = gl.bufferSubData;
  gl.bufferData = function(target, data, usage) {
    if (target !== gl.UNIFORM_BUFFER) return originalBufferData(target, data, usage);
    if (!uniformTarget) { fail(gl.INVALID_OPERATION); return; }
    if (!usageOk(usage)) { fail(gl.INVALID_ENUM); return; }
    if (typeof data === "number") {
      if ((data | 0) < 0) { fail(gl.INVALID_VALUE); return; }
      uniformTarget.data = new Uint8Array(data | 0);
      uniformTarget.rangeOffset = 0;
      return;
    }
    const copy = copyBytes(data);
    if (!copy) { fail(gl.INVALID_VALUE); return; }
    uniformTarget.data = copy;
    uniformTarget.rangeOffset = 0;
  };
  gl.bufferSubData = function(target, offset, data) {
    if (target !== gl.UNIFORM_BUFFER) return originalBufferSubData(target, offset, data);
    if (!uniformTarget || !uniformTarget.data) { fail(gl.INVALID_OPERATION); return; }
    const dest = offset | 0;
    const copy = copyBytes(data);
    if (dest < 0 || !copy || dest + copy.length > uniformTarget.data.length) { fail(gl.INVALID_VALUE); return; }
    for (let i = 0; i < copy.length; i += 1) uniformTarget.data[dest + i] = copy[i];
  };
  gl.bindBufferBase = function(target, index, buffer) {
    if (target !== gl.UNIFORM_BUFFER) { fail(gl.INVALID_ENUM); return; }
    const slot = index | 0;
    if (slot < 0 || slot >= uniformBindings.length) { fail(gl.INVALID_VALUE); return; }
    if (buffer && buffer.__kind !== "buffer") { fail(gl.INVALID_OPERATION); return; }
    const stored = buffer && buffer.__kind === "buffer" ? buffer : null;
    if (stored) stored.rangeOffset = 0;
    uniformBindings[slot] = stored;
    uniformTarget = stored;
  };
  gl.bindBufferRange = function(target, index, buffer, offset, size) {
    if ((offset | 0) !== 0 && ((offset | 0) % 256) !== 0) { fail(gl.INVALID_VALUE); return; }
    gl.bindBufferBase(target, index, buffer);
    if (buffer && buffer.__kind === "buffer") buffer.rangeOffset = offset | 0;
    if ((size | 0) < 0) fail(gl.INVALID_VALUE);
  };
  const originalGetProgramParameter = gl.getProgramParameter;
  gl.getProgramParameter = function(program, name) {
    if (name === gl.ACTIVE_UNIFORM_BLOCKS) return program && program.linked && program.linked.uniformBlocks ? program.linked.uniformBlocks.length : 0;
    return originalGetProgramParameter(program, name);
  };
  gl.getUniformBlockIndex = function(program, name) {
    const blocks = program && program.linked && program.linked.uniformBlocks;
    if (!blocks) return gl.INVALID_INDEX;
    for (let i = 0; i < blocks.length; i += 1) if (blocks[i].name === name) return i;
    return gl.INVALID_INDEX;
  };
  gl.getActiveUniformBlockName = function(program, index) {
    const blocks = program && program.linked && program.linked.uniformBlocks;
    const block = blocks && blocks[index | 0];
    if (!block) { fail(gl.INVALID_VALUE); return null; }
    return block.name;
  };
  gl.getActiveUniformBlockParameter = function(program, index, pname) {
    const blocks = program && program.linked && program.linked.uniformBlocks;
    const block = blocks && blocks[index | 0];
    if (!block) { fail(gl.INVALID_VALUE); return null; }
    if (pname === gl.UNIFORM_BLOCK_BINDING) return program.blockBindings && program.blockBindings[index | 0] != null ? program.blockBindings[index | 0] : block.binding;
    if (pname === gl.UNIFORM_BLOCK_DATA_SIZE) return block.dataSize;
    if (pname === gl.UNIFORM_BLOCK_ACTIVE_UNIFORMS) return block.members.length;
    fail(gl.INVALID_ENUM);
    return null;
  };
  gl.uniformBlockBinding = function(program, index, binding) {
    const blocks = program && program.linked && program.linked.uniformBlocks;
    if (!blocks || !blocks[index | 0]) { fail(gl.INVALID_VALUE); return; }
    if ((binding | 0) < 0 || (binding | 0) >= uniformBindings.length) { fail(gl.INVALID_VALUE); return; }
    if (!program.blockBindings) program.blockBindings = [];
    program.blockBindings[index | 0] = binding | 0;
  };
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
    if (pname === gl.UNPACK_ALIGNMENT && (param === 1 || param === 2 || param === 4 || param === 8)) unpackAlignment = param;
    else if (pname === gl.UNPACK_FLIP_Y_WEBGL) unpackFlipY = !!param;
    else if (pname === gl.UNPACK_PREMULTIPLY_ALPHA_WEBGL) unpackPremultiply = !!param;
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
  function expandTexels(format, type, width, height, bytes) {
    const bpp = texelBytes(format, type);
    if (!bpp) return null;
    const rowPixels = unpackRowLength || width;
    const rowBytes = Math.ceil(rowPixels * bpp / unpackAlignment) * unpackAlignment;
    const needed = (unpackSkipRows + height) * rowBytes;
    if (!bytes || bytes.length < needed) return null;
    const rgba = new Uint8Array(width * height * 4);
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
        else if (format === gl.RED || format === gl.LUMINANCE) pixel = [bytes[src], bytes[src], bytes[src], 255];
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
  const originalTexImage = gl.texImage2D;
  function uploadRgba(target, width, height, rgba) {
    originalPixelStore(gl.UNPACK_ALIGNMENT, 1);
    originalPixelStore(gl.UNPACK_FLIP_Y_WEBGL, false);
    originalPixelStore(gl.UNPACK_PREMULTIPLY_ALPHA_WEBGL, false);
    originalTexImage(target, 0, gl.RGBA, width, height, 0, gl.RGBA, gl.UNSIGNED_BYTE, rgba);
    originalPixelStore(gl.UNPACK_ALIGNMENT, unpackAlignment);
    originalPixelStore(gl.UNPACK_FLIP_Y_WEBGL, unpackFlipY);
    originalPixelStore(gl.UNPACK_PREMULTIPLY_ALPHA_WEBGL, unpackPremultiply);
  }
  gl.texImage2D = function(target, level, internalFormat, width, height, border, format, type, pixels) {
    if (arguments.length <= 6) return originalTexImage.apply(gl, arguments);
    const pixelFormat = baseFormat(format);
    const storedFormat = baseFormat(internalFormat);
    if (!pixelFormat || !storedFormat || storedFormat !== pixelFormat) { fail(gl.INVALID_OPERATION); return; }
    if ((level | 0) !== 0 || (border | 0) !== 0) { fail(gl.INVALID_VALUE); return; }
    const w = width | 0;
    const h = height | 0;
    if (w < 0 || h < 0 || w > 2048 || h > 2048) { fail(gl.INVALID_VALUE); return; }
    if (!w || !h) return uploadRgba(target, w, h, null);
    if (!pixels) return uploadRgba(target, w, h, null);
    const expanded = expandTexels(pixelFormat, type, w, h, copyBytes(pixels));
    if (!expanded) { fail(gl.INVALID_OPERATION); return; }
    uploadRgba(target, w, h, expanded);
  };
  gl.texSubImage2D = function(target, level, xoffset, yoffset, width, height, format, type, pixels) {
    if (target !== gl.TEXTURE_2D) { fail(gl.INVALID_ENUM); return; }
    const texture = gl.getParameter(gl.TEXTURE_BINDING_2D);
    if (!texture || !texture.data) { fail(gl.INVALID_OPERATION); return; }
    if ((level | 0) !== 0) { fail(gl.INVALID_VALUE); return; }
    let sourceFormat = format;
    let sourceType = type;
    let sourceWidth = width | 0;
    let sourceHeight = height | 0;
    let source = pixels;
    let dx = xoffset | 0;
    let dy = yoffset | 0;
    if (arguments.length <= 7) {
      sourceFormat = width;
      sourceType = height;
      source = format;
      if (!source || !(source.width > 0)) { fail(gl.INVALID_OPERATION); return; }
      sourceWidth = source.width | 0;
      sourceHeight = source.height | 0;
      source = source.data;
    }
    const pixelFormat = baseFormat(sourceFormat);
    if (!pixelFormat) { fail(gl.INVALID_ENUM); return; }
    if (dx < 0 || dy < 0 || sourceWidth < 0 || sourceHeight < 0 || dx + sourceWidth > texture.width || dy + sourceHeight > texture.height) { fail(gl.INVALID_VALUE); return; }
    const expanded = expandTexels(pixelFormat, sourceType, sourceWidth, sourceHeight, source ? copyBytes(source) : null);
    if (!expanded) { fail(gl.INVALID_OPERATION); return; }
    for (let y = 0; y < sourceHeight; y += 1) {
      for (let x = 0; x < sourceWidth; x += 1) {
        const src = (y * sourceWidth + x) * 4;
        const dst = ((dy + y) * texture.width + (dx + x)) * 4;
        texture.data[dst] = expanded[src];
        texture.data[dst + 1] = expanded[src + 1];
        texture.data[dst + 2] = expanded[src + 2];
        texture.data[dst + 3] = expanded[src + 3];
      }
    }
  };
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
  return gl;
}
