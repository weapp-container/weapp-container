import assert from 'node:assert/strict'
import test from 'node:test'
import { readCoreSource } from './lib/core-bootstrap-source.ts'

// Sized game canvases keep a software readback for fillRect, clearRect, and
// putImageData. The host command queue is stubbed; this does not rasterize text.
const sources = ['webgl-glsl300.ts', 'webgl-depth.ts', 'webgl-shader.ts', 'webgl-filter.ts', 'webgl-raster.ts', 'webgl-targets.ts', 'webgl-pixels.ts', 'webgl.ts', 'webgl2.ts', 'offscreen-raster.ts', 'canvas.ts']
  .map(name => readCoreSource(name)).join('\n')
const { createGameCanvas, createOffscreenCanvas } = new Function(`
  ${sources}
  const __container_options = options => options;
  globalThis.__container_capability = function() { return 'supported'; };
  globalThis.__container_error = function(name, code) { return { errMsg: name, code: code }; };
  globalThis.__container_offscreen_canvas_id = 0;
  globalThis.encodeBase64 = function() { return 'AAAA'; };
  return { createGameCanvas: __container_create_game_canvas, createOffscreenCanvas: __container_create_offscreen_canvas };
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

test('game and offscreen canvases rasterize ellipses and restore the drawing transform', () => {
  for (const canvas of [createGameCanvas(8, 8), createOffscreenCanvas({width: 8, height: 8})]) {
    const ctx = canvas.getContext('2d')
    ctx.fillStyle = '#ff0000'
    ctx.beginPath()
    ctx.ellipse(4, 4, 3, 2, 0, 0, 2 * Math.PI)
    ctx.fill()
    ctx.fillStyle = '#00ff00'
    ctx.fillRect(0, 0, 1, 1)
    const pixel = (x, y) => [...ctx.getImageData(x, y, 1, 1).data]
    assert.deepEqual(pixel(4, 4), [255, 0, 0, 255])
    assert.deepEqual(pixel(0, 0), [0, 255, 0, 255])
    assert.deepEqual(pixel(4, 0), [0, 0, 0, 0])
  }
})

test('gradient snapshots preserve earlier draws and sample the restored drawing transform', () => {
  const ctx = createGameCanvas(16, 8).getContext('2d')
  const brush = ctx.createLinearGradient(0, 0, 4, 0)
  brush.addColorStop(0, 'hsl(0,100%,50%)')
  ctx.setFillStyle(brush)
  ctx.translate(4, 0)
  ctx.scale(2, 1)
  ctx.fillRect(0, 0, 4, 2)
  ctx.save()
  ctx.fillStyle = '#fff'
  ctx.translate(1, 0)
  brush.addColorStop(1, 'blue')
  ctx.restore()
  assert.equal(ctx.fillStyle, brush)
  ctx.beginPath()
  ctx.rect(0, 2, 4, 2)
  ctx.fill()
  ctx.strokeStyle = brush
  ctx.lineWidth = 2
  ctx.beginPath()
  ctx.moveTo(0, 6)
  ctx.lineTo(4, 6)
  ctx.stroke()
  const data = ctx.getImageData(0, 0, 16, 8).data
  const pixel = (x, y) => Array.from(data.subarray((y * 16 + x) * 4, (y * 16 + x + 1) * 4))
  assert.deepEqual(pixel(11, 1), [255, 0, 0, 255])
  for (const y of [3, 6]) {
    assert.deepEqual(pixel(4, y), [239, 0, 16, 255])
    assert.deepEqual(pixel(11, y), [16, 0, 239, 255])
  }
})

test('offscreen vector tiles preserve device clips, neighboring pixels and out-of-bounds padding', () => {
  const ctx = createOffscreenCanvas({ width: 16, height: 8 }).getContext('2d')
  ctx.font = 'bold 18px sans-serif'
  ctx.textAlign = 'center'
  ctx.textBaseline = 'middle'
  ctx.save()
  ctx.beginPath()
  ctx.rect(11, 3, 4, 3)
  ctx.clip()
  ctx.scale(2, 2)
  ctx.fillStyle = '#102030'
  ctx.fillRect(4, 1, 4, 3)
  ctx.restore()
  ctx.fillStyle = '#ff0000'
  ctx.fillRect(15, 4, 1, 1)
  const tile = ctx.getImageData(14, 4, 3, 1).data
  assert.deepEqual(Array.from(tile), [16, 32, 48, 255, 255, 0, 0, 255, 0, 0, 0, 0])
  tile.fill(0)
  assert.deepEqual(Array.from(ctx.getImageData(10, 3, 2, 1).data), [0, 0, 0, 0, 16, 32, 48, 255])
  assert.deepEqual(Array.from(ctx.getImageData(14, 4, 1, 1).data), [16, 32, 48, 255])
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
  const webgl = other.getContext('webgl', { stencil: true, depth: false })
  assert.equal(webgl.getParameter(webgl.STENCIL_BITS), 8)
  assert.equal(other.getContext('webgl'), webgl)
  assert.equal(webgl.getParameter(webgl.DEPTH_BITS), 0)
  assert.equal(webgl.createVertexArray, undefined)
})
