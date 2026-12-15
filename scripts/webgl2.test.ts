import assert from 'node:assert/strict'
import test from 'node:test'
import { readCoreSource } from './lib/core-bootstrap-source.ts'

// WebGL 2 is the same QuickJS bootstrap source as WebGL 1, plus the lowering,
// depth, and context files. These tests drive that source from Node.
const raster = readCoreSource('webgl-raster.ts')
const glsl = readCoreSource('webgl-glsl300.ts')
const depth = readCoreSource('webgl-depth.ts')
const webgl = readCoreSource('webgl.ts')
const webgl2 = readCoreSource('webgl2.ts')
const createWebGL = new Function(`${raster}\n${webgl}\nreturn __container_create_webgl_context;`)()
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

test('WebGL 1 still has no depth buffer and no vertex arrays', () => {
  const gl = createWebGL(canvas(4, 4))
  assert.equal(gl.getParameter(gl.DEPTH_BITS), 0)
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

test('GLSL ES 3.00 rejects control flow and if still does not draw', () => {
  const gl = createWebGL2(canvas(2, 2))
  gl.clearColor(0, 0, 1, 1)
  gl.clear(gl.COLOR_BUFFER_BIT)
  const fragment = shader(gl, gl.FRAGMENT_SHADER, '#version 300 es\nout vec4 fragColor;\nvoid main(){ if (true) fragColor = vec4(1.0); }')
  assert.equal(gl.getShaderParameter(fragment, gl.COMPILE_STATUS), false)
  assert.match(gl.getShaderInfoLog(fragment), /if is not supported/)
  assert.deepEqual(pixel(gl, 0, 0), [0, 0, 255, 255])
  assert.equal(gl.texImage3D(), undefined)
  gl.texImage3D()
  assert.equal(gl.getError(), gl.INVALID_OPERATION)
})
