// 24-bit window depth and 8-bit stencil for draws that attach those buffers.
// WebGL 1 draws do not attach them, so their pixels stay the same. The test
// runs before the fragment shader. gl_FragDepth, discard, and separate
// front/back stencil state are not available. Depth is quantized to 24 bits
// and compared as an integer; it is not a floating-point depth texture.
function __container_webgl_reject_fragment(draw, x, y, w0, w1, w2, v0, v1, v2) {
  const index = y * draw.width + x;
  if (draw.stencilTest && draw.stencilBuffer) {
    const bits = draw.stencilCompareMask & 255;
    const stored = draw.stencilBuffer[index] & bits;
    const ref = (draw.stencilRef | 0) & bits;
    if (!__webgl_depth_compare(draw.stencilFunc, stored, ref)) {
      __webgl_stencil_write(draw, index, draw.stencilFail);
      return true;
    }
  }
  if (draw.depthTest && draw.depthBuffer) {
    const zNumer = w0 * v0.z + w1 * v1.z + w2 * v2.z;
    const wNumer = w0 * v0.w + w1 * v1.w + w2 * v2.w;
    let windowZ = wNumer !== 0 ? (zNumer / wNumer) * 0.5 + 0.5 : 0;
    if (!(windowZ > 0)) windowZ = 0;
    else if (windowZ > 1) windowZ = 1;
    const sample = __webgl_depth_quantize(draw.depthNear + windowZ * (draw.depthFar - draw.depthNear));
    if (!__webgl_depth_compare(draw.depthFunc, sample, draw.depthBuffer[index])) {
      if (draw.stencilTest && draw.stencilBuffer) __webgl_stencil_write(draw, index, draw.stencilDepthFail);
      return true;
    }
    if (draw.depthMask) draw.depthBuffer[index] = sample;
  }
  if (draw.stencilTest && draw.stencilBuffer) __webgl_stencil_write(draw, index, draw.stencilPass);
  return false;
}
function __webgl_depth_quantize(value) {
  if (!(value > 0)) return 0;
  if (value >= 1) return 16777215;
  return Math.round(value * 16777215);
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
function __webgl_stencil_write(draw, index, op) {
  const current = draw.stencilBuffer[index];
  const mask = draw.stencilWriteMask & 255;
  let next = current;
  if (op === 0) next = 0;
  else if (op === 7680) next = current;
  else if (op === 7681) next = (draw.stencilRef | 0) & 255;
  else if (op === 7682) next = current >= 255 ? 255 : current + 1;
  else if (op === 7683) next = current <= 0 ? 0 : current - 1;
  else if (op === 5386) next = (~current) & 255;
  else if (op === 34055) next = (current + 1) & 255;
  else if (op === 34056) next = (current - 1) & 255;
  else return;
  draw.stencilBuffer[index] = (current & ~mask) | (next & mask);
}
