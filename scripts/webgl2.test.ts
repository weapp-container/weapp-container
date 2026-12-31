import assert from 'node:assert/strict'
import test from 'node:test'
import { readCoreSource } from './lib/core-bootstrap-source.ts'

// WebGL 2 is the same QuickJS bootstrap source as WebGL 1, plus the lowering,
// depth, and context files. These tests drive that source from Node.
const raster = [readCoreSource('webgl-shader.ts'), readCoreSource('webgl-filter.ts'), readCoreSource('webgl-raster.ts')].join('\n')
const glsl = readCoreSource('webgl-glsl300.ts')
const depth = readCoreSource('webgl-depth.ts')
const webgl = [readCoreSource('webgl-targets.ts'), readCoreSource('webgl-pixels.ts'), readCoreSource('webgl.ts')].join('\n')
const webgl2 = readCoreSource('webgl2.ts')
const createWebGL = new Function(`${depth}\n${raster}\n${webgl}\nreturn __container_create_webgl_context;`)()
const createWebGL2 = new Function(`${glsl}\n${depth}\n${raster}\n${webgl}\n${webgl2}\nreturn __container_create_webgl2_context;`)()

const vertex100 = 'attribute vec2 a_position; void main(){ gl_Position = vec4(a_position, 0.0, 1.0); }'
const red100 = 'void main(){ gl_FragColor = vec4(1.0, 0.0, 0.0, 1.0); }'

function canvas(width, height) {
  return { width, height }
}

function shader(gl, type, source) {
  const compiled = gl.createShader(type)
  gl.shaderSource(compiled, source)
  gl.compileShader(compiled)
  return compiled
}

function mustCompile(gl, type, source) {
  const compiled = shader(gl, type, source)
  assert.equal(gl.getShaderParameter(compiled, gl.COMPILE_STATUS), true, gl.getShaderInfoLog(compiled) || source)
  return compiled
}

function program(gl, vs, fs) {
  const linked = gl.createProgram()
  gl.attachShader(linked, mustCompile(gl, gl.VERTEX_SHADER, vs))
  gl.attachShader(linked, mustCompile(gl, gl.FRAGMENT_SHADER, fs))
  gl.linkProgram(linked)
  assert.equal(gl.getProgramParameter(linked, gl.LINK_STATUS), true, gl.getProgramInfoLog(linked))
  gl.useProgram(linked)
  return linked
}

function pixel(gl, x, y) {
  const bytes = new Uint8Array(4)
  gl.readPixels(x, y, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, bytes)
  return [bytes[0], bytes[1], bytes[2], bytes[3]]
}

function fullScreen(gl) {
  const buffer = gl.createBuffer()
  gl.bindBuffer(gl.ARRAY_BUFFER, buffer)
  gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 3, -1, -1, 3]), gl.STATIC_DRAW)
  const location = gl.getAttribLocation(gl.getParameter(gl.CURRENT_PROGRAM), 'a_position')
  gl.enableVertexAttribArray(location)
  gl.vertexAttribPointer(location, 2, gl.FLOAT, false, 0, 0)
  return location
}

test('16-bit depth follows the framebuffer even when default depth is disabled', () => {
  for (const second of [false, true]) {
    const opts = { depth: false }
    const gl = second ? createWebGL2(canvas(4, 4), opts) : createWebGL(canvas(4, 4), null, false, opts)
    const f = gl.createFramebuffer(), d = gl.createRenderbuffer()
    const F = gl.FRAMEBUFFER, R = gl.RENDERBUFFER, T = gl.TEXTURE_2D
    gl.bindFramebuffer(F, f)
    gl.bindTexture(T, gl.createTexture())
    gl.texImage2D(T, 0, gl.RGBA, 2, 2, 0, gl.RGBA, gl.UNSIGNED_BYTE, null)
    gl.framebufferTexture2D(F, gl.COLOR_ATTACHMENT0, T, gl.getParameter(gl.TEXTURE_BINDING_2D), 0)
    gl.bindRenderbuffer(R, d)
    gl.renderbufferStorage(R, gl.DEPTH_COMPONENT16, 1, 2)
    gl.framebufferRenderbuffer(F, gl.DEPTH_ATTACHMENT, R, d)
    assert.equal(gl.checkFramebufferStatus(F), gl.FRAMEBUFFER_INCOMPLETE_DIMENSIONS)
    gl.renderbufferStorage(R, gl.DEPTH_COMPONENT16, 2, 2)
    assert.equal(gl.checkFramebufferStatus(F), gl.FRAMEBUFFER_COMPLETE)
    assert.equal(gl.getParameter(gl.DEPTH_BITS), 16)
    const p = program(gl, 'attribute vec2 a_position;uniform float z;void main(){gl_Position=vec4(a_position,z,1.);}',
      'uniform vec4 color;void main(){gl_FragColor=color;}')
    fullScreen(gl)
    gl.viewport(0, 0, 2, 2)
    gl.enable(gl.DEPTH_TEST)
    function paint(z, red) {
      gl.uniform1f(gl.getUniformLocation(p, 'z'), z)
      gl.uniform4f(gl.getUniformLocation(p, 'color'), red, 1 - red, 0, 1)
      gl.drawArrays(gl.TRIANGLES, 0, 3)
    }
    paint(-0.5, 0)
    gl.depthMask(false)
    gl.clear(gl.DEPTH_BUFFER_BIT)
    gl.depthMask(true)
    gl.enable(gl.SCISSOR_TEST)
    gl.scissor(1, 0, 1, 2)
    gl.clear(gl.DEPTH_BUFFER_BIT)
    gl.disable(gl.SCISSOR_TEST)
    paint(0.5, 1)
    assert.deepEqual(pixel(gl, 0, 1), [0, 255, 0, 255])
    assert.deepEqual(pixel(gl, 1, 1), [255, 0, 0, 255])
    gl.deleteRenderbuffer(d)
    assert.equal(gl.getParameter(gl.DEPTH_BITS), 0)
    paint(0.75, 1)
    assert.deepEqual(pixel(gl, 0, 1), [255, 0, 0, 255])
    assert.equal(gl.getError(), gl.NO_ERROR)
  }
})

test('separate framebuffer bindings survive readback, texture replacement and a canvas resize', () => {
  const surface = canvas(3, 3)
  const gl = createWebGL2(surface, { stencil: true })
  const f = gl.createFramebuffer(), t = gl.createTexture()
  gl.bindTexture(gl.TEXTURE_2D, t)
  gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA8, 2, 2, 0, gl.RGBA, gl.UNSIGNED_BYTE, null)
  gl.bindFramebuffer(gl.FRAMEBUFFER, f)
  gl.framebufferTexture2D(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.TEXTURE_2D, t, 0)
  gl.clearBufferfv(gl.COLOR, 0, [1, 0, 0, 1])
  assert.equal(gl.getParameter(gl.STENCIL_BITS), 0)
  gl.bindFramebuffer(gl.DRAW_FRAMEBUFFER, null)
  assert.equal(gl.getParameter(gl.READ_FRAMEBUFFER_BINDING), f)
  assert.equal(gl.getParameter(gl.DRAW_FRAMEBUFFER_BINDING), null)
  surface.width = 6
  gl.clearBufferfv(gl.COLOR, 0, [0, 0, 1, 1])
  assert.deepEqual(pixel(gl, 1, 1), [255, 0, 0, 255])
  gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA8, 1, 1, 0, gl.RGBA, gl.UNSIGNED_BYTE, new Uint8Array([120, 8, 11, 255]))
  assert.deepEqual(pixel(gl, 0, 0), [120, 8, 11, 255])
  gl.deleteFramebuffer(f)
  assert.equal(gl.getParameter(gl.READ_FRAMEBUFFER_BINDING), null)
  assert.equal(gl.getParameter(gl.STENCIL_BITS), 8)
  assert.deepEqual(pixel(gl, 5, 1), [0, 0, 255, 255])
  assert.equal(gl.getError(), gl.NO_ERROR)
})

test('WebGL 1 shares depth testing without exposing WebGL 2 methods', () => {
  const gl = createWebGL(canvas(4, 4))
  assert.equal(gl.getParameter(gl.DEPTH_BITS), 24)
  assert.equal(gl.getParameter(gl.VERSION), 'WebGL 1.0 (weapp-container software)')
  assert.equal(gl.createVertexArray, undefined)
  assert.equal(gl.drawArraysInstanced, undefined)
  program(gl, vertex100, red100)
  fullScreen(gl)
  gl.clearColor(0, 0, 1, 1)
  gl.clear(gl.COLOR_BUFFER_BIT)
  gl.enable(gl.DEPTH_TEST)
  gl.drawArrays(gl.TRIANGLES, 0, 3)
  assert.deepEqual(pixel(gl, 1, 1), [255, 0, 0, 255])
  // This WebGL 1 function was built without the 3.00 lowering file.
  const fragment = shader(gl, gl.FRAGMENT_SHADER, '#version 300 es\nout vec4 fragColor; void main(){ fragColor = vec4(0.0, 1.0, 0.0, 1.0); }')
  assert.equal(gl.getShaderParameter(fragment, gl.COMPILE_STATUS), false)
})

test('only WebGL 2 generates a complete chain for odd non-power-of-two dimensions', () => {
  for (const second of [false, true]) {
    const gl = (second ? createWebGL2 : createWebGL)(canvas(1, 1))
    program(gl, 'attribute vec2 a_position; varying vec2 uv;void main(){gl_Position=vec4(a_position,0.,1.);uv=a_position;}',
      'varying vec2 uv;uniform sampler2D tex;void main(){gl_FragColor=texture2D(tex,uv);}')
    gl.bindTexture(gl.TEXTURE_2D, gl.createTexture())
    const pixels = new Uint8Array(3 * 5 * 4).fill(33)
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, 3, 5, 0, gl.RGBA, gl.UNSIGNED_BYTE, pixels)
    gl.generateMipmap(gl.TEXTURE_2D)
    assert.equal(gl.getError(), second ? gl.NO_ERROR : gl.INVALID_OPERATION)
    fullScreen(gl)
    gl.drawArrays(gl.TRIANGLES, 0, 3)
    assert.deepEqual(pixel(gl, 0, 0), second ? [33, 33, 33, 33] : [0, 0, 0, 255])
    if (second) {
      const image = { width: 3, height: 5, data: new Uint8Array(60).fill(115) }
      gl.texSubImage2D(gl.TEXTURE_2D, 0, 0, 0, gl.RGBA, gl.UNSIGNED_BYTE, image)
      image.data.fill(0)
      gl.drawArrays(gl.TRIANGLES, 0, 3)
      assert.deepEqual(pixel(gl, 0, 0), [33, 33, 33, 33])
      gl.generateMipmap(gl.TEXTURE_2D)
      gl.drawArrays(gl.TRIANGLES, 0, 3)
      assert.equal(gl.getError(), gl.NO_ERROR)
      assert.deepEqual(pixel(gl, 0, 0), [115, 115, 115, 115])
    }
  }
})

test('pixel offsets and skips apply to the destination only with no trailing row padding', () => {
  const gl = createWebGL2(canvas(2, 2))
  gl.clearColor(1, 0, 0, 1)
  gl.clear(gl.COLOR_BUFFER_BIT)
  gl.pixelStorei(gl.PACK_ROW_LENGTH, 3)
  gl.pixelStorei(gl.PACK_SKIP_ROWS, 1)
  gl.pixelStorei(gl.PACK_SKIP_PIXELS, 1)
  gl.pixelStorei(gl.PACK_ALIGNMENT, 8)
  gl.pixelStorei(gl.PACK_SKIP_ROWS, -1)
  assert.equal(gl.getError(), gl.INVALID_VALUE)
  assert.equal(gl.getParameter(gl.PACK_SKIP_ROWS), 1)
  assert.equal(gl.getParameter(gl.PACK_ROW_LENGTH), 3)
  const image = new Uint8Array(42).fill(21)
  gl.readPixels(0, 0, 1, 2, gl.RGBA, gl.UNSIGNED_BYTE, image, 2)
  const expected = new Uint8Array(42).fill(21)
  expected.set([255, 0, 0, 255], 22)
  expected.set([255, 0, 0, 255], 38)
  assert.deepEqual(image, expected)
  assert.equal(gl.getError(), gl.NO_ERROR)
  gl.pixelStorei(gl.PACK_ROW_LENGTH, 0)
  gl.readPixels(0, 0, 1, 2, gl.RGBA, gl.UNSIGNED_BYTE, image)
  assert.equal(gl.getError(), gl.INVALID_OPERATION)
  assert.deepEqual(image, expected)
})

test('depth test keeps the closer triangle', () => {
  const gl = createWebGL2(canvas(4, 4))
  assert.equal(gl.getParameter(gl.VERSION), 'WebGL 2.0 (weapp-container software)')
  assert.equal(gl.getParameter(gl.DEPTH_BITS), 24)
  assert.equal(gl.getParameter(gl.STENCIL_BITS), 0)
  assert.equal(gl.getContextAttributes().depth, true)
  assert.equal(gl.getContextAttributes().stencil, false)
  const vs = `
    attribute vec2 a_position;
    uniform float u_z;
    void main() { gl_Position = vec4(a_position, u_z, 1.0); }
  `
  program(gl, vs, 'void main(){ gl_FragColor = vec4(1.0, 0.0, 0.0, 1.0); }')
  fullScreen(gl)
  const z = gl.getUniformLocation(gl.getParameter(gl.CURRENT_PROGRAM), 'u_z')
  gl.clearColor(0, 0, 1, 1)
  gl.clear(gl.COLOR_BUFFER_BIT | gl.DEPTH_BUFFER_BIT)
  gl.enable(gl.DEPTH_TEST)
  gl.uniform1f(z, 0)
  gl.drawArrays(gl.TRIANGLES, 0, 3)
  program(gl, vs, 'void main(){ gl_FragColor = vec4(0.0, 1.0, 0.0, 1.0); }')
  fullScreen(gl)
  gl.uniform1f(gl.getUniformLocation(gl.getParameter(gl.CURRENT_PROGRAM), 'u_z'), 0.9)
  gl.drawArrays(gl.TRIANGLES, 0, 3)
  assert.equal(gl.getError(), gl.NO_ERROR)
  assert.deepEqual(pixel(gl, 0, 0), [255, 0, 0, 255], 'farther green triangle is rejected')
  gl.clear(gl.DEPTH_BUFFER_BIT)
  gl.drawArrays(gl.TRIANGLES, 0, 3)
  assert.deepEqual(pixel(gl, 0, 0), [0, 255, 0, 255], 'the same triangle passes after a depth clear')
})

test('stencil rejects a fragment after REPLACE', () => {
  const gl = createWebGL2(canvas(2, 2), { stencil: true })
  assert.equal(gl.getParameter(gl.STENCIL_BITS), 8)
  program(gl, vertex100, red100)
  fullScreen(gl)
  gl.clearColor(0, 0, 1, 1)
  gl.clear(gl.COLOR_BUFFER_BIT | gl.STENCIL_BUFFER_BIT)
  gl.enable(gl.STENCIL_TEST)
  gl.stencilFunc(gl.ALWAYS, 1, 0xff)
  gl.stencilOp(gl.KEEP, gl.KEEP, gl.REPLACE)
  gl.drawArrays(gl.TRIANGLES, 0, 3)
  gl.clear(gl.COLOR_BUFFER_BIT)
  gl.stencilFunc(gl.NOTEQUAL, 1, 0xff)
  gl.stencilOp(gl.KEEP, gl.KEEP, gl.KEEP)
  program(gl, vertex100, 'void main(){ gl_FragColor = vec4(0.0, 1.0, 0.0, 1.0); }')
  fullScreen(gl)
  gl.drawArrays(gl.TRIANGLES, 0, 3)
  assert.deepEqual(pixel(gl, 0, 0), [0, 0, 255, 255])
  gl.stencilFunc(gl.EQUAL, 1, 0xff)
  gl.drawArrays(gl.TRIANGLES, 0, 3)
  assert.equal(gl.getError(), gl.NO_ERROR)
  assert.deepEqual(pixel(gl, 1, 1), [0, 255, 0, 255])
})

test('WebGL2 bounded clears respect depth and stencil write masks and preserve clear values', () => {
  const gl = createWebGL2(canvas(4, 2), { stencil: true })
  program(gl, vertex100, red100)
  fullScreen(gl)
  gl.clearColor(0, 0, 1, 1)
  gl.clearDepth(0)
  gl.clearStencil(0xa0)
  gl.clear(gl.COLOR_BUFFER_BIT | gl.DEPTH_BUFFER_BIT | gl.STENCIL_BUFFER_BIT)
  gl.enable(gl.SCISSOR_TEST)
  gl.scissor(1, 0, 2, 1)
  gl.stencilMask(0x0f)
  gl.clearBufferfi(gl.DEPTH_STENCIL, 0, 1, 0x05)
  assert.equal(gl.getParameter(gl.DEPTH_CLEAR_VALUE), 0)
  assert.equal(gl.getParameter(gl.STENCIL_CLEAR_VALUE), 0xa0)
  gl.disable(gl.SCISSOR_TEST)
  gl.depthMask(false)
  gl.clear(gl.DEPTH_BUFFER_BIT)
  gl.enable(gl.DEPTH_TEST)
  gl.enable(gl.STENCIL_TEST)
  gl.stencilFunc(gl.EQUAL, 0xa5, 0xff)
  gl.drawArrays(gl.TRIANGLES, 0, 3)
  assert.deepEqual(pixel(gl, 1, 0), [255, 0, 0, 255])
  assert.deepEqual(pixel(gl, 1, 1), [0, 0, 255, 255])
  gl.disable(gl.STENCIL_TEST)
  gl.drawArrays(gl.TRIANGLES, 0, 3)
  assert.deepEqual(pixel(gl, 0, 0), [0, 0, 255, 255])
  gl.disable(gl.DEPTH_TEST)
  gl.enable(gl.SCISSOR_TEST)
  gl.scissor(2, 1, 1, 1)
  gl.clearBufferfv(gl.COLOR, 0, new Float32Array([8, 0, 1, 0, 1]), 1)
  assert.equal(gl.getError(), gl.NO_ERROR)
  assert.deepEqual(pixel(gl, 2, 1), [0, 255, 0, 255])
  assert.deepEqual(pixel(gl, 2, 0), [255, 0, 0, 255])
  assert.deepEqual([...gl.getParameter(gl.COLOR_CLEAR_VALUE)], [0, 0, 1, 1])
})

test('an initial partial depth clear leaves distant depth outside the box and honours write masks', () => {
  for (const target of ['clip', 'masked', 'outside']) {
    const gl = createWebGL2(canvas(4, 2))
    gl.clearDepth(-0.5)
    assert.equal(gl.getParameter(gl.DEPTH_CLEAR_VALUE), 0)
    gl.enable(gl.SCISSOR_TEST)
    gl.scissor(target === 'outside' ? 8 : -1, 0, 3, 1)
    gl.depthMask(target !== 'masked')
    gl.clear(gl.DEPTH_BUFFER_BIT)
    gl.disable(gl.SCISSOR_TEST)
    gl.clearDepth(1.5)
    assert.equal(gl.getParameter(gl.DEPTH_CLEAR_VALUE), 1)
    gl.clearColor(0, 0, 1, 1)
    gl.clear(gl.COLOR_BUFFER_BIT)
    gl.enable(gl.DEPTH_TEST)
    program(gl, vertex100, red100)
    fullScreen(gl)
    gl.drawArrays(gl.TRIANGLES, 0, 3)
    for (const y of [0, 1]) {
      for (const x of [0, 1, 2, 3]) {
        const hidden = target === 'clip' && y === 0 && x < 2
        assert.deepEqual(pixel(gl, x, y), hidden ? [0, 0, 255, 255] : [255, 0, 0, 255])
      }
    }
  }
})

test('temporary buffer values never round or replace ordinary clear state', () => {
  const gl = createWebGL2(canvas(2, 1), { stencil: true })
  gl.clearColor(0.7, 0.9, 0.3, 1)
  gl.clear(gl.COLOR_BUFFER_BIT)
  const expected = pixel(gl, 1, 0)
  gl.clearBufferfv(gl.COLOR, 0, [0, 1, 0, 1])
  gl.clear(gl.COLOR_BUFFER_BIT)
  assert.deepEqual(pixel(gl, 1, 0), expected)
  for (const index of [-1, 1]) {
    gl.clearBufferfi(gl.DEPTH_STENCIL, index, 0.75, 0xff)
    assert.equal(gl.getError(), gl.INVALID_VALUE)
  }
})

test('a VAO instanced draw depth-tests two triangles', () => {
  const gl = createWebGL2(canvas(8, 8), { stencil: true })
  const vs = `#version 300 es
    layout(location = 0) in vec2 a_position;
    layout(location = 1) in vec4 a_inst;
    layout(location = 2) in vec3 a_color;
    out vec3 v_color;
    void main() {
      gl_Position = vec4(a_position + a_inst.xy, a_inst.z, 1.0);
      v_color = a_color;
    }
  `
  const fs = `#version 300 es
    precision mediump float;
    in vec3 v_color;
    out vec4 fragColor;
    void main() { fragColor = vec4(v_color, 1.0); }
  `
  const linked = program(gl, vs, fs)
  assert.equal(gl.getAttribLocation(linked, 'a_position'), 0)
  assert.equal(gl.getAttribLocation(linked, 'a_inst'), 1)
  assert.equal(gl.getAttribLocation(linked, 'a_color'), 2)
  const vao = gl.createVertexArray()
  gl.bindVertexArray(vao)
  const positions = gl.createBuffer()
  gl.bindBuffer(gl.ARRAY_BUFFER, positions)
  gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 3, -1, -1, 3]), gl.STATIC_DRAW)
  gl.enableVertexAttribArray(0)
  gl.vertexAttribPointer(0, 2, gl.FLOAT, false, 0, 0)
  const instances = gl.createBuffer()
  gl.bindBuffer(gl.ARRAY_BUFFER, instances)
  gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([
    0, 0, 0.5, 0,
    1, 0, -0.5, 0,
  ]), gl.STATIC_DRAW)
  gl.enableVertexAttribArray(1)
  gl.vertexAttribPointer(1, 4, gl.FLOAT, false, 0, 0)
  gl.vertexAttribDivisor(1, 1)
  const colors = gl.createBuffer()
  gl.bindBuffer(gl.ARRAY_BUFFER, colors)
  gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([
    1, 0, 0,
    0, 1, 0,
  ]), gl.STATIC_DRAW)
  gl.enableVertexAttribArray(2)
  gl.vertexAttribPointer(2, 3, gl.FLOAT, false, 0, 0)
  gl.vertexAttribDivisor(2, 1)
  gl.bindVertexArray(null)
  gl.bindBuffer(gl.ARRAY_BUFFER, gl.createBuffer())
  gl.bindVertexArray(vao)
  assert.equal(gl.getParameter(gl.VERTEX_ARRAY_BINDING), vao)
  gl.clearColor(0, 0, 1, 1)
  gl.clear(gl.COLOR_BUFFER_BIT | gl.DEPTH_BUFFER_BIT)
  gl.enable(gl.DEPTH_TEST)
  gl.drawArraysInstanced(gl.TRIANGLES, 0, 3, 2)
  assert.equal(gl.getError(), gl.NO_ERROR)
  for (let y = 0; y < 8; y += 1) {
    for (let x = 0; x < 8; x += 1) {
      assert.deepEqual(pixel(gl, x, y), x < 4 ? [255, 0, 0, 255] : [0, 255, 0, 255], `${x},${y}`)
    }
  }
})

test('an std140 uniform block supplies the fragment color', () => {
  const gl = createWebGL2(canvas(2, 2))
  const vs = `#version 300 es
    in vec2 a_position;
    void main() { gl_Position = vec4(a_position, 0.0, 1.0); }
  `
  const fs = `#version 300 es
    precision mediump float;
    layout(std140) uniform ColorBlock { vec4 u_color; float u_pad; vec3 u_extra; };
    out vec4 fragColor;
    void main() { fragColor = vec4(u_color.rgb, u_extra.r); }
  `
  const linked = program(gl, vs, fs)
  const index = gl.getUniformBlockIndex(linked, 'ColorBlock')
  assert.equal(index, 0)
  assert.equal(gl.getActiveUniformBlockName(linked, 0), 'ColorBlock')
  assert.equal(gl.getActiveUniformBlockParameter(linked, 0, gl.UNIFORM_BLOCK_DATA_SIZE), 48)
  gl.uniformBlockBinding(linked, index, 2)
  const block = gl.createBuffer()
  const data = new ArrayBuffer(48)
  const floats = new Float32Array(data)
  floats.set([0.0, 0.0, 1.0, 1.0], 0)
  floats[4] = 0
  floats.set([1.0, 0.0, 0.0], 8)
  gl.bindBuffer(gl.UNIFORM_BUFFER, block)
  gl.bufferData(gl.UNIFORM_BUFFER, data, gl.STATIC_DRAW)
  gl.bindBufferBase(gl.UNIFORM_BUFFER, 2, block)
  assert.equal(gl.getIndexedParameter(gl.UNIFORM_BUFFER_BINDING, 2), block)
  fullScreen(gl)
  gl.drawArrays(gl.TRIANGLES, 0, 3)
  assert.equal(gl.getError(), gl.NO_ERROR)
  assert.deepEqual(pixel(gl, 0, 0), [0, 0, 255, 255])
  assert.equal(gl.getUniformBlockIndex(linked, 'Missing'), gl.INVALID_INDEX)
})

test('two WebGL 2 uploads cannot alias each other or their offscreen canvas', () => {
  const { createCanvas, createGl } = new Function('globalThis', `
    const __container_capability = () => "supported";
    const __container_options = options => options;
    ${readCoreSource('offscreen-raster.ts')}
    ${readCoreSource('canvas.ts')}
    ${glsl}\n${depth}\n${raster}\n${webgl}\n${webgl2}
    return { createCanvas: __container_create_offscreen_canvas, createGl: __container_create_webgl2_context };
  `)({ __container_offscreen_canvas_id: 0 })
  const source = createCanvas({ width: 1, height: 1 })
  const paint = source.getContext('2d')
  paint.fillStyle = '#336699'
  paint.fillRect(0, 0, 1, 1)
  const gl = createGl(canvas(2, 2))
  program(gl, vertex100, 'uniform sampler2D u_tex; void main(){ gl_FragColor = texture2D(u_tex, vec2(0.5, 0.5)); }')
  fullScreen(gl)
  function upload() {
    const texture = gl.createTexture()
    gl.bindTexture(gl.TEXTURE_2D, texture)
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.NEAREST)
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, source)
    return texture
  }
  function sample(texture) {
    gl.bindTexture(gl.TEXTURE_2D, texture)
    gl.drawArrays(gl.TRIANGLES, 0, 3)
    assert.equal(gl.getError(), gl.NO_ERROR)
    return pixel(gl, 0, 0)
  }
  const first = upload()
  const second = upload()
  paint.clearRect(0, 0, 1, 1)
  assert.deepEqual(sample(first), [51, 102, 153, 255])
  const patch = new Uint8Array([17, 18, 19, 255])
  gl.texSubImage2D(gl.TEXTURE_2D, 0, 0, 0, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, patch)
  assert.deepEqual(sample(first), [...patch])
  assert.deepEqual(sample(second), [51, 102, 153, 255])
  assert.deepEqual([...paint.getImageData(0, 0, 1, 1).data], [0, 0, 0, 0])
})

test('texSubImage2D and RGB565 update level 0', () => {
  const gl = createWebGL2(canvas(2, 2))
  program(gl, vertex100, 'uniform sampler2D u_tex; void main(){ gl_FragColor = texture2D(u_tex, vec2(0.25, 0.25)); }')
  fullScreen(gl)
  const texture = gl.createTexture()
  gl.bindTexture(gl.TEXTURE_2D, texture)
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.NEAREST)
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.NEAREST)
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE)
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE)
  gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA8, 2, 2, 0, gl.RGBA, gl.UNSIGNED_BYTE, new Uint8Array([
    255, 0, 0, 255, 255, 0, 0, 255,
    255, 0, 0, 255, 255, 0, 0, 255,
  ]))
  gl.texSubImage2D(gl.TEXTURE_2D, 0, 0, 0, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, new Uint8Array([0, 255, 0, 255]))
  gl.uniform1i(gl.getUniformLocation(gl.getParameter(gl.CURRENT_PROGRAM), 'u_tex'), 0)
  gl.drawArrays(gl.TRIANGLES, 0, 3)
  assert.equal(gl.getError(), gl.NO_ERROR)
  assert.deepEqual(pixel(gl, 0, 0), [0, 255, 0, 255])
  const packed = new Uint8Array(2)
  packed[0] = 0x00
  packed[1] = 0xf8
  gl.pixelStorei(gl.UNPACK_ALIGNMENT, 1)
  gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGB565, 1, 1, 0, gl.RGB, gl.UNSIGNED_SHORT_5_6_5, packed)
  gl.drawArrays(gl.TRIANGLES, 0, 3)
  assert.equal(gl.getError(), gl.NO_ERROR)
  assert.deepEqual(pixel(gl, 0, 0), [255, 0, 0, 255])
})

test('WebGL 2 restores VAO index state and rejects incomplete instanced draws atomically', () => {
  const gl = createWebGL2(canvas(2, 2))
  const vs = `#version 300 es
    layout(location = 3) in highp vec2 a_position;
    layout(location = 4) in float green;
    out vec3 v_color;
    void main() {
      gl_Position = vec4(a_position, 0.0, 1.0);
      v_color = vec3(float(gl_InstanceID), green, 0.0);
    }`
  const fs = `#version 300 es
    in vec3 v_color;
    layout(location = 0) out mediump vec4 result;
    void main() { result = vec4(v_color, 1.0); }`
  const linked = program(gl, vs, fs)
  assert.equal(gl.getUniformLocation(linked, '__container_instance_id'), null)
  assert.equal(gl.getProgramParameter(linked, gl.ACTIVE_UNIFORMS), 0)
  const vao = gl.createVertexArray()
  gl.bindVertexArray(vao)
  assert.equal(fullScreen(gl), 3)
  const color = gl.createBuffer()
  gl.bindBuffer(gl.ARRAY_BUFFER, color)
  gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([0]), gl.DYNAMIC_DRAW)
  gl.vertexAttribPointer(4, 1, gl.FLOAT, false, 0, 0)
  gl.enableVertexAttribArray(4)
  gl.vertexAttribDivisor(4, 1)
  const indices = gl.createBuffer()
  gl.bindBuffer(gl.ELEMENT_ARRAY_BUFFER, indices)
  gl.bufferData(gl.ELEMENT_ARRAY_BUFFER, new Uint32Array([123, 0, 1, 2]), gl.STATIC_DRAW)
  gl.bindVertexArray(null)
  assert.equal(gl.getParameter(gl.ELEMENT_ARRAY_BUFFER_BINDING), null)
  assert.equal(gl.getVertexAttrib(4, gl.VERTEX_ATTRIB_ARRAY_DIVISOR), 0)
  gl.bindVertexArray(vao)
  assert.equal(gl.getParameter(gl.ELEMENT_ARRAY_BUFFER_BINDING), indices)
  assert.equal(gl.getVertexAttrib(4, gl.VERTEX_ATTRIB_ARRAY_DIVISOR), 1)
  gl.clearColor(0, 0, 1, 1)
  gl.clear(gl.COLOR_BUFFER_BIT)
  gl.drawElementsInstanced(gl.TRIANGLES, 3, gl.UNSIGNED_INT, 4, 2)
  assert.equal(gl.getError(), gl.INVALID_OPERATION)
  assert.deepEqual(pixel(gl, 0, 0), [0, 0, 255, 255])
  gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([0, 1]), gl.DYNAMIC_DRAW)
  gl.drawElementsInstanced(gl.TRIANGLES, 3, gl.UNSIGNED_INT, 2, 2)
  assert.equal(gl.getError(), gl.INVALID_OPERATION)
  gl.drawElementsInstanced(gl.TRIANGLES, 3, gl.UNSIGNED_INT, 4, 2)
  assert.equal(gl.getError(), gl.NO_ERROR)
  assert.deepEqual(pixel(gl, 1, 0), [255, 255, 0, 255])
  gl.drawArrays(gl.TRIANGLES, 0, 3)
  assert.deepEqual(pixel(gl, 1, 0), [0, 0, 0, 255])
  gl.bindVertexArray(null)
  gl.deleteBuffer(indices)
  gl.bindVertexArray(vao)
  assert.equal(gl.getParameter(gl.ELEMENT_ARRAY_BUFFER_BINDING), null)
  gl.deleteVertexArray(vao)
  assert.equal(gl.getParameter(gl.VERTEX_ARRAY_BINDING), null)
  gl.bindVertexArray(vao)
  assert.equal(gl.getError(), gl.INVALID_OPERATION)
})

test('std140 ranges are per binding, revalidate storage and observe subdata writes', () => {
  const gl = createWebGL2(canvas(1, 1))
  const linked = program(gl, `#version 300 es
    in vec2 a_position;
    void main() { gl_Position = vec4(a_position, 0.0, 1.0); }`, `#version 300 es
    layout(std140) uniform Red { vec4 first; };
    layout(std140) uniform Green { vec4 second; };
    out vec4 result;
    void main() { result = vec4(first.r, second.g, 0.0, 1.0); }`)
  fullScreen(gl)
  gl.uniformBlockBinding(linked, gl.getUniformBlockIndex(linked, 'Red'), 2)
  gl.uniformBlockBinding(linked, gl.getUniformBlockIndex(linked, 'Green'), 3)
  const buffer = gl.createBuffer()
  gl.bindBuffer(gl.UNIFORM_BUFFER, buffer)
  gl.bufferData(gl.UNIFORM_BUFFER, 272, gl.DYNAMIC_DRAW)
  gl.bufferSubData(gl.UNIFORM_BUFFER, 0, new Float32Array([1, 0, 0, 1]))
  gl.bufferSubData(gl.UNIFORM_BUFFER, 256, new Float32Array([0, 1, 0, 1]))
  gl.bindBufferRange(gl.UNIFORM_BUFFER, 2, buffer, 0, 16)
  gl.bindBufferRange(gl.UNIFORM_BUFFER, 3, buffer, 256, 16)
  gl.bindBufferRange(gl.UNIFORM_BUFFER, 3, buffer, 8, 16)
  assert.equal(gl.getError(), gl.INVALID_VALUE)
  assert.equal(gl.getIndexedParameter(gl.UNIFORM_BUFFER_START, 2), 0)
  assert.equal(gl.getIndexedParameter(gl.UNIFORM_BUFFER_START, 3), 256)
  assert.equal(gl.getIndexedParameter(gl.UNIFORM_BUFFER_SIZE, 2), 16)
  gl.drawArrays(gl.TRIANGLES, 0, 3)
  assert.deepEqual(pixel(gl, 0, 0), [255, 255, 0, 255])
  gl.bufferSubData(gl.UNIFORM_BUFFER, 260, new Float32Array([0]))
  gl.drawArrays(gl.TRIANGLES, 0, 3)
  assert.equal(gl.getError(), gl.NO_ERROR)
  assert.deepEqual(pixel(gl, 0, 0), [255, 0, 0, 255])
  gl.bufferData(gl.UNIFORM_BUFFER, 16, gl.DYNAMIC_DRAW)
  gl.drawArrays(gl.TRIANGLES, 0, 3)
  assert.equal(gl.getError(), gl.INVALID_OPERATION)
  assert.deepEqual(pixel(gl, 0, 0), [255, 0, 0, 255])
  gl.bufferData(gl.UNIFORM_BUFFER, 16777217, gl.STATIC_DRAW)
  assert.equal(gl.getError(), gl.OUT_OF_MEMORY)
  gl.deleteBuffer(buffer)
  assert.equal(gl.getIndexedParameter(gl.UNIFORM_BUFFER_BINDING, 2), null)
  assert.equal(gl.getIndexedParameter(gl.UNIFORM_BUFFER_BINDING, 3), null)
  assert.equal(gl.getParameter(gl.UNIFORM_BUFFER_BINDING), null)
  gl.bindBufferBase(gl.UNIFORM_BUFFER, 2, buffer)
  assert.equal(gl.getError(), gl.INVALID_OPERATION)
})

test('WebGL 2 subimages honor row skips, view offsets and the last unpadded row', () => {
  const gl = createWebGL2(canvas(1, 1))
  program(gl, vertex100, 'uniform sampler2D tex; void main(){ gl_FragColor = texture2D(tex, vec2(0.5)); }')
  fullScreen(gl)
  gl.bindTexture(gl.TEXTURE_2D, gl.createTexture())
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.NEAREST)
  gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGB8, 1, 1, 0, gl.RGB, gl.UNSIGNED_BYTE, null)
  gl.pixelStorei(gl.UNPACK_ROW_LENGTH, 2)
  gl.pixelStorei(gl.UNPACK_SKIP_ROWS, 1)
  gl.pixelStorei(gl.UNPACK_SKIP_PIXELS, 1)
  const pixels = new Uint8Array(15)
  pixels.set([11, 22, 33], 12)
  gl.texSubImage2D(gl.TEXTURE_2D, 0, 0, 0, 1, 1, gl.RGB, gl.UNSIGNED_BYTE, pixels.subarray(1))
  gl.drawArrays(gl.TRIANGLES, 0, 3)
  assert.equal(gl.getError(), gl.NO_ERROR)
  assert.deepEqual(pixel(gl, 0, 0), [11, 22, 33, 255])
  gl.texSubImage2D(gl.TEXTURE_2D, 0, 0, 0, 1, 1, gl.RGB, gl.UNSIGNED_BYTE, pixels.subarray(2))
  assert.equal(gl.getError(), gl.INVALID_OPERATION)
  gl.drawArrays(gl.TRIANGLES, 0, 3)
  assert.deepEqual(pixel(gl, 0, 0), [11, 22, 33, 255])
})

test('WebGL 2 bindings reject foreign and forged handles without replacing current resources', () => {
  const gl = createWebGL2(canvas(1, 1))
  const other = createWebGL2(canvas(1, 1))
  const vao = gl.createVertexArray()
  const buffer = gl.createBuffer()
  gl.bindVertexArray(vao)
  gl.bindBufferBase(gl.UNIFORM_BUFFER, 1, buffer)
  assert.deepEqual(Object.keys(vao), [])
  assert.deepEqual(Object.keys(buffer), [])
  for (const invalid of [other.createVertexArray(), { __kind: 'vertex-array' }, buffer]) {
    gl.bindVertexArray(invalid)
    assert.equal(gl.getError(), gl.INVALID_OPERATION)
    assert.equal(gl.getParameter(gl.VERTEX_ARRAY_BINDING), vao)
  }
  for (const invalid of [other.createBuffer(), { __kind: 'buffer' }, vao]) {
    gl.bindBufferBase(gl.UNIFORM_BUFFER, 1, invalid)
    assert.equal(gl.getError(), gl.INVALID_OPERATION)
    assert.equal(gl.getIndexedParameter(gl.UNIFORM_BUFFER_BINDING, 1), buffer)
  }
  const linked = program(gl, vertex100, 'uniform vec4 color; void main(){ gl_FragColor = color; }')
  fullScreen(gl)
  const location = gl.getUniformLocation(linked, 'color')
  gl.uniform4f(location, 0, 1, 0, 1)
  gl.drawArrays(gl.TRIANGLES, 0, 3)
  assert.equal(gl.getError(), gl.NO_ERROR)
  assert.deepEqual(pixel(gl, 0, 0), [0, 255, 0, 255])
  gl.linkProgram(linked)
  gl.uniform4f(location, 1, 0, 0, 1)
  assert.equal(gl.getError(), gl.INVALID_OPERATION)
})

test('WebGL 2 clearBuffer preserves clear state and respects the depth write mask', () => {
  const gl = createWebGL2(canvas(1, 1))
  program(gl, vertex100, red100)
  fullScreen(gl)
  gl.enable(gl.DEPTH_TEST)
  gl.clearDepth(1)
  gl.clearColor(0, 1, 0, 1)
  gl.clearBufferfv(gl.COLOR, 0, [0, 0, 1, 1])
  gl.clearBufferfv(gl.DEPTH, 0, [0])
  gl.depthMask(false)
  gl.clear(gl.DEPTH_BUFFER_BIT)
  gl.drawArrays(gl.TRIANGLES, 0, 3)
  assert.deepEqual(pixel(gl, 0, 0), [0, 0, 255, 255])
  gl.depthMask(true)
  gl.clear(gl.DEPTH_BUFFER_BIT | gl.COLOR_BUFFER_BIT)
  assert.deepEqual(pixel(gl, 0, 0), [0, 255, 0, 255])
  gl.drawArrays(gl.TRIANGLES, 0, 3)
  assert.equal(gl.getError(), gl.NO_ERROR)
  assert.deepEqual(pixel(gl, 0, 0), [255, 0, 0, 255])
})

test('incompatible std140 stages fail to link without leaving an executable', () => {
  const gl = createWebGL2(canvas(1, 1))
  const linked = gl.createProgram()
  gl.attachShader(linked, mustCompile(gl, gl.VERTEX_SHADER, `#version 300 es
    layout(std140) uniform Shared { vec4 position; };
    void main() { gl_Position = position; }`))
  gl.attachShader(linked, mustCompile(gl, gl.FRAGMENT_SHADER, `#version 300 es
    layout(std140) uniform Shared { vec4 color; };
    out vec4 result;
    void main() { result = color; }`))
  gl.linkProgram(linked)
  assert.equal(gl.getProgramParameter(linked, gl.LINK_STATUS), false)
  assert.match(gl.getProgramInfoLog(linked), /declared differently/)
  gl.useProgram(linked)
  assert.equal(gl.getError(), gl.INVALID_OPERATION)
})

test('GLSL ES 3.00 rejects loops without mutating pixels', () => {
  const gl = createWebGL2(canvas(2, 2))
  gl.clearColor(0, 0, 1, 1)
  gl.clear(gl.COLOR_BUFFER_BIT)
  const fragment = shader(gl, gl.FRAGMENT_SHADER, '#version 300 es\nout vec4 fragColor;\nvoid main(){ while (true) fragColor = vec4(1.0); }')
  assert.equal(gl.getShaderParameter(fragment, gl.COMPILE_STATUS), false)
  assert.match(gl.getShaderInfoLog(fragment), /while is not supported/)
  assert.deepEqual(pixel(gl, 0, 0), [0, 0, 255, 255])
  assert.equal(gl.texImage3D(), undefined)
  gl.texImage3D()
  assert.equal(gl.getError(), gl.INVALID_OPERATION)
})

test('masked stencil clears and storage lifetime follow the attachment, not the canvas', () => {
  for (const second of [false, true]) {
    for (const packed of [false, true]) {
      const opts = { depth: false, stencil: false }
      const gl = second ? createWebGL2(canvas(4, 2), opts) : createWebGL(canvas(4, 2), null, false, opts)
      const F = gl.FRAMEBUFFER, R = gl.RENDERBUFFER, T = gl.TEXTURE_2D
      const slot = packed ? gl.DEPTH_STENCIL_ATTACHMENT : gl.STENCIL_ATTACHMENT
      const format = packed ? (second ? gl.DEPTH24_STENCIL8 : gl.DEPTH_STENCIL) : gl.STENCIL_INDEX8
      const image = gl.createRenderbuffer()
      gl.bindRenderbuffer(R, image)
      gl.renderbufferStorage(R, format, 4, 2)
      assert.equal(gl.getRenderbufferParameter(R, gl.RENDERBUFFER_STENCIL_SIZE), 8)
      assert.equal(gl.getRenderbufferParameter(R, gl.RENDERBUFFER_DEPTH_SIZE), packed ? 24 : 0)
      function attach() {
        const f = gl.createFramebuffer(), tex = gl.createTexture()
        gl.bindFramebuffer(F, f)
        gl.bindTexture(T, tex)
        gl.texImage2D(T, 0, gl.RGBA, 4, 2, 0, gl.RGBA, gl.UNSIGNED_BYTE, null)
        gl.framebufferTexture2D(F, gl.COLOR_ATTACHMENT0, T, tex, 0)
        gl.framebufferRenderbuffer(F, slot, R, image)
        assert.equal(gl.checkFramebufferStatus(F), gl.FRAMEBUFFER_COMPLETE)
        assert.equal(gl.getFramebufferAttachmentParameter(F, slot, gl.FRAMEBUFFER_ATTACHMENT_OBJECT_NAME), image)
        assert.equal(gl.getParameter(gl.DEPTH_BITS), packed ? 24 : 0)
        return f
      }
      const first = attach()
      gl.clearStencil(0xa0)
      gl.clear(gl.STENCIL_BUFFER_BIT)
      gl.stencilMask(15)
      gl.enable(gl.SCISSOR_TEST)
      gl.scissor(0, 0, 2, 2)
      if (second) gl.clearBufferiv(gl.STENCIL, 0, new Int32Array([2, 7]), 1)
      else {
        gl.clearStencil(7)
        gl.clear(gl.STENCIL_BUFFER_BIT)
      }
      gl.disable(gl.SCISSOR_TEST)
      attach()
      program(gl, vertex100, red100)
      fullScreen(gl)
      gl.enable(gl.STENCIL_TEST)
      gl.stencilFunc(gl.EQUAL, 0xa7, 255)
      gl.drawArrays(gl.TRIANGLES, 0, 3)
      assert.deepEqual(pixel(gl, 0, 1), [255, 0, 0, 255])
      assert.deepEqual(pixel(gl, 3, 1), [0, 0, 0, 0])
      gl.renderbufferStorage(R, format, 4, 2)
      gl.deleteRenderbuffer(image)
      assert.equal(gl.getParameter(gl.STENCIL_BITS), 0)
      gl.bindFramebuffer(F, first)
      assert.equal(gl.getParameter(gl.STENCIL_BITS), 8)
      gl.stencilFunc(gl.EQUAL, 0, 255)
      gl.drawArrays(gl.TRIANGLES, 0, 3)
      assert.deepEqual(pixel(gl, 0, 1), [255, 0, 0, 255])
      assert.deepEqual(pixel(gl, 3, 1), [255, 0, 0, 255])
      gl.stencilMaskSeparate(gl.BACK, 0)
      gl.drawArrays(gl.TRIANGLES, 0, 3)
      assert.equal(gl.getError(), gl.INVALID_OPERATION)
      gl.bindFramebuffer(F, null)
      gl.stencilFunc(gl.NEVER, 0, 255)
      gl.drawArrays(gl.TRIANGLES, 0, 3)
      assert.deepEqual(pixel(gl, 0, 0), [255, 0, 0, 255])
      assert.equal(gl.getError(), gl.NO_ERROR)
    }
  }
})

test('combined attachments have separate WebGL 1 identity and WebGL 2 dual binding', () => {
  for (const second of [false, true]) {
    const gl = second ? createWebGL2(canvas(2, 2)) : createWebGL(canvas(2, 2))
    const F = gl.FRAMEBUFFER, R = gl.RENDERBUFFER, T = gl.TEXTURE_2D
    gl.bindFramebuffer(F, gl.createFramebuffer())
    const tex = gl.createTexture(), ds = gl.createRenderbuffer(), stencil = gl.createRenderbuffer()
    gl.bindTexture(T, tex)
    gl.texImage2D(T, 0, gl.RGBA, 2, 2, 0, gl.RGBA, gl.UNSIGNED_BYTE, null)
    gl.framebufferTexture2D(F, gl.COLOR_ATTACHMENT0, T, tex, 0)
    gl.bindRenderbuffer(R, ds)
    gl.renderbufferStorage(R, second ? gl.DEPTH24_STENCIL8 : gl.DEPTH_STENCIL, 2, 2)
    gl.framebufferRenderbuffer(F, gl.DEPTH_STENCIL_ATTACHMENT, R, ds)
    assert.equal(gl.getFramebufferAttachmentParameter(F, gl.DEPTH_ATTACHMENT, gl.FRAMEBUFFER_ATTACHMENT_OBJECT_TYPE), second ? R : gl.NONE)
    gl.bindRenderbuffer(R, stencil)
    gl.renderbufferStorage(R, gl.STENCIL_INDEX8, 2, 2)
    gl.framebufferRenderbuffer(F, gl.STENCIL_ATTACHMENT, R, stencil)
    assert.equal(gl.checkFramebufferStatus(F), gl.FRAMEBUFFER_UNSUPPORTED)
    gl.clear(gl.STENCIL_BUFFER_BIT)
    assert.equal(gl.getError(), gl.INVALID_FRAMEBUFFER_OPERATION)
    gl.framebufferRenderbuffer(F, gl.DEPTH_STENCIL_ATTACHMENT, R, null)
    assert.equal(gl.getParameter(gl.STENCIL_BITS), second ? 0 : 8)
    gl.framebufferRenderbuffer(F, gl.STENCIL_ATTACHMENT, R, null)
    gl.framebufferRenderbuffer(F, gl.DEPTH_ATTACHMENT, R, stencil)
    assert.equal(gl.checkFramebufferStatus(F), gl.FRAMEBUFFER_INCOMPLETE_ATTACHMENT)
    gl.framebufferRenderbuffer(F, gl.DEPTH_ATTACHMENT, R, null)
    assert.equal(gl.checkFramebufferStatus(F), gl.FRAMEBUFFER_COMPLETE)
  }
})
