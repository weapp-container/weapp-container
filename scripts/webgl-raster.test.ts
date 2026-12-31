import assert from 'node:assert/strict'
import test from 'node:test'
import { readCoreSource } from './lib/core-bootstrap-source.ts'

// The software WebGL subset is plain JavaScript included in the QuickJS
// bootstrap. These tests drive that same source from Node.
const raster = readCoreSource('webgl-raster.ts')
const webgl = readCoreSource('webgl.ts')
const createContext = new Function(`${raster}\n${webgl}\nreturn __container_create_webgl_context;`)()

const vertex = 'attribute vec2 a_position; void main(){ gl_Position = vec4(a_position, 0.0, 1.0); }'
const red = 'void main(){ gl_FragColor = vec4(1.0, 0.0, 0.0, 1.0); }'

function context(width, height) {
  return createContext({ width, height })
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

function triangle(gl) {
  const buffer = gl.createBuffer()
  gl.bindBuffer(gl.ARRAY_BUFFER, buffer)
  gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 3, -1, -1, 3]), gl.STATIC_DRAW)
  const location = gl.getAttribLocation(gl.getParameter(gl.CURRENT_PROGRAM), 'a_position')
  assert.ok(location >= 0)
  gl.enableVertexAttribArray(location)
  gl.vertexAttribPointer(location, 2, gl.FLOAT, false, 0, 0)
  gl.drawArrays(gl.TRIANGLES, 0, 3)
}

function pixel(gl, x, y) {
  const bytes = new Uint8Array(4)
  gl.readPixels(x, y, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, bytes)
  return [bytes[0], bytes[1], bytes[2], bytes[3]]
}

test('clear and readPixels still write the drawing buffer', () => {
  const gl = context(2, 2)
  gl.clearColor(0, 1, 0, 1)
  gl.clear(gl.COLOR_BUFFER_BIT)
  assert.deepEqual(pixel(gl, 0, 0), [0, 255, 0, 255])
  assert.equal(gl.getParameter(gl.RENDERER), 'software-canvas')
  assert.equal(gl.getParameter(gl.DEPTH_BITS), 0)
})

test('linked shader plans keep simultaneous swizzles and refresh uniforms between draws', () => {
  const gl = context(4, 4)
  const linked = program(gl, vertex, `uniform vec4 tint;
    void main(){vec4 c=tint; c.xy=c.yx; gl_FragColor=c;}`)
  const tint = gl.getUniformLocation(linked, 'tint')
  gl.uniform4f(tint, 1, 0, 0, 1)
  triangle(gl)
  assert.deepEqual(pixel(gl, 1, 1), [0, 255, 0, 255])
  gl.uniform4f(tint, 0, 1, 0.5, 1)
  gl.drawArrays(gl.TRIANGLES, 0, 3)
  assert.deepEqual(pixel(gl, 1, 1), [255, 0, 128, 255])
})

test('a cached shader reselects nested branches and keeps mat2 scalar constructors diagonal', () => {
  const gl = context(2, 2)
  const linked = program(gl, vertex, `uniform float mode;
    void main(){
      vec2 c = mat2(0.5) * vec2(1., 0.);
      gl_FragColor = mode < 0. ? vec4(c, 0., 1.) : (mode == 0. ? vec4(0., 1., 0., 1.) : vec4(0., 0., 1., 1.));
    }`)
  const mode = gl.getUniformLocation(linked, 'mode')
  gl.uniform1f(mode, -1)
  triangle(gl)
  assert.deepEqual(pixel(gl, 1, 1), [128, 0, 0, 255])
  gl.uniform1f(mode, 0)
  gl.drawArrays(gl.TRIANGLES, 0, 3)
  assert.deepEqual(pixel(gl, 1, 1), [0, 255, 0, 255])
  gl.uniform1f(mode, 1)
  gl.drawArrays(gl.TRIANGLES, 0, 3)
  assert.deepEqual(pixel(gl, 1, 1), [0, 0, 255, 255])
})

test('strips and fans preserve winding and the first fan vertex when the vertex ring wraps', () => {
  const gl = context(8, 8)
  program(gl, vertex, red)
  gl.enable(gl.CULL_FACE)
  gl.cullFace(gl.BACK)
  gl.bindBuffer(gl.ARRAY_BUFFER, gl.createBuffer())
  const loc = gl.getAttribLocation(gl.getParameter(gl.CURRENT_PROGRAM), 'a_position')
  gl.enableVertexAttribArray(loc)
  for (const [mode, coords] of [
    [gl.TRIANGLE_STRIP, [-1, 1, -1, -1, 0, 1, 0, -1, 1, 1, 1, -1]],
    [gl.TRIANGLE_FAN, [0, 0, -1, -1, 1, -1, 1, 1, -1, 1, -1, -1]],
  ]) {
    gl.clear(gl.COLOR_BUFFER_BIT)
    gl.bufferData(gl.ARRAY_BUFFER, new Float32Array(coords), gl.STATIC_DRAW)
    gl.vertexAttribPointer(loc, 2, gl.FLOAT, false, 0, 0)
    gl.drawArrays(mode, 0, coords.length / 2)
    assert.equal(gl.getError(), gl.NO_ERROR)
    for (const x of [1, 6]) for (const y of [1, 6]) assert.deepEqual(pixel(gl, x, y), [255, 0, 0, 255])
  }
})

test('an out-of-range final vertex rejects the whole draw before painting any triangles', () => {
  const gl = context(4, 4)
  program(gl, vertex, red)
  triangle(gl)
  gl.clearColor(0, 0, 1, 1)
  gl.clear(gl.COLOR_BUFFER_BIT)
  gl.drawArrays(gl.TRIANGLES, 0, 6)
  assert.equal(gl.getError(), gl.INVALID_OPERATION)
  assert.deepEqual(pixel(gl, 1, 1), [0, 0, 255, 255])
  const indices = gl.createBuffer()
  gl.bindBuffer(gl.ELEMENT_ARRAY_BUFFER, indices)
  gl.bufferData(gl.ELEMENT_ARRAY_BUFFER, new Uint16Array([0, 1, 2, 1, 2, 3]), gl.STATIC_DRAW)
  gl.drawElements(gl.TRIANGLES, 6, gl.UNSIGNED_SHORT, 0)
  assert.equal(gl.getError(), gl.INVALID_OPERATION)
  assert.deepEqual(pixel(gl, 1, 1), [0, 0, 255, 255])
})

test('control flow is rejected and does not draw', () => {
  const gl = context(4, 4)
  gl.clearColor(0, 0, 1, 1)
  gl.clear(gl.COLOR_BUFFER_BIT)
  const fragment = shader(gl, gl.FRAGMENT_SHADER, 'void main(){ if (true) gl_FragColor = vec4(1.0); }')
  assert.equal(gl.getShaderParameter(fragment, gl.COMPILE_STATUS), false)
  assert.match(gl.getShaderInfoLog(fragment), /if is not supported/)
  const linked = gl.createProgram()
  gl.attachShader(linked, mustCompile(gl, gl.VERTEX_SHADER, vertex))
  gl.attachShader(linked, fragment)
  gl.linkProgram(linked)
  assert.equal(gl.getProgramParameter(linked, gl.LINK_STATUS), false)
  gl.drawArrays(gl.TRIANGLES, 0, 3)
  assert.equal(gl.getError(), gl.INVALID_OPERATION)
  assert.deepEqual(pixel(gl, 0, 0), [0, 0, 255, 255])
})

test('a compiled triangle paints every pixel of a 4x4 buffer', () => {
  const gl = context(4, 4)
  gl.clearColor(0, 1, 0, 1)
  gl.clear(gl.COLOR_BUFFER_BIT)
  program(gl, vertex, red)
  triangle(gl)
  assert.equal(gl.getError(), gl.NO_ERROR)
  for (let y = 0; y < 4; y += 1) {
    for (let x = 0; x < 4; x += 1) assert.deepEqual(pixel(gl, x, y), [255, 0, 0, 255])
  }
})

test('points and lines are rejected instead of being pretended', () => {
  const gl = context(4, 4)
  program(gl, vertex, red)
  gl.drawArrays(gl.POINTS, 0, 1)
  assert.equal(gl.getError(), gl.INVALID_OPERATION)
  gl.drawArrays(gl.LINES, 0, 2)
  assert.equal(gl.getError(), gl.INVALID_OPERATION)
})

test('mat4 uniform, scissor, and back-face culling affect coverage', () => {
  const gl = context(4, 4)
  const vs = `
    attribute vec2 a_position;
    uniform mat4 u_mvp;
    void main() { gl_Position = u_mvp * vec4(a_position, 0.0, 1.0); }
  `
  program(gl, vs, red)
  const location = gl.getUniformLocation(gl.getParameter(gl.CURRENT_PROGRAM), 'u_mvp')
  gl.uniformMatrix4fv(location, false, [
    1, 0, 0, 0,
    0, 1, 0, 0,
    0, 0, 1, 0,
    4, 0, 0, 1,
  ])
  gl.clearColor(0, 0, 1, 1)
  gl.clear(gl.COLOR_BUFFER_BIT)
  triangle(gl)
  assert.deepEqual(pixel(gl, 1, 1), [0, 0, 255, 255], 'translated triangle should leave the buffer')
  gl.uniformMatrix4fv(location, false, [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1])
  gl.enable(gl.SCISSOR_TEST)
  gl.scissor(2, 0, 2, 4)
  triangle(gl)
  assert.deepEqual(pixel(gl, 0, 0), [0, 0, 255, 255])
  assert.deepEqual(pixel(gl, 3, 0), [255, 0, 0, 255])
  gl.disable(gl.SCISSOR_TEST)
  gl.clear(gl.COLOR_BUFFER_BIT)
  const cw = gl.createBuffer()
  gl.bindBuffer(gl.ARRAY_BUFFER, cw)
  gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, -1, 1, 1, -1]), gl.STATIC_DRAW)
  const attrib = gl.getAttribLocation(gl.getParameter(gl.CURRENT_PROGRAM), 'a_position')
  gl.vertexAttribPointer(attrib, 2, gl.FLOAT, false, 0, 0)
  gl.enable(gl.CULL_FACE)
  gl.drawArrays(gl.TRIANGLES, 0, 3)
  assert.deepEqual(pixel(gl, 0, 0), [0, 0, 255, 255], 'clockwise triangle is culled')
  gl.disable(gl.CULL_FACE)
  gl.drawArrays(gl.TRIANGLES, 0, 3)
  assert.deepEqual(pixel(gl, 0, 0), [255, 0, 0, 255])
})

test('src-alpha blending composites over the clear color', () => {
  const gl = context(4, 4)
  program(gl, vertex, 'void main(){ gl_FragColor = vec4(0.0, 1.0, 0.0, 0.5); }')
  gl.clearColor(1, 0, 0, 1)
  gl.clear(gl.COLOR_BUFFER_BIT)
  gl.enable(gl.BLEND)
  gl.blendFunc(gl.SRC_ALPHA, gl.ONE_MINUS_SRC_ALPHA)
  triangle(gl)
  assert.deepEqual(pixel(gl, 2, 2), [128, 128, 0, 191])
})

test('Cocos-style sprite shader samples a textured quad', () => {
  const gl = context(4, 4)
  const vs = `
    attribute vec2 a_position;
    attribute vec2 a_texCoord;
    attribute vec4 a_color;
    varying vec2 v_texCoord;
    varying vec4 v_color;
    void main() {
      gl_Position = vec4(a_position, 0.0, 1.0);
      v_texCoord = a_texCoord;
      v_color = a_color;
    }
  `
  const fs = `
    #ifdef GL_ES
    precision lowp float;
    #endif
    varying vec2 v_texCoord;
    varying vec4 v_color;
    uniform sampler2D CC_Texture0;
    void main() {
      gl_FragColor = v_color * texture2D(CC_Texture0, v_texCoord);
    }
  `
  const linked = program(gl, vs, fs)
  assert.equal(gl.getProgramParameter(linked, gl.ACTIVE_ATTRIBUTES), 3)
  assert.equal(gl.getActiveUniform(linked, 0).name, 'CC_Texture0')
  const positions = gl.createBuffer()
  gl.bindBuffer(gl.ARRAY_BUFFER, positions)
  gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 1, -1, -1, 1, 1, 1]), gl.STATIC_DRAW)
  const position = gl.getAttribLocation(linked, 'a_position')
  gl.enableVertexAttribArray(position)
  gl.vertexAttribPointer(position, 2, gl.FLOAT, false, 0, 0)
  const coords = gl.createBuffer()
  gl.bindBuffer(gl.ARRAY_BUFFER, coords)
  gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([0, 0, 1, 0, 0, 1, 1, 1]), gl.STATIC_DRAW)
  const texCoord = gl.getAttribLocation(linked, 'a_texCoord')
  gl.enableVertexAttribArray(texCoord)
  gl.vertexAttribPointer(texCoord, 2, gl.FLOAT, false, 0, 0)
  const colors = gl.createBuffer()
  gl.bindBuffer(gl.ARRAY_BUFFER, colors)
  gl.bufferData(gl.ARRAY_BUFFER, new Uint8Array([
    128, 128, 128, 255, 128, 128, 128, 255, 128, 128, 128, 255, 128, 128, 128, 255,
  ]), gl.STATIC_DRAW)
  const color = gl.getAttribLocation(linked, 'a_color')
  gl.enableVertexAttribArray(color)
  gl.vertexAttribPointer(color, 4, gl.UNSIGNED_BYTE, true, 0, 0)
  const indices = gl.createBuffer()
  gl.bindBuffer(gl.ELEMENT_ARRAY_BUFFER, indices)
  gl.bufferData(gl.ELEMENT_ARRAY_BUFFER, new Uint16Array([0, 1, 2, 2, 1, 3]), gl.STATIC_DRAW)
  const texture = gl.createTexture()
  gl.bindTexture(gl.TEXTURE_2D, texture)
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.NEAREST)
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.NEAREST)
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE)
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE)
  gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, {
    width: 2,
    height: 2,
    data: new Uint8Array([
      255, 0, 0, 255, 0, 255, 0, 255,
      0, 0, 255, 255, 255, 255, 255, 255,
    ]),
  })
  gl.uniform1i(gl.getUniformLocation(linked, 'CC_Texture0'), 0)
  gl.drawElements(gl.TRIANGLES, 6, gl.UNSIGNED_SHORT, 0)
  assert.equal(gl.getError(), gl.NO_ERROR)
  assert.deepEqual(pixel(gl, 0, 0), [128, 0, 0, 255])
  assert.deepEqual(pixel(gl, 3, 0), [0, 128, 0, 255])
  assert.deepEqual(pixel(gl, 0, 3), [0, 0, 128, 255])
  assert.deepEqual(pixel(gl, 3, 3), [128, 128, 128, 255])
})

test('object-like defines, built-ins, and a mismatched varying', () => {
  const gl = context(4, 4)
  program(gl, vertex, `
    #define RED 1.0
    #if defined(GL_ES)
    void main(){ gl_FragColor = vec4(dot(vec3(RED, 0.0, 0.0), vec3(1.0, 0.0, 0.0)), mix(0.0, 1.0, 0.5), 0.0, 1.0); }
    #endif
  `)
  triangle(gl)
  assert.deepEqual(pixel(gl, 1, 1), [255, 128, 0, 255])
  const broken = gl.createProgram()
  gl.attachShader(broken, mustCompile(gl, gl.VERTEX_SHADER, 'attribute vec2 a_position; varying vec2 v_uv; void main(){ gl_Position = vec4(a_position, 0.0, 1.0); v_uv = a_position; }'))
  gl.attachShader(broken, mustCompile(gl, gl.FRAGMENT_SHADER, 'varying vec4 v_uv; void main(){ gl_FragColor = v_uv; }'))
  gl.linkProgram(broken)
  assert.equal(gl.getProgramParameter(broken, gl.LINK_STATUS), false)
  assert.match(gl.getProgramInfoLog(broken), /vec2 in the vertex shader and vec4/)
  const tangent = shader(gl, gl.FRAGMENT_SHADER, 'void main(){ gl_FragColor = vec4(tan(1.0)); }')
  assert.equal(gl.getShaderParameter(tangent, gl.COMPILE_STATUS), false)
  assert.match(gl.getShaderInfoLog(tangent), /tan/)
})

test('texture upload snapshots the owned offscreen 2D pixels, not public canvas properties', () => {
  const { createCanvas, createGl } = new Function('globalThis', `
    const __container_capability = () => "supported";
    const __container_options = options => options;
    ${readCoreSource('offscreen-raster.ts')}
    ${readCoreSource('canvas.ts')}
    ${raster}
    ${webgl}
    return { createCanvas: __container_create_offscreen_canvas, createGl: __container_create_webgl_context };
  `)({ __container_offscreen_canvas_id: 0 })
  const canvas = createCanvas({ type: '2d', width: 1, height: 1 })
  const paint = canvas.getContext('2d')
  paint.fillStyle = '#336699'
  paint.fillRect(0, 0, 1, 1)
  const gl = createGl({ width: 2, height: 2 })
  program(gl, vertex, 'uniform sampler2D u_tex; void main(){ gl_FragColor = texture2D(u_tex, vec2(0.5, 0.5)); }')
  gl.bindTexture(gl.TEXTURE_2D, gl.createTexture())
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.NEAREST)
  const upload = source => gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, source)
  upload({ ...canvas })
  assert.equal(gl.getError(), gl.INVALID_OPERATION)
  canvas.getContext = paint.getImageData = () => assert.fail('public readback was called')
  canvas.data = new Uint8Array([255, 0, 0, 255])
  upload(canvas)
  assert.equal(gl.getError(), gl.NO_ERROR)
  paint.clearRect(0, 0, 1, 1)
  triangle(gl)
  assert.deepEqual(pixel(gl, 0, 0), [51, 102, 153, 255])
  upload(canvas)
  triangle(gl)
  assert.deepEqual(pixel(gl, 0, 0), [0, 0, 0, 0])
  const atlas = createCanvas({ type: '2d', width: 8, height: 8 })
  const ctx = atlas.getContext('2d')
  ctx.translate(4, 4)
  const brush = ctx.createLinearGradient(-4, 0, 4, 0)
  brush.addColorStop(0, '#ff0000')
  brush.addColorStop(1, '#0000ff')
  ctx.fillStyle = brush
  ctx.beginPath()
  ctx.arc(0, 0, 3, 0, 2 * Math.PI)
  ctx.fill()
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.NEAREST)
  upload(atlas)
  assert.equal(gl.getError(), gl.NO_ERROR)
  triangle(gl)
  assert.deepEqual(pixel(gl, 0, 0), [112, 0, 143, 255])
})

test('flip-y changes which texel is at the bottom, and a bound framebuffer is not the screen', () => {
  const gl = context(2, 2)
  program(gl, vertex, 'uniform sampler2D u_tex; void main(){ gl_FragColor = texture2D(u_tex, vec2(0.5, 0.25)); }')
  const texture = gl.createTexture()
  gl.bindTexture(gl.TEXTURE_2D, texture)
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.NEAREST)
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.NEAREST)
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE)
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE)
  const bytes = new Uint8Array([255, 0, 0, 255, 0, 255, 0, 255])
  gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, 1, 2, 0, gl.RGBA, gl.UNSIGNED_BYTE, bytes)
  triangle(gl)
  assert.deepEqual(pixel(gl, 0, 0), [255, 0, 0, 255])
  gl.pixelStorei(gl.UNPACK_FLIP_Y_WEBGL, true)
  gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, 1, 2, 0, gl.RGBA, gl.UNSIGNED_BYTE, bytes)
  triangle(gl)
  assert.deepEqual(pixel(gl, 0, 0), [0, 255, 0, 255])
  const framebuffer = gl.createFramebuffer()
  gl.bindFramebuffer(gl.FRAMEBUFFER, framebuffer)
  assert.equal(gl.checkFramebufferStatus(gl.FRAMEBUFFER), gl.FRAMEBUFFER_INCOMPLETE_MISSING_ATTACHMENT)
  gl.drawArrays(gl.TRIANGLES, 0, 3)
  assert.equal(gl.getError(), gl.INVALID_FRAMEBUFFER_OPERATION)
})

test('software WebGL 1 does not expose OES_texture_float or vertex texture units', () => {
  const gl = context(2, 2)
  assert.equal(gl.getExtension('OES_texture_float'), null)
  assert.equal(gl.getParameter(gl.MAX_VERTEX_TEXTURE_IMAGE_UNITS), 0)
  assert.equal(gl.TEXTURE1, gl.TEXTURE0 + 1)
  const tex = gl.createTexture()
  gl.bindTexture(gl.TEXTURE_2D, tex)
  gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, 1, 1, 0, gl.RGBA, gl.FLOAT, new Float32Array(4))
  assert.equal(gl.getError(), gl.INVALID_ENUM)
})
