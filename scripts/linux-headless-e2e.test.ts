import assert from 'node:assert/strict'
import { createHash } from 'node:crypto'
import { mkdtemp, readFile, rm } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import path from 'node:path'
import { spawnSync } from 'node:child_process'
import test from 'node:test'
import { fileURLToPath } from 'node:url'

// Headless pack -> QuickJS simulator evidence for one mini-program and one
// mini-game. This does not start official WeChat DevTools, a GPU presenter,
// an emulator, or a device.
const root = path.resolve(fileURLToPath(new URL('..', import.meta.url)))
const binary = process.env.WEAPP_SIMULATOR_BIN
  || path.join(root, 'target/debug/weapp-simulator')
const packer = path.join(root, 'tools/container-manifest/bin/container-pack.mjs')
const miniProgram = path.join(root, 'fixtures/linux-headless-e2e/miniprogram')
const miniGame = path.join(root, 'examples/apps/community/github-stack-tower')
const miniProgramScript = path.join(root, 'fixtures/linux-headless-e2e/miniprogram.script.jsonl')
const miniGameScript = path.join(root, 'fixtures/linux-headless-e2e/minigame.script.jsonl')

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

async function pixelDigest(file) {
  const snapshot = JSON.parse(await readFile(file, 'utf8'))
  assert.equal(snapshot.format, 'rgba8-premultiplied')
  assert.ok(snapshot.width > 0 && snapshot.height > 0, 'snapshot has no pixels')
  assert.equal(snapshot.pixels.length, snapshot.width * snapshot.height * 4)
  const bytes = Buffer.from(snapshot.pixels)
  let opaque = 0
  for (let index = 3; index < bytes.length; index += 4) if (bytes[index] !== 0) opaque += 1
  return {
    width: snapshot.width,
    height: snapshot.height,
    opaque,
    sha256: createHash('sha256').update(bytes).digest('hex'),
  }
}

function simulate(pack, { script, snapshot, report }) {
  const args = ['run', '--pack', pack, '--engine', 'quickjs', '--snapshot', snapshot, '--report', report]
  if (script) args.push('--script', script)
  return parseJsonValues(run(binary, args).stdout)
}

test('linux headless e2e drives a mini-program and the stack-tower mini-game', { timeout: 180_000 }, async () => {
  const directory = await mkdtemp(path.join(tmpdir(), 'weapp-linux-e2e-'))
  try {
    const programPack = path.join(directory, 'miniprogram')
    const gamePack = path.join(directory, 'minigame')
    run(process.execPath, [packer, miniProgram, '--out', programPack, '--compiler-commit', 'linux-headless-e2e'])
    run(process.execPath, [packer, miniGame, '--game', '--out', gamePack, '--compiler-commit', 'linux-headless-e2e'])
    const gameManifest = JSON.parse(await readFile(path.join(gamePack, 'manifest.json'), 'utf8'))
    assert.equal(gameManifest.schemaVersion, 4)
    assert.equal(gameManifest.app.appJson, 'game.json')
    assert.deepEqual(gameManifest.routes, [])

    const programInitial = path.join(directory, 'program-initial.json')
    const programFinal = path.join(directory, 'program-final.json')
    const programReport = path.join(directory, 'program-report.json')
    simulate(programPack, { snapshot: programInitial, report: path.join(directory, 'program-initial-report.json') })
    const driven = simulate(programPack, {
      script: miniProgramScript, snapshot: programFinal, report: programReport,
    })
    assertAccepted(driven)
    const initialState = messageByRequest(driven, 'read-initial')
    const incremented = messageByRequest(driven, 'increment')
    const remembered = messageByRequest(driven, 'remember')
    const opened = messageByRequest(driven, 'open-detail')
    const finalState = messageByRequest(driven, 'read-final')
    assert.ok(initialState && incremented && remembered && opened && finalState, 'mini-program script did not return every call')
    assert.equal(incremented.payload.result[0], 1)
    assert.equal(remembered.payload.result[0], 1)
    assert.equal(opened.payload.result[0], true)
    assert.deepEqual(initialState.payload.result[0], {
      stack: ['pages/home/index'], route: 'pages/home/index',
      data: { count: 0, label: 'ready' }, stored: '',
    })
    assert.deepEqual(finalState.payload.result[0], {
      stack: ['pages/home/index', 'pages/detail/index'], route: 'pages/detail/index',
      data: { from: 'home' }, stored: 1,
    })
    const programEvidence = JSON.parse(await readFile(programReport, 'utf8'))
    assert.equal(programEvidence.status, 'passed')
    assert.equal(programEvidence.engine, 'quickjs')
    assert.equal(programEvidence.route, 'pages/detail/index')
    assert.match(programEvidence.notes.join('\n'), /does not certify WeChat DevTools/)
    const homePixels = await pixelDigest(programInitial)
    const detailPixels = await pixelDigest(programFinal)
    assert.ok(homePixels.opaque > 0, 'home page raster is empty')
    assert.ok(detailPixels.opaque > 0, 'detail page raster is empty')
    assert.notEqual(homePixels.sha256, detailPixels.sha256, 'navigation did not change the page raster')

    const gameInitial = path.join(directory, 'game-initial.json')
    const gameFinal = path.join(directory, 'game-final.json')
    const gameReport = path.join(directory, 'game-report.json')
    const gameStartup = simulate(gamePack, {
      snapshot: gameInitial, report: path.join(directory, 'game-initial-report.json'),
    })
    assert.equal(gameStartup[0].route, null)
    assert.equal(gameStartup[0].snapshot.width > 0, true)
    const played = simulate(gamePack, { script: miniGameScript, snapshot: gameFinal, report: gameReport })
    assertAccepted(played)
    const touch = messageByRequest(played, 'touch-start')
    assert.equal(touch.payload.ok, true)
    assert.equal(touch.payload.listeners, 1)
    assert.equal(played.filter(value => value.simulatorControl === 'advance').length, 2)
    const gameEvidence = JSON.parse(await readFile(gameReport, 'utf8'))
    assert.equal(gameEvidence.status, 'passed')
    assert.equal(gameEvidence.engine, 'quickjs')
    assert.equal(gameEvidence.route, null)
    assert.match(gameEvidence.notes.join('\n'), /does not certify WeChat DevTools/)
    const menuPixels = await pixelDigest(gameInitial)
    const playPixels = await pixelDigest(gameFinal)
    assert.equal(menuPixels.width, playPixels.width)
    assert.equal(menuPixels.height, playPixels.height)
    assert.ok(menuPixels.opaque > 100, 'mini-game startup did not paint a canvas frame')
    assert.notEqual(menuPixels.sha256, playPixels.sha256, 'touch and animation frames did not change the game canvas')
  } finally {
    await rm(directory, { recursive: true, force: true })
  }
})
