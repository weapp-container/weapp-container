#!/usr/bin/env node
import { randomBytes, timingSafeEqual } from 'node:crypto'
import { spawn, execFile } from 'node:child_process'
import { createServer } from 'node:http'
import { access, readFile } from 'node:fs/promises'
import { constants } from 'node:fs'
import { homedir } from 'node:os'
import { delimiter, dirname, join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { promisify } from 'node:util'
import { compatibilityMetadata, inspectProject } from './devtools-compatibility.ts'
import { checkForUpdate } from './lib/devtools-update.ts'
import {
  defaultLauncherStatePath,
  loadLauncherState,
  rememberProject,
  saveLauncherState,
} from './lib/devtools-launcher-state.ts'

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..')
const runFile = promisify(execFile)
const limitLogLines = 120
const SURFACES = new Set(['web', 'desktop', 'both'])

export function normalizeLaunchRoute(value) {
  if (value === undefined || value === null || value === '') return null
  if (typeof value !== 'string') throw new Error('初始页面必须是 app.json 中的页面路径')
  const route = value.trim().replace(/^\//, '').split('?')[0]
  if (!route || !/^[A-Za-z0-9_./-]+$/.test(route) || route.includes('..')) {
    throw new Error('初始页面必须是 app.json 中的页面路径')
  }
  return route
}

export function normalizeLaunchQuery(value) {
  if (value === undefined || value === null || value === '') return ''
  if (typeof value !== 'string') throw new Error('页面参数必须是 key=value 查询字符串')
  const query = value.trim().replace(/^\?/, '')
  if (!query) return ''
  if (query.length > 1024 || !/^[A-Za-z0-9._~%+\-=&]+$/.test(query)) {
    throw new Error('页面参数必须是 key=value 查询字符串')
  }
  return query
}

export function launchRouteArgument(route, query) {
  const path = normalizeLaunchRoute(route)
  const launchQuery = normalizeLaunchQuery(query)
  if (!path) return launchQuery ? `?${launchQuery}` : null
  return launchQuery ? `${path}?${launchQuery}` : path
}

export function normalizeLaunchViewport(value) {
  if (value === undefined || value === null || value === '') return '375x667'
  if (typeof value !== 'string' || !/^\d{3,4}x\d{3,4}$/.test(value.trim())) {
    throw new Error('视口必须是 WIDTHxHEIGHT，例如 375x667')
  }
  const [width, height] = value.trim().split('x').map(Number)
  if (width < 200 || width > 4096 || height < 200 || height > 4096) {
    throw new Error('视口宽高必须在 200 到 4096 之间')
  }
  return `${width}x${height}`
}

const NAVIGATE_ACTIONS = new Set(['reLaunch', 'navigateTo', 'redirectTo', 'switchTab', 'navigateBack'])

export function normalizeNavigateAction(value) {
  if (value === undefined || value === null || value === '') return 'reLaunch'
  if (typeof value !== 'string' || !NAVIGATE_ACTIONS.has(value)) {
    throw new Error('打开页面只支持 reLaunch、navigateTo、redirectTo、switchTab 或 navigateBack')
  }
  return value
}

const STORAGE_ACTIONS = new Set(['set', 'remove', 'clear'])

export function normalizeStorageAction(value) {
  if (typeof value !== 'string' || !STORAGE_ACTIONS.has(value)) {
    throw new Error('本地存储只支持写入、删除或清空')
  }
  return value
}

export function normalizeStorageKey(value) {
  if (typeof value !== 'string') throw new Error('存储键不能为空')
  const key = value.trim()
  if (!key || key.length > 1024) throw new Error('存储键不能为空')
  return key
}

export function parseStorageValue(value) {
  if (value === undefined) throw new Error('写入存储需要提供值')
  if (typeof value !== 'string') return value
  const text = value.trim()
  if (!text) return ''
  try {
    return JSON.parse(text)
  } catch {
    return value
  }
}

const PAGE_DATA_ACTIONS = new Set(['set', 'delete'])

export function normalizePageDataAction(value) {
  if (typeof value !== 'string' || !PAGE_DATA_ACTIONS.has(value)) {
    throw new Error('页面数据只支持写入或删除')
  }
  return value
}

export function normalizePageDataPath(value) {
  if (typeof value !== 'string') throw new Error('页面数据路径不能为空')
  const path = value.trim()
  if (!path || path.length > 256 || path.startsWith('.') || path.endsWith('.') || path.includes('..')) {
    throw new Error('页面数据路径无效')
  }
  if (!/^[A-Za-z_$][\w$]*(?:\.[A-Za-z_$][\w$]*|\[\d+\])*$/.test(path) && !/^[A-Za-z_$][\w$]*\[\d+\](?:\.[A-Za-z_$][\w$]*|\[\d+\])*$/.test(path)) {
    throw new Error('页面数据路径无效')
  }
  return path
}

export function readPageDataPath(data, path) {
  const tokens = path.match(/[A-Za-z_$][\w$]*|\[\d+\]/g) ?? []
  let current = data
  for (const token of tokens) {
    if (current == null || typeof current !== 'object') return undefined
    const key = token.startsWith('[') ? Number(token.slice(1, -1)) : token
    if (!Object.hasOwn(current, key)) return undefined
    current = current[key]
  }
  return current
}

async function readPreviewJson(previewUrl, path, init = {}) {
  const preview = await fetch(new URL(path, previewUrl), {
    cache: 'no-store',
    signal: AbortSignal.timeout(2000),
    ...init,
  })
  const value = await preview.json().catch(() => ({}))
  if (!preview.ok) {
    const message = value.error?.message || value.error || `HTTP ${preview.status}`
    throw new Error(`预览请求失败：${message}`)
  }
  return value
}

async function waitForPreview(previewUrl, predicate, timeoutMs = 4000, timeoutLabel = '等待页面切换超时') {
  const deadline = Date.now() + timeoutMs
  let last
  while (Date.now() < deadline) {
    last = await readPreviewJson(previewUrl, '/api/state')
    if (predicate(last)) return last
    await new Promise(resolveWait => setTimeout(resolveWait, 50))
  }
  throw new Error(`${timeoutLabel}：${last?.route ?? '未知路由'}`)
}

async function callPreviewBridge(previewUrl, sessionId, op, payload, requestId) {
  return readPreviewJson(previewUrl, '/api/bridge', {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({
      protocolVersion: '1.0',
      sessionId,
      requestId,
      kind: 'request',
      op,
      payload,
    }),
  })
}

async function callPreviewApi(previewUrl, sessionId, payload, requestId) {
  return callPreviewBridge(previewUrl, sessionId, 'api.call', payload, requestId)
}

function storageHasKey(storage, key) {
  return Boolean(storage?.values && Object.hasOwn(storage.values, key))
    || (Array.isArray(storage?.undefinedKeys) && storage.undefinedKeys.includes(key))
}

export function simulatorArguments(project, surface, { software = false, outDir, route, query, viewport } = {}) {
  if (!SURFACES.has(surface)) throw new Error('请选择 Web Player、Desktop Player 或同时运行')
  const launchRoute = launchRouteArgument(route, query ?? (typeof route === 'string' && route.includes('?') ? route.slice(route.indexOf('?') + 1) : ''))
  if (launchRoute?.startsWith('?')) throw new Error('页面参数需要同时选择初始页面')
  const launchViewport = normalizeLaunchViewport(viewport)
  return [
    'dev', '--project', project, '--surface', surface, '--port', '0',
    ...(launchRoute ? ['--route', launchRoute] : []),
    ...(launchViewport !== '375x667' ? ['--viewport', launchViewport] : []),
    ...(software ? ['--software'] : []),
    ...(outDir ? ['--out-dir', outDir] : []),
  ]
}

async function chooseProjectDirectory(platform = process.platform) {
  if (platform === 'darwin') {
    const { stdout } = await runFile('osascript', ['-e', 'POSIX path of (choose folder with prompt "选择小程序项目目录")'])
    return stdout.trim()
  }
  if (platform === 'win32') {
    const command = 'Add-Type -AssemblyName System.Windows.Forms; $d = New-Object System.Windows.Forms.FolderBrowserDialog; if ($d.ShowDialog() -eq [System.Windows.Forms.DialogResult]::OK) { [Console]::Write($d.SelectedPath) }'
    const { stdout } = await runFile('powershell.exe', ['-NoProfile', '-STA', '-Command', command], { windowsHide: true })
    return stdout.trim()
  }
  const { stdout } = await runFile('zenity', ['--file-selection', '--directory', '--title=选择小程序项目目录'])
  return stdout.trim()
}

export async function validateProject(value, options = {}) {
  return (await inspectProject(value, options)).project
}

function sendJson(response, status, value) {
  const body = Buffer.from(JSON.stringify(value))
  response.writeHead(status, {
    'content-type': 'application/json; charset=utf-8',
    'content-length': body.length,
    'cache-control': 'no-store',
    'x-content-type-options': 'nosniff',
  })
  response.end(body)
}

async function readJson(request, limit = 16 * 1024) {
  let size = 0
  const chunks = []
  for await (const chunk of request) {
    size += chunk.length
    if (size > limit) throw new Error('请求内容超出限制')
    chunks.push(chunk)
  }
  return JSON.parse(Buffer.concat(chunks).toString('utf8'))
}

function nativePickerError(error) {
  return error.code === 1 || error.code === 255 || /User canceled|(-128)/i.test(error.message)
}

function childRunning(child) {
  return Boolean(child && child.exitCode === null && child.signalCode === null)
}

async function resolvePnpm(installRoot) {
  const packaged = join(installRoot, 'bin', process.platform === 'win32' ? 'pnpm.cmd' : 'pnpm')
  try {
    await access(packaged, process.platform === 'win32' ? constants.R_OK : constants.X_OK)
    return packaged
  } catch {
    return process.platform === 'win32' ? 'pnpm.cmd' : 'pnpm'
  }
}

function launcherEnvironment(installRoot) {
  const nodeBin = process.platform === 'win32' ? join(installRoot, 'node') : join(installRoot, 'node', 'bin')
  return {
    ...process.env,
    PATH: `${join(installRoot, 'bin')}${delimiter}${nodeBin}${delimiter}${process.env.PATH ?? ''}`,
    COREPACK_ENABLE_AUTO_PIN: '0',
    COREPACK_HOME: join(process.env.LOCALAPPDATA || join(homedir(), '.cache'), 'weapp-devtools', 'corepack'),
  }
}

function attachLogs(child, addLog) {
  for (const stream of [child.stdout, child.stderr]) {
    if (!stream) continue
    let buffered = ''
    stream.setEncoding('utf8')
    stream.on('data', data => {
      buffered += data
      const lines = buffered.split(/\r?\n/)
      buffered = lines.pop() ?? ''
      for (const line of lines) if (line) addLog(line)
      if (buffered.length > 2048) {
        addLog(buffered)
        buffered = ''
      }
    })
    stream.on('end', () => { if (buffered) addLog(buffered) })
  }
}

export async function createLauncher({
  installRoot = root,
  openBrowser = url => {
    const command = process.platform === 'darwin' ? 'open' : process.platform === 'win32' ? 'cmd' : 'xdg-open'
    const args = process.platform === 'win32' ? ['/c', 'start', '', url] : [url]
    const child = spawn(command, args, { detached: true, stdio: 'ignore', windowsHide: true })
    child.once('error', () => {})
    child.unref()
  },
  chooseProject = chooseProjectDirectory,
  spawnProcess = spawn,
  software = false,
  outputRoot,
  statePath = defaultLauncherStatePath(),
} = {}) {
  let metadata = compatibilityMetadata()
  try {
    const packagedMetadata = JSON.parse(await readFile(join(installRoot, 'weapp-devtools.json'), 'utf8'))
    if (!packagedMetadata || packagedMetadata.schemaVersion !== 1
      || packagedMetadata.name !== 'weapp-container-devtools'
      || typeof packagedMetadata.version !== 'string'
      || typeof packagedMetadata.target !== 'string'
      || typeof packagedMetadata.weappViteCommit !== 'string') {
      throw new Error('DevTools 安装元数据无效，请重新安装发行包')
    }
    metadata = { ...metadata, ...packagedMetadata }
  } catch (error) {
    if (error.code !== 'ENOENT') throw error
  }
  const token = randomBytes(32).toString('hex')
  const logs = []
  let child
  let childKind
  let surface
  let project
  let previewUrl
  let exitCode
  let closePromise
  let stopping = false
  let preflight
  let launcherState = await loadLauncherState(statePath)
  let route = launcherState.lastRoute
  let query = launcherState.lastQuery || ''
  let viewport = launcherState.lastViewport || '375x667'
  const persist = async (nextProject, nextSurface, extras = {}) => {
    launcherState = await saveLauncherState(rememberProject(launcherState, nextProject, nextSurface, extras), statePath)
  }
  const addLog = line => {
    const value = String(line).slice(0, 2048)
    logs.push(value)
    if (logs.length > limitLogLines) logs.splice(0, logs.length - limitLogLines)
    const match = value.match(/weapp-simulator: web surface (http:\/\/127\.0\.0\.1:\d+)/)
    if (match) previewUrl = match[1]
  }
  const currentStatus = () => {
    const running = childKind === 'player' && childRunning(child)
    const installing = childKind === 'install' && childRunning(child)
    return {
      running: Boolean(running),
      installing: Boolean(installing),
      stopping,
      project: project ?? launcherState.lastProject,
      surface: surface ?? launcherState.lastSurface,
      previewUrl: childKind === 'player' && childRunning(child) ? previewUrl : undefined,
      exitCode,
      logs: [...logs],
      preflight,
      metadata,
      route: route ?? launcherState.lastRoute,
      query: query || launcherState.lastQuery || '',
      viewport: viewport || launcherState.lastViewport || '375x667',
      recentProjects: [...launcherState.recentProjects],
      lastProject: launcherState.lastProject,
      lastSurface: launcherState.lastSurface,
      lastRoute: launcherState.lastRoute,
      lastQuery: launcherState.lastQuery || '',
      lastViewport: launcherState.lastViewport,
    }
  }
  const occupy = (nextChild, kind) => {
    child = nextChild
    childKind = kind
    nextChild.once('error', error => addLog(`${kind === 'install' ? '安装' : '启动'}失败：${error.message}`))
    nextChild.once('exit', (code, signal) => {
      exitCode = code ?? signal
      stopping = false
      if (child === nextChild) {
        child = undefined
        childKind = undefined
      }
    })
  }
  const startPlayer = async input => {
    if (childRunning(child)) {
      const error = new Error(childKind === 'install' ? '正在安装项目依赖' : 'Player 已在运行')
      error.status = 409
      throw error
    }
    preflight = await inspectProject(input.project, { metadata, requireDependencies: true })
    project = preflight.project
    surface = SURFACES.has(input.surface) ? input.surface : (launcherState.lastSurface || 'desktop')
    route = preflight.compileType === 'game' ? null : normalizeLaunchRoute(input.route)
    query = preflight.compileType === 'game' ? '' : normalizeLaunchQuery(input.query)
    if (query && !route) route = preflight.pages[0] || null
    if (route && !preflight.pages.includes(route)) throw new Error(`初始页面不在 app.json 中：${route}`)
    viewport = normalizeLaunchViewport(input.viewport ?? launcherState.lastViewport)
    const args = simulatorArguments(project, surface, { software, outDir: outputRoot, route, query, viewport })
    previewUrl = undefined
    exitCode = undefined
    stopping = false
    const executable = join(installRoot, 'bin', process.platform === 'win32' ? 'weapp-simulator.exe' : 'weapp-simulator')
    await access(executable, constants.X_OK).catch(async error => {
      if (process.platform !== 'win32') throw error
      await access(executable, constants.R_OK)
    })
    const nextChild = spawnProcess(executable, args, {
      cwd: project,
      env: launcherEnvironment(installRoot),
      stdio: ['ignore', 'pipe', 'pipe'],
      windowsHide: surface === 'web',
    })
    attachLogs(nextChild, addLog)
    occupy(nextChild, 'player')
    await persist(project, surface, { route, query, viewport })
    return { running: true, project, surface, route, query, viewport }
  }
  const server = createServer(async (request, response) => {
    try {
      const address = server.address()
      const expectedHost = `127.0.0.1:${address.port}`
      if (request.headers.host !== expectedHost) return sendJson(response, 403, { error: 'Host rejected' })
      const url = new URL(request.url ?? '/', `http://${expectedHost}`)
      if (url.pathname === '/' && request.method === 'GET') {
        const html = await readFile(join(installRoot, 'scripts/devtools-launcher.html'))
        response.writeHead(200, {
          'content-type': 'text/html; charset=utf-8',
          'content-length': html.length,
          'cache-control': 'no-store',
          'content-security-policy': "default-src 'self'; style-src 'self' 'unsafe-inline'; script-src 'self' 'unsafe-inline'; connect-src 'self'; frame-src http://127.0.0.1:*; base-uri 'none'; frame-ancestors 'none'",
          'x-content-type-options': 'nosniff',
          'referrer-policy': 'no-referrer',
        })
        return response.end(html)
      }
      const supplied = Buffer.from(String(request.headers.authorization ?? '').replace(/^Bearer /, ''))
      const expected = Buffer.from(token)
      if (supplied.length !== expected.length || !timingSafeEqual(supplied, expected)) {
        return sendJson(response, 403, { error: 'Session expired' })
      }
      const origin = request.headers.origin
      if (origin && origin !== `http://${expectedHost}`) return sendJson(response, 403, { error: 'Origin rejected' })
      if (url.pathname === '/api/status' && request.method === 'GET') {
        return sendJson(response, 200, currentStatus())
      }
      if (url.pathname === '/api/preview/state' && request.method === 'GET') {
        if (!previewUrl) return sendJson(response, 200, { available: false })
        try {
          const preview = await fetch(new URL('/api/state', previewUrl), {
            cache: 'no-store',
            signal: AbortSignal.timeout(2000),
          })
          if (!preview.ok) return sendJson(response, 200, { available: false, error: `预览状态请求失败：HTTP ${preview.status}` })
          const state = await preview.json()
          return sendJson(response, 200, {
            available: true,
            route: state.route ?? null,
            lifecycleState: state.lifecycleState ?? null,
            status: state.status ?? null,
            engine: state.engine ?? null,
            revision: state.revision ?? null,
            gameSurface: state.gameSurface === true,
            diagnostics: Array.isArray(state.diagnosticHistory?.records)
              ? state.diagnosticHistory.records.slice(-20)
              : Array.isArray(state.diagnostics) ? state.diagnostics.slice(-20) : [],
            console: Array.isArray(state.console) ? state.console.slice(-40) : [],
            pageData: state.pageData ?? null,
            storage: state.storage ?? null,
            pageStack: Array.isArray(state.pageStack) ? state.pageStack : [],
            pageChrome: state.pageChrome ?? null,
            network: Array.isArray(state.network) ? state.network.slice(-40) : [],
            mediaPicker: state.mediaPicker ?? null,
            scanCode: state.scanCode ?? null,
            location: state.location ?? null,
            chooseLocation: state.chooseLocation ?? null,
            openedLocation: state.openedLocation ?? null,
            locationUpdates: state.locationUpdates === true,
            clipboard: state.clipboard ?? null,
            networkStatus: state.networkStatus ?? null,
            device: state.device ?? null,
            permissions: state.permissions ?? null,
            sessionId: state.sessionId ?? null,
          })
        } catch (error) {
          return sendJson(response, 200, { available: false, error: error.message })
        }
      }
      if (url.pathname === '/api/browse' && request.method === 'POST') {
        try {
          const selected = await chooseProject()
          return sendJson(response, 200, { project: selected || null })
        } catch (error) {
          if (nativePickerError(error)) return sendJson(response, 200, { project: null })
          return sendJson(response, 500, { error: `目录选择器启动失败：${error.message}` })
        }
      }
      if (url.pathname === '/api/preflight' && request.method === 'POST') {
        const input = await readJson(request)
        preflight = await inspectProject(input.project, { metadata })
        await persist(preflight.project, surface ?? launcherState.lastSurface, {
          route: route ?? launcherState.lastRoute,
          query: query || launcherState.lastQuery || '',
          viewport: viewport || launcherState.lastViewport,
        })
        return sendJson(response, 200, preflight)
      }
      if (url.pathname === '/api/update/check' && request.method === 'GET') {
        try {
          return sendJson(response, 200, await checkForUpdate({ metadata }))
        } catch (error) {
          return sendJson(response, 200, { status: 'unavailable', error: error.message })
        }
      }
      if (url.pathname === '/api/start' && request.method === 'POST') {
        try {
          return sendJson(response, 202, await startPlayer(await readJson(request)))
        } catch (error) {
          return sendJson(response, error.status === 409 ? 409 : 400, { error: error.message })
        }
      }
      if (url.pathname === '/api/restart' && request.method === 'POST') {
        const input = await readJson(request)
        if (childRunning(child)) {
          stopping = true
          await stopChild(child)
        }
        try {
          return sendJson(response, 202, await startPlayer({
            project: input.project || project || launcherState.lastProject,
            surface: input.surface || surface || launcherState.lastSurface,
            route: input.route ?? route ?? launcherState.lastRoute,
            query: input.query ?? query ?? launcherState.lastQuery,
            viewport: input.viewport ?? viewport ?? launcherState.lastViewport,
          }))
        } catch (error) {
          return sendJson(response, error.status === 409 ? 409 : 400, { error: error.message })
        }
      }
      if (url.pathname === '/api/install' && request.method === 'POST') {
        if (childRunning(child)) {
          return sendJson(response, 409, { error: childKind === 'install' ? '正在安装项目依赖' : '请先停止 Player 再安装依赖' })
        }
        const input = await readJson(request)
        preflight = await inspectProject(input.project, { metadata })
        if (!preflight.packagePath) throw new Error('项目没有 package.json，无法安装依赖')
        project = preflight.project
        exitCode = undefined
        stopping = false
        addLog(`开始安装依赖：${project}`)
        const nextChild = spawnProcess(await resolvePnpm(installRoot), ['install'], {
          cwd: project,
          env: launcherEnvironment(installRoot),
          stdio: ['ignore', 'pipe', 'pipe'],
          windowsHide: true,
        })
        attachLogs(nextChild, addLog)
        occupy(nextChild, 'install')
        await persist(project, surface ?? launcherState.lastSurface)
        return sendJson(response, 202, { installing: true, project })
      }
      if (url.pathname === '/api/stop' && request.method === 'POST') {
        if (!childRunning(child)) return sendJson(response, 200, { running: false, installing: false })
        stopping = true
        const owned = child
        await stopChild(owned)
        return sendJson(response, 200, { running: false, installing: false })
      }
      if (url.pathname === '/api/logs/clear' && request.method === 'POST') {
        logs.splice(0, logs.length)
        return sendJson(response, 200, { logs: [] })
      }
      if (url.pathname === '/api/preview/navigate' && request.method === 'POST') {
        if (!previewUrl || childKind !== 'player' || !childRunning(child)) {
          return sendJson(response, 409, { error: '运行时打开页面需要正在运行的 Player' })
        }
        const input = await readJson(request)
        if (preflight?.compileType === 'game') throw new Error('小游戏没有页面路由')
        const action = normalizeNavigateAction(input.action)
        const pages = preflight?.pages ?? []
        const tabBarPages = preflight?.tabBarPages ?? []
        const target = action === 'navigateBack'
          ? null
          : (normalizeLaunchRoute(input.route) || pages[0] || null)
        const targetQuery = action === 'navigateBack' || action === 'switchTab' ? '' : normalizeLaunchQuery(input.query)
        const targetUrl = target && targetQuery ? `${target}?${targetQuery}` : target
        if (action !== 'navigateBack') {
          if (!target) throw new Error('请选择要打开的页面')
          if (pages.length && !pages.includes(target)) throw new Error(`页面不在 app.json 中：${target}`)
          if (action === 'switchTab' && !tabBarPages.includes(target)) {
            throw new Error(`切换 Tab 需要 tabBar 页面：${target}`)
          }
          if ((action === 'navigateTo' || action === 'redirectTo') && tabBarPages.includes(target)) {
            throw new Error(`${action === 'navigateTo' ? '压入页面' : '重定向'}不能打开 tabBar 页面，请使用切换 Tab：${target}`)
          }
        }
        const before = await readPreviewJson(previewUrl, '/api/state')
        if (typeof before.sessionId !== 'string' || !before.sessionId) {
          throw new Error('预览会话尚未就绪')
        }
        if (action === 'navigateBack' && (!Array.isArray(before.pageStack) || before.pageStack.length <= 1)) {
          throw new Error('当前已在页面栈底部，无法返回')
        }
        const payload = action === 'navigateBack'
          ? { name: 'wx.navigateBack', delta: 1 }
          : { name: `wx.${action}`, url: targetUrl }
        await callPreviewApi(previewUrl, before.sessionId, payload, `devtools-nav-${Date.now()}`)
        const after = await waitForPreview(previewUrl, state => {
          if (action === 'navigateBack') {
            const beforeDepth = Array.isArray(before.pageStack) ? before.pageStack.length : 0
            const afterDepth = Array.isArray(state.pageStack) ? state.pageStack.length : 0
            return afterDepth < beforeDepth || (state.route && state.route !== before.route)
          }
          return state.route === target || state.pageData?.path === target
        })
        if (action !== 'navigateBack' && target) {
          route = target
          query = targetQuery
          if (project) await persist(project, surface ?? launcherState.lastSurface, { route, query, viewport })
        }
        const actionLabel = action === 'navigateBack'
          ? '返回上一页'
          : action === 'switchTab'
            ? `切换到 Tab ${target}`
            : action === 'redirectTo'
              ? `重定向到 ${target}`
              : `打开页面 ${target}`
        addLog(`已${actionLabel}：${after.route ?? target ?? ''}`)
        return sendJson(response, 200, {
          route: after.route ?? null,
          pageStack: Array.isArray(after.pageStack) ? after.pageStack : [],
          pageData: after.pageData ?? null,
        })
      }
      if (url.pathname === '/api/preview/storage' && request.method === 'POST') {
        if (!previewUrl || childKind !== 'player' || !childRunning(child)) {
          return sendJson(response, 409, { error: '修改本地存储需要正在运行的 Player' })
        }
        const input = await readJson(request)
        const action = normalizeStorageAction(input.action)
        const key = action === 'clear' ? null : normalizeStorageKey(input.key)
        const value = action === 'set' ? parseStorageValue(input.value) : undefined
        const before = await readPreviewJson(previewUrl, '/api/state')
        if (typeof before.sessionId !== 'string' || !before.sessionId) {
          throw new Error('预览会话尚未就绪')
        }
        const payload = action === 'clear'
          ? { name: 'wx.clearStorage' }
          : action === 'remove'
            ? { name: 'wx.removeStorage', key }
            : { name: 'wx.setStorage', key, data: value }
        await callPreviewApi(previewUrl, before.sessionId, payload, `devtools-storage-${Date.now()}`)
        const after = await waitForPreview(previewUrl, state => {
          const storage = state.storage
          if (action === 'clear') {
            return storage && Object.keys(storage.values ?? {}).length === 0 && (storage.undefinedKeys ?? []).length === 0
          }
          if (action === 'remove') return !storageHasKey(storage, key)
          return storageHasKey(storage, key) && JSON.stringify(storage.values?.[key]) === JSON.stringify(value)
        }, 4000, '等待本地存储更新超时')
        const actionLabel = action === 'clear' ? '清空本地存储' : action === 'remove' ? `删除存储 ${key}` : `写入存储 ${key}`
        addLog(`已${actionLabel}`)
        return sendJson(response, 200, { storage: after.storage ?? null })
      }
      if (url.pathname === '/api/preview/page-data' && request.method === 'POST') {
        if (!previewUrl || childKind !== 'player' || !childRunning(child)) {
          return sendJson(response, 409, { error: '修改页面数据需要正在运行的 Player' })
        }
        if (preflight?.compileType === 'game') throw new Error('小游戏没有页面数据')
        const input = await readJson(request)
        const action = normalizePageDataAction(input.action)
        const path = normalizePageDataPath(input.path)
        const value = action === 'set' ? parseStorageValue(input.value) : undefined
        const before = await readPreviewJson(previewUrl, '/api/state')
        if (typeof before.sessionId !== 'string' || !before.sessionId) {
          throw new Error('预览会话尚未就绪')
        }
        const pageId = Number(before.pageData?.id)
        if (!Number.isSafeInteger(pageId) || pageId <= 0) throw new Error('当前页面尚未就绪')
        await callPreviewBridge(previewUrl, before.sessionId, 'data.patch.batch', {
          pageId,
          patches: [action === 'delete' ? { path, op: 'delete' } : { path, op: 'set', value }],
        }, `devtools-page-data-${Date.now()}`)
        const after = await waitForPreview(previewUrl, state => {
          const current = readPageDataPath(state.pageData?.data, path)
          if (action === 'delete') return current === undefined
          return JSON.stringify(current) === JSON.stringify(value)
        }, 4000, '等待页面数据更新超时')
        addLog(action === 'delete' ? `已删除页面数据 ${path}` : `已写入页面数据 ${path}`)
        return sendJson(response, 200, { pageData: after.pageData ?? null })
      }
      if (url.pathname === '/api/preview/media' && request.method === 'POST') {
        if (!previewUrl || childKind !== 'player' || !childRunning(child)) {
          return sendJson(response, 409, { error: '选择媒体需要正在运行的 Player' })
        }
        const input = await readJson(request, 4 * 1024 * 1024)
        const preview = await fetch(new URL('/api/media', previewUrl), {
          method: 'POST',
          headers: { 'content-type': 'application/json' },
          body: JSON.stringify(input),
          signal: AbortSignal.timeout(4000),
        })
        const text = await preview.text()
        if (!preview.ok) throw new Error(text || `媒体请求失败：HTTP ${preview.status}`)
        addLog(input.cancel ? '已取消媒体选择' : '已提交所选媒体')
        return sendJson(response, 200, { ok: true })
      }
      if (url.pathname === '/api/preview/location' && request.method === 'POST') {
        if (!previewUrl || childKind !== 'player' || !childRunning(child)) {
          return sendJson(response, 409, { error: '设置位置需要正在运行的 Player' })
        }
        const input = await readJson(request)
        const preview = await fetch(new URL('/api/location', previewUrl), {
          method: 'POST',
          headers: { 'content-type': 'application/json' },
          body: JSON.stringify(input),
          signal: AbortSignal.timeout(4000),
        })
        const text = await preview.text()
        if (!preview.ok) throw new Error(text || `位置请求失败：HTTP ${preview.status}`)
        addLog('已设置模拟位置')
        return sendJson(response, 200, { ok: true })
      }
      if (url.pathname === '/api/preview/network-status' && request.method === 'POST') {
        if (!previewUrl || childKind !== 'player' || !childRunning(child)) {
          return sendJson(response, 409, { error: '设置网络状态需要正在运行的 Player' })
        }
        const input = await readJson(request)
        const preview = await fetch(new URL('/api/network-status', previewUrl), {
          method: 'POST',
          headers: { 'content-type': 'application/json' },
          body: JSON.stringify(input),
          signal: AbortSignal.timeout(4000),
        })
        const text = await preview.text()
        if (!preview.ok) {
          let message = text
          try {
            const parsed = JSON.parse(text)
            if (parsed && typeof parsed.error === 'string' && parsed.error) message = parsed.error
          } catch {}
          throw new Error(message || `网络状态请求失败：HTTP ${preview.status}`)
        }
        addLog('已设置网络状态')
        return sendJson(response, 200, { ok: true })
      }
      if (url.pathname === '/api/preview/device' && request.method === 'POST') {
        if (!previewUrl || childKind !== 'player' || !childRunning(child)) {
          return sendJson(response, 409, { error: '设置设备状态需要正在运行的 Player' })
        }
        const input = await readJson(request)
        const preview = await fetch(new URL('/api/device', previewUrl), {
          method: 'POST',
          headers: { 'content-type': 'application/json' },
          body: JSON.stringify(input),
          signal: AbortSignal.timeout(4000),
        })
        const text = await preview.text()
        if (!preview.ok) {
          let message = text
          try {
            const parsed = JSON.parse(text)
            if (parsed && typeof parsed.error === 'string' && parsed.error) message = parsed.error
          } catch {}
          throw new Error(message || `设备状态请求失败：HTTP ${preview.status}`)
        }
        addLog('已设置设备状态')
        return sendJson(response, 200, { ok: true })
      }
      if (url.pathname === '/api/preview/permission' && request.method === 'POST') {
        if (!previewUrl || childKind !== 'player' || !childRunning(child)) {
          return sendJson(response, 409, { error: '设置权限需要正在运行的 Player' })
        }
        const input = await readJson(request)
        const preview = await fetch(new URL('/api/permission', previewUrl), {
          method: 'POST',
          headers: { 'content-type': 'application/json' },
          body: JSON.stringify(input),
          signal: AbortSignal.timeout(4000),
        })
        const text = await preview.text()
        if (!preview.ok) {
          let message = text
          try {
            const parsed = JSON.parse(text)
            if (parsed && typeof parsed.error === 'string' && parsed.error) message = parsed.error
          } catch {}
          throw new Error(message || `权限请求失败：HTTP ${preview.status}`)
        }
        addLog('已设置权限')
        return sendJson(response, 200, { ok: true })
      }
      if (url.pathname === '/api/preview/clipboard' && request.method === 'POST') {
        if (!previewUrl || childKind !== 'player' || !childRunning(child)) {
          return sendJson(response, 409, { error: '写入剪贴板需要正在运行的 Player' })
        }
        const input = await readJson(request)
        const preview = await fetch(new URL('/api/clipboard', previewUrl), {
          method: 'POST',
          headers: { 'content-type': 'application/json' },
          body: JSON.stringify(input),
          signal: AbortSignal.timeout(4000),
        })
        const text = await preview.text()
        if (!preview.ok) {
          let message = text
          try {
            const parsed = JSON.parse(text)
            if (parsed && typeof parsed.error === 'string' && parsed.error) message = parsed.error
          } catch {}
          throw new Error(message || `剪贴板请求失败：HTTP ${preview.status}`)
        }
        addLog('已写入剪贴板')
        return sendJson(response, 200, { ok: true })
      }
      if (url.pathname === '/api/preview/choose-location' && request.method === 'POST') {
        if (!previewUrl || childKind !== 'player' || !childRunning(child)) {
          return sendJson(response, 409, { error: '选择位置需要正在运行的 Player' })
        }
        const input = await readJson(request)
        const preview = await fetch(new URL('/api/choose-location', previewUrl), {
          method: 'POST',
          headers: { 'content-type': 'application/json' },
          body: JSON.stringify(input),
          signal: AbortSignal.timeout(4000),
        })
        const text = await preview.text()
        if (!preview.ok) {
          let message = text
          try {
            const parsed = JSON.parse(text)
            if (parsed && typeof parsed.error === 'string' && parsed.error) message = parsed.error
          } catch {}
          throw new Error(message || `位置选择失败：HTTP ${preview.status}`)
        }
        addLog(input.cancel ? '已取消位置选择' : '已提交所选位置')
        return sendJson(response, 200, { ok: true })
      }
      if (url.pathname === '/api/preview/scan' && request.method === 'POST') {
        if (!previewUrl || childKind !== 'player' || !childRunning(child)) {
          return sendJson(response, 409, { error: '扫码需要正在运行的 Player' })
        }
        const input = await readJson(request)
        const preview = await fetch(new URL('/api/scan', previewUrl), {
          method: 'POST',
          headers: { 'content-type': 'application/json' },
          body: JSON.stringify(input),
          signal: AbortSignal.timeout(4000),
        })
        const text = await preview.text()
        if (!preview.ok) throw new Error(text || `扫码请求失败：HTTP ${preview.status}`)
        addLog(input.cancel ? '已取消扫码' : '已提交扫码结果')
        return sendJson(response, 200, { ok: true })
      }
      sendJson(response, 404, { error: 'Not found' })
    } catch (error) {
      sendJson(response, 400, { error: error.message })
    }
  })
  await new Promise((resolveListen, reject) => {
    server.once('error', reject)
    server.listen(0, '127.0.0.1', resolveListen)
  })
  const { port } = server.address()
  const page = `http://127.0.0.1:${port}/#session=${token}`
  if (openBrowser) openBrowser(page)
  return {
    page,
    close() {
      closePromise ??= Promise.resolve().then(async () => {
        if (childRunning(child)) {
          stopping = true
          await stopChild(child)
        }
        await new Promise((resolveClose, rejectClose) => {
          server.close(error => error ? rejectClose(error) : resolveClose())
        })
      })
      return closePromise
    },
  }
}

function stopChild(owned) {
  if (!owned || owned.exitCode !== null || owned.signalCode !== null) return Promise.resolve()
  return new Promise(resolveExit => {
    let finished = false
    const finish = () => {
      if (finished) return
      finished = true
      clearTimeout(timer)
      owned.off('exit', finish)
      resolveExit()
    }
    const timer = setTimeout(() => {
      if (owned.exitCode === null && owned.signalCode === null) owned.kill('SIGKILL')
      finish()
    }, 12_000)
    timer.unref()
    owned.once('exit', finish)
    owned.kill('SIGINT')
  })
}

function optionValue(arguments_, name) {
  const index = arguments_.indexOf(name)
  if (index === -1) return null
  const value = arguments_[index + 1]
  if (!value || value.startsWith('--')) throw new Error(`${name} requires a value`)
  return value
}

async function runInspect(arguments_) {
  const project = optionValue(arguments_, '--project')
  if (!project) throw new Error('inspect requires --project <dir>')
  const result = await inspectProject(project, { metadata: compatibilityMetadata() })
  process.stdout.write(`${JSON.stringify(result, null, 2)}\n`)
}

async function runDirect(arguments_) {
  const executable = join(root, 'bin', process.platform === 'win32' ? 'weapp-simulator.exe' : 'weapp-simulator')
  const nodeBin = process.platform === 'win32' ? join(root, 'node') : join(root, 'node', 'bin')
  const child = spawn(executable, arguments_, {
    stdio: 'inherit',
    env: { ...process.env, PATH: `${join(root, 'bin')}${delimiter}${nodeBin}${delimiter}${process.env.PATH ?? ''}` },
  })
  const forward = signal => child.kill(signal)
  process.once('SIGINT', forward)
  process.once('SIGTERM', forward)
  const code = await new Promise((resolveExit, reject) => {
    child.once('error', reject)
    child.once('exit', (status, signal) => resolveExit(status ?? (signal ? 1 : 0)))
  })
  process.off('SIGINT', forward)
  process.off('SIGTERM', forward)
  process.exitCode = code
}

function helpText() {
  return `Weapp Container DevTools

Usage:
  weapp-devtools [gui]
  weapp-devtools inspect --project <dir>
  weapp-devtools dev --project <dir> --surface web|desktop|both
`
}

async function main(arguments_) {
  const command = arguments_[0]
  if (command === '--version' || command === '-v') {
    const metadata = JSON.parse(await readFile(join(root, 'weapp-devtools.json'), 'utf8'))
    process.stdout.write(`${metadata.version}\n`)
    return
  }
  if (command === '--help' || command === '-h') {
    process.stdout.write(helpText())
    return
  }
  if (command === 'inspect') return runInspect(arguments_.slice(1))
  if (command === 'dev') return runDirect(arguments_)
  if (command === 'native') {
    const launcher = await createLauncher({ openBrowser: null })
    let closing
    const close = () => {
      closing ??= launcher.close().finally(() => process.exit())
      return closing
    }
    process.stdin.once('end', close)
    process.stdin.resume()
    process.once('SIGINT', close)
    process.once('SIGTERM', close)
    process.stdout.write(`${launcher.page}\n`)
    return
  }
  if (command && command !== 'gui') throw new Error(`Unknown command: ${command}`)
  const launcher = await createLauncher()
  process.stdout.write(`Weapp Container DevTools: ${launcher.page}\n`)
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  main(process.argv.slice(2)).catch(error => {
    process.stderr.write(`weapp-devtools: ${error.message}\n`)
    process.exitCode = 1
  })
}
