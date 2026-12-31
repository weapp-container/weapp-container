// Both versions share face state, but each target owns its depth/stencil images.
function __container_webgl_depth(gl, depthRequested, stencilRequested, fail) {
  let depthBuffer = null, stencilBuffer = null;
  let bufferWidth = 0, bufferHeight = 0;
  let stencilClear = 0;
  function face() {
    return { func: gl.ALWAYS, ref: 0, compareMask: 255, writeMask: 255, fail: gl.KEEP, depthFail: gl.KEEP, pass: gl.KEEP };
  }
  const front = face(), back = face();
  function resize(width, height) {
    bufferWidth = width;
    bufferHeight = height;
    depthBuffer = stencilBuffer = null;
  }
  function syncTargets(depth, stencil) {
    const size = bufferWidth * bufferHeight;
    if (depth && depthRequested && !depthBuffer) {
      depthBuffer = new Uint32Array(size);
      depthBuffer.fill(16777215);
    }
    if (stencil && stencilRequested && !stencilBuffer) stencilBuffer = new Uint8Array(size);
  }
  function compatible() {
    return front.ref === back.ref && front.compareMask === back.compareMask && front.writeMask === back.writeMask;
  }
  function annotate(state, stencilTest) {
    const target = state.target;
    if (!target) syncTargets(state.depthTest, stencilTest);
    const z = target && (target.packed || target.depth);
    if (state.depthTest) state.depthBuffer = target ? z?.data : depthBuffer;
    if (stencilTest) state.stencilBuffer = target ? (target.packed || target.stencil)?.stencil : stencilBuffer;
    if (state.stencilBuffer) {
      state.front = front;
      state.back = back;
    }
  }
  function clear(mask, left, bottom, right, top, depthValue, stencilValue = stencilClear, depthMask, target) {
    if (!target) syncTargets(depthMask && (mask & gl.DEPTH_BUFFER_BIT), mask & gl.STENCIL_BUFFER_BIT);
    const width = target ? target.color.width : bufferWidth;
    const z = target && (target.packed || target.depth);
    const depth = depthMask && (mask & gl.DEPTH_BUFFER_BIT) && (target ? z?.data : depthBuffer);
    const stencil = target ? (target.packed || target.stencil)?.stencil : stencilBuffer;
    const bits = stencil && (mask & gl.STENCIL_BUFFER_BIT) ? front.writeMask & 255 : 0;
    if (!depth && !bits) return;
    const sample = depth ? __webgl_depth_quantize(depthValue, z?.depthBits === 16 ? 65535 : 16777215) : 0;
    const value = stencilValue & bits;
    for (let y = bottom; y < top; y++) {
      const start = y * width + left, end = y * width + right;
      if (depth) depth.fill(sample, start, end);
      if (bits === 255) stencil.fill(value, start, end);
      else if (bits) {
        for (let i = start; i < end; i++) stencil[i] = (stencil[i] & ~bits) | value;
      }
    }
  }
  function parameter(key) {
    switch (key) {
      case gl.STENCIL_CLEAR_VALUE: return stencilClear;
      case gl.STENCIL_FUNC: return front.func;
      case gl.STENCIL_REF: return front.ref;
      case gl.STENCIL_VALUE_MASK: return front.compareMask;
      case gl.STENCIL_WRITEMASK: return front.writeMask;
      case gl.STENCIL_FAIL: return front.fail;
      case gl.STENCIL_PASS_DEPTH_FAIL: return front.depthFail;
      case gl.STENCIL_PASS_DEPTH_PASS: return front.pass;
      case gl.STENCIL_BACK_FUNC: return back.func;
      case gl.STENCIL_BACK_REF: return back.ref;
      case gl.STENCIL_BACK_VALUE_MASK: return back.compareMask;
      case gl.STENCIL_BACK_WRITEMASK: return back.writeMask;
      case gl.STENCIL_BACK_FAIL: return back.fail;
      case gl.STENCIL_BACK_PASS_DEPTH_FAIL: return back.depthFail;
      case gl.STENCIL_BACK_PASS_DEPTH_PASS: return back.pass;
      default: return undefined;
    }
  }
  function change(side, update) {
    if (side !== gl.FRONT && side !== gl.BACK && side !== gl.FRONT_AND_BACK) return fail(gl.INVALID_ENUM);
    if (side !== gl.BACK) update(front);
    if (side !== gl.FRONT) update(back);
  }
  function stencilOpValue(op) {
    return op === gl.KEEP || op === 0 || op === gl.REPLACE || op === gl.INCR || op === gl.DECR || op === gl.INVERT || op === gl.INCR_WRAP || op === gl.DECR_WRAP;
  }
  gl.stencilFuncSeparate = function(side, func, ref, mask) {
    if (!(func >= gl.NEVER && func <= gl.ALWAYS && Number.isInteger(func))) return fail(gl.INVALID_ENUM);
    change(side, state => {
      state.func = func;
      state.ref = Math.max(0, Math.min(255, ref | 0));
      state.compareMask = mask >>> 0;
    });
  };
  gl.stencilOpSeparate = function(side, failed, depthFailed, pass) {
    if (!stencilOpValue(failed) || !stencilOpValue(depthFailed) || !stencilOpValue(pass)) return fail(gl.INVALID_ENUM);
    change(side, state => { state.fail = failed; state.depthFail = depthFailed; state.pass = pass; });
  };
  gl.stencilMaskSeparate = (side, mask) => change(side, state => { state.writeMask = mask >>> 0; });
  gl.stencilFunc = (func, ref, mask) => gl.stencilFuncSeparate(gl.FRONT_AND_BACK, func, ref, mask);
  gl.stencilOp = (failed, depthFailed, pass) => gl.stencilOpSeparate(gl.FRONT_AND_BACK, failed, depthFailed, pass);
  gl.stencilMask = mask => gl.stencilMaskSeparate(gl.FRONT_AND_BACK, mask);
  gl.clearStencil = function(value) { stencilClear = value | 0; };
  return { annotate, clear, resize, parameter, compatible, front, back, get clearValue() { return stencilClear; } };
}
// Shaders that can discard defer these attachment updates until after shading.
function __container_webgl_reject_fragment(draw, stencil, x, y, w0, w1, w2, v0, v1, v2) {
  const index = y * draw.width + x;
  if (stencil) {
    const bits = stencil.compareMask & 255;
    const stored = draw.stencilBuffer[index] & bits;
    const ref = (stencil.ref | 0) & bits;
    if (!__webgl_depth_compare(stencil.func, ref, stored)) {
      __webgl_stencil_write(draw, stencil, index, stencil.fail);
      return true;
    }
  }
  if (draw.depthTest && draw.depthBuffer) {
    const z = __webgl_window_depth(draw, w0, w1, w2, v0, v1, v2);
    const sample = __webgl_depth_quantize(z, draw.target?.depth?.depthBits === 16 ? 65535 : 16777215);
    if (!__webgl_depth_compare(draw.depthFunc, sample, draw.depthBuffer[index])) {
      if (stencil) __webgl_stencil_write(draw, stencil, index, stencil.depthFail);
      return true;
    }
    if (draw.depthMask) draw.depthBuffer[index] = sample;
  }
  if (stencil) __webgl_stencil_write(draw, stencil, index, stencil.pass);
  return false;
}
function __webgl_depth_quantize(value, max = 16777215) {
  if (!(value > 0)) return 0;
  if (value >= 1) return max;
  return Math.round(value * max);
}
function __webgl_depth_compare(func, left, right) {
  if (func === 512) return false;
  if (func === 513) return left < right;
  if (func === 514) return left === right;
  if (func === 515) return left <= right;
  if (func === 516) return left > right;
  if (func === 517) return left !== right;
  if (func === 518) return left >= right;
  return true;
}
function __webgl_stencil_write(draw, stencil, index, op) {
  const current = draw.stencilBuffer[index];
  const mask = stencil.writeMask & 255;
  let next = current;
  if (op === 0) next = 0;
  else if (op === 7680) next = current;
  else if (op === 7681) next = (stencil.ref | 0) & 255;
  else if (op === 7682) next = current >= 255 ? 255 : current + 1;
  else if (op === 7683) next = current <= 0 ? 0 : current - 1;
  else if (op === 5386) next = (~current) & 255;
  else if (op === 34055) next = (current + 1) & 255;
  else if (op === 34056) next = (current - 1) & 255;
  else return;
  draw.stencilBuffer[index] = (current & ~mask) | (next & mask);
}
