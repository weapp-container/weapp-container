import assert from 'node:assert/strict'
import { createHash } from 'node:crypto'
import { mkdtemp, readFile, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import path from 'node:path'
import { spawnSync } from 'node:child_process'
import { deflateSync } from 'node:zlib'
import test from 'node:test'
import { fileURLToPath } from 'node:url'

// Cocos2d-html5 canvas scene through the same QuickJS pack/run path as
// pnpm e2e:linux-headless. The game also paints one software-WebGL triangle
// and instantiates a small Clang wasm object. This does not boot Unity or
// Cocos Creator, and it does not use official WeChat DevTools or a device.
const root = path.resolve(fileURLToPath(new URL('..', import.meta.url)))
const binary = process.env.WEAPP_SIMULATOR_BIN
  || path.join(root, 'target/debug/weapp-simulator')
const packer = path.join(root, 'tools/container-manifest/bin/container-pack.mjs')
const game = path.join(root, 'examples/apps/community/cocos2d-html5-lanterns')
const bootScript = path.join(root, 'fixtures/linux-headless-e2e/cocos-lanterns-boot.script.jsonl')
const script = path.join(root, 'fixtures/linux-headless-e2e/cocos-lanterns.script.jsonl')
const evidencePng = process.env.WEAPP_ENGINE_E2E_PNG
const webgl2Png = process.env.WEAPP_ENGINE_E2E_WEBGL2_PNG

function run(command, args) {
  const result = spawnSync(command, args, { encoding: 'utf8', maxBuffer: 64 * 1024 * 1024 })
  if (result.error) throw result.error
  if (result.status !== 0) {
    throw new Error(`${path.basename(command)} exited ${result.status}\n${result.stderr}\n${result.stdout}`)
  }
  return result
}

function parseJsonValues(text) {
  const values = []
  let index = 0
  while (index < text.length) {
    while (index < text.length && ' \n\r\t'.includes(text[index])) index += 1
    if (index >= text.length) break
    const start = index
    let depth = 0
    let inString = false
    let escaped = false
    for (; index < text.length; index += 1) {
      const char = text[index]
      if (inString) {
        if (escaped) escaped = false
        else if (char === '\\') escaped = true
        else if (char === '"') inString = false
        continue
      }
      if (char === '"') inString = true
      else if (char === '{' || char === '[') depth += 1
      else if (char === '}' || char === ']') {
        depth -= 1
        if (depth === 0) {
          index += 1
          break
        }
      }
    }
    values.push(JSON.parse(text.slice(start, index)))
  }
  return values
}

function messageByRequest(values, requestId) {
  for (const value of values) {
    if (!Array.isArray(value.messages)) continue
    const message = value.messages.find(item => item.requestId === requestId)
    if (message) return message
  }
  return undefined
}

function assertAccepted(values) {
  for (const value of values) {
    if (value.simulatorControl) {
      assert.equal(value.ok, true, JSON.stringify(value))
      continue
    }
    for (const message of Array.isArray(value.messages) ? value.messages : []) {
      if (message.op === 'error' || message.payload?.ok === false) {
        assert.fail(`bridge rejected ${message.requestId || message.op}: ${JSON.stringify(message.payload)}`)
      }
    }
  }
}

function pngChunk(type, data) {
  const block = Buffer.concat([Buffer.from(type), data])
  const length = Buffer.alloc(4)
  length.writeUInt32BE(block.length - 4)
  const crc = Buffer.alloc(4)
  crc.writeUInt32BE(crc32(block) >>> 0)
  return Buffer.concat([length, block, crc])
}

function crc32(buffer) {
  let crc = -1
  for (const byte of buffer) {
    crc ^= byte
    for (let bit = 0; bit < 8; bit += 1) crc = (crc >>> 1) ^ (crc & 1 ? 0xedb88320 : 0)
  }
  return crc ^ -1
}

function rgbaToPng(width, height, pixels) {
  const stride = width * 4
  const raw = Buffer.alloc((stride + 1) * height)
  for (let y = 0; y < height; y += 1) {
    const row = y * (stride + 1)
    raw[row] = 0
    pixels.copy(raw, row + 1, y * stride, y * stride + stride)
  }
  const header = Buffer.alloc(13)
  header.writeUInt32BE(width, 0)
  header.writeUInt32BE(height, 4)
  header[8] = 8
  header[9] = 6
  return Buffer.concat([
    Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]),
    pngChunk('IHDR', header),
    pngChunk('IDAT', deflateSync(raw)),
    pngChunk('IEND', Buffer.alloc(0)),
  ])
}

async function inspectRaster(file) {
  const snapshot = JSON.parse(await readFile(file, 'utf8'))
  assert.equal(snapshot.format, 'rgba8-premultiplied')
  assert.ok(snapshot.width > 0 && snapshot.height > 0)
  assert.equal(snapshot.pixels.length, snapshot.width * snapshot.height * 4)
  const bytes = Buffer.from(snapshot.pixels)
  const colors = new Set()
  const scoreRegionEnd = snapshot.width * Math.floor(snapshot.height * 0.125) * 4
  let opaque = 0
  let sprite = 0
  let scoreLabel = 0
  for (let index = 0; index < bytes.length; index += 4) {
    if (bytes[index + 3] !== 0) opaque += 1
    if (index % 16 === 0) colors.add(bytes.readUInt32BE(index))
    if (bytes[index] === 255 && bytes[index + 1] === 0 && bytes[index + 2] === 180 && bytes[index + 3] === 255) {
      sprite += 1
    }
    // The label's interior may land between pixels after a half-pixel translation.
    if (index < scoreRegionEnd && bytes[index] >= 235 && bytes[index + 1] >= 215
      && bytes[index + 2] >= 165 && bytes[index + 2] <= 186 && bytes[index + 3] === 255) {
      scoreLabel += 1
    }
  }
  return {
    width: snapshot.width,
    height: snapshot.height,
    opaque,
    sprite,
    scoreLabel,
    scoreHash: createHash('sha256').update(bytes.subarray(0, scoreRegionEnd)).digest('hex'),
    colors: colors.size,
    sha256: createHash('sha256').update(bytes).digest('hex'),
    png: rgbaToPng(snapshot.width, snapshot.height, bytes),
  }
}

function simulate(pack, { script: scriptPath, snapshot, report }) {
  const args = ['run', '--pack', pack, '--engine', 'quickjs', '--snapshot', snapshot, '--report', report]
  if (scriptPath) args.push('--script', scriptPath)
  return parseJsonValues(run(binary, args).stdout)
}

test('linux headless e2e plays the cocos2d-html5 canvas lantern scene', { timeout: 180_000 }, async () => {
  const directory = await mkdtemp(path.join(tmpdir(), 'weapp-cocos-e2e-'))
  try {
    const pack = path.join(directory, 'lanterns')
    run(process.execPath, [packer, game, '--game', '--out', pack, '--compiler-commit', 'linux-headless-engine-e2e'])
    const manifest = JSON.parse(await readFile(path.join(pack, 'manifest.json'), 'utf8'))
    assert.equal(manifest.schemaVersion, 4)
    assert.equal(manifest.app.entryModule, 'game.js')
    assert.ok(manifest.modules.some(module => module.id === 'module:engine/cocos2d-html5.canvas.js'))

    const earlyShot = path.join(directory, 'early.json')
    const playedShot = path.join(directory, 'played.json')
    const early = simulate(pack, {
      script: bootScript, snapshot: earlyShot, report: path.join(directory, 'early-report.json'),
    })
    assert.equal(early[0].route, null)
    const played = simulate(pack, { script, snapshot: playedShot, report: path.join(directory, 'played-report.json') })
    assertAccepted(played)
    const before = messageByRequest(played, 'status-before')
    const touch = messageByRequest(played, 'touch-lantern')
    const after = messageByRequest(played, 'status-after')
    assert.ok(before && touch && after, 'lantern script did not return status and touch')
    assert.equal(touch.payload.ok, true)
    assert.ok(touch.payload.listeners >= 1, 'touch did not reach a listener')
    const started = before.payload.result[0]
    const finished = after.payload.result[0]
    assert.equal(started.bootError, '')
    assert.equal(started.engine, 'Cocos2d-JS v3.17')
    assert.equal(started.render, 'canvas')
    assert.equal(started.spriteWidth, 32)
    assert.equal(started.spriteHeight, 32)
    assert.equal(started.spriteError, '')
    assert.equal(started.limits.webgl, 'software')
    assert.equal(started.limits.webgl2SameCanvas, null)
    assert.equal(started.limits.webgl2, 'software')
    assert.equal(started.limits.webgl2Error, null)
    assert.equal(started.limits.webgl2Version, 'WebGL 2.0 (weapp-container software)')
    assert.equal(started.limits.depthBits, 24)
    assert.equal(started.limits.stencilBits, 8)
    assert.deepEqual(started.limits.webgl2Left, [255, 0, 0, 255])
    assert.deepEqual(started.limits.webgl2Right, [0, 255, 0, 255])
    assert.equal(started.limits.webgl2Pixels.length, 8 * 8 * 4)
    for (let y = 0; y < 8; y += 1) {
      for (let x = 0; x < 8; x += 1) {
        const offset = (y * 8 + x) * 4
        const rgba = started.limits.webgl2Pixels.slice(offset, offset + 4)
        assert.deepEqual(rgba, x < 4 ? [255, 0, 0, 255] : [0, 255, 0, 255], `webgl2 ${x},${y}`)
      }
    }
    assert.equal(started.limits.webglError, null)
    assert.deepEqual(started.limits.webglClear, [0, 255, 0, 255])
    assert.equal(started.limits.webglCompile, true)
    assert.equal(started.limits.webglLog, '')
    assert.deepEqual(started.limits.webglTriangle, [255, 0, 0, 255])
    assert.equal(started.limits.webglDrawError, 0)
    assert.equal(started.limits.webAssembly, 'object')
    assert.equal(started.limits.wxWebAssembly, 'object')
    assert.equal(started.limits.wasmAdd, 42)
    assert.equal(started.limits.wasmLoad, 0x01020304)
    assert.equal(started.limits.wasmMemory, 0x01020304)
    assert.equal(started.limits.wxWasmAdd, 42)
    assert.equal(started.limits.wasmInstantiate, 'promise')
    assert.equal(started.limits.wasmError, null)
    assert.equal(started.limits.audioContext, 'undefined')
    assert.ok(started.frames >= 1, 'director did not paint a frame')
    assert.equal(started.score, 0)
    assert.equal(started.alive, 4)
    assert.equal(finished.score, 1)
    assert.equal(finished.alive, 3)
    assert.ok(finished.frames > started.frames, 'animation frames did not advance after the touch')
    const menu = await inspectRaster(earlyShot)
    const scene = await inspectRaster(playedShot)
    assert.ok(menu.opaque > 100, 'startup raster is empty')
    assert.ok(menu.colors > 4, 'startup raster is a flat clear')
    assert.ok(menu.scoreLabel > 16, `startup score label did not paint, matched ${menu.scoreLabel} pixels`)
    assert.ok(scene.scoreLabel > 16, `updated score label did not paint, matched ${scene.scoreLabel} pixels`)
    assert.notEqual(menu.scoreHash, scene.scoreHash, 'score label did not change after touch')
    assert.ok(scene.sprite > 32, `sprite bitmap did not paint, matched ${scene.sprite} pixels`)
    assert.notEqual(menu.sha256, scene.sha256, 'touch and animation did not change the canvas')
    const report = JSON.parse(await readFile(path.join(directory, 'played-report.json'), 'utf8'))
    assert.equal(report.status, 'passed')
    assert.equal(report.engine, 'quickjs')
    assert.equal(report.route, null)
    if (evidencePng) await writeFile(evidencePng, scene.png)
    if (webgl2Png) {
      const raw = Buffer.from(started.limits.webgl2Pixels)
      const flipped = Buffer.alloc(raw.length)
      const stride = 8 * 4
      for (let y = 0; y < 8; y += 1) raw.copy(flipped, (7 - y) * stride, y * stride, y * stride + stride)
      await writeFile(webgl2Png, rgbaToPng(8, 8, flipped))
    }
  } finally {
    await rm(directory, { recursive: true, force: true })
  }
})
