import assert from 'node:assert/strict'
import test from 'node:test'
import { readCoreSource } from './lib/core-bootstrap-source.ts'

// Sized game canvases keep a software readback for fillRect, clearRect, and
// putImageData. The host command queue is stubbed; this does not rasterize text.
const sources = ['webgl-glsl300.ts', 'webgl-depth.ts', 'webgl-raster.ts', 'webgl.ts', 'webgl2.ts', 'canvas.ts']
  .map(name => readCoreSource(name)).join('\n')
const createGameCanvas = new Function(`
  ${sources}
  globalThis.__container_capability = function() { return 'supported'; };
  globalThis.__container_error = function(name, code) { return { errMsg: name, code: code }; };
  globalThis.__container_offscreen_canvas_id = 0;
  globalThis.encodeBase64 = function() { return 'AAAA'; };
  return __container_create_game_canvas;
`)()

test('getImageData reads fillRect, clearRect, and putImageData', () => {
  const canvas = createGameCanvas(32, 24)
  const ctx = canvas.getContext('2d')
  ctx.fillStyle = '#125c55'
  ctx.fillRect(0, 0, 20, 20)
  ctx.clearRect(10, 10, 1, 1)
  const rgba = Array.from(ctx.getImageData(10, 10, 2, 1).data)
  assert.deepEqual(rgba.slice(0, 4), [0, 0, 0, 0])
  assert.deepEqual(rgba.slice(4), [18, 92, 85, 255])
  const image = ctx.createImageData(2, 1)
  image.data.set([1, 2, 3, 255, 4, 5, 6, 255])
  ctx.putImageData(image, 1, 2)
  assert.deepEqual(Array.from(ctx.getImageData(1, 2, 2, 1).data), [1, 2, 3, 255, 4, 5, 6, 255])
  ctx.putImageData()
  assert.deepEqual(Array.from(ctx.getImageData(1, 2, 1, 1).data), [1, 2, 3, 255])
})

test('a transformed fillRect is not copied into the readback', () => {
  const canvas = createGameCanvas(8, 8)
  const ctx = canvas.getContext('2d')
  ctx.translate(1, 0)
  ctx.fillStyle = '#ffffff'
  ctx.fillRect(0, 0, 8, 8)
  assert.deepEqual(Array.from(ctx.getImageData(0, 0, 1, 1).data), [0, 0, 0, 0])
  ctx.setTransform(1, 0, 0, 1, 0, 0)
  ctx.fillStyle = 'rgb(9, 8, 7)'
  ctx.fillRect(0, 0, 1, 1)
  assert.deepEqual(Array.from(ctx.getImageData(0, 0, 1, 1).data), [9, 8, 7, 255])
})

test('the first context kind wins and webgl2 is a different object from webgl', () => {
  const canvas = createGameCanvas(4, 4)
  const gl = canvas.getContext('webgl2', { stencil: true })
  assert.equal(gl.getParameter(gl.VERSION), 'WebGL 2.0 (weapp-container software)')
  assert.equal(gl.getParameter(gl.STENCIL_BITS), 8)
  assert.equal(canvas.getContext('webgl'), null)
  assert.equal(canvas.getContext('2d'), null)
  assert.equal(canvas.getContext('bitmaprenderer'), null)
  const other = createGameCanvas(4, 4)
  assert.equal(other.getContext('webgl2', { failIfMajorPerformanceCaveat: true }), null)
  const webgl = other.getContext('webgl')
  assert.equal(webgl.getParameter(webgl.DEPTH_BITS), 0)
  assert.equal(webgl.createVertexArray, undefined)
})
