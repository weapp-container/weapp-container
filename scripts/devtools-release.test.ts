import assert from 'node:assert/strict'
import { EventEmitter } from 'node:events'
import { generateKeyPairSync, sign } from 'node:crypto'
import { PassThrough } from 'node:stream'
import { createServer } from 'node:http'
import { chmod, cp, lstat, mkdir, mkdtemp, readFile, readdir, realpath, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { basename, join, resolve } from 'node:path'
import { execFileSync } from 'node:child_process'
import test from 'node:test'
import { buildDebRoot, createDmg, debianPackageVersion, msiProductCode, msiProductVersion, renderDebControl, renderMsiSource, validateInstallerSigningEnvironment } from './lib/devtools-installers.ts'
import { collectLicenses, copyCompiler, createArchive, extractArchive, fetchBytes, packageDevtools } from './package-devtools-release.ts'
import { createLauncher, normalizeLaunchQuery, normalizeNavigateAction, normalizePageDataAction, normalizePageDataPath, normalizeStorageAction, normalizeStorageKey, parseStorageValue, readPageDataPath, simulatorArguments } from './devtools-launcher.ts'
import { canonicalUpdatePayload, checkForUpdate, verifyUpdateManifest } from './lib/devtools-update.ts'
import { emptyLauncherState, loadLauncherState, rememberProject, saveLauncherState } from './lib/devtools-launcher-state.ts'
import { inspectProject } from './devtools-compatibility.ts'
import { createUpdateManifest } from './create-devtools-update-manifest.ts'

class FakeChild extends EventEmitter {
  constructor() {
    super()
    this.exitCode = null
    this.signalCode = null
    this.stdout = new PassThrough()
    this.stderr = new PassThrough()
  }

  kill(signal) {
    if (this.exitCode !== null || this.signalCode !== null) return true
    setImmediate(() => {
      this.signalCode = signal
      this.emit('exit', null, signal)
      this.stdout.end()
      this.stderr.end()
    })
    return true
  }
}

async function temporaryDirectory(t) {
  const directory = await mkdtemp(join(tmpdir(), 'weapp-devtools-test-'))
  t.after(() => rm(directory, { recursive: true, force: true }))
  return directory
}

test('simulator CLI arguments keep paths with spaces as one argument', () => {
  const project = '/tmp/example mini program'
  assert.deepEqual(simulatorArguments(project, 'web'), ['dev', '--project', project, '--surface', 'web', '--port', '0'])
  assert.deepEqual(simulatorArguments(project, 'desktop'), ['dev', '--project', project, '--surface', 'desktop', '--port', '0'])
  assert.deepEqual(simulatorArguments(project, 'both'), ['dev', '--project', project, '--surface', 'both', '--port', '0'])
  assert.throws(() => simulatorArguments(project, 'mobile'), /请选择 Web Player、Desktop Player 或同时运行/)
  assert.deepEqual(simulatorArguments(project, 'web', { software: true }), ['dev', '--project', project, '--surface', 'web', '--port', '0', '--software'])
  assert.deepEqual(simulatorArguments(project, 'web', { outDir: '/tmp/devtools output' }), ['dev', '--project', project, '--surface', 'web', '--port', '0', '--out-dir', '/tmp/devtools output'])
  assert.deepEqual(simulatorArguments(project, 'web', { route: 'pages/detail/index', viewport: '390x844' }), ['dev', '--project', project, '--surface', 'web', '--port', '0', '--route', 'pages/detail/index', '--viewport', '390x844'])
  assert.deepEqual(simulatorArguments(project, 'web', { route: 'pages/detail/index', query: 'id=7&from=devtools' }), ['dev', '--project', project, '--surface', 'web', '--port', '0', '--route', 'pages/detail/index?id=7&from=devtools'])
  assert.equal(normalizeLaunchQuery('?id=7'), 'id=7')
  assert.throws(() => normalizeLaunchQuery('id=7 extra'), /页面参数必须是 key=value 查询字符串/)
  assert.throws(() => simulatorArguments(project, 'web', { route: '../secret' }), /初始页面必须是 app.json 中的页面路径/)
  assert.throws(() => simulatorArguments(project, 'web', { viewport: '10x10' }), /视口必须是 WIDTHxHEIGHT/)
  assert.equal(normalizeNavigateAction(undefined), 'reLaunch')
  assert.equal(normalizeNavigateAction('navigateTo'), 'navigateTo')
  assert.equal(normalizeNavigateAction('redirectTo'), 'redirectTo')
  assert.equal(normalizeNavigateAction('switchTab'), 'switchTab')
  assert.throws(() => normalizeNavigateAction('reLaunchApp'), /打开页面只支持 reLaunch、navigateTo、redirectTo、switchTab 或 navigateBack/)
  assert.equal(normalizeStorageAction('set'), 'set')
  assert.throws(() => normalizeStorageAction('get'), /本地存储只支持写入、删除或清空/)
  assert.equal(normalizeStorageKey(' fixture '), 'fixture')
  assert.throws(() => normalizeStorageKey('  '), /存储键不能为空/)
  assert.equal(parseStorageValue('1'), 1)
  assert.equal(parseStorageValue('"text"'), 'text')
  assert.equal(parseStorageValue('hello'), 'hello')
  assert.deepEqual(parseStorageValue('{"ok":true}'), { ok: true })
  assert.equal(normalizePageDataAction('set'), 'set')
  assert.throws(() => normalizePageDataAction('clear'), /页面数据只支持写入或删除/)
  assert.equal(normalizePageDataPath(' user.name '), 'user.name')
  assert.equal(normalizePageDataPath('items[1].title'), 'items[1].title')
  assert.throws(() => normalizePageDataPath('items..title'), /页面数据路径无效/)
  assert.equal(readPageDataPath({ items: [{ title: 'A' }] }, 'items[0].title'), 'A')
})

test('direct DevTools CLI forwards the dev subcommand and host fixture path', { skip: process.platform === 'win32' }, async t => {
  const directory = await realpath(await temporaryDirectory(t))
  await mkdir(join(directory, 'bin'))
  await cp('scripts', join(directory, 'scripts'), {
    recursive: true,
    filter: source => /(?:^|\/)(?:scripts|lib|devtools-launcher\.ts|devtools-compatibility\.ts|devtools-update\.ts|devtools-launcher-state\.ts)$/.test(source),
  })
  await mkdir(join(directory, 'tools/container-manifest'), { recursive: true })
  await cp('tools/container-manifest/compiler-compatibility.json', join(directory, 'tools/container-manifest/compiler-compatibility.json'))
  const binary = join(directory, 'bin/weapp-simulator')
  await writeFile(binary, '#!/bin/sh\nprintf "%s\\n" "$@"\n', { mode: 0o755 })
  const args = ['dev', '--project', 'example with spaces', '--host-fixtures', 'example replies.json']
  const output = execFileSync(process.execPath, [join(directory, 'scripts/devtools-launcher.ts'), ...args], { encoding: 'utf8' })
  assert.deepEqual(output.trimEnd().split('\n'), args)
})

test('launcher serves a loopback-only authenticated API and owns child shutdown', async t => {
  const directory = await temporaryDirectory(t)
  const installRoot = join(directory, 'DevTools Bundle')
  const project = join(directory, 'Example Mini Program')
  const simulatorExecutable = process.platform === 'win32' ? 'weapp-simulator.exe' : 'weapp-simulator'
  await mkdir(join(installRoot, 'scripts'), { recursive: true })
  await mkdir(join(installRoot, 'bin'), { recursive: true })
  await mkdir(project)
  await writeFile(join(installRoot, 'scripts/devtools-launcher.html'), await readFile(resolve(process.cwd(), 'scripts/devtools-launcher.html'), 'utf8'))
  await writeFile(join(installRoot, 'bin', simulatorExecutable), 'fixture')
  await chmod(join(installRoot, 'bin', simulatorExecutable), 0o755)
  await writeFile(join(project, 'package.json'), JSON.stringify({ name: 'fixture' }))
  await writeFile(join(project, 'project.config.json'), JSON.stringify({ compileType: 'miniprogram', miniprogramRoot: '.', srcMiniprogramRoot: '.' }))
  await writeFile(join(project, 'app.json'), JSON.stringify({ pages: ['pages/index/index'] }))

  let page
  let spawnArguments
  let spawnOptions
  let ownedChild
  const launcher = await createLauncher({
    installRoot,
    statePath: join(directory, 'launcher-state.json'),
    openBrowser: value => { page = value },
    chooseProject: async () => project,
    spawnProcess: (_executable, arguments_, options) => {
      spawnArguments = arguments_
      spawnOptions = options
      ownedChild = new FakeChild()
      setImmediate(() => ownedChild.stdout.write('weapp-simulator: web surface http://127.0.0.1:43121\n'))
      return ownedChild
    },
  })
  t.after(() => launcher.close())

  const pageUrl = new URL(page)
  const html = await fetch(pageUrl)
  assert.equal(html.status, 200)
  const launcherHtml = await html.text()
  assert.match(launcherHtml, /DevTools/)
  assert.match(launcherHtml, /<option value="desktop" selected>Desktop Player<\/option>/)
  assert.match(launcherHtml, /<option value="web">Web Player<\/option>/)
  assert.match(launcherHtml, /<option value="both">Desktop \+ Web Player<\/option>/)
  assert.match(launcherHtml, /安装依赖/)
  assert.match(launcherHtml, /最近项目/)
  assert.match(launcherHtml, /运行诊断/)
  assert.match(launcherHtml, /控制台/)
  assert.match(launcherHtml, /页面数据/)
  assert.match(launcherHtml, /id="setPageData"/)
  assert.match(launcherHtml, /id="deletePageData"/)
  assert.match(launcherHtml, /本地存储/)
  assert.match(launcherHtml, /id="setStorage"/)
  assert.match(launcherHtml, /id="removeStorage"/)
  assert.match(launcherHtml, /id="clearStorage"/)
  assert.match(launcherHtml, /页面栈/)
  assert.match(launcherHtml, /页面参数/)
  assert.match(launcherHtml, /打开页面/)
  assert.match(launcherHtml, /压入页面/)
  assert.match(launcherHtml, />返回</)
  assert.match(launcherHtml, /初始页面/)
  assert.match(launcherHtml, /运行预览/)
  assert.match(launcherHtml, /id="previewFrame"/)
  assert.match(html.headers.get('content-security-policy') ?? '', /frame-src http:\/\/127\.0\.0\.1:\*/)
  const token = new URLSearchParams(pageUrl.hash.slice(1)).get('session')
  const api = async (path, body, headers = {}) => fetch(new URL(path, pageUrl), {
    method: body === undefined ? 'GET' : 'POST',
    headers: { authorization: `Bearer ${token}`, ...(body === undefined ? {} : { 'content-type': 'application/json' }), ...headers },
    body: body === undefined ? undefined : JSON.stringify(body),
  })

  assert.equal((await fetch(`http://localhost:${pageUrl.port}/api/status`, { headers: { authorization: `Bearer ${token}` } })).status, 403)
  assert.equal((await api('/api/status', undefined, { origin: 'http://example.invalid' })).status, 403)
  const browse = await api('/api/browse', {})
  assert.deepEqual((await browse.json()).project, project)

  const preflight = await api('/api/preflight', { project })
  assert.equal(preflight.status, 200)
  assert.equal((await preflight.json()).appPath, join(await realpath(project), 'app.json'))
  const updateCheck = await api('/api/update/check')
  assert.equal(updateCheck.status, 200)
  assert.equal((await updateCheck.json()).status, 'disabled')

  const start = await api('/api/start', { project })
  assert.equal(start.status, 202)
  assert.deepEqual(spawnArguments, ['dev', '--project', await realpath(project), '--surface', 'desktop', '--port', '0'])
  assert.equal(spawnOptions.cwd, await realpath(project))
  assert.ok(spawnOptions.env.PATH.includes(join(installRoot, 'bin')))
  assert.equal((await api('/api/start', { project, surface: 'web' })).status, 409)
  await new Promise(resolve => setTimeout(resolve, 10))
  const state = await (await api('/api/status')).json()
  assert.equal(state.running, true)
  assert.equal(state.previewUrl, 'http://127.0.0.1:43121')

  const stopped = await api('/api/stop', {})
  assert.equal(stopped.status, 200)
  assert.equal(ownedChild.signalCode, 'SIGINT')
  const stoppedState = await (await api('/api/status')).json()
  assert.equal(stoppedState.running, false)
  assert.equal(stoppedState.previewUrl, undefined)

  const missingRoute = await api('/api/start', { project, surface: 'web', route: 'pages/missing/index' })
  assert.equal(missingRoute.status, 400)
  assert.match((await missingRoute.json()).error, /初始页面不在 app.json 中/)
  const webStart = await api('/api/start', { project, surface: 'web', route: 'pages/index/index', query: 'from=launcher', viewport: '390x844' })
  assert.equal(webStart.status, 202)
  assert.deepEqual(spawnArguments, ['dev', '--project', await realpath(project), '--surface', 'web', '--port', '0', '--route', 'pages/index/index?from=launcher', '--viewport', '390x844'])
  await api('/api/stop', {})
  const remembered = await (await api('/api/status')).json()
  assert.equal(remembered.lastProject, await realpath(project))
  assert.equal(remembered.lastSurface, 'web')
  assert.equal(remembered.lastRoute, 'pages/index/index')
  assert.equal(remembered.lastQuery, 'from=launcher')
  assert.equal(remembered.lastViewport, '390x844')
  assert.deepEqual(remembered.recentProjects, [await realpath(project)])
  await Promise.all([launcher.close(), launcher.close()])
})

test('launcher starts a mini-game without a page route', async t => {
  const directory = await temporaryDirectory(t)
  const installRoot = join(directory, 'DevTools Bundle')
  const project = join(directory, 'Tap Counter Game')
  const simulatorExecutable = process.platform === 'win32' ? 'weapp-simulator.exe' : 'weapp-simulator'
  await mkdir(join(installRoot, 'scripts'), { recursive: true })
  await mkdir(join(installRoot, 'bin'), { recursive: true })
  await mkdir(project)
  await writeFile(join(installRoot, 'scripts/devtools-launcher.html'), await readFile(resolve(process.cwd(), 'scripts/devtools-launcher.html'), 'utf8'))
  await writeFile(join(installRoot, 'bin', simulatorExecutable), 'fixture')
  await chmod(join(installRoot, 'bin', simulatorExecutable), 0o755)
  await writeFile(join(project, 'project.config.json'), JSON.stringify({ compileType: 'game', miniprogramRoot: './' }))
  await writeFile(join(project, 'game.json'), JSON.stringify({ deviceOrientation: 'portrait' }))
  await writeFile(join(project, 'game.js'), 'wx.createCanvas()\n')

  let spawned
  let page
  let child
  const launcher = await createLauncher({
    installRoot,
    statePath: join(directory, 'launcher-state.json'),
    openBrowser: value => { page = value },
    spawnProcess: (_executable, arguments_) => {
      spawned = arguments_
      child = new FakeChild()
      return child
    },
  })
  t.after(() => launcher.close())
  const pageUrl = new URL(page)
  const token = new URLSearchParams(pageUrl.hash.slice(1)).get('session')
  const api = async (path, body) => fetch(new URL(path, pageUrl), {
    method: body === undefined ? 'GET' : 'POST',
    headers: { authorization: `Bearer ${token}`, ...(body === undefined ? {} : { 'content-type': 'application/json' }) },
    body: body === undefined ? undefined : JSON.stringify(body),
  })

  const started = await api('/api/start', { project, surface: 'web', route: 'pages/index/index', query: 'from=launcher' })
  assert.equal(started.status, 202, await started.clone().text())
  assert.deepEqual(spawned, ['dev', '--project', await realpath(project), '--surface', 'web', '--port', '0'])
  child.stdout.write('weapp-simulator: web surface http://127.0.0.1:43121\n')
  await new Promise(resolveWait => setTimeout(resolveWait, 20))
  const navigate = await api('/api/preview/navigate', { route: 'pages/index/index' })
  assert.equal(navigate.status, 400)
  assert.match((await navigate.json()).error, /小游戏没有页面路由/)
  await api('/api/stop', {})
})

test('launcher inspect CLI prints project pages and compiler facts', { skip: process.platform === 'win32' }, async t => {
  const directory = await realpath(await temporaryDirectory(t))
  await mkdir(join(directory, 'scripts/lib'), { recursive: true })
  await cp('scripts/devtools-launcher.ts', join(directory, 'scripts/devtools-launcher.ts'))
  await cp('scripts/devtools-compatibility.ts', join(directory, 'scripts/devtools-compatibility.ts'))
  await cp('scripts/lib/devtools-update.ts', join(directory, 'scripts/lib/devtools-update.ts'))
  await cp('scripts/lib/devtools-launcher-state.ts', join(directory, 'scripts/lib/devtools-launcher-state.ts'))
  await mkdir(join(directory, 'tools/container-manifest'), { recursive: true })
  await cp('tools/container-manifest/compiler-compatibility.json', join(directory, 'tools/container-manifest/compiler-compatibility.json'))
  const project = join(directory, 'Example Mini Program')
  await mkdir(project)
  await writeFile(join(project, 'project.config.json'), JSON.stringify({ compileType: 'miniprogram', miniprogramRoot: '.', srcMiniprogramRoot: '.' }))
  await writeFile(join(project, 'app.json'), JSON.stringify({ pages: ['pages/index/index'] }))
  const output = execFileSync(process.execPath, [join(directory, 'scripts/devtools-launcher.ts'), 'inspect', '--project', project], { encoding: 'utf8' })
  const result = JSON.parse(output)
  assert.equal(result.project, project)
  assert.deepEqual(result.pages, ['pages/index/index'])
  assert.equal(result.compileType, 'miniprogram')
})

test('launcher restart, dependency install, and log clearing stay on the authenticated API', async t => {
  const directory = await temporaryDirectory(t)
  const installRoot = join(directory, 'DevTools Bundle')
  const project = join(directory, 'Example Mini Program')
  const simulatorExecutable = process.platform === 'win32' ? 'weapp-simulator.exe' : 'weapp-simulator'
  await mkdir(join(installRoot, 'scripts'), { recursive: true })
  await mkdir(join(installRoot, 'bin'), { recursive: true })
  await mkdir(project)
  await writeFile(join(installRoot, 'scripts/devtools-launcher.html'), await readFile(resolve(process.cwd(), 'scripts/devtools-launcher.html'), 'utf8'))
  await writeFile(join(installRoot, 'bin', simulatorExecutable), 'fixture')
  await chmod(join(installRoot, 'bin', simulatorExecutable), 0o755)
  await writeFile(join(project, 'package.json'), JSON.stringify({ name: 'fixture', dependencies: { leftpad: '1.0.0' } }))
  await writeFile(join(project, 'project.config.json'), JSON.stringify({ compileType: 'miniprogram', miniprogramRoot: '.', srcMiniprogramRoot: '.' }))
  await writeFile(join(project, 'app.json'), JSON.stringify({ pages: ['pages/index/index'] }))

  const spawned = []
  let ownedChild
  let page
  const launcher = await createLauncher({
    installRoot,
    statePath: join(directory, 'launcher-state.json'),
    openBrowser: value => { page = value },
    spawnProcess: (executable, arguments_, options) => {
      spawned.push({ executable, arguments_, cwd: options.cwd })
      ownedChild = new FakeChild()
      return ownedChild
    },
  })
  t.after(() => launcher.close())
  const pageUrl = new URL(page)
  const token = new URLSearchParams(pageUrl.hash.slice(1)).get('session')
  const api = async (path, body) => fetch(new URL(path, pageUrl), {
    method: body === undefined ? 'GET' : 'POST',
    headers: { authorization: `Bearer ${token}`, ...(body === undefined ? {} : { 'content-type': 'application/json' }) },
    body: body === undefined ? undefined : JSON.stringify(body),
  })

  const missing = await (await api('/api/preflight', { project })).json()
  assert.equal(missing.dependenciesInstalled, false)
  assert.deepEqual(missing.pages, ['pages/index/index'])

  const install = await api('/api/install', { project })
  assert.equal(install.status, 202)
  assert.equal(spawned.at(-1).arguments_[0], 'install')
  assert.equal((await (await api('/api/status')).json()).installing, true)
  assert.equal((await api('/api/start', { project, surface: 'web' })).status, 409)
  await api('/api/stop', {})
  assert.equal((await (await api('/api/status')).json()).installing, false)

  await mkdir(join(project, 'node_modules/leftpad'), { recursive: true })
  await writeFile(join(project, 'node_modules/leftpad/package.json'), JSON.stringify({ name: 'leftpad', version: '1.0.0', main: 'index.js' }))
  await writeFile(join(project, 'node_modules/leftpad/index.js'), 'module.exports = {}\n')
  const start = await api('/api/start', { project, surface: 'both' })
  assert.equal(start.status, 202, await start.clone().text())
  assert.deepEqual(spawned.at(-1).arguments_, ['dev', '--project', await realpath(project), '--surface', 'both', '--port', '0'])
  const restart = await api('/api/restart', { project, surface: 'desktop' })
  assert.equal(restart.status, 202)
  assert.deepEqual(spawned.at(-1).arguments_, ['dev', '--project', await realpath(project), '--surface', 'desktop', '--port', '0'])
  await api('/api/logs/clear', {})
  assert.deepEqual((await (await api('/api/status')).json()).logs, [])
  await api('/api/stop', {})
})

test('launcher proxies Web Player runtime diagnostics from the preview origin', async t => {
  const directory = await temporaryDirectory(t)
  const installRoot = join(directory, 'DevTools Bundle')
  const project = join(directory, 'Example Mini Program')
  const simulatorExecutable = process.platform === 'win32' ? 'weapp-simulator.exe' : 'weapp-simulator'
  await mkdir(join(installRoot, 'scripts'), { recursive: true })
  await mkdir(join(installRoot, 'bin'), { recursive: true })
  await mkdir(project)
  await writeFile(join(installRoot, 'scripts/devtools-launcher.html'), await readFile(resolve(process.cwd(), 'scripts/devtools-launcher.html'), 'utf8'))
  await writeFile(join(installRoot, 'bin', simulatorExecutable), 'fixture')
  await chmod(join(installRoot, 'bin', simulatorExecutable), 0o755)
  await writeFile(join(project, 'package.json'), JSON.stringify({ name: 'fixture' }))
  await writeFile(join(project, 'project.config.json'), JSON.stringify({ compileType: 'miniprogram', miniprogramRoot: '.', srcMiniprogramRoot: '.' }))
  await writeFile(join(project, 'app.json'), JSON.stringify({ pages: ['pages/index/index'] }))

  const preview = createServer(async (request, response) => {
    if (request.method === 'POST' && request.url === '/api/media') {
      response.writeHead(202, { 'content-type': 'application/json' })
      response.end(JSON.stringify({ ok: true, queued: true }))
      return
    }
    if (request.method === 'POST' && request.url === '/api/scan') {
      response.writeHead(202, { 'content-type': 'application/json' })
      response.end(JSON.stringify({ ok: true, queued: true }))
      return
    }
    if (request.method === 'POST' && request.url === '/api/permission') {
      const chunks = []
      for await (const chunk of request) chunks.push(chunk)
      const body = JSON.parse(Buffer.concat(chunks).toString('utf8') || '{}')
      if (body.permission === 'network') {
        response.writeHead(400, { 'content-type': 'application/json' })
        response.end(JSON.stringify({ ok: false, error: 'permission must be location, camera, clipboard, device, or profile' }))
        return
      }
      response.writeHead(202, { 'content-type': 'application/json' })
      response.end(JSON.stringify({ ok: true, queued: true }))
      return
    }
    if (request.method === 'POST' && request.url === '/api/device') {
      const chunks = []
      for await (const chunk of request) chunks.push(chunk)
      const body = JSON.parse(Buffer.concat(chunks).toString('utf8') || '{}')
      if (body.brightness === 1.5) {
        response.writeHead(400, { 'content-type': 'application/json' })
        response.end(JSON.stringify({ ok: false, error: 'device brightness must be a number between 0 and 1' }))
        return
      }
      response.writeHead(202, { 'content-type': 'application/json' })
      response.end(JSON.stringify({ ok: true, queued: true }))
      return
    }
    if (request.method === 'POST' && request.url === '/api/network-status') {
      const chunks = []
      for await (const chunk of request) chunks.push(chunk)
      const body = JSON.parse(Buffer.concat(chunks).toString('utf8') || '{}')
      if (body.networkType === 'ethernet') {
        response.writeHead(400, { 'content-type': 'application/json' })
        response.end(JSON.stringify({ ok: false, error: 'wx.getNetworkType networkType must be wifi, 5g, 4g, 3g, 2g, unknown, or none' }))
        return
      }
      response.writeHead(202, { 'content-type': 'application/json' })
      response.end(JSON.stringify({ ok: true, queued: true }))
      return
    }
    if (request.method === 'POST' && request.url === '/api/clipboard') {
      const chunks = []
      for await (const chunk of request) chunks.push(chunk)
      const body = JSON.parse(Buffer.concat(chunks).toString('utf8') || '{}')
      if (typeof body.data !== 'string') {
        response.writeHead(400, { 'content-type': 'application/json' })
        response.end(JSON.stringify({ ok: false, error: 'clipboard request requires data' }))
        return
      }
      response.writeHead(202, { 'content-type': 'application/json' })
      response.end(JSON.stringify({ ok: true, queued: true }))
      return
    }
    if (request.method === 'POST' && request.url === '/api/location') {
      response.writeHead(202, { 'content-type': 'application/json' })
      response.end(JSON.stringify({ ok: true, queued: true }))
      return
    }
    if (request.method === 'POST' && request.url === '/api/choose-location') {
      const chunks = []
      for await (const chunk of request) chunks.push(chunk)
      const body = JSON.parse(Buffer.concat(chunks).toString('utf8') || '{}')
      if (body.latitude === 91) {
        response.writeHead(400, { 'content-type': 'application/json' })
        response.end(JSON.stringify({ ok: false, error: 'choose location latitude must be between -90 and 90' }))
        return
      }
      response.writeHead(202, { 'content-type': 'application/json' })
      response.end(JSON.stringify({ ok: true, queued: true }))
      return
    }
    if (request.url === '/api/state') {
      response.writeHead(200, { 'content-type': 'application/json' })
      response.end(JSON.stringify({
        status: 'ready', route: 'pages/index/index', lifecycleState: 'show', engine: 'quickjs', revision: 4,
        diagnostics: [{ severity: 'warning', code: 'WXSS', message: 'unused selector' }],
        diagnosticHistory: { records: [{ severity: 'warning', code: 'WXSS', message: 'unused selector' }] },
        console: [{ level: 'log', message: 'fixture ready' }],
        pageData: { path: 'pages/index/index', data: { count: 1 } },
        storage: { values: { fixture: 'devtools-loop' }, undefinedKeys: [] },
        pageStack: [{ id: '1', path: 'pages/index/index', query: {} }],
        pageChrome: { title: 'DevTools development loop', tabBar: { visible: true, selectedIndex: 0, list: [{ text: 'Home' }, { text: 'Mine' }] } },
        network: [{ id: '1', method: 'GET', url: 'https://example.test/fixture', state: 'completed', statusCode: 200, requestHeaders: { 'x-trace': 'devtools', authorization: '***' }, requestBody: { note: 'hello' }, responseHeaders: { 'content-type': 'application/json', 'set-cookie': '***' }, response: { ok: true } }],
        mediaPicker: { callId: 'media-1', name: 'wx.chooseImage', count: 1, mediaType: ['image'] },
        scanCode: { callId: 'scan-1', name: 'wx.scanCode', onlyFromCamera: false, scanType: ['qrCode'] },
        location: { latitude: 31.2304, longitude: 121.4737, speed: 0, accuracy: 12, altitude: 0, verticalAccuracy: 0, horizontalAccuracy: 12 },
        chooseLocation: { callId: 'choice-1', name: 'wx.chooseLocation', latitude: 31.2304, longitude: 121.4737 },
        openedLocation: { latitude: 31.2304, longitude: 121.4737, scale: 16, name: 'Bund', address: 'Zhongshan East 1st Road' },
        locationUpdates: true,
        clipboard: { data: 'devtools-clipboard' },
        networkStatus: { networkType: 'wifi', isConnected: true },
        device: { brightness: 1, keepScreenOn: false, batteryLevel: 100, batteryCharging: false, vibrations: [] },
        permissions: { location: true, camera: true, clipboard: true, device: true, profile: false },
        sessionId: 'session-fixture',
      }))
      return
    }
    response.writeHead(404)
    response.end()
  })
  await new Promise(resolveListen => preview.listen(0, '127.0.0.1', resolveListen))
  t.after(() => new Promise(resolveClose => preview.close(resolveClose)))
  const previewUrl = `http://127.0.0.1:${preview.address().port}`

  let page
  const launcher = await createLauncher({
    installRoot,
    statePath: join(directory, 'launcher-state.json'),
    openBrowser: value => { page = value },
    spawnProcess: () => {
      const child = new FakeChild()
      setImmediate(() => child.stdout.write(`weapp-simulator: web surface ${previewUrl}\n`))
      return child
    },
  })
  t.after(() => launcher.close())
  const pageUrl = new URL(page)
  const token = new URLSearchParams(pageUrl.hash.slice(1)).get('session')
  const api = async (path, body) => fetch(new URL(path, pageUrl), {
    method: body === undefined ? 'GET' : 'POST',
    headers: { authorization: `Bearer ${token}`, ...(body === undefined ? {} : { 'content-type': 'application/json' }) },
    body: body === undefined ? undefined : JSON.stringify(body),
  })

  assert.deepEqual(await (await api('/api/preview/state')).json(), { available: false })
  await api('/api/start', { project, surface: 'web' })
  await new Promise(resolveWait => setTimeout(resolveWait, 20))
  const diagnostics = await (await api('/api/preview/state')).json()
  assert.equal(diagnostics.available, true)
  assert.equal(diagnostics.route, 'pages/index/index')
  assert.equal(diagnostics.revision, 4)
  assert.equal(diagnostics.gameSurface, false)
  assert.equal(diagnostics.diagnostics[0].code, 'WXSS')
  assert.equal(diagnostics.console[0].message, 'fixture ready')
  assert.equal(diagnostics.pageData.data.count, 1)
  assert.equal(diagnostics.storage.values.fixture, 'devtools-loop')
  assert.equal(diagnostics.pageStack[0].path, 'pages/index/index')
  assert.equal(diagnostics.pageChrome.title, 'DevTools development loop')
  assert.equal(diagnostics.pageChrome.tabBar.list[0].text, 'Home')
  assert.equal(diagnostics.network[0].url, 'https://example.test/fixture')
  assert.equal(diagnostics.network[0].statusCode, 200)
  assert.equal(diagnostics.network[0].requestHeaders['x-trace'], 'devtools')
  assert.equal(diagnostics.network[0].requestHeaders.authorization, '***')
  assert.equal(diagnostics.network[0].requestBody.note, 'hello')
  assert.equal(diagnostics.network[0].responseHeaders['content-type'], 'application/json')
  assert.equal(diagnostics.network[0].responseHeaders['set-cookie'], '***')
  assert.equal(diagnostics.network[0].response.ok, true)
  assert.equal(diagnostics.mediaPicker.callId, 'media-1')
  assert.equal(diagnostics.mediaPicker.name, 'wx.chooseImage')
  assert.equal(diagnostics.scanCode.callId, 'scan-1')
  assert.equal(diagnostics.scanCode.name, 'wx.scanCode')
  assert.equal(diagnostics.location.latitude, 31.2304)
  assert.equal(diagnostics.location.longitude, 121.4737)
  assert.equal(diagnostics.chooseLocation.callId, 'choice-1')
  assert.equal(diagnostics.openedLocation.name, 'Bund')
  assert.equal(diagnostics.locationUpdates, true)
  assert.equal(diagnostics.clipboard.data, 'devtools-clipboard')
  assert.equal(diagnostics.networkStatus.networkType, 'wifi')
  assert.equal(diagnostics.device.brightness, 1)
  assert.equal(diagnostics.device.batteryLevel, 100)
  assert.equal(diagnostics.permissions.location, true)
  assert.equal(diagnostics.permissions.profile, false)
  assert.equal(diagnostics.sessionId, 'session-fixture')
  const media = await api('/api/preview/media', { callId: 'media-1', cancel: true })
  assert.equal(media.status, 200)
  assert.equal((await media.json()).ok, true)
  const scan = await api('/api/preview/scan', { callId: 'scan-1', cancel: true })
  assert.equal(scan.status, 200)
  assert.equal((await scan.json()).ok, true)
  const permission = await api('/api/preview/permission', { permission: 'location', granted: false })
  assert.equal(permission.status, 200)
  assert.equal((await permission.json()).ok, true)
  const invalidPermission = await api('/api/preview/permission', { permission: 'network', granted: false })
  assert.equal(invalidPermission.status, 400)
  assert.equal((await invalidPermission.json()).error, 'permission must be location, camera, clipboard, device, or profile')
  const device = await api('/api/preview/device', { brightness: 0.4, batteryLevel: 15, batteryCharging: true })
  assert.equal(device.status, 200)
  assert.equal((await device.json()).ok, true)
  const invalidDevice = await api('/api/preview/device', { brightness: 1.5 })
  assert.equal(invalidDevice.status, 400)
  assert.equal((await invalidDevice.json()).error, 'device brightness must be a number between 0 and 1')
  const networkStatus = await api('/api/preview/network-status', { networkType: 'none' })
  assert.equal(networkStatus.status, 200)
  assert.equal((await networkStatus.json()).ok, true)
  const invalidNetwork = await api('/api/preview/network-status', { networkType: 'ethernet' })
  assert.equal(invalidNetwork.status, 400)
  assert.equal((await invalidNetwork.json()).error, 'wx.getNetworkType networkType must be wifi, 5g, 4g, 3g, 2g, unknown, or none')
  const clipboard = await api('/api/preview/clipboard', { data: 'from-launcher' })
  assert.equal(clipboard.status, 200)
  assert.equal((await clipboard.json()).ok, true)
  const invalidClipboard = await api('/api/preview/clipboard', { data: 1 })
  assert.equal(invalidClipboard.status, 400)
  assert.equal((await invalidClipboard.json()).error, 'clipboard request requires data')
  const location = await api('/api/preview/location', { latitude: 31.2304, longitude: 121.4737 })
  assert.equal(location.status, 200)
  assert.equal((await location.json()).ok, true)
  const choice = await api('/api/preview/choose-location', { callId: 'choice-1', cancel: true })
  assert.equal(choice.status, 200)
  assert.equal((await choice.json()).ok, true)
  const invalidChoice = await api('/api/preview/choose-location', { callId: 'choice-1', latitude: 91, longitude: 121.4737 })
  assert.equal(invalidChoice.status, 400)
  assert.equal((await invalidChoice.json()).error, 'choose location latitude must be between -90 and 90')
  await api('/api/stop', {})
})

test('launcher opens a declared page through the Web Player bridge', async t => {
  const directory = await temporaryDirectory(t)
  const installRoot = join(directory, 'DevTools Bundle')
  const project = join(directory, 'Example Mini Program')
  const simulatorExecutable = process.platform === 'win32' ? 'weapp-simulator.exe' : 'weapp-simulator'
  await mkdir(join(installRoot, 'scripts'), { recursive: true })
  await mkdir(join(installRoot, 'bin'), { recursive: true })
  await mkdir(project)
  await writeFile(join(installRoot, 'scripts/devtools-launcher.html'), await readFile(resolve(process.cwd(), 'scripts/devtools-launcher.html'), 'utf8'))
  await writeFile(join(installRoot, 'bin', simulatorExecutable), 'fixture')
  await chmod(join(installRoot, 'bin', simulatorExecutable), 0o755)
  await writeFile(join(project, 'package.json'), JSON.stringify({ name: 'fixture' }))
  await writeFile(join(project, 'project.config.json'), JSON.stringify({ compileType: 'miniprogram', miniprogramRoot: '.', srcMiniprogramRoot: '.' }))
  await writeFile(join(project, 'app.json'), JSON.stringify({
    pages: ['pages/index/index', 'pages/detail/index', 'pages/home/index'],
    tabBar: { list: [{ pagePath: 'pages/home/index', text: 'Home' }] },
  }))

  let currentRoute = 'pages/index/index'
  let pageStack = [{ id: '1', path: 'pages/index/index', query: {} }]
  const bridgeCalls = []
  const preview = createServer((request, response) => {
    if (request.method === 'GET' && request.url === '/api/state') {
      response.writeHead(200, { 'content-type': 'application/json' })
      response.end(JSON.stringify({
        status: 'ready',
        route: currentRoute,
        sessionId: 'session-nav',
        pageStack,
        pageData: { path: currentRoute, data: { title: currentRoute } },
      }))
      return
    }
    if (request.method === 'POST' && request.url === '/api/bridge') {
      const chunks = []
      request.on('data', chunk => chunks.push(chunk))
      request.on('end', () => {
        const envelope = JSON.parse(Buffer.concat(chunks).toString('utf8'))
        bridgeCalls.push(envelope)
        const opened = String(envelope.payload?.url ?? '')
        const openedPath = opened.split('?')[0]
        const openedQuery = Object.fromEntries(new URLSearchParams(opened.split('?')[1] ?? ''))
        if (envelope.payload?.name === 'wx.reLaunch') {
          currentRoute = openedPath
          pageStack = [{ id: '2', path: currentRoute, query: openedQuery }]
        } else if (envelope.payload?.name === 'wx.navigateTo') {
          currentRoute = openedPath
          pageStack = [...pageStack, { id: String(pageStack.length + 1), path: currentRoute, query: openedQuery }]
        } else if (envelope.payload?.name === 'wx.redirectTo') {
          currentRoute = openedPath
          pageStack = [...pageStack.slice(0, -1), { id: String(pageStack.length + 1), path: currentRoute, query: openedQuery }]
        } else if (envelope.payload?.name === 'wx.switchTab') {
          currentRoute = openedPath
          pageStack = [{ id: 'tab', path: currentRoute, query: {} }]
        } else if (envelope.payload?.name === 'wx.navigateBack') {
          pageStack = pageStack.slice(0, -1)
          currentRoute = pageStack.at(-1)?.path ?? 'pages/index/index'
        }
        response.writeHead(200, { 'content-type': 'application/json' })
        response.end(JSON.stringify({ queued: true }))
      })
      return
    }
    response.writeHead(404)
    response.end()
  })
  await new Promise(resolveListen => preview.listen(0, '127.0.0.1', resolveListen))
  t.after(() => new Promise(resolveClose => preview.close(resolveClose)))
  const previewUrl = `http://127.0.0.1:${preview.address().port}`

  let page
  const launcher = await createLauncher({
    installRoot,
    statePath: join(directory, 'launcher-state.json'),
    openBrowser: value => { page = value },
    spawnProcess: () => {
      const child = new FakeChild()
      setImmediate(() => child.stdout.write(`weapp-simulator: web surface ${previewUrl}\n`))
      return child
    },
  })
  t.after(() => launcher.close())
  const pageUrl = new URL(page)
  const token = new URLSearchParams(pageUrl.hash.slice(1)).get('session')
  const api = async (path, body) => fetch(new URL(path, pageUrl), {
    method: body === undefined ? 'GET' : 'POST',
    headers: { authorization: `Bearer ${token}`, ...(body === undefined ? {} : { 'content-type': 'application/json' }) },
    body: body === undefined ? undefined : JSON.stringify(body),
  })

  const idle = await api('/api/preview/navigate', { route: 'pages/detail/index' })
  assert.equal(idle.status, 409)
  await api('/api/start', { project, surface: 'web' })
  await new Promise(resolveWait => setTimeout(resolveWait, 20))
  const opened = await api('/api/preview/navigate', { route: 'pages/detail/index', query: 'id=7', action: 'reLaunch' })
  assert.equal(opened.status, 200, await opened.clone().text())
  const openedBody = await opened.json()
  assert.equal(openedBody.route, 'pages/detail/index')
  assert.equal(openedBody.pageStack[0].query.id, '7')
  assert.equal(bridgeCalls[0].sessionId, 'session-nav')
  assert.equal(bridgeCalls[0].op, 'api.call')
  assert.equal(bridgeCalls[0].payload.name, 'wx.reLaunch')
  assert.equal(bridgeCalls[0].payload.url, 'pages/detail/index?id=7')
  const pushed = await api('/api/preview/navigate', { route: 'pages/index/index', action: 'navigateTo' })
  assert.equal(pushed.status, 200, await pushed.clone().text())
  assert.equal((await pushed.json()).pageStack.length, 2)
  const back = await api('/api/preview/navigate', { action: 'navigateBack' })
  assert.equal(back.status, 200, await back.clone().text())
  assert.equal((await back.json()).route, 'pages/detail/index')
  const rootBack = await api('/api/preview/navigate', { action: 'navigateBack' })
  assert.equal(rootBack.status, 400)
  assert.match((await rootBack.json()).error, /无法返回/)
  const unknown = await api('/api/preview/navigate', { route: 'pages/missing/index' })
  assert.equal(unknown.status, 400)
  const redirected = await api('/api/preview/navigate', { route: 'pages/index/index', query: 'from=redirect', action: 'redirectTo' })
  assert.equal(redirected.status, 200, await redirected.clone().text())
  assert.equal((await redirected.json()).route, 'pages/index/index')
  assert.equal(bridgeCalls.at(-1).payload.name, 'wx.redirectTo')
  assert.equal(bridgeCalls.at(-1).payload.url, 'pages/index/index?from=redirect')
  const tabPush = await api('/api/preview/navigate', { route: 'pages/home/index', action: 'navigateTo' })
  assert.equal(tabPush.status, 400)
  assert.match((await tabPush.json()).error, /切换 Tab/)
  const switched = await api('/api/preview/navigate', { route: 'pages/home/index', query: 'id=9', action: 'switchTab' })
  assert.equal(switched.status, 200, await switched.clone().text())
  assert.equal((await switched.json()).route, 'pages/home/index')
  assert.equal(bridgeCalls.at(-1).payload.name, 'wx.switchTab')
  assert.equal(bridgeCalls.at(-1).payload.url, 'pages/home/index')
  const ordinaryTab = await api('/api/preview/navigate', { route: 'pages/detail/index', action: 'switchTab' })
  assert.equal(ordinaryTab.status, 400)
  assert.match((await ordinaryTab.json()).error, /tabBar 页面/)
  await api('/api/stop', {})
})

test('launcher writes and deletes current page data through the player bridge', async t => {
  const directory = await temporaryDirectory(t)
  const installRoot = join(directory, 'DevTools Bundle')
  const project = join(directory, 'Example Mini Program')
  const simulatorExecutable = process.platform === 'win32' ? 'weapp-simulator.exe' : 'weapp-simulator'
  await mkdir(join(installRoot, 'scripts'), { recursive: true })
  await mkdir(join(installRoot, 'bin'), { recursive: true })
  await mkdir(project)
  await writeFile(join(installRoot, 'scripts/devtools-launcher.html'), await readFile(resolve(process.cwd(), 'scripts/devtools-launcher.html'), 'utf8'))
  await writeFile(join(installRoot, 'bin', simulatorExecutable), 'fixture')
  await chmod(join(installRoot, 'bin', simulatorExecutable), 0o755)
  await writeFile(join(project, 'package.json'), JSON.stringify({ name: 'fixture' }))
  await writeFile(join(project, 'project.config.json'), JSON.stringify({ compileType: 'miniprogram', miniprogramRoot: '.', srcMiniprogramRoot: '.' }))
  await writeFile(join(project, 'app.json'), JSON.stringify({ pages: ['pages/index/index'] }))

  const pageData = { id: '1', path: 'pages/index/index', query: {}, data: { count: 0, message: 'ready' } }
  const bridgeCalls = []
  const preview = createServer((request, response) => {
    if (request.method === 'GET' && request.url === '/api/state') {
      response.writeHead(200, { 'content-type': 'application/json' })
      response.end(JSON.stringify({ status: 'ready', route: 'pages/index/index', sessionId: 'session-page-data', pageData }))
      return
    }
    if (request.method === 'POST' && request.url === '/api/bridge') {
      const chunks = []
      request.on('data', chunk => chunks.push(chunk))
      request.on('end', () => {
        const envelope = JSON.parse(Buffer.concat(chunks).toString('utf8'))
        bridgeCalls.push(envelope)
        const patch = envelope.payload?.patches?.[0]
        if (envelope.op === 'data.patch.batch' && patch?.op === 'set') pageData.data[patch.path] = patch.value
        if (envelope.op === 'data.patch.batch' && patch?.op === 'delete') delete pageData.data[patch.path]
        response.writeHead(200, { 'content-type': 'application/json' })
        response.end(JSON.stringify({ queued: true }))
      })
      return
    }
    response.writeHead(404)
    response.end()
  })
  await new Promise(resolveListen => preview.listen(0, '127.0.0.1', resolveListen))
  t.after(() => new Promise(resolveClose => preview.close(resolveClose)))
  const previewUrl = `http://127.0.0.1:${preview.address().port}`

  let page
  const launcher = await createLauncher({
    installRoot,
    statePath: join(directory, 'launcher-state.json'),
    openBrowser: value => { page = value },
    spawnProcess: () => {
      const child = new FakeChild()
      setImmediate(() => child.stdout.write(`weapp-simulator: web surface ${previewUrl}\n`))
      return child
    },
  })
  t.after(() => launcher.close())
  const pageUrl = new URL(page)
  const token = new URLSearchParams(pageUrl.hash.slice(1)).get('session')
  const api = async (path, body) => fetch(new URL(path, pageUrl), {
    method: body === undefined ? 'GET' : 'POST',
    headers: { authorization: `Bearer ${token}`, ...(body === undefined ? {} : { 'content-type': 'application/json' }) },
    body: body === undefined ? undefined : JSON.stringify(body),
  })

  const idle = await api('/api/preview/page-data', { action: 'set', path: 'count', value: '4' })
  assert.equal(idle.status, 409)
  await api('/api/start', { project, surface: 'web' })
  await new Promise(resolveWait => setTimeout(resolveWait, 20))
  const written = await api('/api/preview/page-data', { action: 'set', path: 'count', value: '4' })
  assert.equal(written.status, 200, await written.clone().text())
  assert.equal((await written.json()).pageData.data.count, 4)
  assert.equal(bridgeCalls[0].sessionId, 'session-page-data')
  assert.equal(bridgeCalls[0].op, 'data.patch.batch')
  assert.equal(bridgeCalls[0].payload.pageId, 1)
  assert.deepEqual(bridgeCalls[0].payload.patches, [{ path: 'count', op: 'set', value: 4 }])
  const deleted = await api('/api/preview/page-data', { action: 'delete', path: 'count' })
  assert.equal(deleted.status, 200, await deleted.clone().text())
  assert.equal((await deleted.json()).pageData.data.count, undefined)
  assert.equal(bridgeCalls.at(-1).payload.patches[0].op, 'delete')
  const badPath = await api('/api/preview/page-data', { action: 'set', path: 'items..title', value: '1' })
  assert.equal(badPath.status, 400)
  await api('/api/stop', {})
})

test('launcher writes, removes, and clears local storage through the player bridge', async t => {
  const directory = await temporaryDirectory(t)
  const installRoot = join(directory, 'DevTools Bundle')
  const project = join(directory, 'Example Mini Program')
  const simulatorExecutable = process.platform === 'win32' ? 'weapp-simulator.exe' : 'weapp-simulator'
  await mkdir(join(installRoot, 'scripts'), { recursive: true })
  await mkdir(join(installRoot, 'bin'), { recursive: true })
  await mkdir(project)
  await writeFile(join(installRoot, 'scripts/devtools-launcher.html'), await readFile(resolve(process.cwd(), 'scripts/devtools-launcher.html'), 'utf8'))
  await writeFile(join(installRoot, 'bin', simulatorExecutable), 'fixture')
  await chmod(join(installRoot, 'bin', simulatorExecutable), 0o755)
  await writeFile(join(project, 'package.json'), JSON.stringify({ name: 'fixture' }))
  await writeFile(join(project, 'project.config.json'), JSON.stringify({ compileType: 'miniprogram', miniprogramRoot: '.', srcMiniprogramRoot: '.' }))
  await writeFile(join(project, 'app.json'), JSON.stringify({ pages: ['pages/index/index'] }))

  const storage = { values: { fixture: 'devtools-loop' }, undefinedKeys: [] }
  const bridgeCalls = []
  const preview = createServer((request, response) => {
    if (request.method === 'GET' && request.url === '/api/state') {
      response.writeHead(200, { 'content-type': 'application/json' })
      response.end(JSON.stringify({ status: 'ready', route: 'pages/index/index', sessionId: 'session-storage', storage }))
      return
    }
    if (request.method === 'POST' && request.url === '/api/bridge') {
      const chunks = []
      request.on('data', chunk => chunks.push(chunk))
      request.on('end', () => {
        const envelope = JSON.parse(Buffer.concat(chunks).toString('utf8'))
        bridgeCalls.push(envelope)
        if (envelope.payload?.name === 'wx.setStorage') storage.values[envelope.payload.key] = envelope.payload.data
        if (envelope.payload?.name === 'wx.removeStorage') delete storage.values[envelope.payload.key]
        if (envelope.payload?.name === 'wx.clearStorage') storage.values = {}
        response.writeHead(200, { 'content-type': 'application/json' })
        response.end(JSON.stringify({ queued: true }))
      })
      return
    }
    response.writeHead(404)
    response.end()
  })
  await new Promise(resolveListen => preview.listen(0, '127.0.0.1', resolveListen))
  t.after(() => new Promise(resolveClose => preview.close(resolveClose)))
  const previewUrl = `http://127.0.0.1:${preview.address().port}`

  let page
  const launcher = await createLauncher({
    installRoot,
    statePath: join(directory, 'launcher-state.json'),
    openBrowser: value => { page = value },
    spawnProcess: () => {
      const child = new FakeChild()
      setImmediate(() => child.stdout.write(`weapp-simulator: web surface ${previewUrl}\n`))
      return child
    },
  })
  t.after(() => launcher.close())
  const pageUrl = new URL(page)
  const token = new URLSearchParams(pageUrl.hash.slice(1)).get('session')
  const api = async (path, body) => fetch(new URL(path, pageUrl), {
    method: body === undefined ? 'GET' : 'POST',
    headers: { authorization: `Bearer ${token}`, ...(body === undefined ? {} : { 'content-type': 'application/json' }) },
    body: body === undefined ? undefined : JSON.stringify(body),
  })

  const idle = await api('/api/preview/storage', { action: 'set', key: 'count', value: '2' })
  assert.equal(idle.status, 409)
  await api('/api/start', { project, surface: 'desktop' })
  await new Promise(resolveWait => setTimeout(resolveWait, 20))
  const written = await api('/api/preview/storage', { action: 'set', key: 'count', value: '2' })
  assert.equal(written.status, 200, await written.clone().text())
  assert.equal((await written.json()).storage.values.count, 2)
  assert.equal(bridgeCalls[0].sessionId, 'session-storage')
  assert.equal(bridgeCalls[0].payload.name, 'wx.setStorage')
  assert.equal(bridgeCalls[0].payload.key, 'count')
  assert.equal(bridgeCalls[0].payload.data, 2)
  const removed = await api('/api/preview/storage', { action: 'remove', key: 'count' })
  assert.equal(removed.status, 200, await removed.clone().text())
  assert.equal((await removed.json()).storage.values.count, undefined)
  assert.equal(bridgeCalls.at(-1).payload.name, 'wx.removeStorage')
  const cleared = await api('/api/preview/storage', { action: 'clear' })
  assert.equal(cleared.status, 200, await cleared.clone().text())
  assert.deepEqual((await cleared.json()).storage.values, {})
  assert.equal(bridgeCalls.at(-1).payload.name, 'wx.clearStorage')
  const missingKey = await api('/api/preview/storage', { action: 'set', key: '  ', value: '1' })
  assert.equal(missingKey.status, 400)
  await api('/api/stop', {})
})

test('launcher state keeps a bounded recent-project list', async t => {
  const directory = await temporaryDirectory(t)
  const statePath = join(directory, 'launcher-state.json')
  assert.deepEqual(await loadLauncherState(statePath), emptyLauncherState())
  let state = emptyLauncherState()
  for (const name of ['a', 'b', 'c', 'd', 'e', 'f', 'g', 'h', 'i']) {
    state = rememberProject(state, `/tmp/${name}`, 'web')
  }
  await saveLauncherState(state, statePath)
  const loaded = await loadLauncherState(statePath)
  assert.equal(loaded.lastProject, '/tmp/i')
  assert.equal(loaded.lastSurface, 'web')
  assert.deepEqual(loaded.recentProjects, ['/tmp/i', '/tmp/h', '/tmp/g', '/tmp/f', '/tmp/e', '/tmp/d', '/tmp/c', '/tmp/b'])
})

test('inspect reports a missing project path without a raw filesystem stack', async () => {
  await assert.rejects(inspectProject('/tmp/does-not-exist-weapp-devtools'), /项目路径不可用/)
})

test('launcher validates the project and reports malformed project metadata', async t => {
  const directory = await temporaryDirectory(t)
  const installRoot = join(directory, 'distribution')
  const project = join(directory, 'invalid project')
  await mkdir(join(installRoot, 'scripts'), { recursive: true })
  await writeFile(join(installRoot, 'scripts/devtools-launcher.html'), '<!doctype html>')
  await mkdir(project)
  await writeFile(join(project, 'project.config.json'), '{')
  let page
  const launcher = await createLauncher({ installRoot, statePath: join(directory, 'launcher-state.json'), openBrowser: value => { page = value } })
  t.after(() => launcher.close())
  const pageUrl = new URL(page)
  const response = await fetch(new URL('/api/start', pageUrl), {
    method: 'POST',
    headers: { authorization: `Bearer ${new URLSearchParams(pageUrl.hash.slice(1)).get('session')}`, 'content-type': 'application/json' },
    body: JSON.stringify({ project, surface: 'web' }),
  })
  assert.equal(response.status, 400)
  assert.match((await response.json()).error, /JSON/)
})

test('update manifests require an Ed25519 signature and select the newest compatible release', async () => {
  const { publicKey, privateKey } = generateKeyPairSync('ed25519')
  const unsigned = {
    schemaVersion: 1,
    channel: 'stable',
    releases: [
      { version: '0.2.0', target: 'macos-arm64', arch: 'x64', url: 'https://example.invalid/incompatible.dmg', sha256: 'c'.repeat(64), size: 10 },
      { version: '0.1.0', target: 'macos-arm64', arch: 'arm64', url: 'https://example.invalid/new.dmg', sha256: 'a'.repeat(64), size: 10 },
      { version: '0.0.9', target: 'macos-arm64', arch: 'arm64', url: 'https://example.invalid/old.dmg', sha256: 'b'.repeat(64), size: 10 },
    ],
  }
  const signature = sign(null, Buffer.from(canonicalUpdatePayload(unsigned)), privateKey).toString('base64url')
  const manifest = { ...unsigned, signature }
  assert.deepEqual(verifyUpdateManifest(manifest, { publicKey: publicKey.export({ type: 'spki', format: 'pem' }) }), unsigned)
  const result = await checkForUpdate({
    metadata: {
      version: '0.0.8', target: 'macos-arm64', arch: 'arm64',
      update: { manifestUrl: 'https://example.invalid/updates.json', publicKey: publicKey.export({ type: 'spki', format: 'pem' }) },
    },
    fetchImpl: async () => ({ ok: true, json: async () => manifest }),
  })
  assert.equal(result.status, 'available')
  assert.equal(result.candidate.version, '0.1.0')
  assert.equal(result.candidate.sha256, 'a'.repeat(64))
  assert.throws(() => verifyUpdateManifest({ ...manifest, signature: 'invalid' }, { publicKey: publicKey.export({ type: 'spki', format: 'pem' }) }), /signature/)
  assert.throws(() => verifyUpdateManifest({ ...manifest, releases: [...manifest.releases, { ...manifest.releases[0], version: '0.2.0', url: 'http://example.invalid/bad.dmg' }] }, { publicKey: publicKey.export({ type: 'spki', format: 'pem' }) }), /HTTPS/)
})

test('the fixed compatibility matrix accepts all four published source projects', async () => {
  for (const project of [
    'examples/apps/community/miniprogram-demo-text',
    'examples/apps/community/ant-design-button',
    'examples/apps/community/taro-blended',
    'examples/apps/shop-demo',
  ]) {
    const result = await inspectProject(resolve(process.cwd(), project))
    assert.equal(result.compatibility.projectType, 'weapp-vite-miniprogram', project)
    assert.equal(basename(result.appPath), 'app.json', project)
    assert.equal(result.compatibility.compiler.expected, '5d739b8bc9e92a738a01ba51d8ce4a64e9c8b076')
    assert.ok(result.pages.length > 0, project)
    assert.equal(result.compileType, 'miniprogram', project)
    assert.ok(Array.isArray(result.tabBarPages), project)
  }
})

test('project preflight reports declared tabBar pages', async () => {
  const result = await inspectProject(resolve(process.cwd(), 'examples/apps/devtools-loop-app'))
  assert.deepEqual(result.tabBarPages, ['pages/home/index', 'pages/mine/index'])
  assert.ok(result.pages.includes('pages/home/index'))
  assert.ok(result.pages.includes('pages/mine/index'))
})

test('project preflight accepts the tap counter mini-game', async () => {
  const result = await inspectProject(resolve(process.cwd(), 'examples/apps/tap-counter-game'))
  assert.equal(result.compileType, 'game')
  assert.equal(basename(result.appPath), 'game.json')
  assert.deepEqual(result.pages, [])
  assert.deepEqual(result.tabBarPages, [])
})

test('stable update manifest generation is deterministic over verified installer assets', async t => {
  const directory = await temporaryDirectory(t)
  const assets = join(directory, 'assets')
  await mkdir(assets)
  for (const filename of ['weapp-container-devtools-macos-arm64.dmg', 'weapp-container-devtools-macos-x86_64.dmg', 'weapp-container-devtools-linux-x86_64.deb', 'weapp-container-devtools-windows-x86_64.msi']) {
    await writeFile(join(assets, filename), `${filename}\n`)
  }
  const { privateKey, publicKey } = generateKeyPairSync('ed25519')
  const manifest = await createUpdateManifest({
    assetsDirectory: assets, version: '1.0.0', tag: 'devtools-v1.0.0', privateKey,
    publicKey: publicKey.export({ type: 'spki', format: 'pem' }),
  })
  assert.equal(manifest.channel, 'stable')
  assert.equal(manifest.releases.length, 4)
  assert.match(manifest.signature, /^[A-Za-z0-9_-]+$/)
})

test('archive extraction keeps drive-like paths local and preserves paths with spaces', async t => {
  const directory = await temporaryDirectory(t)
  const source = join(directory, 'source package')
  const output = join(directory, 'extracted package')
  await mkdir(source)
  await mkdir(output)
  await writeFile(join(source, 'entry.js'), 'verified payload')
  const name = process.platform === 'win32' ? 'renderer.tgz' : 'C:renderer.tgz'
  execFileSync('tar', ['-czf', `./${name}`, '-C', 'source package', 'entry.js'], { cwd: directory })
  extractArchive(join(directory, name), output)
  assert.equal(await readFile(join(output, 'entry.js'), 'utf8'), 'verified payload')
})

test('Linux and macOS archives contain the package root and preserve relative paths', async t => {
  if (process.platform === 'win32') return t.skip('tar.gz validation runs on Unix')
  const directory = await temporaryDirectory(t)
  const source = join(directory, 'DevTools Bundle')
  await mkdir(join(source, 'bin'), { recursive: true })
  await writeFile(join(source, 'bin/weapp-devtools'), 'launcher')
  const archive = join(directory, 'DevTools Bundle.tar.gz')
  await createArchive(source, archive, 'linux-x86_64')
  const listing = execFileSync('tar', ['-tzf', archive], { encoding: 'utf8' })
  assert.match(listing, new RegExp(`^${basename(source)}/bin/weapp-devtools$`, 'm'))
})

test('compiler packaging preserves the runnable CLI entry in both package locations', async t => {
  const directory = await temporaryDirectory(t)
  const sourceWorkspace = join(directory, 'source-workspace')
  const compilerSource = join(sourceWorkspace, 'packages/weapp-vite')
  const targetRoot = join(directory, 'staging')
  const temporaryRoot = join(directory, 'temporary')
  await mkdir(join(compilerSource, 'bin'), { recursive: true })
  await mkdir(join(compilerSource, 'dist'), { recursive: true })
  await writeFile(join(compilerSource, 'package.json'), JSON.stringify({
    name: 'weapp-vite',
    version: '7.16.0',
    type: 'module',
    main: './dist/index.mjs',
    exports: { './*': './*' },
    files: ['bin', 'dist'],
    dependencies: {},
  }))
  await writeFile(join(compilerSource, 'bin/weapp-vite.js'), '#!/usr/bin/env node\n')
  await writeFile(join(compilerSource, 'dist/index.mjs'), 'export {}\n')
  await writeFile(join(compilerSource, 'dist/cli.mjs'), 'export {}\n')
  await mkdir(join(compilerSource, 'src'), { recursive: true })
  await mkdir(join(compilerSource, 'test'), { recursive: true })
  await writeFile(join(compilerSource, 'src/index.ts'), 'export {}\n')
  await writeFile(join(compilerSource, 'test/compiler.test.ts'), 'test.skip()\n')

  await copyCompiler(targetRoot, { node: 'darwin-arm64', os: 'darwin', cpu: 'arm64' }, temporaryRoot, sourceWorkspace)

  for (const location of ['packages/weapp-vite', 'node_modules/weapp-vite']) {
    const packagePath = join(targetRoot, 'vendor/weapp-vite', location)
    assert.equal(await readFile(join(packagePath, 'dist/cli.mjs'), 'utf8'), 'export {}\n')
    await assert.rejects(readFile(join(packagePath, 'src/index.ts')))
    await assert.rejects(readFile(join(packagePath, 'test/compiler.test.ts')))
  }
})

test('installer metadata maps preview versions to native package formats', () => {
  assert.equal(msiProductVersion('0.1.0-preview.7.2'), '0.1.702')
  assert.equal(msiProductVersion('0.1.0'), '0.1.999')
  assert.equal(msiProductVersion('0.1.1-preview.1.0'), '0.1.1100')
  assert.equal(debianPackageVersion('0.1.0-preview.7.2'), '0.1.0~preview.7.2')
  assert.match(renderDebControl('0.1.0-preview.7.2'), /Version: 0\.1\.0~preview\.7\.2/)
  assert.match(renderDebControl('0.1.0-preview.7.2'), /Architecture: amd64/)
  assert.match(renderDebControl('0.1.0-preview.7.2'), /libgtk-3-0/)
  assert.match(renderDebControl('0.1.0-preview.7.2'), /libwebkit2gtk-4\.1-0/)
  assert.match(renderMsiSource('0.1.0-preview.7.2'), /Version="0\.1\.702"/)
  assert.match(renderMsiSource('0.1.0-preview.7.2'), /InstallScope="perUser"/)
  assert.match(renderMsiSource('0.1.0-preview.7.2'), /AllowDowngrades="yes"/)
  assert.doesNotMatch(renderMsiSource('0.1.0-preview.7.2'), /AllowSameVersionUpgrades/)
  assert.ok(renderMsiSource('0.1.0-preview.7.2').includes(String.raw`Target="[INSTALLFOLDER]bin\weapp-devtools.vbs"`))
  assert.ok(renderMsiSource('0.1.0-preview.7.2').includes(String.raw`Key="Software\WeappContainer\DevTools"`))
  assert.equal(msiProductCode('0.1.0-preview.7.2'), msiProductCode('0.1.0-preview.7.2'))
  assert.notEqual(msiProductCode('0.1.0-preview.7.1'), msiProductCode('0.1.0-preview.7.2'))
})

test('launcher refuses malformed installed DevTools metadata', async t => {
  const directory = await temporaryDirectory(t)
  const installRoot = join(directory, 'distribution')
  await mkdir(installRoot, { recursive: true })
  await writeFile(join(installRoot, 'weapp-devtools.json'), '{')
  await assert.rejects(createLauncher({ installRoot, statePath: join(directory, 'launcher-state.json'), openBrowser() {} }), /JSON|position|property/i)
})

test('installer metadata rejects versions that cannot be represented safely', () => {
  assert.throws(() => msiProductVersion('256.0.0'), /Windows Installer version limits/)
  assert.throws(() => msiProductVersion('0.1.0-preview.10.0'), /Windows Installer version limits/)
  assert.throws(() => debianPackageVersion('preview'), /Unsupported DevTools release version/)
})

test('stable installer signing fails closed while previews may remain unsigned', () => {
  for (const target of ['macos-arm64', 'macos-x86_64']) {
    assert.deepEqual(validateInstallerSigningEnvironment(target, '1.0.0-preview.1.0', {}), { enabled: false, notarize: false })
    assert.throws(() => validateInstallerSigningEnvironment(target, '1.0.0', {}), new RegExp(`Stable ${target} signing requires`))
    assert.deepEqual(validateInstallerSigningEnvironment(target, '1.0.0-preview.1.0', { WEAPP_DEVTOOLS_MACOS_SIGNING_IDENTITY: 'Developer ID Application: Example' }), { enabled: true, notarize: false })
    assert.throws(() => validateInstallerSigningEnvironment(target, '1.0.0-preview.1.0', { WEAPP_DEVTOOLS_MACOS_NOTARY_KEY_PATH: 'key.p8' }), new RegExp(`Preview ${target} signing requires`))
  }
  assert.deepEqual(validateInstallerSigningEnvironment('windows-x86_64', '1.0.0', {
    WEAPP_DEVTOOLS_WINDOWS_SIGNTOOL: 'signtool.exe',
    WEAPP_DEVTOOLS_WINDOWS_SIGNING_CERTIFICATE_PATH: 'certificate.pfx',
    WEAPP_DEVTOOLS_WINDOWS_SIGNING_CERTIFICATE_PASSWORD: 'secret',
  }), { enabled: true })
})

test('Debian package layout includes launcher, menu entry, icon, licenses, and runtime metadata', async t => {
  const directory = await temporaryDirectory(t)
  const source = join(directory, 'DevTools Bundle')
  const packageRoot = join(directory, 'deb-root')
  const iconPath = join(directory, 'icon.png')
  await mkdir(join(source, 'bin'), { recursive: true })
  await writeFile(join(source, 'bin/weapp-devtools'), 'launcher')
  await writeFile(join(source, 'LICENSE'), 'license')
  await writeFile(join(source, 'README.md'), 'readme')
  await writeFile(iconPath, 'icon')

  await buildDebRoot(source, packageRoot, '0.1.0-preview.7.2', iconPath)

  assert.match(await readFile(join(packageRoot, 'DEBIAN/control'), 'utf8'), /Version: 0\.1\.0~preview\.7\.2/)
  assert.equal(await readFile(join(packageRoot, 'usr/bin/weapp-devtools'), 'utf8'), '#!/bin/sh\nset -eu\nexec /opt/weapp-container-devtools/bin/weapp-devtools "$@"\n')
  assert.match(await readFile(join(packageRoot, 'usr/share/applications/weapp-container-devtools.desktop'), 'utf8'), /Exec=weapp-devtools gui/)
  assert.equal(await readFile(join(packageRoot, 'usr/share/icons/hicolor/128x128/apps/weapp-container-devtools.png'), 'utf8'), 'icon')
  assert.equal(await readFile(join(packageRoot, 'usr/share/doc/weapp-container-devtools/copyright'), 'utf8'), 'license')
})

test('dependency licenses use shallow paths for Windows Installer harvesting', async t => {
  const directory = await temporaryDirectory(t)
  const installRoot = join(directory, 'DevTools Bundle')
  const packageRoot = join(installRoot, 'vendor/weapp-vite/node_modules/@scope/compiler/node_modules/parser/node_modules/types/node_modules/string-utils')
  await mkdir(packageRoot, { recursive: true })
  await writeFile(join(packageRoot, 'package.json'), JSON.stringify({ name: '@scope/string-utils', version: '1.2.3' }))
  await writeFile(join(packageRoot, 'LICENSE'), 'license text')

  await collectLicenses(installRoot)

  const licenseDirectory = join(installRoot, 'LICENSES/dependencies')
  const [packageDirectory] = await readdir(licenseDirectory)
  assert.match(packageDirectory, /^@scope\+string-utils-1\.2\.3-[a-f0-9]{8}$/)
  assert.equal(await readFile(join(licenseDirectory, packageDirectory, 'LICENSE'), 'utf8'), 'license text')
  assert.ok(join(licenseDirectory, packageDirectory, 'LICENSE').length < 180)
})

test('macOS DMG contains an Applications shortcut and a runnable app bundle', async t => {
  if (process.platform !== 'darwin') return t.skip('DMG validation requires macOS')
  const directory = await temporaryDirectory(t)
  const source = join(directory, 'DevTools Bundle')
  const output = join(directory, 'weapp-container-devtools.dmg')
  const iconPath = join(process.cwd(), 'assets/brand/png/weapp-container-avatar-128.png')
  const mountPoint = join(directory, 'mounted')
  await mkdir(join(source, 'bin'), { recursive: true })
  await mkdir(join(source, 'node/bin'), { recursive: true })
  await mkdir(join(source, 'scripts'), { recursive: true })
  await writeFile(join(source, 'bin/weapp-devtools-native'), 'native launcher')
  await chmod(join(source, 'bin/weapp-devtools-native'), 0o755)
  await writeFile(join(source, 'node/bin/node'), 'node')
  await writeFile(join(source, 'scripts/devtools-launcher.ts'), 'launcher')
  await writeFile(join(source, 'LICENSE'), 'license')
  await writeFile(join(source, 'README.md'), 'readme')
  await mkdir(mountPoint)

  const signingEnvironment = ['WEAPP_DEVTOOLS_MACOS_SIGNING_IDENTITY', 'WEAPP_DEVTOOLS_MACOS_NOTARY_KEY_PATH', 'WEAPP_DEVTOOLS_MACOS_NOTARY_KEY_ID', 'WEAPP_DEVTOOLS_MACOS_NOTARY_ISSUER']
  const previousSigningEnvironment = Object.fromEntries(signingEnvironment.map(name => [name, process.env[name]]))
  process.env.WEAPP_DEVTOOLS_MACOS_SIGNING_IDENTITY = '-'
  for (const name of signingEnvironment.slice(1)) delete process.env[name]
  try {
    await createDmg({ target: 'macos-arm64', source, output, version: '0.1.0-preview.7.2', iconPath })
  } finally {
    for (const name of signingEnvironment) {
      if (previousSigningEnvironment[name] === undefined) delete process.env[name]
      else process.env[name] = previousSigningEnvironment[name]
    }
  }
  execFileSync('hdiutil', ['attach', '-nobrowse', '-readonly', '-mountpoint', mountPoint, output], { stdio: 'ignore' })
  try {
    const app = join(mountPoint, 'Weapp Container DevTools.app')
    assert.equal(await readFile(join(app, 'Contents/Info.plist'), 'utf8').then(value => /CFBundleIdentifier/.test(value)), true)
    const appExecutable = await readFile(join(app, 'Contents/MacOS/WeappContainerDevTools'), 'utf8')
    assert.equal(appExecutable.startsWith('#!/bin/sh'), true)
    assert.match(appExecutable, /exec "\$RESOURCES\/bin\/weapp-devtools-native"/)
    assert.equal(await readFile(join(app, 'Contents/Resources/bin/weapp-devtools-native'), 'utf8'), 'native launcher')
    assert.equal((await lstat(join(app, 'Contents/Resources/bin/weapp-devtools-native'))).mode & 0o111, 0o111)
    assert.equal(await readFile(join(app, 'Contents/Resources/scripts/devtools-launcher.ts'), 'utf8'), 'launcher')
    assert.equal((await lstat(join(mountPoint, 'Applications'))).isSymbolicLink(), true)
    execFileSync('codesign', ['--verify', '--deep', '--strict', app], { stdio: 'ignore' })
  } finally {
    execFileSync('hdiutil', ['detach', mountPoint], { stdio: 'ignore' })
  }
})

test('package refuses unknown targets before touching the output directory', async t => {
  const directory = await temporaryDirectory(t)
  const output = join(directory, 'must-not-exist')
  await assert.rejects(packageDevtools({ target: 'freebsd-x86_64', output }), /Unsupported target/)
})

test('release downloads retry rate limits and fail immediately on missing files', async t => {
  let attempts = 0
  const server = createServer((request, response) => {
    if (request.url === '/missing') {
      response.writeHead(404)
      response.end('missing')
      return
    }
    attempts += 1
    if (attempts < 3) {
      response.writeHead(429, { 'retry-after': '0' })
      response.end('slow down')
      return
    }
    response.writeHead(200)
    response.end('font-license')
  })
  await new Promise(resolveListen => server.listen(0, '127.0.0.1', resolveListen))
  t.after(() => new Promise(resolveClose => server.close(resolveClose)))
  const origin = `http://127.0.0.1:${server.address().port}`
  assert.equal((await fetchBytes(`${origin}/ofl`)).toString(), 'font-license')
  assert.equal(attempts, 3)
  await assert.rejects(fetchBytes(`${origin}/missing`), /Download failed 404/)
  assert.equal(attempts, 3)
})
