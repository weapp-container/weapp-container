#!/usr/bin/env node
// Optional --wechat uses a separate temporary project, not an existing user tab.
import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import { cp, mkdtemp, readFile, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'

const root = fileURLToPath(new URL('../', import.meta.url))
const fixture = join(root, 'examples/apps/js-engine-bench')
const includeWechat = process.argv.includes('--wechat')
const runs = Number(process.env.WEAPP_CONTAINER_BENCH_SAMPLES ?? 5)
if (!Number.isSafeInteger(runs) || runs < 1 || runs > 100) throw Error('Expected 1–100 samples')
const digest = createHash('sha256').update(await readFile(join(fixture, 'workload.js'))).digest('hex')
const built = execFileSync('cargo', ['test', '--release', '--locked', '--no-run', '--message-format=json',
  '-p', 'weapp-container-runtime', '--features', 'quickjs-native,v8-native', '--test', 'js_engine_bench'],
{ cwd: root, encoding: 'utf8', maxBuffer: 16 << 20, stdio: ['ignore', 'pipe', 'inherit'] })
const binary = built.trim().split('\n').map(line => JSON.parse(line))
  .find(item => item.target?.name === 'js_engine_bench' && item.executable)?.executable
assert.ok(binary, 'missing native benchmark executable')

function native(engine: string) {
  const output = execFileSync(binary, ['--ignored', '--exact', `benchmark_${engine}`, '--nocapture', '--test-threads=1'],
    { cwd: root, encoding: 'utf8', timeout: 60_000 })
  const marker = output.match(/JS_ENGINE_BENCH (\{[^\n]+\})/)
  assert.ok(marker, `native benchmark did not execute: ${output}`)
  const report = JSON.parse(marker[1])
  assert.equal(report.engine, engine)
  return report
}

const rows = []
const engines = includeWechat ? ['quickjs', 'v8', 'wechat'] : ['quickjs', 'v8']
const expected = new Map<string, number>()
const cli = process.env.WEAPP_CONTAINER_WECHAT_CLI || '/Applications/wechatwebdevtools.app/Contents/MacOS/cli'
const project = includeWechat ? await mkdtemp(join(tmpdir(), 'weapp-engine-bench-')) : undefined
let program
let wechat
try {
  if (project) {
    const entry = process.env.WEAPP_CONTAINER_AUTOMATOR_MODULE || join(root, 'vendor/weapp-vite/node_modules/@weapp-vite/miniprogram-automator/dist/index.mjs')
    const { Launcher } = await import(pathToFileURL(resolve(entry)).href)
    // DevTools automation rejects touristappid. Use the repository's WeChat
    // acceptance configuration in the temporary copy, never in the fixture.
    const source = process.env.WEAPP_CONTAINER_WECHAT_CONFIG || join(root, 'examples/apps/devtools-loop-app/project.config.json')
    const { appid } = JSON.parse(await readFile(source, 'utf8'))
    assert.match(appid, /^wx[a-f0-9]{16}$/i, 'expected a local mini-program test AppID')
    await cp(fixture, project, { recursive: true })
    const path = join(project, 'project.config.json')
    const config = JSON.parse(await readFile(path, 'utf8'))
    await writeFile(path, JSON.stringify({ ...config, appid }))
    program = await new Launcher().launch({ runtimeProvider: 'devtools', platform: 'wechat', cliPath: cli, projectPath: project, timeout: 45_000 })
    const { platform, SDKVersion, version } = await program.callWxMethod('getSystemInfoSync')
    assert.equal(platform, 'devtools')
    wechat = { platform, SDKVersion, version }
  }
  for (let round = 0; round < runs; round++) {
    for (let offset = 0; offset < engines.length; offset++) {
      const engine = engines[(round + offset) % engines.length]
      // A fresh native process each time. WeChat relaunches the same app in
      // the open IDE; the guest measures only the warmed computation.
      let report
      if (engine === 'wechat') {
        const page = round ? await program.reLaunch('/pages/index/index') : await program.currentPage()
        assert.equal(page.path, 'pages/index/index')
        const suite = await page.callMethodWithOptions('runBenchmark', { routeOnly: true, timeout: 15_000 })
        assert.ok(suite, 'WeChat did not load the benchmark page')
        report = { engine, suite }
      } else {
        report = native(engine)
      }
      for (const name of ['scalar', 'project', 'matrix']) {
        const { checksum, count, calls, samplesMs } = report.suite[name]
        assert.equal(count, name === 'matrix' ? 256 : 4096)
        assert.ok(Number.isSafeInteger(checksum))
        if (!expected.has(name)) expected.set(name, checksum)
        assert.equal(checksum, expected.get(name), `${engine}: ${name} disagrees with native reference`)
        assert.ok(Number.isSafeInteger(calls) && calls >= 8 && calls <= 32768 && !(calls & (calls - 1)))
        assert.equal(samplesMs.length, 7)
        assert.ok(samplesMs.every((ms: number) => Number.isFinite(ms) && ms >= 20))
      }
      rows.push({ round, ...report })
    }
  }
  if (program && process.env.WEAPP_CONTAINER_BENCH_SCREENSHOT) {
    await program.screenshot({ path: resolve(process.env.WEAPP_CONTAINER_BENCH_SCREENSHOT) })
  }
  console.log(JSON.stringify({ sourceSha256: digest, platform: process.platform, arch: process.arch, wechat, rows }))
} finally {
  if (program) {
    await program.disconnect()
    execFileSync(cli, ['close', '--project', project!], { timeout: 15_000, stdio: 'ignore' })
  }
  if (project) await rm(project, { recursive: true, force: true })
}
