import assert from 'node:assert/strict'
import test from 'node:test'
import { readCoreSource } from './lib/core-bootstrap-source.ts'

const source = [
  'image-decode.ts', 'webgl-depth.ts', 'webgl-shader.ts', 'webgl-filter.ts',
  'webgl-raster.ts', 'webgl-native.ts', 'webgl-targets.ts', 'webgl-pixels.ts', 'webgl.ts', 'canvas.ts',
]
  .map(readCoreSource).join('\n')
const { createContext, frame } = new Function(`${source}
  return { createContext: __container_create_webgl_context, frame: __container_gl_frame };
`)()

test('page fallback coalesces updates and converts premultiplied colors only for replay', () => {
  const queued = [], frames = []
  const presentation = {
    id: '__page_canvas_7', context: '17', layer: false, size: { width: 1, height: 2 },
    schedule(flush) { queued.push(flush) },
    submit(frame) { frames.push(frame) },
  }
  const gl = createContext({}, presentation, false, { premultipliedAlpha: true })
  assert.equal(gl.getParameter(gl.RENDERER), 'software-canvas')
  assert.equal(queued.length, 0, 'opening an empty context does not publish a transparent replacement')
  gl.clearColor(0, 0, 1, 1)
  gl.clear(gl.COLOR_BUFFER_BIT)
  gl.enable(gl.SCISSOR_TEST)
  gl.scissor(0, 0, 1, 1)
  gl.clearColor(0.5, 0, 0, 0.5)
  gl.clear(gl.COLOR_BUFFER_BIT)
  assert.equal(queued.length, 1)
  queued.shift()()
  assert.equal(frames.length, 1)
  const swap = frames[0]
  assert.equal(swap.canvasId, presentation.id)
  assert.equal(swap.reserve, false)
  assert.deepEqual(swap.commands[0], { op: 'setTransform', args: [1, 0, 0, -1, 0, 2] })
  assert.deepEqual(swap.commands.at(-1).args, ['bitmap', 1, 0, 0, 1, 2, 0, 0, 1, 2])
  assert.deepEqual([...Buffer.from(swap.bitmaps[0].rgba, 'base64')], [255, 0, 0, 128, 0, 0, 255, 255])
  const raw = new Uint8Array(8)
  gl.readPixels(0, 0, 1, 2, gl.RGBA, gl.UNSIGNED_BYTE, raw)
  assert.deepEqual([...raw], [128, 0, 0, 128, 0, 0, 255, 255])
  gl.readPixels(0, 0, 1, 2, gl.RGBA, gl.UNSIGNED_BYTE, raw.subarray(4))
  assert.equal(gl.getError(), gl.INVALID_OPERATION)
  assert.deepEqual([...raw.subarray(4)], [0, 0, 255, 255])
  assert.equal(queued.length, 0)
})

test('a game bitmap crossing 4 MiB uses adjacent frame-local strips', () => {
  const pixels = new Uint8Array(2048 * 513 * 4)
  pixels.set([20, 30, 40, 255], 4 * 1024 * 1024)
  const swap = frame('game', 2048, 513, pixels, false)
  assert.deepEqual(swap.commands.slice(2).map(command => command.args), [
    ['frameBitmap', 1, 0, 0, 2048, 512, 0, 0, 2048, 512],
    ['frameBitmap', 2, 0, 0, 2048, 1, 0, 512, 2048, 1],
  ])
  assert.equal(Buffer.byteLength(swap.bitmaps[0].rgba, 'base64'), 4 * 1024 * 1024)
  assert.deepEqual([...Buffer.from(swap.bitmaps[1].rgba, 'base64').subarray(0, 4)], [20, 30, 40, 255])
  assert.throws(() => frame('game', 2048, 514, pixels, false), RangeError)
})

test('ANGLE validates all instance streams before the first instance writes pixels', () => {
  const gl = createContext({ width: 1, height: 1 })
  const ext = gl.getExtension('ANGLE_instanced_arrays')
  const program = gl.createProgram()
  for (const [type, code] of [
    [gl.VERTEX_SHADER, `attribute vec2 p; attribute vec2 shift;
      void main(){ gl_Position = vec4(p + shift, 0.0, 1.0); }`],
    [gl.FRAGMENT_SHADER, 'void main(){ gl_FragColor = vec4(1.0, 0.0, 0.0, 1.0); }'],
  ]) {
    const shader = gl.createShader(type)
    gl.shaderSource(shader, code)
    gl.compileShader(shader)
    gl.attachShader(program, shader)
  }
  gl.linkProgram(program)
  assert.equal(gl.getProgramParameter(program, gl.LINK_STATUS), true, gl.getProgramInfoLog(program))
  gl.useProgram(program)
  for (const name of ['p', 'shift']) {
    const index = gl.getAttribLocation(program, name)
    gl.bindBuffer(gl.ARRAY_BUFFER, gl.createBuffer())
    gl.bufferData(gl.ARRAY_BUFFER, new Float32Array(name === 'p' ? [-1, -1, 3, -1, -1, 3] : [0, 0]), gl.STATIC_DRAW)
    gl.enableVertexAttribArray(index)
    gl.vertexAttribPointer(index, 2, gl.FLOAT, false, 0, 0)
    if (name === 'shift') ext.vertexAttribDivisorANGLE(index, 2)
  }
  const pixel = new Uint8Array(4)
  ext.drawArraysInstancedANGLE(gl.TRIANGLES, 0, 3, 3)
  assert.equal(gl.getError(), gl.INVALID_OPERATION)
  gl.readPixels(0, 0, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, pixel)
  assert.deepEqual([...pixel], [0, 0, 0, 0])
  ext.drawArraysInstancedANGLE(gl.TRIANGLES, 0, 3, 2)
  assert.equal(gl.getError(), gl.NO_ERROR)
  gl.readPixels(0, 0, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, pixel)
  assert.deepEqual([...pixel], [255, 0, 0, 255])
})
