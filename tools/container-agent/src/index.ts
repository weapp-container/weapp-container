// @ts-nocheck
import { createHash, randomBytes, randomUUID, timingSafeEqual } from 'node:crypto'
import { lstat, mkdir, mkdtemp, open, readFile, readdir, realpath, rename, rm, rmdir, writeFile } from 'node:fs/promises'
import { createWriteStream } from 'node:fs'
import { spawn } from 'node:child_process'
import { createServer } from 'node:http'
import { createRequire } from 'node:module'
import { basename, dirname, isAbsolute, join, relative, resolve, sep } from 'node:path'
import { fileURLToPath } from 'node:url'
import { gameStarterFiles, starterFiles } from './starter.ts'
import { scanCompatibility } from './compatibility-inspector.ts'
import { runScenario } from './scenario-runner.ts'
import { AgentError } from './errors.ts'
import { copyDirectory, digestArtifact, digestDirectory, exists, inside, now, projectPath, readJson, safeJson, walkFiles, writeJson } from './project-io.ts'
import { jobStoreFor } from './job-store.ts'
import { commandResult, runCommand } from './command.ts'
import { copyVerifiedArtifact, readVerifiedRelease, validateReleaseVersion, verifyArtifactDigest, verifyReleasePack } from './release-artifacts.ts'
import { stageWechatProject, uploadWechatProject } from './wechat-project.ts'
import { installedToolchain } from './installed-toolchain.ts'
import { waitForProcessesExit } from './preview-process.ts'
export { digestDirectory } from './project-io.ts'
export { JobStore } from './job-store.ts'
export { runCommand } from './command.ts'
export { buildNativeApp } from './app-build.ts'
export { AgentError } from './errors.ts'
export { exportApp } from './app-export.ts'
export { runScenario } from './scenario-runner.ts'

const PACKAGE_ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..')
const SOURCE_ENTRY = resolve(dirname(fileURLToPath(import.meta.url))) === resolve(PACKAGE_ROOT, 'src')
const CLI_ENTRY = SOURCE_ENTRY ? join(PACKAGE_ROOT, 'src', 'cli.ts') : join(PACKAGE_ROOT, 'dist', 'cli.mjs')
const CLI_RUNTIME_ARGS = SOURCE_ENTRY ? ['--experimental-strip-types'] : []
const REPOSITORY_ROOT = resolve(PACKAGE_ROOT, '../..')
const DEFAULT_TIMEOUT_MS = 120_000

function sleep(ms, signal) {
  if (!signal) return new Promise(resolvePromise => setTimeout(resolvePromise, ms))
  if (signal.aborted) return Promise.reject(signal.reason ?? new AgentError('ERR_CANCELLED', 'Operation cancelled'))
  return new Promise((resolvePromise, rejectPromise) => {
    const finish = callback => value => {
      clearTimeout(timer)
      signal.removeEventListener('abort', abort)
      callback(value)
    }
    const resolve = finish(resolvePromise)
    const reject = finish(rejectPromise)
    const abort = () => reject(signal.reason ?? new AgentError('ERR_CANCELLED', 'Operation cancelled'))
    const timer = setTimeout(resolve, ms)
    signal.addEventListener('abort', abort, { once: true })
  })
}

async function packageManager(root) {
  if (await exists(join(root, 'pnpm-lock.yaml'))) return 'pnpm'
  if (await exists(join(root, 'yarn.lock'))) return 'yarn'
  if (await exists(join(root, 'bun.lockb'))) return 'bun'
  return 'npm'
}

export async function inspectProject(projectRoot) {
  const root = resolve(projectRoot)
  const diagnostics = []
  async function readConfig(path, fallback) {
    try {
      return await readJson(join(root, path), fallback)
    } catch (error) {
      if (!(error instanceof SyntaxError)) throw error
      diagnostics.push({ code: 'ERR_INVALID_JSON', path, message: error.message, hint: `Correct the JSON in ${path} and run inspect again.` })
      return fallback
    }
  }
  const projectConfig = await readConfig('project.config.json', null)
  const packageJson = await readConfig('package.json', {}) ?? {}
  const configuredOutput = projectConfig?.miniprogramRoot
  const declaredSource = projectConfig?.srcMiniprogramRoot
  const game = projectConfig?.compileType === 'game' || (!projectConfig?.compileType && (
    await exists(join(root, 'game.json')) || await exists(join(root, 'src/game.json'))
  ))
  const entryConfig = game ? 'game.json' : 'app.json'
  let sourceRoot = declaredSource
  if (!sourceRoot) {
    if (await exists(join(root, 'src', entryConfig))) sourceRoot = 'src'
    else if (await exists(join(root, entryConfig))) sourceRoot = '.'
    else if (configuredOutput && await exists(join(projectPath(root, configuredOutput), entryConfig))) sourceRoot = configuredOutput
    else sourceRoot = await exists(join(root, 'src')) ? 'src' : '.'
  }
  const outputRoot = configuredOutput || 'dist'
  const sourceDirectory = projectPath(root, sourceRoot)
  projectPath(root, outputRoot)
  const entry = join(sourceDirectory, entryConfig)
  const app = await readConfig(relative(root, entry), {}) ?? {}
  const pages = !game && Array.isArray(app.pages) ? app.pages : []
  const sourceFiles = await walkFiles(sourceDirectory).catch(error => {
    if (error.code !== 'ENOENT') throw error
    diagnostics.push({ code: 'ERR_SOURCE_ROOT_MISSING', path: sourceRoot, message: 'Mini-program source directory is missing.', hint: 'Check srcMiniprogramRoot in project.config.json.' })
    return []
  })
  if (!projectConfig) diagnostics.push({ code: 'WARN_PROJECT_CONFIG', path: 'project.config.json', message: 'Project configuration is missing or unreadable.', hint: `Set compileType to ${game ? 'game' : 'miniprogram'} and srcMiniprogramRoot to the folder containing ${entryConfig}.` })
  if (game) {
    for (const name of ['game.json', 'game.js']) {
      if (!await exists(join(sourceDirectory, name))) diagnostics.push({ code: 'WARN_GAME_ENTRY', path: relative(root, join(sourceDirectory, name)), message: `The game source has no ${name}. Use --game-dir for precompiled game output.` })
    }
  } else if (!pages.length) diagnostics.push({ code: 'WARN_APP_PAGES', path: relative(root, entry), message: 'No mini-program pages are configured.', hint: 'Add the first page route to the pages array in app.json.' })
  if (packageJson.devDependencies?.['weapp-vite'] || packageJson.dependencies?.['weapp-vite']) {
    if (!projectCompiler(root)) diagnostics.push({ code: 'WARN_COMPILER_NOT_INSTALLED', path: 'package.json', message: 'The project compiler is missing.', hint: 'Install the dependencies declared by this project, then run inspect again.' })
  }
  return {
    root,
    kind: game || pages.length > 0 || projectConfig ? 'native' : 'unknown',
    targetKind: game ? 'minigame' : 'miniprogram',
    packageManager: await packageManager(root),
    sourceRoot,
    outputRoot,
    pages,
    subPackages: app.subPackages ?? app.subpackages ?? [],
    scripts: packageJson.scripts ?? {},
    appId: projectConfig?.appid ?? null,
    projectConfig: projectConfig ? join(root, 'project.config.json') : null,
    appJson: !game && await exists(entry) ? entry : null,
    ...(game ? { gameJson: await exists(entry) ? entry : null } : {}),
    sourceFileCount: sourceFiles.length,
    sourceDigest: await digestDirectory(root),
    compatibility: await scanCompatibility(root, sourceFiles),
    diagnostics,
    warnings: [
      ...(projectConfig ? [] : ['project.config.json is missing']),
      ...(game || pages.length ? [] : ['app.json has no pages']),
    ],
  }
}

export async function createProject(projectRoot, name, kind = 'miniprogram') {
  const root = resolve(projectRoot)
  if (typeof name !== 'string' || !name.trim() || [...name].some(character => character.charCodeAt(0) < 32)) {
    throw new AgentError('ERR_PROJECT_NAME', 'Pass a non-empty, single-line display name with --name.')
  }
  if (kind !== 'miniprogram' && kind !== 'minigame') throw new AgentError('ERR_PROJECT_KIND', 'Project kind must be miniprogram or minigame.')
  const createdRoot = await mkdir(root, { recursive: true })
  if (!(await lstat(root)).isDirectory()) {
    throw new AgentError('ERR_PROJECT_EXISTS', `Project destination must be an empty directory: ${root}`)
  }
  const lock = join(root, '.weapp-container-create')
  const owned = []
  try {
    await mkdir(lock)
  } catch (error) {
    if (error.code !== 'EEXIST') throw error
    throw new AgentError('ERR_PROJECT_EXISTS', `Project creation already in progress: ${root}`)
  }
  try {
    if ((await readdir(root)).some(entry => entry !== basename(lock))) {
      throw new AgentError('ERR_PROJECT_EXISTS', `Project destination must be empty: ${root}`)
    }
    const files = (kind === 'minigame' ? gameStarterFiles : starterFiles)(name.trim())
    for (const [path, content] of Object.entries(files)) {
      const target = join(root, path)
      const parent = await mkdir(dirname(target), { recursive: true })
      if (parent) {
        for (let directory = dirname(target); inside(parent, directory); directory = dirname(directory)) {
          owned.push({ path: directory, directory: true })
        }
      }
      const file = await open(target, 'wx')
      owned.push({ path: target, directory: false })
      try {
        await file.writeFile(content)
      } finally {
        await file.close()
      }
    }
    return { projectRoot: root, name: name.trim(), files: Object.keys(files) }
  } catch (error) {
    for (const entry of owned.filter(entry => !entry.directory)) await rm(entry.path, { force: true })
    for (const entry of owned.filter(entry => entry.directory).sort((a, b) => b.path.length - a.path.length)) {
      await rmdir(entry.path).catch(cleanup => { if (cleanup.code !== 'ENOTEMPTY') throw cleanup })
    }
    throw error
  } finally {
    await rmdir(lock)
    if (createdRoot) await rmdir(root).catch(error => { if (error.code !== 'ENOTEMPTY') throw error })
  }
}

async function resolveSourceFile(projectRoot, value, { createParents = false } = {}) {
  if (typeof value !== 'string' || !value.trim() || isAbsolute(value) || value.includes('\0')) {
    throw new AgentError('ERR_SOURCE_PATH', 'A project-relative source file path is required')
  }
  const segments = value.replaceAll('\\', '/').replace(/^\.\//, '').split('/')
  if (segments.some(segment => !segment || segment === '.' || segment === '..'
    || segment === 'node_modules' || segment === '.git' || segment === '.weapp-container'
    || segment === '.weapp-vite' || segment === 'dist' || segment === 'coverage'
    || segment === 'target'
    || (segment.startsWith('.env') && segment !== '.env.example'))) {
    throw new AgentError('ERR_SOURCE_PATH', `Source path is not writable: ${value}`)
  }
  const project = await inspectProject(projectRoot)
  const root = project.root
  await realpath(root)
  const target = projectPath(root, join(...segments))
  let current = root
  for (const segment of segments.slice(0, -1)) {
    current = join(current, segment)
    try {
      const entry = await lstat(current)
      if (entry.isSymbolicLink() || !entry.isDirectory()) throw new AgentError('ERR_SOURCE_PATH', `Source path traverses a non-directory: ${segment}`)
    } catch (error) {
      if (error?.code !== 'ENOENT' || !createParents) throw error
      await mkdir(current)
    }
  }
  try {
    const entry = await lstat(target)
    if (entry.isSymbolicLink() || !entry.isFile()) throw new AgentError('ERR_SOURCE_PATH', `Source path is not a regular file: ${value}`)
  } catch (error) {
    if (error?.code !== 'ENOENT') throw error
  }
  return { project, target }
}

export async function listProjectFiles(projectRoot) {
  const project = await inspectProject(projectRoot)
  await realpath(project.root)
  return {
    files: (await walkFiles(project.root)).map(file => relative(project.root, file).split(sep).join('/')),
  }
}

export async function readProjectFile(projectRoot, path) {
  const { target } = await resolveSourceFile(projectRoot, path)
  return { path, content: await readFile(target, 'utf8') }
}

export async function writeProjectFile(projectRoot, path, content) {
  if (typeof content !== 'string') throw new AgentError('ERR_SOURCE_CONTENT', 'File content must be a string')
  if (Buffer.byteLength(content) > 5 * 1024 * 1024) throw new AgentError('ERR_SOURCE_CONTENT', 'Source files must be 5 MB or smaller')
  const { target } = await resolveSourceFile(projectRoot, path, { createParents: true })
  const existing = await lstat(target).catch(error => error?.code === 'ENOENT' ? null : Promise.reject(error))
  const temporary = join(dirname(target), `.agent-write-${randomUUID()}.tmp`)
  try {
    await writeFile(temporary, content, { flag: 'wx', mode: existing ? existing.mode & 0o777 : 0o644 })
    await rename(temporary, target)
  } catch (error) {
    await rm(temporary, { force: true })
    throw error
  }
  return { path, bytes: Buffer.byteLength(content), digest: createHash('sha256').update(content).digest('hex') }
}

export async function initProject(projectRoot) {
  const project = await inspectProject(projectRoot)
  const stateRoot = join(project.root, '.weapp-container')
  const configPath = join(stateRoot, 'agent.json')
  await mkdir(stateRoot, { recursive: true })
  const config = {
    schemaVersion: 1,
    projectRoot: project.root,
    sourceRoot: project.sourceRoot,
    outputRoot: project.outputRoot,
    packageManager: project.packageManager,
    initializedAt: now(),
  }
  try {
    await writeFile(configPath, safeJson(config), { flag: 'wx', mode: 0o600 })
  } catch (error) {
    if (error?.code !== 'EEXIST') throw error
    throw new AgentError('ERR_ALREADY_INITIALIZED', `Agent configuration already exists: ${configPath}`)
  }
  return { ...config, configPath }
}

function projectCompiler(projectRoot, installedFallback = false) {
  try {
    const require = createRequire(join(projectRoot, 'package.json'))
    let entry
    try { entry = require.resolve('weapp-vite/package.json') }
    catch (error) {
      if (!installedFallback || error.code !== 'MODULE_NOT_FOUND') throw error
      entry = createRequire(import.meta.url).resolve('weapp-vite/package.json')
    }
    const metadata = require(entry)
    const bin = typeof metadata.bin === 'string' ? metadata.bin : metadata.bin?.wv
    return bin ? { entry: resolve(dirname(entry), bin), commit: metadata.gitHead } : null
  } catch (error) {
    if (!['MODULE_NOT_FOUND', 'ERR_PACKAGE_PATH_NOT_EXPORTED'].includes(error.code)) throw error
    return null
  }
}

async function resolveWv(projectRoot, explicit) {
  if (explicit) return explicit
  if (process.env.WEAPP_CONTAINER_WV_BIN) return process.env.WEAPP_CONTAINER_WV_BIN
  const candidates = [
    join(projectRoot, 'node_modules/.bin', process.platform === 'win32' ? 'wv.cmd' : 'wv'),
    ...(SOURCE_ENTRY ? [join(REPOSITORY_ROOT, 'vendor/weapp-vite/node_modules/.bin/wv')] : []),
  ]
  for (const candidate of candidates) if (await exists(candidate)) return candidate
  return 'wv'
}

async function compilerCommit() {
  const result = await runCommand('git', ['-C', join(REPOSITORY_ROOT, 'vendor/weapp-vite'), 'rev-parse', 'HEAD'], { timeoutMs: 10_000 })
  return result.code === 0 ? result.stdout.trim() : 'unknown'
}

export async function buildProject(projectRoot, options = {}) {
  const project = await inspectProject(projectRoot)
  const root = project.root
  const stateRoot = projectPath(root, options.stateRoot ?? '.weapp-container')
  const buildRoot = join(stateRoot, 'builds', options.jobId ?? randomUUID())
  const platform = options.platform ?? 'weapp'
  const game = project.targetKind === 'minigame' || !!options.gameDirectory
  if (game && platform !== 'weapp') throw new AgentError('ERR_GAME_PLATFORM', 'Mini-game builds target WeChat only.')
  const configuredOutput = options.outputRoot ?? project.outputRoot
  let output = options.outputRoot === undefined
    && resolve(root, configuredOutput) === resolve(root, project.sourceRoot)
    ? join(buildRoot, 'raw')
    : projectPath(root, configuredOutput)
  if (!game && (output === root || inside(output, resolve(root, project.sourceRoot)))) {
    throw new AgentError('ERR_BUILD_OUTPUT', 'Set miniprogramRoot to a build directory separate from the source.')
  }
  const wechatDirectory = game || (options.freezeWechat && platform === 'weapp') ? join(buildRoot, 'wechat') : null
  const gameInput = game ? resolve(root, options.gameDirectory ?? project.sourceRoot) : null
  if (game) output = join(wechatDirectory, 'payload')
  const createsPack = platform === 'weapp'
  const packDirectory = createsPack ? (options.out ? resolve(root, options.out) : join(buildRoot, 'pack')) : null
  if (packDirectory && (inside(packDirectory, root) || inside(output, packDirectory) || inside(packDirectory, output))) {
    throw new AgentError('ERR_PACK_OUTPUT', 'Choose a pack destination separate from the project root and compiler output.')
  }
  await mkdir(stateRoot, { recursive: true })
  const buildLock = join(stateRoot, 'build.lock')
  const packParent = packDirectory ? dirname(packDirectory) : null
  if (packParent) await mkdir(packParent, { recursive: true })
  const packLock = packDirectory ? join(packParent, `.${basename(packDirectory)}.weapp-pack-lock`) : null
  try {
    await mkdir(buildLock)
  } catch (error) {
    if (error.code !== 'EEXIST') throw error
    throw new AgentError('ERR_BUILD_BUSY', `A build is already using ${output}`)
  }
  let packLockOwned = false
  let staging
  try {
    if (packLock) {
      try {
        await mkdir(packLock)
        packLockOwned = true
      } catch (error) {
        if (error.code !== 'EEXIST') throw error
        throw new AgentError('ERR_PACK_EXISTS', `Pack destination is in use: ${packDirectory}`)
      }
      const destination = await lstat(packDirectory).catch(error => {
        if (error.code !== 'ENOENT') throw error
      })
      if (destination) throw new AgentError('ERR_PACK_EXISTS', `Pack destination already exists: ${packDirectory}`)
    }
    await mkdir(buildRoot, { recursive: true })
    let build
    let commit = 'unknown'
    if (game) {
      await stageWechatProject(root, gameInput, wechatDirectory, true)
      build = { kind: 'staged-game', inputDirectory: gameInput }
    } else {
      const compiler = !options.commandRunner && !options.wvBin && !process.env.WEAPP_CONTAINER_WV_BIN ? projectCompiler(root, !SOURCE_ENTRY) : null
      const wv = compiler ? process.execPath : await resolveWv(root, options.wvBin)
      const buildArgs = ['build', root, '-p', platform, '--outDir', output]
      if (compiler) buildArgs.unshift(compiler.entry)
      const runner = options.commandRunner ?? runCommand
      const result = await runner(wv, buildArgs, { cwd: root, timeoutMs: options.timeoutMs }).catch(error => {
        if (error.code !== 'ENOENT') throw error
        throw new AgentError('ERR_COMPILER_NOT_FOUND', 'Install the project compiler or provide --wv-bin.', { cause: error })
      })
      if (result.code !== 0) throw new AgentError('ERR_BUILD_FAILED', result.stderr || result.stdout || 'weapp-vite build failed', { cause: result })
      build = commandResult(wv, buildArgs, result)
      commit = compiler?.commit ?? (SOURCE_ENTRY && wv.startsWith(join(REPOSITORY_ROOT, 'vendor/weapp-vite') + sep) ? await compilerCommit() : 'unknown')
      if (wechatDirectory) output = await stageWechatProject(root, output, wechatDirectory, false)
    }
    const sourceDigest = await digestDirectory(root)
    if (!createsPack) {
      const result = {
        project,
        platform,
        build,
        pack: null,
        packDirectory: null,
        outputDirectory: output,
        compilerCommit: commit,
        sourceDigest,
        manifest: null,
        generatedAt: now(),
      }
      await writeJson(join(buildRoot, 'build-report.json'), result)
      return result
    }
    const wechat = wechatDirectory ? { directory: wechatDirectory, digest: await digestArtifact(wechatDirectory) } : null
    staging = await mkdtemp(join(packParent, '.weapp-pack-'))
    const packContainer = options.packContainer ?? (await import('@weapp-container/container-manifest')).packContainer
    const pack = await packContainer(output, staging, { compilerCommit: commit, project: root, resolveRoot: root, platform, ...(game ? { mode: 'game' } : {}) }).catch(error => {
      const details = error.diagnostics?.filter(diagnostic => diagnostic.severity === 'error')
        .map(diagnostic => [diagnostic.path, diagnostic.message].filter(Boolean).join(' ')).join('\n')
      throw new AgentError('ERR_PACK_FAILED', details || error.message, { cause: error })
    })
    const manifest = pack?.manifest ?? await readJson(join(staging, 'manifest.json'), {})
    if (wechat) await verifyArtifactDigest(wechat.directory, wechat.digest, 'WeChat build output changed while generating the portable pack')
    const result = {
      project,
      platform,
      build,
      pack: pack ? { diagnostics: pack.diagnostics, blobCount: pack.blobCount } : { code: 0, signal: null, stdout: 'Portable pack created', stderr: '' },
      packDirectory,
      outputDirectory: output,
      ...(wechat ? { wechat } : {}),
      ...(options.freezeWechat ? { packArtifactDigest: await digestArtifact(staging) } : {}),
      compilerCommit: manifest.compiler?.commit ?? commit,
      integrityRoot: manifest.integrity?.root,
      sourceDigest,
      manifest,
      generatedAt: now(),
    }
    await writeJson(join(buildRoot, 'build-report.json'), result)
    await rename(staging, packDirectory)
    return result
  } finally {
    if (staging) await rm(staging, { recursive: true, force: true })
    if (packLockOwned) await rmdir(packLock)
    await rmdir(buildLock)
  }
}

async function readProcessLog(path) {
  try { return await readFile(path, 'utf8') } catch { return '' }
}

async function controlRequest(url, token, path, options = {}) {
  const response = await fetch(new URL(path, url), {
    ...options,
    headers: { ...(options.headers ?? {}), 'x-weapp-container-token': token },
  })
  const text = await response.text()
  let value
  try { value = JSON.parse(text) } catch { value = { text } }
  if (!response.ok) throw new AgentError('ERR_PREVIEW_CONTROL', `${path} HTTP ${response.status}`, { cause: value })
  return value
}

function ownedToken(value, expected) {
  const actual = Buffer.from(String(value ?? ''))
  const target = Buffer.from(String(expected ?? ''))
  return actual.length === target.length && timingSafeEqual(actual, target)
}

function isLoopbackUrl(value) {
  try {
    const url = new URL(value)
    return url.protocol === 'http:' && url.hostname === '127.0.0.1' && Number(url.port) > 0
      && !url.username && !url.password
  } catch {
    return false
  }
}

async function removePreviewSession(file, token) {
  if ((await readJson(file, null))?.token === token) await rm(file, { force: true })
}

export async function runPreviewDaemon(options) {
  const root = resolve(options.projectRoot)
  const pathsRoot = join(root, '.weapp-container', 'preview')
  await mkdir(pathsRoot, { recursive: true })
  const logPath = options.logPath ?? join(pathsRoot, `${Date.now()}-${randomUUID()}.log`)
  const sessionPath = options.sessionPath ?? join(root, '.weapp-container', 'preview.json')
  const errorPath = options.errorPath ?? `${sessionPath}.error`
  const token = options.token
  if (!token) throw new AgentError('ERR_PREVIEW_CONTROL', 'Preview daemon requires an ownership token')
  const compiler = options.wvBin ?? process.env.WEAPP_CONTAINER_WV_BIN ?? projectCompiler(root, !SOURCE_ENTRY)?.entry
  const simulator = options.simulatorCommand
    ? { command: options.simulatorCommand, prefix: options.simulatorPrefix ?? [], cwd: root }
    : await simulatorBinary(root, pathsRoot, compiler)
  const input = options.packDirectory ? ['--pack', options.packDirectory] : ['--project', root]
  const args = [...simulator.prefix, 'dev', ...input, '--surface', options.surface ?? 'web', '--engine', options.engine ?? 'quickjs', '--renderer', options.renderer ?? (options.packDirectory ? 'auto' : 'webview'), '--port', String(options.port ?? 0), '--out-dir', pathsRoot]
  if (options.hostFixtures) args.push('--host-fixtures', options.hostFixtures)
  if (simulator.manifestPath) args.push('--toolchain-manifest', simulator.manifestPath)
  args.push('--node-bin', process.execPath)
  if (compiler) args.push('--wv-bin', compiler)
  const log = createWriteStream(logPath, { mode: 0o600 })
  const child = spawn(simulator.command, args, { cwd: simulator.cwd, detached: process.platform !== 'win32', stdio: ['ignore', 'pipe', 'pipe'], windowsHide: true })
  child.stdout.pipe(log, { end: false })
  child.stderr.pipe(log, { end: false })
  let spawnError
  let simulatorExit
  child.once('error', error => { spawnError = error })
  const unexpectedExit = () => new AgentError('ERR_PREVIEW_PROCESS_EXIT', `Simulator exited unexpectedly with code ${simulatorExit?.code ?? child.exitCode} and signal ${simulatorExit?.signal ?? child.signalCode}. See ${logPath}`)
  const startedAt = now()
  let url
  const waitUntilReady = async () => {
    const deadline = Date.now() + (options.timeoutMs ?? DEFAULT_TIMEOUT_MS)
    while (Date.now() < deadline) {
      if (spawnError) throw new AgentError('ERR_PREVIEW_START_FAILED', `Could not start simulator: ${spawnError.message}`, { cause: spawnError })
      if (simulatorExit || child.exitCode !== null || child.signalCode !== null) throw unexpectedExit()
      const content = await readProcessLog(logPath)
      const match = content.match(/weapp-simulator: (?:game )?web surface (http:\/\/127\.0\.0\.1:\d+\/?)/i)
      if (match) { url = match[1].endsWith('/') ? match[1] : `${match[1]}/`; return }
      await sleep(100, options.signal)
    }
    throw new AgentError('ERR_PREVIEW_START_FAILED', `Simulator did not announce a Web URL. See ${logPath}`)
  }
  const terminate = async () => {
    if (simulatorExit || child.exitCode !== null || child.signalCode !== null) return
    if (process.platform !== 'win32') {
      try { process.kill(-child.pid, 'SIGTERM') } catch {}
    } else {
      const killer = spawn('taskkill', ['/PID', String(child.pid), '/T', '/F'], { windowsHide: true, stdio: 'ignore' })
      await new Promise(resolvePromise => { killer.once('error', resolvePromise); killer.once('close', resolvePromise) })
      if (child.exitCode === null) child.kill('SIGTERM')
    }
    await new Promise(resolvePromise => {
      const timer = setTimeout(resolvePromise, 5000)
      child.once('close', () => { clearTimeout(timer); resolvePromise() })
    })
  }
  let server
  let serverClosing = false
  let stopping = false
  let exitRecord
  const closeServer = () => {
    if (!server?.listening || serverClosing) return
    serverClosing = true
    server.close()
  }
  child.once('close', (code, signal) => {
    simulatorExit = { code, signal }
    if (stopping || spawnError) closeServer()
    else {
      const error = unexpectedExit()
      exitRecord = writeJson(errorPath, { code: error.code, message: error.message }).catch(() => {})
      void exitRecord.then(closeServer)
    }
  })
  const handleSignal = () => { stopping = true; void terminate().finally(closeServer) }
  process.once('SIGINT', handleSignal)
  process.once('SIGTERM', handleSignal)
  try {
    await waitUntilReady()
    server = createServer(async (request, response) => {
      if (!ownedToken(request.headers['x-weapp-container-token'], token)) {
        response.writeHead(401, { 'content-type': 'application/json' }); response.end(JSON.stringify({ error: 'unauthorized' })); return
      }
      if (request.url === '/status' && request.method === 'GET') {
        let state = null
        let stateError = null
        try {
          const result = await fetch(new URL('/api/state', url), { signal: AbortSignal.timeout(1000) })
          if (!result.ok) throw new Error(`/api/state returned HTTP ${result.status}`)
          state = await result.json()
        } catch (error) {
          stateError = { name: error?.name ?? 'Error', message: error?.message ?? String(error) }
        }
        response.writeHead(200, { 'content-type': 'application/json' }); response.end(JSON.stringify({ status: state?.status === 'ready' ? 'ready' : 'starting', url, project: root, logPath, startedAt, pid: child.pid, state, stateError })); return
      }
      if (request.url === '/stop' && request.method === 'POST') {
        stopping = true
        response.writeHead(202, { 'content-type': 'application/json' }); response.end(JSON.stringify({ stopping: true }));
        await terminate(); closeServer(); return
      }
      response.writeHead(404, { 'content-type': 'application/json' }); response.end(JSON.stringify({ error: 'not found' }))
    })
    await new Promise((resolvePromise, rejectPromise) => { server.once('error', rejectPromise); server.listen(0, '127.0.0.1', resolvePromise) })
    const closed = new Promise(resolvePromise => server.once('close', resolvePromise))
    if (simulatorExit) throw unexpectedExit()
    const address = server.address()
    const session = { schemaVersion: 2, pid: child.pid, daemonPid: process.pid, controlUrl: `http://127.0.0.1:${address.port}/`, url, project: root, packDirectory: options.packDirectory ?? null, logPath, token, startedAt }
    await writeJson(sessionPath, session)
    await closed
    if (!stopping) throw unexpectedExit()
  } catch (error) {
    await writeJson(errorPath, { code: error?.code ?? 'ERR_PREVIEW_START_FAILED', message: error?.message ?? String(error) }).catch(() => {})
    throw error
  } finally {
    process.removeListener('SIGINT', handleSignal)
    process.removeListener('SIGTERM', handleSignal)
    await terminate()
    await exitRecord
    closeServer()
    log.end()
    await removePreviewSession(sessionPath, token)
  }
}

async function simulatorBinary(projectRoot, toolchainDirectory, compiler) {
  const configured = process.env.WEAPP_CONTAINER_SIMULATOR_BIN
  if (configured) {
    if (await exists(configured)) return { command: configured, prefix: [], cwd: projectRoot }
    throw new AgentError('ERR_SIMULATOR_NOT_FOUND', `WEAPP_CONTAINER_SIMULATOR_BIN does not exist: ${configured}`)
  }
  if (!SOURCE_ENTRY) {
    if (!compiler) throw new AgentError('ERR_COMPILER_NOT_FOUND', 'Install weapp-vite or provide --wv-bin.')
    return installedToolchain(toolchainDirectory, compiler)
  }
  const binaryName = process.platform === 'win32' ? 'weapp-simulator.exe' : 'weapp-simulator'
  const candidates = [
    join(PACKAGE_ROOT, 'bin', binaryName),
    join(projectRoot, 'node_modules/.bin', binaryName),
  ]
  for (const candidate of candidates) {
    if (await exists(candidate)) return { command: candidate, prefix: [], cwd: projectRoot }
  }
  const local = join(REPOSITORY_ROOT, 'target/debug/weapp-simulator')
  if (await exists(local)) return { command: local, prefix: [], cwd: projectRoot }
  if (await exists(join(REPOSITORY_ROOT, 'Cargo.toml'))) {
    return {
      command: process.env.CARGO ?? 'cargo',
      prefix: ['run', '-p', 'container-simulator', '--locked', '--features', 'quickjs-native', '--'],
      cwd: REPOSITORY_ROOT,
    }
  }
  return { command: binaryName, prefix: [], cwd: projectRoot }
}

export class PreviewStore {
  constructor(root) {
    this.root = resolve(root)
    this.file = join(this.root, '.weapp-container', 'preview.json')
  }

  async status() {
    const session = await readJson(this.file, null)
    if (!session) return { status: 'closed' }
    if (!session.controlUrl || !session.token) return { status: 'unknown', reason: 'legacy preview session has no ownership control' }
    if (typeof session.project !== 'string' || !isAbsolute(session.project) || !isLoopbackUrl(session.controlUrl) || !/^[a-f0-9]{64}$/i.test(session.token)) {
      return { status: 'unknown', reason: 'preview session ownership data is invalid' }
    }
    let expectedProject
    let sessionProject
    try {
      [expectedProject, sessionProject] = await Promise.all([realpath(this.root), realpath(session.project)])
    } catch {
      return { status: 'unknown', reason: 'preview project path cannot be resolved' }
    }
    if (sessionProject !== expectedProject) {
      return { status: 'unknown', reason: 'preview session ownership data is invalid' }
    }
    try {
      const status = await controlRequest(session.controlUrl, session.token, '/status')
      return isLoopbackUrl(status.url) ? status : { status: 'unknown', reason: 'preview URL is not a loopback address' }
    } catch {
      return { status: 'unknown', reason: 'preview control endpoint is unreachable' }
    }
  }

  async start(options = {}) {
    const existing = await this.status()
    if (existing.status === 'ready' || existing.status === 'starting') return existing
    if (existing.status === 'unknown') throw new AgentError('ERR_PREVIEW_STATE_UNKNOWN', 'An existing preview session cannot be authenticated or stopped safely')
    let pack = options.packDirectory ? resolve(this.root, options.packDirectory) : null
    if (pack) {
      const manifest = await readJson(join(pack, 'manifest.json'), null)
      if (!manifest) throw new AgentError('ERR_PACK_NOT_FOUND', `Pack manifest does not exist: ${pack}`)
      if (manifest.schemaVersion !== 4) throw new AgentError('ERR_PREVIEW_PACK_KIND', 'Preview with --pack requires a mini-game pack. To preview a mini-program, pass its source with --project.')
    } else if (options.gameDirectory || (await inspectProject(this.root)).targetKind === 'minigame') {
      pack = (await buildProject(this.root, { gameDirectory: options.gameDirectory })).packDirectory
    }
    const pathsRoot = join(this.root, '.weapp-container', 'preview')
    await mkdir(pathsRoot, { recursive: true })
    const logPath = join(pathsRoot, `${Date.now()}-${randomUUID()}.log`)
    const errorPath = `${this.file}.error`
    await rm(errorPath, { force: true })
    const token = randomBytes(32).toString('hex')
    const daemonArgs = [...CLI_RUNTIME_ARGS, CLI_ENTRY, '--preview-daemon', '--project', this.root, '--token', token, '--surface', options.surface ?? 'web', '--engine', options.engine ?? 'quickjs', '--renderer', options.renderer ?? (pack ? 'auto' : 'webview'), '--port', String(options.port ?? 0), '--log', logPath, '--error', errorPath]
    if (pack) daemonArgs.push('--pack', resolve(pack))
    if (options.hostFixtures) daemonArgs.push('--host-fixtures', resolve(this.root, options.hostFixtures))
    if (options.wvBin) daemonArgs.push('--wv-bin', options.wvBin)
    if (options.simulatorCommand) daemonArgs.push('--simulator-command', options.simulatorCommand, '--simulator-prefix', JSON.stringify(options.simulatorPrefix ?? []))
    const daemonLogPath = `${logPath}.daemon.log`
    const daemonLog = await open(daemonLogPath, 'a', 0o600)
    let daemon
    let daemonError
    try {
      daemon = spawn(process.execPath, daemonArgs, { cwd: this.root, detached: true, stdio: ['ignore', daemonLog.fd, daemonLog.fd], windowsHide: true })
      daemon.once('error', error => { daemonError = error })
    } finally { await daemonLog.close() }
    daemon.unref()
    let announced
    try {
      const timeoutMs = options.timeoutMs ?? DEFAULT_TIMEOUT_MS
      const deadline = Date.now() + timeoutMs
      while (Date.now() < deadline) {
        if (options.signal?.aborted) throw options.signal.reason ?? new AgentError('ERR_CANCELLED', 'Preview start cancelled')
        const session = await readJson(this.file, null)
        if (session?.token === token) {
          announced = session
          return await waitForPreviewReady(this, timeoutMs, options.signal)
        }
        const failure = await readJson(errorPath, null)
        if (failure) throw new AgentError(failure.code ?? 'ERR_PREVIEW_START_FAILED', failure.message ?? 'Preview daemon failed')
        if (daemonError || daemon.exitCode !== null || daemon.signalCode !== null) {
          throw new AgentError('ERR_PREVIEW_START_FAILED', `Preview daemon exited before readiness with code ${daemon.exitCode} and signal ${daemon.signalCode}${daemonError ? `: ${daemonError.message}` : ''}. See ${daemonLogPath}`)
        }
        await sleep(100, options.signal)
      }
      throw new AgentError('ERR_PREVIEW_START_FAILED', `Preview daemon did not become ready. See ${logPath}`)
    } catch (error) {
      // The daemon unlinks preview.json before exiting. Keep the authenticated
      // session so cleanup still waits for both PIDs and never stops a replacement.
      const session = announced ?? await readJson(this.file, null)
      if (session?.token === token) {
        try { await this.#stopSession(session) } catch (stopError) {
          throw new AgentError(error?.code ?? 'ERR_PREVIEW_START_FAILED', `${error?.message ?? String(error)}. Preview cleanup failed: ${stopError.message}`, { cause: { error, stopError } })
        }
      } else {
        daemon.kill('SIGTERM')
        await waitForProcessesExit([daemon.pid])
      }
      throw error
    }
  }

  async stop() {
    return this.#stopSession(await readJson(this.file, null))
  }

  async #stopSession(session) {
    if (!session) return { status: 'closed' }
    if (session.controlUrl && session.token) {
      let requestError
      try { await controlRequest(session.controlUrl, session.token, '/stop', { method: 'POST' }) } catch (error) { requestError = error }
      try { await waitForProcessesExit([session.pid, session.daemonPid]) } catch (error) {
        throw new AgentError('ERR_PREVIEW_STOP_FAILED', requestError?.message ?? error.message, { cause: { requestError, error } })
      }
    } else throw new AgentError('ERR_PREVIEW_STOP_FAILED', 'Preview session is not owned by this agent')
    await removePreviewSession(this.file, session.token)
    return { status: 'closed', pid: session.pid, daemonPid: session.daemonPid }
  }

  async request(path, options = {}) {
    const status = await this.status()
    if (!status.url) throw new AgentError('ERR_PREVIEW_UNAVAILABLE', 'Preview is not running')
    const response = await fetch(new URL(path, status.url), options)
    const text = await response.text()
    let value
    try { value = JSON.parse(text) } catch { value = { text } }
    if (!response.ok) throw new AgentError('ERR_PREVIEW_HTTP', `${path} HTTP ${response.status}`, { cause: value })
    return value
  }
}

async function waitForPreviewReady(preview, timeoutMs = DEFAULT_TIMEOUT_MS, signal) {
  const deadline = Date.now() + timeoutMs
  let lastState
  while (Date.now() < deadline) {
    if (signal?.aborted) throw signal.reason ?? new AgentError('ERR_CANCELLED', 'Preview readiness wait cancelled')
    const state = await preview.status()
    const failure = await readJson(`${preview.file}.error`, null)
    if (failure) throw new AgentError(failure.code ?? 'ERR_PREVIEW_START_FAILED', failure.message ?? 'Preview daemon failed')
    lastState = state
    if (state.status === 'ready') return state
    if (state.status === 'unknown') throw new AgentError('ERR_PREVIEW_STATE_UNKNOWN', state.reason ?? 'Preview state is unknown')
    if (state.status === 'closed') throw new AgentError('ERR_PREVIEW_START_FAILED', 'Preview closed before becoming ready')
    const diagnostics = Array.isArray(state.state?.diagnostics) ? state.state.diagnostics : []
    const errors = diagnostics.filter(diagnostic => diagnostic?.severity === 'error')
    if (state.status === 'error' || state.state?.status === 'error' || errors.length) {
      const message = errors.map(diagnostic => [diagnostic.code, diagnostic.message].filter(Boolean).join(': ')).join('\n')
        || 'The simulator reported an error before the preview became ready.'
      throw new AgentError('ERR_PREVIEW_BUILD_FAILED', message, { cause: { state: state.state, diagnostics: errors } })
    }
    await sleep(100, signal)
  }
  const diagnostics = Array.isArray(lastState?.state?.diagnostics) ? lastState.state.diagnostics : []
  const lastObservation = lastState ? {
    controlStatus: lastState.status,
    simulatorStatus: lastState.state?.status ?? null,
    revision: lastState.state?.revision ?? null,
    stateError: lastState.stateError ?? null,
    diagnostics: diagnostics.map(diagnostic => ({
      severity: diagnostic.severity,
      code: diagnostic.code,
      message: diagnostic.message,
    })),
  } : null
  throw new AgentError('ERR_PREVIEW_READY_TIMEOUT',
    `Preview did not become ready within ${timeoutMs}ms. Last simulator state: ${JSON.stringify(lastObservation)}`)
}

export async function prepareRelease(projectRoot, version, options = {}) {
  validateReleaseVersion(version)
  const root = resolve(projectRoot)
  const build = options.buildResult ?? await buildProject(root, { ...options, freezeWechat: true })
  if (build.platform && build.platform !== 'weapp') throw new AgentError('ERR_RELEASE_PLATFORM', 'Container releases require a weapp portable pack')
  if (!build.packDirectory) throw new AgentError('ERR_RELEASE_PACK_REQUIRED', 'Container releases require a successful weapp portable pack')
  const releaseRoot = projectPath(root, options.releaseRoot ?? '.weapp-container/releases')
  const destination = join(releaseRoot, version)
  if (await exists(destination)) throw new AgentError('ERR_RELEASE_EXISTS', `Release already exists: ${version}`)
  const staging = join(releaseRoot, `.prepare-${version}-${randomUUID()}`)
  await mkdir(releaseRoot, { recursive: true })
  let manifest
  try {
    await mkdir(staging)
    const pack = join(staging, 'pack')
    await copyDirectory(build.packDirectory, pack, { rejectLinks: true })
    const packArtifactDigest = await digestArtifact(pack)
    if (build.packArtifactDigest && packArtifactDigest !== build.packArtifactDigest) {
      throw new AgentError('ERR_RELEASE_INTEGRITY', 'Portable pack changed after the build')
    }
    if (build.wechat) {
      await copyVerifiedArtifact(build.wechat.directory, build.wechat.digest, join(staging, 'wechat'))
    }
    const evidence = options.evidence ?? [await runRuntimeSmoke(build, pack, options).catch(error => ({
      type: 'simulator-runtime-smoke', status: 'failed', error: { code: error.code ?? 'ERR_RUNTIME_SMOKE', message: error.message },
    }))]
    await verifyArtifactDigest(pack, packArtifactDigest, 'Portable pack changed during release verification')
    if (build.wechat) {
      await verifyArtifactDigest(join(staging, 'wechat'), build.wechat.digest, 'WeChat artifact changed during release verification')
    }
    const projectDigest = await digestDirectory(root)
    if (build.packArtifactDigest && projectDigest !== build.sourceDigest) {
      throw new AgentError('ERR_RELEASE_SOURCE_CHANGED', 'Project source changed after the build. Prepare the release again.')
    }
    const releaseStatus = evidence.some(item => item.status === 'failed')
      ? 'failed'
      : evidence.length > 0 && evidence.every(item => item.status === 'passed') ? 'verified' : 'draft'
    manifest = {
      schemaVersion: 1,
      version,
      projectDigest,
      sourceDigest: build.sourceDigest,
      compilerIdentity: build.compilerCommit,
      packDigest: await digestDirectory(pack, { includeHidden: true, ignoredDirectories: new Set() }),
      packArtifactDigest,
      ...(build.wechat ? { wechatDigest: build.wechat.digest } : {}),
      evidence,
      createdAt: now(),
      status: releaseStatus,
      buildReport: 'build-report.json',
    }
    await writeJson(join(staging, 'build-report.json'), { ...build, evidence })
    await writeJson(join(staging, 'release.json'), manifest)
    await rename(staging, destination)
  } catch (error) {
    await rm(staging, { recursive: true, force: true })
    if (error?.code === 'EEXIST' || error?.code === 'ENOTEMPTY') {
      throw new AgentError('ERR_RELEASE_EXISTS', `Release already exists: ${version}`, { cause: error })
    }
    throw error
  }
  return { ...manifest, path: destination }
}

async function runRuntimeSmoke(build, pack, options = {}) {
  const simulator = await simulatorBinary(build.project.root)
  const reportFile = 'runtime-smoke.json'
  const reportPath = join(dirname(pack), reportFile)
  const route = build.manifest?.schemaVersion === 4 ? null : build.project.pages?.[0]
  const args = [...simulator.prefix, 'run', '--pack', pack, ...(route ? ['--route', route] : []), '--report', reportPath]
  const result = await runCommand(simulator.command, args, { cwd: REPOSITORY_ROOT, timeoutMs: options.timeoutMs ?? DEFAULT_TIMEOUT_MS })
  const report = await readJson(reportPath, null)
  if (result.code !== 0 || report?.status !== 'passed') {
    throw new AgentError('ERR_RUNTIME_SMOKE_FAILED', result.stderr || report?.error || result.stdout || 'Simulator runtime smoke did not pass', { cause: { command: commandResult(simulator.command, args, result), report } })
  }
  return { type: 'simulator-runtime-smoke', status: 'passed', engine: report.engine ?? 'quickjs', route: report.route ?? route ?? null, reportPath: reportFile, report }
}

/** Create a disposable DevTools import from exactly the bytes eligible for upload. */
export async function stageReleasePreview(projectRoot, version, options = {}) {
  if (!options.out) throw new AgentError('ERR_PREVIEW_OUTPUT', 'Pass a new preview directory with --out.')
  const root = await realpath(resolve(projectRoot))
  const target = await readVerifiedRelease(root, version)
  if (!target.wechatDigest) throw new AgentError('ERR_PUBLISH_ARTIFACT_REQUIRED', 'Prepare a new release containing a WeChat artifact.', { status: 'blocked' })
  await verifyReleasePack(target.path, target)
  const requested = resolve(root, options.out)
  if (inside(root, requested) || inside(requested, root)) throw new AgentError('ERR_PREVIEW_OUTPUT', 'Choose a preview directory outside the source project.')
  await mkdir(dirname(requested), { recursive: true })
  const parent = await realpath(dirname(requested))
  const preview = join(parent, basename(requested))
  if (inside(root, preview) || inside(preview, root)) throw new AgentError('ERR_PREVIEW_OUTPUT', 'Choose a preview directory outside the source project.')
  const staging = await mkdtemp(join(parent, '.weapp-release-preview-'))
  try {
    await copyVerifiedArtifact(join(target.path, 'wechat'), target.wechatDigest, staging)
    const config = await readJson(join(staging, 'project.config.json'))
    await mkdir(preview).catch(error => {
      if (error.code !== 'EEXIST') throw error
      throw new AgentError('ERR_PREVIEW_OUTPUT', 'Choose a new preview directory.')
    })
    try {
      await rename(staging, preview)
    } catch (error) {
      await rmdir(preview)
      throw error
    }
    return { version, status: 'staged', wechatDigest: target.wechatDigest, compileType: config.compileType, path: preview }
  } finally {
    await rm(staging, { recursive: true, force: true })
  }
}

export async function commitRelease(projectRoot, version, options = {}) {
  if (options.confirmed !== true) throw new AgentError('ERR_CONFIRMATION_REQUIRED', 'Release commit requires explicit confirmation')
  validateReleaseVersion(version)
  const root = resolve(projectRoot)
  const releaseRoot = projectPath(root, '.weapp-container/releases')
  const destination = join(releaseRoot, version)
  const manifestPath = join(destination, 'release.json')
  const manifest = await readJson(manifestPath, null)
  if (!manifest) throw new AgentError('ERR_RELEASE_NOT_FOUND', `Release does not exist: ${version}`)
  if (manifest.status !== 'verified' && manifest.status !== 'committed') throw new AgentError('ERR_RELEASE_INVALID_STATE', `Release cannot be committed from ${manifest.status}`)
  await verifyReleasePack(destination, manifest)
  if (await digestDirectory(root) !== manifest.projectDigest) throw new AgentError('ERR_RELEASE_SOURCE_CHANGED', 'Project source changed after release preparation')
  const updated = { ...manifest, status: 'committed', committedAt: now() }
  await writeJson(manifestPath, updated)
  await writeJson(join(releaseRoot, 'current.json'), { schemaVersion: 1, version, updatedAt: now() })
  return { ...updated, path: destination }
}

export async function listReleases(projectRoot) {
  const releaseRoot = projectPath(resolve(projectRoot), '.weapp-container/releases')
  const entries = await readdir(releaseRoot, { withFileTypes: true }).catch(() => [])
  const releases = []
  for (const entry of entries.filter(entry => entry.isDirectory())) {
    const manifest = await readJson(join(releaseRoot, entry.name, 'release.json'), null)
    if (manifest) releases.push({ ...manifest, path: join(releaseRoot, entry.name) })
  }
  releases.sort((a, b) => a.createdAt.localeCompare(b.createdAt))
  return { current: await readJson(join(releaseRoot, 'current.json'), null), releases }
}

export async function rollbackRelease(projectRoot, version, options = {}) {
  if (options.confirmed !== true) throw new AgentError('ERR_CONFIRMATION_REQUIRED', 'Release rollback requires explicit confirmation')
  const listing = await listReleases(projectRoot)
  const target = listing.releases.find(release => release.version === version)
  if (!target) throw new AgentError('ERR_RELEASE_NOT_FOUND', `Release does not exist: ${version}`)
  if (target.status !== 'committed') throw new AgentError('ERR_RELEASE_INVALID_STATE', `Release cannot be rolled back from ${target.status}`)
  await verifyReleasePack(target.path, target)
  await writeJson(join(resolve(projectRoot), '.weapp-container/releases/current.json'), { schemaVersion: 1, version, updatedAt: now(), rolledBack: true })
  return { ...target, status: 'rolled_back', current: version }
}

export async function publishRelease(projectRoot, version, options = {}) {
  if (options.confirmed !== true) throw new AgentError('ERR_CONFIRMATION_REQUIRED', 'Release publish requires explicit confirmation')
  const root = resolve(projectRoot)
  const listing = await listReleases(root)
  const target = listing.releases.find(release => release.version === version)
  if (!target) throw new AgentError('ERR_RELEASE_NOT_FOUND', `Release does not exist: ${version}`)
  if (target.status !== 'committed') throw new AgentError('ERR_RELEASE_INVALID_STATE', `Release cannot be published from ${target.status}`)
  await verifyReleasePack(target.path, target)
  if (await digestDirectory(root) !== target.projectDigest) throw new AgentError('ERR_RELEASE_SOURCE_CHANGED', 'Project source changed after release preparation')
  const platform = options.platform ?? 'weapp'
  const configuredKeyPath = options.privateKeyPath ?? process.env.WEAPP_CI_PRIVATE_KEY_PATH
  const privateKeyPath = configuredKeyPath ? resolve(root, configuredKeyPath) : undefined
  if (platform === 'weapp' && !privateKeyPath) {
    throw new AgentError('ERR_PUBLISH_CREDENTIALS', '微信发布需要 WEAPP_CI_PRIVATE_KEY_PATH 指向代码上传私钥', { status: 'blocked' })
  }
  if (platform === 'weapp' && privateKeyPath && !await exists(privateKeyPath)) {
    throw new AgentError('ERR_PUBLISH_CREDENTIALS', `微信上传私钥文件不存在: ${privateKeyPath}`, { status: 'blocked' })
  }
  if (platform === 'weapp') {
    if (!target.wechatDigest) {
      throw new AgentError('ERR_PUBLISH_ARTIFACT_REQUIRED', 'Prepare a new release with the original WeChat build artifact before uploading.', { status: 'blocked' })
    }
    const receiptPath = join(target.path, 'publish.json')
    const lockPath = join(target.path, '.publish-lock')
    await mkdir(lockPath).catch(error => {
      if (error.code !== 'EEXIST') throw error
      throw new AgentError('ERR_PUBLISH_BUSY', 'Another upload owns this release.')
    })
    try {
      const recorded = await readJson(receiptPath, null)
      if (recorded?.status === 'uploaded' && recorded.wechatDigest === target.wechatDigest) return { ...recorded, releasePath: target.path }
      const directory = join(lockPath, 'wechat')
      await copyVerifiedArtifact(join(target.path, 'wechat'), target.wechatDigest, directory)
      options.signal?.throwIfAborted()
      const result = await (options.uploadWechat ?? uploadWechatProject)({
        projectRoot: root,
        directory,
        keyPath: privateKeyPath,
        version,
        description: options.description ?? `weapp-container ${version}`,
      })
      const receipt = {
        schemaVersion: 1,
        version,
        platform,
        status: 'uploaded',
        wechatDigest: target.wechatDigest,
        appId: result.appId,
        providerVersion: result.providerVersion,
        uploadedAt: now(),
      }
      await writeJson(receiptPath, receipt)
      return { ...receipt, releasePath: target.path }
    } finally {
      await rm(lockPath, { recursive: true, force: true })
    }
  }
  const wv = await resolveWv(root, options.wvBin)
  const args = ['build', '--upload', '-p', platform, '--uv', version, '--desc', options.description ?? `weapp-container ${version}`]
  const runner = options.commandRunner ?? runCommand
  const publish = await runner(wv, args, {
    cwd: root,
    timeoutMs: options.timeoutMs,
    env: privateKeyPath ? { WEAPP_CI_PRIVATE_KEY_PATH: privateKeyPath } : undefined,
    signal: options.signal,
  })
  if (publish.code !== 0) throw new AgentError('ERR_PUBLISH_FAILED', publish.stderr || publish.stdout || 'Mini-program publish failed', { cause: commandResult(wv, args, publish) })
  const receipt = {
    schemaVersion: 1,
    version,
    platform,
    status: 'uploaded',
    command: [wv, ...args].join(' '),
    uploadedAt: now(),
  }
  await writeJson(join(target.path, 'publish.json'), receipt)
  return { ...receipt, releasePath: target.path }
}

export function toolCatalog() {
  return [
    ['container_project_init', 'Initialize local agent state for a mini-program project.', { projectPath: { type: 'string' } }],
    ['container_project_inspect', 'Inspect a local mini-program project.', { projectPath: { type: 'string' } }],
    ['container_project_files', 'List source files available to the coding agent.', { projectPath: { type: 'string' } }],
    ['container_project_file_read', 'Read a project-relative source file.', { projectPath: { type: 'string' }, path: { type: 'string' } }],
    ['container_project_file_write', 'Write a project-relative source file atomically.', { projectPath: { type: 'string' }, path: { type: 'string' }, content: { type: 'string' } }],
    ['container_build', 'Compile a mini-program or stage a mini-game and create a portable pack for weapp output.', { projectPath: { type: 'string' }, platform: { type: 'string' }, gameDirectory: { type: 'string' }, out: { type: 'string' }, wvBin: { type: 'string' }, timeoutMs: { type: 'number' } }],
    ['container_preview_start', 'Start a local Web simulator preview from project sources or a mini-game pack.', { projectPath: { type: 'string' }, packDirectory: { type: 'string' }, gameDirectory: { type: 'string' }, hostFixtures: { type: 'string' }, wvBin: { type: 'string' }, surface: { type: 'string' }, renderer: { type: 'string' }, port: { type: 'number' }, timeoutMs: { type: 'number' }, simulatorCommand: { type: 'string' }, simulatorPrefix: { type: 'array', items: { type: 'string' } } }],
    ['container_preview_status', 'Read preview status and simulator state.', { projectPath: { type: 'string' } }],
    ['container_preview_stop', 'Stop the preview owned by this project session.', { projectPath: { type: 'string' } }],
    ['container_preview_snapshot', 'Read a preview state or snapshot endpoint.', { projectPath: { type: 'string' }, resource: { type: 'string' } }],
    ['container_test_start', 'Run a deterministic scenario against the current preview.', { projectPath: { type: 'string' }, scenario: { type: 'object' } }],
    ['container_job_status', 'Read a job status.', { projectPath: { type: 'string' }, jobId: { type: 'string' } }],
    ['container_job_events', 'Read durable job events.', { projectPath: { type: 'string' }, jobId: { type: 'string' } }],
    ['container_job_cancel', 'Cancel a running agent job.', { projectPath: { type: 'string' }, jobId: { type: 'string' } }],
    ['container_test_cancel', 'Cancel a running test job.', { projectPath: { type: 'string' }, jobId: { type: 'string' } }],
    ['container_release_prepare', 'Create a local versioned release artifact.', { projectPath: { type: 'string' }, version: { type: 'string' }, gameDirectory: { type: 'string' }, wvBin: { type: 'string' } }],
    ['container_release_preview', 'Stage a verified copy of the frozen WeChat project for DevTools import.', { projectPath: { type: 'string' }, version: { type: 'string' }, out: { type: 'string' } }],
    ['container_release_commit', 'Commit a verified local release after explicit confirmation.', { projectPath: { type: 'string' }, version: { type: 'string' }, confirmed: { type: 'boolean' } }],
    ['container_release_list', 'List local releases and current version.', { projectPath: { type: 'string' } }],
    ['container_release_rollback', 'Switch the current local release pointer after explicit confirmation.', { projectPath: { type: 'string' }, version: { type: 'string' }, confirmed: { type: 'boolean' } }],
    ['container_release_publish', 'Publish a committed release through the configured mini-program upload provider.', { projectPath: { type: 'string' }, version: { type: 'string' }, platform: { type: 'string' }, description: { type: 'string' }, privateKeyPath: { type: 'string' }, wvBin: { type: 'string' }, timeoutMs: { type: 'number' }, confirmed: { type: 'boolean' } }],
  ].map(([name, description, properties]) => ({ name, description, inputSchema: { type: 'object', properties, additionalProperties: false } }))
}

export async function callTool(name, args = {}) {
  const root = resolve(args.projectPath ?? process.cwd())
  if (name === 'container_project_init') return initProject(root)
  if (name === 'container_project_inspect') return inspectProject(root)
  if (name === 'container_project_files') return listProjectFiles(root)
  if (name === 'container_project_file_read') return readProjectFile(root, args.path)
  if (name === 'container_project_file_write') return writeProjectFile(root, args.path, args.content)
  if (name === 'container_build') return buildProject(root, args)
  if (name === 'container_preview_start') {
    const preview = new PreviewStore(root)
    return preview.start(args)
  }
  if (name === 'container_preview_status') return new PreviewStore(root).status()
  if (name === 'container_preview_stop') return new PreviewStore(root).stop()
  if (name === 'container_preview_snapshot') return new PreviewStore(root).request(args.resource === 'state' ? '/api/state' : '/api/snapshot')
  const jobs = jobStoreFor(root)
  if (name === 'container_test_start') {
    const preview = new PreviewStore(root)
    return jobs.start('test', { scenario: args.scenario ?? {} }, async (job, signal) => {
      let ownedPreview = false
      const before = await preview.status()
      if (before.status === 'closed') { await preview.start({ ...(args.preview ?? {}), signal }); ownedPreview = true }
      if (before.status === 'unknown') throw new AgentError('ERR_PREVIEW_STATE_UNKNOWN', 'An existing preview session cannot be authenticated')
      try {
        await waitForPreviewReady(preview, args.timeoutMs ?? DEFAULT_TIMEOUT_MS, signal)
        return await runScenario({ request: (path, options) => preview.request(path, { ...options, signal }), status: () => preview.status() }, args.scenario, { signal, projectRoot: root, jobId: job.jobId, artifactRoot: join(root, '.weapp-container', 'agent', 'artifacts', job.jobId) })
      } finally {
        if (ownedPreview) await preview.stop().catch(() => {})
      }
    })
  }
  if (name === 'container_job_status') return jobs.status(args.jobId)
  if (name === 'container_job_events') return jobs.events(args.jobId)
  if (name === 'container_job_cancel' || name === 'container_test_cancel') return jobs.cancel(args.jobId)
  if (name === 'container_release_prepare') return prepareRelease(root, args.version, args)
  if (name === 'container_release_preview') return stageReleasePreview(root, args.version, args)
  if (name === 'container_release_commit') return commitRelease(root, args.version, { confirmed: args.confirmed })
  if (name === 'container_release_list') return listReleases(root)
  if (name === 'container_release_rollback') return rollbackRelease(root, args.version, { confirmed: args.confirmed })
  if (name === 'container_release_publish') {
    return jobs.start('release-publish', {
      version: args.version,
      platform: args.platform ?? 'weapp',
      description: args.description ?? null,
    }, async (_job, signal) => publishRelease(root, args.version, { ...args, signal }))
  }
  throw new AgentError('ERR_TOOL_NOT_FOUND', `Unknown tool: ${name}`)
}

export async function serveMcp(
  projectRoot = process.cwd(),
  input: AsyncIterable<{ toString(): string }> = process.stdin,
  output: { write(chunk: string): unknown } = process.stdout,
) {
  const tools = toolCatalog()
  let buffer = ''
  for await (const chunk of input) {
    buffer += chunk.toString()
    let index
    while ((index = buffer.indexOf('\n')) >= 0) {
      const line = buffer.slice(0, index).trim()
      buffer = buffer.slice(index + 1)
      if (!line) continue
      let request
      try { request = JSON.parse(line) } catch {
        output.write(`${JSON.stringify({ jsonrpc: '2.0', id: null, error: { code: -32700, message: 'Parse error' } })}\n`)
        continue
      }
      if (request.method?.startsWith('notifications/')) continue
      if (request.id === undefined) continue
      const response = { jsonrpc: '2.0', id: request.id }
      try {
        if (request.method === 'initialize') response.result = { protocolVersion: request.params?.protocolVersion ?? '2024-11-05', capabilities: { tools: {} }, serverInfo: { name: 'weapp-container-agent', version: '0.1.0' } }
        else if (request.method === 'tools/list') response.result = { tools }
        else if (request.method === 'tools/call') {
          const result = await callTool(request.params?.name, { projectPath: projectRoot, ...(request.params?.arguments ?? {}) })
          response.result = { content: [{ type: 'text', text: JSON.stringify(result) }], structuredContent: result }
        } else throw new AgentError('ERR_METHOD_NOT_FOUND', `Unsupported MCP method: ${request.method}`)
      } catch (error) {
        if (request.method === 'tools/call') {
          const errorValue = { code: error?.code ?? 'ERR_MCP', message: error?.message ?? String(error) }
          response.result = {
            isError: true,
            content: [{ type: 'text', text: JSON.stringify(errorValue) }],
            structuredContent: errorValue,
          }
        } else {
          response.error = { code: -32000, message: error?.message ?? String(error), data: { code: error?.code ?? 'ERR_MCP' } }
        }
      }
      output.write(`${JSON.stringify(response)}\n`)
    }
  }
}
