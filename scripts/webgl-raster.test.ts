import assert from 'node:assert/strict'
import test from 'node:test'
import { runInNewContext } from 'node:vm'
import { readCoreSource } from './lib/core-bootstrap-source.ts'

// The software WebGL subset is plain JavaScript included in the QuickJS
// bootstrap. These tests drive that same source from Node.
const raster = [readCoreSource('webgl-shader.ts'), readCoreSource('webgl-filter.ts'), readCoreSource('webgl-raster.ts')].join('\n')
const webgl = [readCoreSource('webgl-depth.ts'), readCoreSource('webgl-targets.ts'), readCoreSource('webgl-pixels.ts'), readCoreSource('webgl.ts')].join('\n')
const webgl2 = [readCoreSource('webgl-glsl300.ts'), readCoreSource('webgl2.ts')].join('\n')
const [createContext, createContext2] = new Function(`${raster}\n${webgl}\n${webgl2}
  return [__container_create_webgl_context, __container_create_webgl2_context];`)()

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

test('smoothstep coverage accepts scalar and matching vector edges and rejects mixed dimensions', () => {
  const gl = context(2, 2)
  program(gl, vertex, `void main(){
    float a=smoothstep(-1.0,1.0,-0.5);
    vec2 b=smoothstep(0.0,1.0,vec2(0.5,2.0));
    float c=smoothstep(vec2(0.0,0.5),vec2(1.0),vec2(0.0,0.875)).y;
    gl_FragColor=vec4(a,b,c);
  }`)
  triangle(gl)
  assert.deepEqual(pixel(gl, 0, 0), [40, 128, 255, 215])
  const invalid = shader(gl, gl.FRAGMENT_SHADER, 'void main(){gl_FragColor=smoothstep(vec2(0.),vec2(1.),vec4(0.5));}')
  assert.equal(gl.getShaderParameter(invalid, gl.COMPILE_STATUS), false)
  assert.match(gl.getShaderInfoLog(invalid), /invalid smoothstep/)
})

test('clear and readPixels still write the drawing buffer', () => {
  const gl = context(2, 2)
  gl.clearColor(0, 1, 0, 1)
  gl.clear(gl.COLOR_BUFFER_BIT)
  assert.deepEqual(pixel(gl, 0, 0), [0, 255, 0, 255])
  assert.equal(gl.getParameter(gl.RENDERER), 'software-canvas')
})

test('clears only the clipped framebuffer rows and enabled colour channels', () => {
  const gl = context(3, 2)
  gl.clearColor(0, 0, 1, 0)
  gl.clear(gl.COLOR_BUFFER_BIT)
  gl.viewport(2, 0, 1, 1)
  gl.enable(gl.SCISSOR_TEST)
  gl.scissor(-1, 1, 3, 7)
  gl.colorMask(true, true, false, true)
  gl.clearColor(1, 0, 0, 1)
  gl.clear(gl.COLOR_BUFFER_BIT)
  assert.deepEqual(pixel(gl, 0, 1), [255, 0, 255, 255])
  assert.deepEqual(pixel(gl, 1, 1), [255, 0, 255, 255])
  assert.deepEqual(pixel(gl, 2, 1), [0, 0, 255, 0])
  assert.deepEqual(pixel(gl, 1, 0), [0, 0, 255, 0])
  gl.scissor(1, 0, 0, 2)
  gl.clear(gl.COLOR_BUFFER_BIT)
  gl.disable(gl.SCISSOR_TEST)
  gl.clear(gl.COLOR_BUFFER_BIT | 1)
  assert.equal(gl.getError(), gl.INVALID_VALUE)
  assert.deepEqual(pixel(gl, 1, 0), [0, 0, 255, 0])
})

test('RGBA readback respects aligned subviews, edge clipping and rejects a short final row atomically', () => {
  const gl = context(1, 2)
  gl.clearColor(0, 1, 0, 1)
  gl.clear(gl.COLOR_BUFFER_BIT)
  assert.equal(gl.getParameter(gl.PACK_ALIGNMENT), 4)
  gl.pixelStorei(gl.PACK_ALIGNMENT, 8)
  gl.pixelStorei(gl.UNPACK_ALIGNMENT, 1)
  const data = new Uint8Array(14).fill(79)
  gl.readPixels(0, 0, 1, 2, gl.RGBA, gl.UNSIGNED_BYTE, data.subarray(1, 12))
  assert.equal(gl.getError(), gl.INVALID_OPERATION)
  assert.ok(data.every(v => v === 79))
  gl.readPixels(0, 0, 1, 2, gl.RGBA, gl.UNSIGNED_BYTE, data.subarray(1, 13))
  assert.deepEqual([...data], [79, 0, 255, 0, 255, 79, 79, 79, 79, 0, 255, 0, 255, 79])
  gl.pixelStorei(gl.PACK_ALIGNMENT, 3)
  assert.equal(gl.getError(), gl.INVALID_VALUE)
  assert.equal(gl.getParameter(gl.PACK_ALIGNMENT), 8)
  assert.equal(gl.getParameter(gl.UNPACK_ALIGNMENT), 1)
  gl.readPixels(-1, 0, 3, 1, gl.RGBA, gl.UNSIGNED_BYTE, data)
  assert.deepEqual([...data.slice(0, 12)], [0, 0, 0, 0, 0, 255, 0, 255, 0, 0, 0, 0])
  gl.readPixels(0, 0, -1, 1, gl.RGBA, gl.UNSIGNED_BYTE, data)
  assert.equal(gl.getError(), gl.INVALID_VALUE)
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

test('unbounded loops are rejected and do not draw', () => {
  const gl = context(4, 4)
  gl.clearColor(0, 0, 1, 1)
  gl.clear(gl.COLOR_BUFFER_BIT)
  const fragment = shader(gl, gl.FRAGMENT_SHADER, 'void main(){ while (true) gl_FragColor = vec4(1.0); }')
  assert.equal(gl.getShaderParameter(fragment, gl.COMPILE_STATUS), false)
  assert.match(gl.getShaderInfoLog(fragment), /while is not supported/)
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

test('source-over keeps masked channels and switches to independent alpha factors on the next draw', () => {
  const gl = context(2, 1)
  program(gl, vertex, 'void main(){gl_FragColor=vec4(.25,.25,0.,.5);}')
  gl.clearColor(40 / 255, 60 / 255, 80 / 255, 100 / 255)
  gl.clear(gl.COLOR_BUFFER_BIT)
  gl.enable(gl.BLEND)
  gl.blendFunc(gl.ONE, gl.ONE_MINUS_SRC_ALPHA)
  gl.colorMask(true, false, true, true)
  triangle(gl)
  assert.deepEqual(pixel(gl, 0, 0), [84, 60, 40, 178])
  gl.colorMask(true, true, true, true)
  gl.blendFuncSeparate(gl.ONE, gl.ONE_MINUS_SRC_ALPHA, gl.ZERO, gl.ONE)
  triangle(gl)
  assert.deepEqual(pixel(gl, 1, 0), [106, 94, 20, 178])
  assert.equal(gl.getError(), gl.NO_ERROR)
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

const uvVertex = `attribute vec2 a_position;
varying vec2 uv;
void main(){ gl_Position = vec4(a_position, 0., 1.); uv = (a_position + 1.) * 0.5; }`

test('a refused CPU pass cannot leak backing stores or corrupt the JS fallback through array extensions', () => {
  const { make, protect, report, row } = runInNewContext(`
    let intercepted = 0, refused = 0;
    globalThis.__container_host_cpu_filter = () => { refused++; return new ArrayBuffer(3); };
    ${raster}
    ${webgl}
    ({ make: __container_create_webgl_context, row: new Uint8Array(16),
       protect() {
         const typed = Object.getPrototypeOf(Uint8Array.prototype);
         for (const [ctor, prop] of [[Uint8Array, 'buffer'], [Uint8Array, 'byteOffset'], [Float64Array, 'buffer']]) {
           const get = Object.getOwnPropertyDescriptor(typed, prop).get;
           Object.defineProperty(ctor.prototype, prop, {get(){intercepted++;return get.call(this)}});
         }
         const size = Object.getOwnPropertyDescriptor(ArrayBuffer.prototype, 'byteLength').get;
         Object.defineProperty(ArrayBuffer.prototype, 'byteLength', {get(){intercepted++;return size.call(this)}});
       },
       report: () => [intercepted,refused,typeof globalThis.__container_host_cpu_filter] })`)
  const gl = make({ width: 4, height: 1 })
  program(gl, uvVertex, 'varying vec2 uv;uniform sampler2D img;void main(){gl_FragColor=texture2D(img,uv);}')
  gl.bindTexture(gl.TEXTURE_2D, gl.createTexture())
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.NEAREST)
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.NEAREST)
  gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, 2, 1, 0, gl.RGBA, gl.UNSIGNED_BYTE,
    new Uint8Array([240, 10, 20, 255, 3, 50, 220, 255]))
  triangle(gl)
  gl.clearColor(0, 0, 0, 1)
  gl.clear(gl.COLOR_BUFFER_BIT)
  protect()
  gl.drawArrays(gl.TRIANGLES, 0, 3)
  assert.deepEqual(Array.from(report()), [0, 2, 'undefined'])
  gl.readPixels(0, 0, 4, 1, gl.RGBA, gl.UNSIGNED_BYTE, row)
  assert.deepEqual(Array.from(row), [240,10,20,255, 240,10,20,255, 3,50,220,255, 3,50,220,255])
  assert.equal(gl.getError(), gl.NO_ERROR)
})

test('color filters preserve aliases across conditional unpremultiply and column-major matrices', () => {
  const gl = context(2, 1)
  const p = program(gl, uvVertex, `varying vec2 uv; uniform sampler2D img; uniform mat4 m;
    void main(){
      vec4 src = texture2D(img, uv);
      vec4 original = src;
      if (src.a > 0.) src.rgb /= src.a;
      vec4 c = clamp(m * src, 0., 1.);
      gl_FragColor = vec4(c.rgb, original.r);
    }`)
  gl.bindTexture(gl.TEXTURE_2D, gl.createTexture())
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.NEAREST)
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.NEAREST)
  gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, 2, 1, 0, gl.RGBA, gl.UNSIGNED_BYTE,
    new Uint8Array([64, 200, 32, 128, 20, 0, 10, 0]))
  const matrix = gl.getUniformLocation(p, 'm')
  gl.uniformMatrix4fv(matrix, false, [0,1,0,0, 0,0,1,0, 1,0,0,0, 0,0,0,1])
  triangle(gl)
  assert.deepEqual(pixel(gl, 0, 0), [64, 128, 255, 64])
  assert.deepEqual(pixel(gl, 1, 0), [10, 20, 0, 20])
  gl.uniformMatrix4fv(matrix, false, [1,0,0,0, 0,1,0,0, 0,0,1,0, 0,0,0,1])
  triangle(gl)
  assert.deepEqual(pixel(gl, 0, 0), [128, 255, 64, 64])
  assert.deepEqual(pixel(gl, 1, 0), [20, 0, 10, 20])
})

test('ordered sampler choices honor ties, swizzles, reassignment and changed units', () => {
  const gl = context(4, 1)
  const p = program(gl, uvVertex, `varying vec2 uv;
    uniform sampler2D a, b, c;
    uniform float split;
    void main() {
      vec4 selected;
      if (uv.x <= split) selected = texture2D(a, uv);
      else if (uv.x < .75) selected = texture2D(b, 1. - uv);
      else selected = texture2D(c, uv.yx);
      vec4 old = selected;
      if (split >= uv.x) selected = texture2D(c, uv);
      else selected = texture2D(a, uv);
      gl_FragColor = vec4(old.r, selected.r, old.g, 1.);
    }`)
  for (let i = 0; i < 3; i++) {
    const v = 40 * (i + 1)
    gl.activeTexture(gl.TEXTURE0 + i)
    gl.bindTexture(gl.TEXTURE_2D, gl.createTexture())
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.NEAREST)
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.NEAREST)
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, 2, 1, 0, gl.RGBA, gl.UNSIGNED_BYTE,
      new Uint8Array([v, 10, 0, 255, v + 1, 20, 0, 255]))
  }
  gl.uniform1i(gl.getUniformLocation(p, 'b'), 1)
  gl.uniform1i(gl.getUniformLocation(p, 'c'), 2)
  gl.uniform1f(gl.getUniformLocation(p, 'split'), .375)
  triangle(gl)
  assert.deepEqual(pixel(gl, 1, 0), [40, 120, 10, 255])
  assert.deepEqual(pixel(gl, 2, 0), [80, 41, 10, 255])
  assert.deepEqual(pixel(gl, 3, 0), [121, 41, 20, 255])
  gl.uniform1i(gl.getUniformLocation(p, 'a'), 1)
  gl.uniform1i(gl.getUniformLocation(p, 'b'), 0)
  gl.uniform1f(gl.getUniformLocation(p, 'split'), .125)
  triangle(gl)
  assert.deepEqual(pixel(gl, 0, 0), [80, 120, 10, 255])
  assert.deepEqual(pixel(gl, 1, 0), [41, 80, 20, 255])
  assert.deepEqual(pixel(gl, 3, 0), [121, 81, 20, 255])
  assert.equal(gl.getError(), gl.NO_ERROR)
})

test('linear sampling preserves fractions on one axis, across wraps and next to texel centers', () => {
  const gl = context(1, 1)
  const p = program(gl, vertex, 'uniform sampler2D tex;uniform vec2 xy;void main(){gl_FragColor=texture2D(tex, xy);}')
  gl.bindTexture(gl.TEXTURE_2D, gl.createTexture())
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR)
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR)
  gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, 2, 2, 0, gl.RGBA, gl.UNSIGNED_BYTE,
    new Uint8Array([0, 0, 0, 255, 240, 0, 0, 255, 0, 200, 0, 255, 240, 200, 120, 255]))
  function at(x, y) {
    gl.uniform2f(gl.getUniformLocation(p, 'xy'), x, y)
    triangle(gl)
    return pixel(gl, 0, 0)
  }
  assert.deepEqual(at(.25, .25), [0, 0, 0, 255])
  assert.deepEqual(at(.25 + 1 / 256, .25), [2, 0, 0, 255])
  assert.deepEqual(at(.75, .5), [240, 100, 60, 255])
  assert.deepEqual(at(1, .75), [120, 200, 60, 255])
  assert.deepEqual(at(.5, .5), [120, 100, 30, 255])
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.MIRRORED_REPEAT)
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE)
  assert.deepEqual(at(-.75, 1.25), [240, 200, 120, 255])
  assert.deepEqual(at(1.5, -.25), [120, 0, 0, 255])
  assert.equal(gl.getError(), gl.NO_ERROR)
})

test('neighbour taps keep independent values when offsets, units and images change', () => {
  const gl = context(4, 1)
  const p = program(gl, uvVertex, `varying vec2 uv;
    uniform sampler2D atlas;
    uniform vec2 shift;
    vec4 tap(vec2 xy) {
      if (xy.x < 0. || xy.x > 1. || xy.y < 0. || xy.y > 1.) return vec4(0.);
      return texture2D(atlas, xy);
    }
    void main(){
      vec4 a = tap(uv - shift);
      vec4 b = tap(uv + shift);
      vec4 keep = a;
      a = max(a, b);
      gl_FragColor = vec4(keep.r, b.r, a.r, min(a.a, 1.));
    }`)
  function image(unit, red, filter) {
    const t = gl.TEXTURE_2D
    gl.activeTexture(gl.TEXTURE0 + unit)
    gl.bindTexture(t, gl.createTexture())
    gl.texParameteri(t, gl.TEXTURE_MIN_FILTER, filter)
    gl.texParameteri(t, gl.TEXTURE_MAG_FILTER, filter)
    gl.texImage2D(t, 0, gl.RGBA, 4, 1, 0, gl.RGBA, gl.UNSIGNED_BYTE,
      new Uint8Array(red.flatMap(r => [r, 0, 0, 255])))
  }
  function draw(unit, step) {
    gl.uniform1i(gl.getUniformLocation(p, 'atlas'), unit)
    gl.uniform2f(gl.getUniformLocation(p, 'shift'), step, 0)
    triangle(gl)
    assert.equal(gl.getError(), gl.NO_ERROR)
    return [0, 1, 2, 3].map(i => pixel(gl, i, 0))
  }
  image(0, [10, 20, 30, 40], gl.NEAREST)
  image(1, [24, 64, 12, 32], gl.LINEAR)
  assert.deepEqual(draw(0, .25), [[0,20,20,255],[10,30,30,255],[20,40,40,255],[30,0,30,255]])
  assert.deepEqual(draw(1, .125), [[28,44,44,255],[44,38,44,255],[38,22,38,255],[22,28,28,255]])
  image(0, [100, 80, 60, 40], gl.NEAREST)
  assert.deepEqual(draw(0, -.25), [[80,0,80,255],[60,100,100,255],[40,80,80,255],[0,60,60,255]])
  assert.deepEqual(draw(2, 0)[1], [0,0,0,255])
})

test('two texture stages observe dynamic fragment coordinates, write masks and uniform changes', () => {
  const gl = context(2, 1)
  const p = program(gl, vertex, `uniform sampler2D lookup;
    uniform float amount;
    void main(){
      vec2 xy = gl_FragCoord.xy * vec2(.5, 1.);
      vec4 a = texture2D(lookup, xy);
      vec4 b = texture2D(lookup, a.rg);
      float k = smoothstep(.0, 1., amount);
      gl_FragColor = mix(a,b,k);
    }`)
  gl.bindTexture(gl.TEXTURE_2D, gl.createTexture())
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.NEAREST)
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.NEAREST)
  gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, 2, 1, 0, gl.RGBA, gl.UNSIGNED_BYTE,
    new Uint8Array([192, 64, 20, 255, 64, 192, 200, 255]))
  const amount = gl.getUniformLocation(p, 'amount')
  gl.uniform1f(amount, 1)
  triangle(gl)
  assert.deepEqual(pixel(gl, 0, 0), [64, 192, 200, 255])
  assert.deepEqual(pixel(gl, 1, 0), [192, 64, 20, 255])
  gl.colorMask(true, false, true, false)
  gl.uniform1f(amount, .5)
  triangle(gl)
  assert.deepEqual(pixel(gl, 0, 0), [128, 192, 110, 255])
  assert.deepEqual(pixel(gl, 1, 0), [128, 64, 110, 255])
})

test('a masked dependent read does not leak its result or change the next draw', () => {
  const gl = context(4, 1)
  const p = program(gl, uvVertex, `varying vec2 uv;
    uniform sampler2D page;
    uniform float edge;
    void main(){
      gl_FragColor = uv.x < edge ? texture2D(page, texture2D(page, uv).rg) : vec4(.2,.4,.6,1.);
    }`)
  gl.bindTexture(gl.TEXTURE_2D, gl.createTexture())
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.NEAREST)
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.NEAREST)
  gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, 2, 1, 0, gl.RGBA, gl.UNSIGNED_BYTE,
    new Uint8Array([192, 64, 20, 255, 64, 192, 200, 255]))
  const edge = gl.getUniformLocation(p, 'edge')
  gl.uniform1f(edge, .5)
  triangle(gl)
  assert.deepEqual(pixel(gl, 0, 0), [64, 192, 200, 255])
  assert.deepEqual(pixel(gl, 3, 0), [51, 102, 153, 255])
  gl.uniform1f(edge, 1.)
  triangle(gl)
  assert.deepEqual(pixel(gl, 3, 0), [192, 64, 20, 255])
})

test('application array extensions cannot replace shader output on a sampler-free draw', () => {
  // Isolate the application realm so the extension cannot affect other cases.
  const make = runInNewContext(`${raster}\n${webgl}\nArray.prototype.pass = () => [1,0,1,1]; __container_create_webgl_context`, { ArrayBuffer, Float32Array, Uint8Array })
  const gl = make({ width: 2, height: 2 })
  program(gl, vertex, 'void main(){gl_FragColor=vec4(0.,1.,0.,1.);}')
  triangle(gl)
  assert.deepEqual(pixel(gl, 0, 0), [0, 255, 0, 255])
})

test('uniform nested branches sample branch-local coordinates in quad lockstep', () => {
  const gl = context(4, 2)
  const p = program(gl, uvVertex, `varying vec2 uv;
    uniform sampler2D image;
    uniform float side;
    vec4 readAt(vec2 p){return texture2D(image,p);}
    vec4 offset(vec2 p){return readAt(p + vec2(.25,0.));}
    void main(){
      vec2 tap = uv;
      if(side > 0.){
        if(true){vec2 local = vec2(.375,.5);gl_FragColor = readAt(local);}
      }else{
        tap = vec2(.125,.5);
        gl_FragColor = offset(tap) * .5 + offset(tap + vec2(.25,0.)) * .5;
      }
    }`)
  gl.bindTexture(gl.TEXTURE_2D, gl.createTexture())
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR)
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.NEAREST)
  gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, 4, 1, 0, gl.RGBA, gl.UNSIGNED_BYTE,
    new Uint8Array([255,0,0,255, 0,255,0,255, 0,0,255,255, 255,255,255,255]))
  for (const side of [1, -1, 1]) {
    gl.uniform1f(gl.getUniformLocation(p, 'side'), side)
    triangle(gl)
    for (let i = 0; i < 8; i++) assert.deepEqual(pixel(gl, i % 4, i >> 2), side > 0 ? [0,255,0,255] : [0,128,128,255])
  }
})

test('explicit mip levels survive base updates, rebuild on request, and die on replacement or deletion', () => {
  const gl = context(4, 4)
  program(gl, uvVertex, 'varying vec2 uv; uniform sampler2D image; void main(){gl_FragColor=texture2D(image,vec2(uv.x,uv.y));}')
  const t = gl.TEXTURE_2D, texture = gl.createTexture()
  gl.bindTexture(t, texture)
  gl.texParameteri(t, gl.TEXTURE_MAG_FILTER, gl.NEAREST)
  const bytes = new Uint8Array(16 * 16 * 4)
  for (let i = 0; i < 256; i++) {
    bytes[i * 4] = (i & 2) ? 0 : 255
    bytes[i * 4 + 3] = 255
  }
  const upload = () => gl.texImage2D(t, 0, gl.RGBA, 16, 16, 0, gl.RGBA, gl.UNSIGNED_BYTE, bytes)
  function read(filter) {
    gl.texParameteri(t, gl.TEXTURE_MIN_FILTER, filter)
    triangle(gl)
    assert.equal(gl.getError(), gl.NO_ERROR)
    return pixel(gl, 1, 1)[0]
  }
  upload()
  assert.equal(read(gl.NEAREST_MIPMAP_NEAREST), 0)
  gl.generateMipmap(t)
  for (const filter of [gl.NEAREST_MIPMAP_NEAREST, gl.LINEAR_MIPMAP_NEAREST, gl.NEAREST_MIPMAP_LINEAR, gl.LINEAR_MIPMAP_LINEAR]) {
    assert.equal(read(filter), 128)
  }
  const patch = new Uint8Array(4 * 4 * 4).fill(232)
  gl.texSubImage2D(t, 0, 4, 4, 4, 4, gl.RGBA, gl.UNSIGNED_BYTE, patch)
  patch.fill(0)
  assert.equal(read(gl.NEAREST_MIPMAP_NEAREST), 128)
  assert.equal(read(gl.NEAREST), 232)
  gl.generateMipmap(t)
  assert.equal(read(gl.NEAREST_MIPMAP_NEAREST), 232)
  assert.equal(pixel(gl, 2, 1)[0], 128)
  upload()
  assert.equal(read(gl.LINEAR_MIPMAP_LINEAR), 0)
  gl.generateMipmap(t)
  gl.deleteTexture(texture)
  assert.equal(gl.getParameter(gl.TEXTURE_BINDING_2D), null)
  assert.equal(gl.isTexture(texture), false)
  gl.bindTexture(t, texture)
  assert.equal(gl.getError(), gl.INVALID_OPERATION)
  gl.drawArrays(gl.TRIANGLES, 0, 3)
  assert.deepEqual(pixel(gl, 1, 1), [0, 0, 0, 255])
})

test('fragment UV scale selects minification, trilinear blends and helper lanes do not paint outside scissor', () => {
  const gl = context(4, 4)
  const p = program(gl, uvVertex, `varying vec2 uv; uniform sampler2D image; uniform float scale;
    void main(){ vec2 tap = (uv - vec2(0.375)) * scale + vec2(0.375, 0.5); gl_FragColor = texture2D(image, tap); }`)
  const scale = gl.getUniformLocation(p, 'scale')
  const t = gl.TEXTURE_2D
  gl.bindTexture(t, gl.createTexture())
  gl.texImage2D(t, 0, gl.RGBA, 4, 1, 0, gl.RGBA, gl.UNSIGNED_BYTE, new Uint8Array([
    0, 0, 0, 255, 255, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0, 255,
  ]))
  gl.generateMipmap(t)
  gl.texParameteri(t, gl.TEXTURE_MAG_FILTER, gl.NEAREST)
  gl.enable(gl.SCISSOR_TEST)
  gl.scissor(1, 1, 1, 1)
  function redAt(factor, filter) {
    gl.uniform1f(scale, factor)
    gl.texParameteri(t, gl.TEXTURE_MIN_FILTER, filter)
    triangle(gl)
    return pixel(gl, 1, 1)[0]
  }
  // LOD 0, 1 and 2 contain 255, 128 and 64 at this UV. Helper lanes
  // outside the one-pixel scissor supply derivatives, not coverage.
  assert.equal(redAt(0.5, gl.LINEAR_MIPMAP_LINEAR), 255)
  assert.equal(redAt(Math.SQRT2, gl.NEAREST_MIPMAP_LINEAR), 192)
  assert.equal(redAt(2, gl.NEAREST_MIPMAP_NEAREST), 128)
  assert.equal(redAt(2, gl.LINEAR_MIPMAP_NEAREST), 96)
  assert.equal(redAt(16, gl.LINEAR_MIPMAP_LINEAR), 64)
  assert.deepEqual(pixel(gl, 0, 1), [0, 0, 0, 0])
  assert.deepEqual(pixel(gl, 1, 0), [0, 0, 0, 0])
  assert.equal(gl.getError(), gl.NO_ERROR)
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
  paint.fillStyle = '#aa5522'
  paint.fillRect(0, 0, 1, 1)
  gl.texSubImage2D(gl.TEXTURE_2D, 0, 0, 0, gl.RGBA, gl.UNSIGNED_BYTE, canvas)
  paint.clearRect(0, 0, 1, 1)
  triangle(gl)
  assert.equal(gl.getError(), gl.NO_ERROR)
  assert.deepEqual(pixel(gl, 0, 0), [170, 85, 34, 255])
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

test('RGBA targets isolate screen, clip clears, sample updated colors and reject feedback before writing', () => {
  const gl = context(4, 4)
  const F = gl.FRAMEBUFFER, T = gl.TEXTURE_2D
  const f = gl.createFramebuffer(), t = gl.createTexture()
  gl.clearColor(0, 0, 1, 1)
  gl.clear(gl.COLOR_BUFFER_BIT)
  gl.bindFramebuffer(F, f)
  gl.clearColor(1, 0, 0, 1)
  gl.clear(gl.COLOR_BUFFER_BIT)
  assert.equal(gl.getError(), gl.INVALID_FRAMEBUFFER_OPERATION)
  const untouched = new Uint8Array(4).fill(37)
  gl.readPixels(0, 0, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, untouched)
  assert.equal(gl.getError(), gl.INVALID_FRAMEBUFFER_OPERATION)
  assert.deepEqual([...untouched], [37, 37, 37, 37])
  gl.bindTexture(T, t)
  gl.texParameteri(T, gl.TEXTURE_MIN_FILTER, gl.NEAREST)
  gl.texParameteri(T, gl.TEXTURE_MAG_FILTER, gl.NEAREST)
  gl.framebufferTexture2D(F, gl.COLOR_ATTACHMENT0, T, t, 0)
  assert.equal(gl.checkFramebufferStatus(F), gl.FRAMEBUFFER_INCOMPLETE_ATTACHMENT)
  gl.texImage2D(T, 0, gl.RGBA, 2, 2, 0, gl.RGBA, gl.UNSIGNED_BYTE, null)
  assert.equal(gl.checkFramebufferStatus(F), gl.FRAMEBUFFER_COMPLETE)
  gl.clear(gl.COLOR_BUFFER_BIT)
  gl.enable(gl.SCISSOR_TEST)
  gl.scissor(0, 0, 1, 2)
  gl.colorMask(false, true, true, true)
  gl.clearColor(0, 1, 0, 1)
  gl.clear(gl.COLOR_BUFFER_BIT)
  gl.disable(gl.SCISSOR_TEST)
  gl.colorMask(true, true, true, true)
  assert.deepEqual(pixel(gl, 0, 0), [255, 255, 0, 255])
  assert.deepEqual(pixel(gl, 1, 1), [255, 0, 0, 255])
  program(gl, uvVertex, 'varying vec2 uv;uniform sampler2D src;void main(){gl_FragColor=texture2D(src,uv);}')
  triangle(gl)
  assert.equal(gl.getError(), gl.INVALID_OPERATION)
  assert.deepEqual(pixel(gl, 1, 1), [255, 0, 0, 255])
  gl.bindFramebuffer(F, null)
  assert.deepEqual(pixel(gl, 0, 0), [0, 0, 255, 255])
  gl.texSubImage2D(T, 0, 1, 0, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, new Uint8Array([0, 255, 0, 255]))
  triangle(gl)
  assert.equal(gl.getError(), gl.NO_ERROR)
  assert.deepEqual(pixel(gl, 1, 3), [255, 255, 0, 255])
  assert.deepEqual(pixel(gl, 3, 0), [0, 255, 0, 255])
  assert.deepEqual(pixel(gl, 3, 3), [255, 0, 0, 255])
})

test('framebuffer handles are context-owned and deletion releases current attachments', () => {
  const gl = context(2, 2), other = context(2, 2)
  const F = gl.FRAMEBUFFER, T = gl.TEXTURE_2D
  const f = gl.createFramebuffer(), texture = gl.createTexture()
  gl.bindFramebuffer(F, f)
  gl.bindFramebuffer(F, other.createFramebuffer())
  assert.equal(gl.getError(), gl.INVALID_OPERATION)
  assert.equal(gl.getParameter(gl.FRAMEBUFFER_BINDING), f)
  gl.framebufferTexture2D(F, gl.COLOR_ATTACHMENT0, T, texture, 0)
  gl.framebufferTexture2D(F, gl.COLOR_ATTACHMENT0, T, other.createTexture(), 0)
  assert.equal(gl.getError(), gl.INVALID_OPERATION)
  const attached = () => gl.getFramebufferAttachmentParameter(F, gl.COLOR_ATTACHMENT0, gl.FRAMEBUFFER_ATTACHMENT_OBJECT_NAME)
  assert.equal(attached(), texture)
  gl.deleteTexture(texture)
  assert.equal(attached(), null)
  assert.equal(gl.getError(), gl.INVALID_ENUM)
  assert.equal(gl.checkFramebufferStatus(F), gl.FRAMEBUFFER_INCOMPLETE_MISSING_ATTACHMENT)
  gl.deleteFramebuffer(f)
  assert.equal(gl.getParameter(gl.FRAMEBUFFER_BINDING), null)
  gl.bindFramebuffer(F, f)
  assert.equal(gl.getError(), gl.INVALID_OPERATION)
})

test('unbound targets retain shared images after deletion, but retired handles cannot be attached again', () => {
  for (const color of [false, true]) {
    const gl = context(4, 4)
    const F = gl.FRAMEBUFFER, T = gl.TEXTURE_2D, R = gl.RENDERBUFFER
    const first = gl.createFramebuffer(), second = gl.createFramebuffer()
    const tex = gl.createTexture(), rb = gl.createRenderbuffer()
    gl.bindTexture(T, tex)
    gl.texImage2D(T, 0, gl.RGBA, 2, 2, 0, gl.RGBA, gl.UNSIGNED_BYTE, null)
    gl.bindRenderbuffer(R, rb)
    gl.renderbufferStorage(R, gl.DEPTH_COMPONENT16, 2, 2)
    const set = () => color
      ? gl.framebufferTexture2D(F, gl.COLOR_ATTACHMENT0, T, tex, 0)
      : gl.framebufferRenderbuffer(F, gl.DEPTH_ATTACHMENT, R, rb)
    for (const fb of [second, first]) {
      gl.bindFramebuffer(F, fb)
      gl.framebufferTexture2D(F, gl.COLOR_ATTACHMENT0, T, tex, 0)
      gl.framebufferRenderbuffer(F, gl.DEPTH_ATTACHMENT, R, rb)
      set()
      assert.equal(gl.checkFramebufferStatus(F), gl.FRAMEBUFFER_COMPLETE)
    }
    gl.clearColor(1, 0, 0, 1)
    gl.clear(gl.COLOR_BUFFER_BIT | gl.DEPTH_BUFFER_BIT)
    if (color) gl.deleteTexture(tex)
    else gl.deleteRenderbuffer(rb)
    const slot = color ? gl.COLOR_ATTACHMENT0 : gl.DEPTH_ATTACHMENT
    assert.equal(gl.getFramebufferAttachmentParameter(F, slot, gl.FRAMEBUFFER_ATTACHMENT_OBJECT_TYPE), gl.NONE)
    assert.equal(gl.getError(), gl.NO_ERROR)
    set()
    assert.equal(gl.getError(), gl.INVALID_OPERATION)
    gl.bindFramebuffer(F, second)
    assert.equal(gl.checkFramebufferStatus(F), gl.FRAMEBUFFER_COMPLETE)
    assert.equal(gl.getFramebufferAttachmentParameter(F, slot, gl.FRAMEBUFFER_ATTACHMENT_OBJECT_NAME), color ? tex : rb)
    assert.deepEqual(pixel(gl, 1, 0), [255, 0, 0, 255])
    gl.deleteFramebuffer(second)
    gl.deleteFramebuffer(first)
    gl.deleteTexture(tex)
    gl.deleteRenderbuffer(rb)
    assert.equal(gl.getError(), gl.NO_ERROR)
  }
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

test('software helpers clamp taps, blend vectors and keep per-branch locals private', () => {
  const gl = context(4, 1)
  const vs = 'attribute vec2 a_position; varying vec2 v; void main(){v=a_position*0.5+0.5;gl_Position=vec4(a_position,0.,1.);}'
  program(gl, vs, `varying vec2 v;
    vec4 ramp(vec2 p) {
      if (p.x < 0. || p.x > 1. || !(p.y > 0. && p.y < 1.)) return vec4(0.);
      return vec4(p.x, 0., 1., 1.);
    }
    void main() {
      vec4 c=ramp(v - vec2(.25,0.));
      c += ramp(v + vec2(.25,0.));
      float a=1.;
      if(c.a > 1.) {float a=c.a; c.rgb /= a;}
      else if (sign(v.x-.5) < 0.) c.g=1.;
      else c.gb *= .5;
      gl_FragColor=vec4(c.rgb,a);
    }`)
  triangle(gl)
  assert.deepEqual(pixel(gl, 0, 0), [96, 255, 255, 255])
  assert.deepEqual(pixel(gl, 1, 0), [96, 0, 255, 255])
  assert.deepEqual(pixel(gl, 3, 0), [159, 0, 128, 255])
})

test('non-boolean tests, recursion, expansion blowups and out-of-scope reads fail compilation', () => {
  const gl = context(1, 1)
  const nested = 'twice('.repeat(18) + '1.' + ')'.repeat(18)
  for (const source of [
    'void main(){if (1.) gl_FragColor=vec4(1.);}',
    'float f(float x){return f(x);} void main(){gl_FragColor=vec4(f(1.));}',
    `float twice(float x){return x+x;} void main(){gl_FragColor=vec4(${nested});}`,
    'void main(){if(true){float x=1.;} gl_FragColor=vec4(x);}',
  ]) {
    const fragment = shader(gl, gl.FRAGMENT_SHADER, source)
    assert.equal(gl.getShaderParameter(fragment, gl.COMPILE_STATUS), false, source)
    assert.match(gl.getShaderInfoLog(fragment), /boolean|software GLSL subset|too large|unknown identifier/)
  }
})

test('fragment coordinates use window centers, depth range and reciprocal clip w; facing tracks both winding and frontFace', () => {
  for (const modern of [false, true]) {
    const gl = modern ? createContext2({ width: 8, height: 6 }) : context(8, 6)
    const input = modern ? '#version 300 es\nin' : 'attribute'
    const output = modern ? '#version 300 es\nprecision highp float; out vec4 color;' : ''
    program(gl, `${input} vec4 position; void main(){ gl_Position = position; }`, `${output}
      void main() {
        bool front = gl_FrontFacing;
        if (front == false) discard;
        ${modern ? 'color' : 'gl_FragColor'} = vec4(gl_FragCoord.xy / vec2(8.,4.), gl_FragCoord.zw);
      }`)
    gl.viewport(2, 1, 4, 4)
    gl.depthRange(.125, .625)
    gl.bindBuffer(gl.ARRAY_BUFFER, gl.createBuffer())
    gl.vertexAttribPointer(0, 4, gl.FLOAT, false, 0, 0)
    gl.enableVertexAttribArray(0)
    const points = [[-1,-1,0,1], [2,-2,1,2], [-4,4,-2,4]]
    // At (3.5, 1.5) screen weights are (1/2, 3/8, 1/8), so NDC z is
    // 1/8, window depth is 13/32 and reciprocal clip w is 23/32.
    for (const reverse of [false, true]) {
      const face = reverse ? points.slice().reverse() : points
      gl.bufferData(gl.ARRAY_BUFFER, new Float32Array(face.flat()), gl.STATIC_DRAW)
      for (const front of [gl.CCW, gl.CW]) {
        gl.frontFace(front)
        gl.clear(gl.COLOR_BUFFER_BIT)
        gl.drawArrays(gl.TRIANGLES, 0, 3)
        assert.deepEqual(pixel(gl, 3, 1), reverse === (front === gl.CW) ? [112, 96, 104, 183] : [0, 0, 0, 0])
        assert.deepEqual(pixel(gl, 1, 1), [0, 0, 0, 0])
      }
    }
    assert.equal(gl.getError(), gl.NO_ERROR)
  }
})

test('discard and fragment inputs are stage-specific and lowering cannot turn inputs into writable outputs', () => {
  const gl = context(1, 1)
  for (const statement of ['if (false) discard;', 'gl_Position = gl_FragCoord;', 'if (gl_FrontFacing) gl_Position.x = 1.;']) {
    const s = shader(gl, gl.VERTEX_SHADER, `void main(){ gl_Position=vec4(0.); ${statement} }`)
    assert.equal(gl.getShaderParameter(s, gl.COMPILE_STATUS), false, statement)
  }
  for (const statement of ['gl_FragCoord = vec4(1.);', 'gl_FragCoord.xy += vec2(1.);', 'gl_FrontFacing = false;', 'discard 1.;']) {
    const s = shader(gl, gl.FRAGMENT_SHADER, `void main(){ ${statement} gl_FragColor = vec4(1.); }`)
    assert.equal(gl.getShaderParameter(s, gl.COMPILE_STATUS), false, statement)
  }
  const gl2 = createContext2({ width: 1, height: 1 })
  for (const name of ['gl_FragCoord', 'gl_FrontFacing', 'discard']) {
    const s = shader(gl2, gl2.FRAGMENT_SHADER, `#version 300 es\nprecision highp float; out vec4 ${name}; void main(){ ${name}=vec4(1.); }`)
    assert.equal(gl2.getShaderParameter(s, gl2.COMPILE_STATUS), false, name)
  }
  gl.clearColor(1, 0, 0, 1)
  gl.clear(gl.COLOR_BUFFER_BIT)
  program(gl, vertex, 'void main(){ discard; }')
  triangle(gl)
  assert.deepEqual(pixel(gl, 0, 0), [255, 0, 0, 255])
})

test('alpha discard suppresses blending, depth, and all three stencil operations in scalar and quad paths', () => {
  for (const quad of [false, true]) {
    const gl = createContext({ width: 2, height: 2 }, null, false, { depth: true, stencil: true })
    const mask = program(gl, vertex, `uniform sampler2D image;
      void main(){
        gl_FragColor = texture2D(image, gl_FragCoord.xy * .5);
        if (gl_FragCoord.y < 1.) {
          if (gl_FragColor.a < .5) discard;
        } else {
          if (gl_FragColor.a >= .5) gl_FragColor.r = 0.;
          else { discard; }
        }
        gl_FragColor = vec4(0.,.25,0.,.25);
      }`)
    const marker = program(gl, vertex, red)
    gl.bindTexture(gl.TEXTURE_2D, gl.createTexture())
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, quad ? gl.LINEAR : gl.NEAREST)
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.NEAREST)
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, 2, 2, 0, gl.RGBA, gl.UNSIGNED_BYTE,
      new Uint8Array([255,0,0,0, 0,255,0,255, 0,255,0,255, 255,0,0,0]))
    const blue = [0, 0, 255, 255], blended = [0, 64, 255, 255], marked = [255, 0, 0, 255]
    function check(killed, kept) {
      assert.deepEqual(pixel(gl, 0, 0), killed)
      assert.deepEqual(pixel(gl, 1, 1), killed)
      assert.deepEqual(pixel(gl, 0, 1), kept)
      assert.deepEqual(pixel(gl, 1, 0), kept)
      assert.equal(gl.getError(), gl.NO_ERROR)
    }
    for (const outcome of ['pass', 'stencil fail', 'depth fail']) {
      gl.clearColor(0, 0, 1, 1)
      gl.clear(gl.COLOR_BUFFER_BIT | gl.DEPTH_BUFFER_BIT | gl.STENCIL_BUFFER_BIT)
      gl.enable(gl.BLEND)
      gl.blendFunc(gl.ONE, gl.ONE)
      gl.enable(gl.DEPTH_TEST)
      gl.depthFunc(outcome === 'depth fail' ? gl.NEVER : gl.LESS)
      gl.enable(gl.STENCIL_TEST)
      gl.stencilFunc(outcome === 'stencil fail' ? gl.NEVER : gl.ALWAYS, 3, 255)
      gl.stencilOp(gl.REPLACE, gl.REPLACE, gl.REPLACE)
      gl.useProgram(mask)
      triangle(gl)
      const survivingColor = outcome === 'pass' ? blended : blue
      check(blue, survivingColor)

      // At equal depth only the discarded samples should still have both
      // the clear depth and clear stencil value.
      gl.disable(gl.BLEND)
      gl.depthFunc(gl.LESS)
      gl.stencilFunc(gl.EQUAL, 0, 255)
      gl.stencilOp(gl.KEEP, gl.KEEP, gl.KEEP)
      gl.useProgram(marker)
      triangle(gl)
      check(marked, survivingColor)

      // Surviving samples replace stencil on pass or failure, but only a
      // passing sample can block the next draw at the same depth.
      gl.clear(gl.COLOR_BUFFER_BIT)
      gl.stencilFunc(gl.EQUAL, 3, 255)
      triangle(gl)
      check(blue, outcome === 'pass' ? blue : marked)
      gl.disable(gl.DEPTH_TEST)
      triangle(gl)
      check(blue, marked)
    }
  }
})

test('discarded quad neighbours still supply local texture coordinates after branch reconvergence', () => {
  const gl = context(2, 2)
  program(gl, vertex, `uniform sampler2D image;
    void main(){
      if (gl_FragCoord.x < 1.) discard;
      vec2 tap = vec2(.4,.5);
      gl_FragColor = texture2D(image,tap);
    }`)
  gl.bindTexture(gl.TEXTURE_2D, gl.createTexture())
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR)
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.NEAREST)
  gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, 4, 1, 0, gl.RGBA, gl.UNSIGNED_BYTE,
    new Uint8Array([0,0,0,255, 255,0,0,255, 0,255,0,255, 0,0,0,255]))
  triangle(gl)
  assert.deepEqual(pixel(gl, 0, 0), [0, 0, 0, 0])
  assert.deepEqual(pixel(gl, 1, 0), [255, 0, 0, 255])
  assert.deepEqual(pixel(gl, 1, 1), [255, 0, 0, 255])
})

test('clipping keeps a triangle crossing the eye plane and rejects far geometry before depth writes', () => {
  const gl = context(4, 4)
  const p = program(gl, 'attribute vec4 a;void main(){gl_Position=a;}', 'uniform vec4 tint;void main(){gl_FragColor=tint;}')
  const tint = gl.getUniformLocation(p, 'tint')
  gl.bindBuffer(gl.ARRAY_BUFFER, gl.createBuffer())
  gl.vertexAttribPointer(0, 4, gl.FLOAT, false, 0, 0)
  gl.enableVertexAttribArray(0)
  function draw(z, w, red) {
    gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1,-1,z,1, 1,-1,z,1, 0,1,z,w]), gl.STATIC_DRAW)
    gl.uniform4f(tint, red, 1, 0, 1)
    gl.drawArrays(gl.TRIANGLES, 0, 3)
  }
  draw(2, 1, 1)
  assert.deepEqual(pixel(gl, 1, 0), [0, 0, 0, 0])
  gl.enable(gl.DEPTH_TEST)
  draw(-.2, -.1, 0)
  draw(.5, 1, 1)
  assert.deepEqual(pixel(gl, 1, 0), [0, 255, 0, 255])
  assert.deepEqual(pixel(gl, 2, 2), [0, 255, 0, 255])
})

test('a shared edge belongs to only one transparent face, including after clipping', () => {
  const gl = context(4, 4)
  program(gl, vertex, 'void main(){gl_FragColor=vec4(.25);}')
  gl.enable(gl.BLEND)
  gl.blendFunc(gl.ONE, gl.ONE)
  gl.bindBuffer(gl.ARRAY_BUFFER, gl.createBuffer())
  gl.vertexAttribPointer(0, 2, gl.FLOAT, false, 0, 0)
  gl.enableVertexAttribArray(0)
  for (const extent of [1, -2]) {
    gl.clear(gl.COLOR_BUFFER_BIT)
    const points = [-1,-1, 1,-1, 1,1, -1,-1, -1,1, 1,1].map((v, i) => v * (i % 2 ? Math.abs(extent) : extent))
    gl.bufferData(gl.ARRAY_BUFFER, new Float32Array(points), gl.STATIC_DRAW)
    gl.drawArrays(gl.TRIANGLES, 0, 6)
    for (let i = 0; i < 16; i++) assert.deepEqual(pixel(gl, i % 4, i >> 2), [64, 64, 64, 64])
  }
})

test('WebGL 1 stencil compares reference against stored bits, honors face operations and resets on resize', () => {
  const canvas = { width: 4, height: 2 }
  const gl = createContext(canvas, null, false, { stencil: true })
  assert.equal(gl.getContextAttributes().stencil, true)
  assert.equal(gl.getParameter(gl.STENCIL_BITS), 8)
  gl.enable(gl.STENCIL_TEST)
  gl.stencilFunc(gl.ALWAYS, 3, 255)
  gl.stencilOpSeparate(gl.FRONT, gl.KEEP, gl.KEEP, gl.REPLACE)
  gl.enable(gl.SCISSOR_TEST)
  gl.scissor(0, 0, 2, 2)
  program(gl, vertex, 'void main(){gl_FragColor=vec4(0.,1.,0.,1.);}')
  triangle(gl)
  gl.disable(gl.SCISSOR_TEST)
  gl.stencilFunc(gl.LESS, 1, 255)
  gl.stencilOp(gl.KEEP, gl.KEEP, gl.KEEP)
  program(gl, vertex, red)
  triangle(gl)
  assert.deepEqual(pixel(gl, 0, 0), [255, 0, 0, 255])
  assert.deepEqual(pixel(gl, 3, 0), [0, 0, 0, 0])
  canvas.width = 5
  triangle(gl)
  assert.deepEqual(pixel(gl, 0, 0), [0, 0, 0, 0])
})

test('neither winding covers a pixel when the triangle collapses at subpixel precision', () => {
  const gl = context(1, 1)
  program(gl, vertex, red)
  gl.bindBuffer(gl.ARRAY_BUFFER, gl.createBuffer())
  gl.vertexAttribPointer(0, 2, gl.FLOAT, false, 0, 0)
  gl.enableVertexAttribArray(0)
  const points = [[-.003, -.001], [-.001, -.003], [-.003, -.003]]
  for (const face of [points, points.slice().reverse()]) {
    gl.bufferData(gl.ARRAY_BUFFER, new Float32Array(face.flat()), gl.STATIC_DRAW)
    gl.drawArrays(gl.TRIANGLES, 0, 3)
    assert.equal(gl.getError(), gl.NO_ERROR)
    assert.deepEqual(pixel(gl, 0, 0), [0, 0, 0, 0])
  }
})
