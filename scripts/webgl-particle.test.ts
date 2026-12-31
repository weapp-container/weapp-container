import assert from 'node:assert/strict'
import test from 'node:test'
import { readCoreSource } from './lib/core-bootstrap-source.ts'

const createContext = new Function(`${readCoreSource('webgl-shader.ts')}\n${readCoreSource('webgl-filter.ts')}\n${readCoreSource('webgl-raster.ts')}\n${readCoreSource('webgl-depth.ts')}\n${readCoreSource('webgl-targets.ts')}\n${readCoreSource('webgl-pixels.ts')}\n${readCoreSource('webgl.ts')}\nreturn __container_create_webgl_context;`)()

// @wevu/pixijs 的 quadBuffer 公共声明和 particleBatch 顶点着色器。
const varying = `
#ifdef GL_FRAGMENT_PRECISION_HIGH
varying highp vec3 vUVAlpha;
#else
varying mediump vec3 vUVAlpha;
#endif
`
const vertex = `uniform vec2 uScale;
${varying}

attribute vec2 aCorner;
attribute float aX, aY, aAngle, aAlpha;
attribute vec4 aRect, aFrame;
attribute vec2 aOrbit;
uniform float uTime;
void main() {
  float angle = aAngle + aOrbit.y * uTime;
  float c = cos(angle), s = sin(angle);
  vec2 local = aRect.xy + aCorner * aRect.zw + vec2(aOrbit.x, 0.);
  vec2 position = vec2(aX, aY) + mat2(c, s, -s, c) * local;
  gl_Position = vec4(position * uScale + vec2(-1., 1.), 0., 1.);
  vec2 corner = aFrame.z < 0. ? vec2(1. - aCorner.y, aCorner.x) : aCorner;
  vUVAlpha = vec3(mix(aFrame.xy, abs(aFrame.zw), corner), clamp(aAlpha, 0., 1.));
}`
const fragment = `
precision mediump float;
uniform sampler2D uTexture;
${varying}
void main() {
  vec4 texel = texture2D(uTexture, vUVAlpha.xy);
  float alpha = texel.a * vUVAlpha.z;
  gl_FragColor = vec4(texel.rgb * alpha, alpha);
}`

test('ANGLE particles rotate around their own orbits and sample normal and rotated frames', () => {
  const gl = createContext({ width: 8, height: 6 })
  const program = gl.createProgram()
  function attach(type, source) {
    const shader = gl.createShader(type)
    gl.shaderSource(shader, source)
    gl.compileShader(shader)
    assert.equal(gl.getShaderParameter(shader, gl.COMPILE_STATUS), true, gl.getShaderInfoLog(shader))
    gl.attachShader(program, shader)
  }
  attach(gl.VERTEX_SHADER, vertex)
  attach(gl.FRAGMENT_SHADER, fragment)
  gl.linkProgram(program)
  assert.equal(gl.getProgramParameter(program, gl.LINK_STATUS), true, gl.getProgramInfoLog(program))
  gl.useProgram(program)
  gl.uniform2f(gl.getUniformLocation(program, 'uScale'), 2 / 8, -2 / 6)
  gl.uniform1f(gl.getUniformLocation(program, 'uTime'), 1)
  gl.bindTexture(gl.TEXTURE_2D, gl.createTexture())
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.NEAREST)
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.NEAREST)
  gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, 2, 1, 0, gl.RGBA, gl.UNSIGNED_BYTE,
    new Uint8Array([255, 0, 0, 255, 0, 255, 0, 255]))

  const ext = gl.getExtension('ANGLE_instanced_arrays')
  assert.ok(ext)
  function stream(name, size, data, divisor = 1) {
    const index = gl.getAttribLocation(program, name)
    gl.bindBuffer(gl.ARRAY_BUFFER, gl.createBuffer())
    gl.bufferData(gl.ARRAY_BUFFER, new Float32Array(data), gl.STATIC_DRAW)
    gl.enableVertexAttribArray(index)
    gl.vertexAttribPointer(index, size, gl.FLOAT, false, 0, 0)
    ext.vertexAttribDivisorANGLE(index, divisor)
  }
  stream('aCorner', 2, [0, 0, 1, 0, 0, 1, 1, 1], 0)
  stream('aX', 1, [0, 7])
  stream('aY', 1, [1, 0])
  stream('aAngle', 1, [0, Math.PI / 4])
  stream('aAlpha', 1, [1, 0.25])
  stream('aRect', 4, [0, 0, 4, 2, 0, 0, 4, 2])
  stream('aFrame', 4, [0, 0, 1, 1, 0, 0, -1, 1])
  stream('aOrbit', 2, [0, 0, 1, Math.PI / 4])
  ext.drawArraysInstancedANGLE(gl.TRIANGLE_STRIP, 0, 4, 2)
  assert.equal(gl.getError(), gl.NO_ERROR)

  function pixel(x, y) {
    const rgba = new Uint8Array(4)
    gl.readPixels(x, y, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, rgba)
    return Array.from(rgba)
  }
  assert.deepEqual(pixel(0, 4), [255, 0, 0, 255])
  assert.deepEqual(pixel(3, 4), [0, 255, 0, 255])
  // 第二个粒子旋转 90°，负帧宽再旋转 UV，红绿仍沿屏幕横向排列。
  assert.deepEqual(pixel(5, 1), [64, 0, 0, 64])
  assert.deepEqual(pixel(6, 1), [0, 64, 0, 64])
  assert.deepEqual(pixel(5, 5), [0, 0, 0, 0])
})
