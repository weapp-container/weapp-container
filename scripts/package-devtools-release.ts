#!/usr/bin/env node
import { createHash } from 'node:crypto'
import { cp, mkdir, readFile, readdir, realpath, rm, stat, writeFile } from 'node:fs/promises'
import { lstatSync } from 'node:fs'
import { basename, dirname, join, relative, resolve, sep } from 'node:path'
import { fileURLToPath } from 'node:url'
import { execFileSync } from 'node:child_process'
import { isDeepStrictEqual } from 'node:util'
import rendererPins from './devtools-renderer-pins.json' with { type: 'json' }
import { createPlatformInstaller, preparePlatformPayload } from './lib/devtools-installers.ts'
import { compatibilityMetadata, DEVTOOLS_COMPATIBILITY } from './devtools-compatibility.ts'

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..')
const COMPILER_COMMIT = DEVTOOLS_COMPATIBILITY.compiler.commit
const NODE_VERSION = '24.22.2'
const CANVASKIT_VERSION = rendererPins.canvaskitVersion
const CANVASKIT = rendererPins.assets
const NODE_TARGETS = {
  'macos-arm64': { node: 'darwin-arm64', os: 'darwin', cpu: 'arm64', archive: 'tar.gz' },
  'macos-x86_64': { node: 'darwin-x64', os: 'darwin', cpu: 'x64', archive: 'tar.gz' },
  'linux-x86_64': { node: 'linux-x64', os: 'linux', cpu: 'x64', archive: 'tar.gz' },
  'windows-x86_64': { node: 'win-x64', os: 'win32', cpu: 'x64', archive: 'zip' },
}

const sha256 = bytes => createHash('sha256').update(bytes).digest('hex')
const json = value => `${JSON.stringify(value, null, 2)}\n`
const escapeRegex = value => value.replace(/[.+?^${}()|[\]\\]/g, '\\$&')

function globMatches(path, pattern) {
  const normalized = pattern.replaceAll('\\', '/').replace(/^\.\//, '').replace(/\/+$/, '')
  const braceStart = normalized.indexOf('{')
  if (braceStart !== -1) {
    const braceEnd = normalized.indexOf('}', braceStart)
    if (braceEnd !== -1) {
      const prefix = normalized.slice(0, braceStart)
      const suffix = normalized.slice(braceEnd + 1)
      return normalized.slice(braceStart + 1, braceEnd).split(',').some(value => globMatches(path, `${prefix}${value}${suffix}`))
    }
  }
  let expression = ''
  for (let index = 0; index < normalized.length; index++) {
    if (normalized[index] === '*' && normalized[index + 1] === '*') {
      if (normalized[index + 2] === '/') {
        expression += '(?:.*/)?'
        index += 2
      } else {
        expression += '.*'
        index++
      }
    } else if (normalized[index] === '*') {
      expression += '[^/]*'
    } else {
      expression += escapeRegex(normalized[index])
    }
  }
  return new RegExp(`^${expression}$`).test(path)
}
function platformFieldMatches(value, targets) {
  if (value === undefined) return true
  const values = Array.isArray(value) ? value : [value]
  const candidates = Array.isArray(targets) ? targets : [targets]
  if (values.some(item => item.startsWith('!') && candidates.includes(item.slice(1)))) return false
  const allowed = values.filter(item => !item.startsWith('!'))
  return allowed.length === 0 || allowed.includes('any') || candidates.some(item => allowed.includes(item))
}

const platformMatches = (pkg, target) => {
  const cpus = Array.isArray(target.cpu) ? target.cpu : [target.cpu]
  const targetOs = target.os === 'win32' ? 'win32' : target.os
  return platformFieldMatches(pkg.os, targetOs) && platformFieldMatches(pkg.cpu, cpus)
}

function targetNativePackageNames(target) {
  const nodes = Array.isArray(target.node) ? target.node : [target.node]
  return nodes.flatMap(node => {
    if (node === 'linux-x64') return [node, 'linux-x64-gnu', 'linux-x64-musl']
    if (node === 'win-x64') return ['win32-x64', 'win32-x64-msvc']
    return [node]
  })
}

function isTargetNativePackage(name, target) {
  return targetNativePackageNames(target).some(suffix => name.includes(suffix))
}

function option(args, name, fallback) {
  const index = args.indexOf(name)
  return index === -1 ? fallback : args[index + 1]
}

function run(command, args, cwd = root) {
  return execFileSync(command, args, { cwd, encoding: 'utf8', stdio: ['ignore', 'pipe', 'inherit'], maxBuffer: 64 * 1024 ** 2 }).trim()
}

export function extractArchive(archive, destination, { compressed = true, stripComponents = 0 } = {}) {
  // GNU tar treats a colon in -f as a remote host. Keep the archive operand
  // explicitly relative, including when the caller supplies a Windows drive.
  const directory = dirname(archive)
  run('tar', [compressed ? '-xzf' : '-xf', `./${basename(archive)}`,
    ...(stripComponents ? [`--strip-components=${stripComponents}`] : []),
    '-C', relative(directory, destination) || '.'], directory)
}

async function packageJson(directory) {
  return JSON.parse(await readFile(join(directory, 'package.json'), 'utf8'))
}

async function findInstalledPackage(name, from, workspaceRoot, sourceRoot) {
  const candidates = []
  let cursor = from
  while (true) {
    candidates.push(join(cursor, 'node_modules', name))
    const parent = dirname(cursor)
    if (parent === cursor) break
    cursor = parent
  }
  candidates.push(join(workspaceRoot, 'node_modules', name), join(sourceRoot, 'node_modules', name))
  for (const candidate of candidates) {
    try {
      const resolved = await realpath(candidate)
      if ((await stat(resolved)).isDirectory()) return resolved
    } catch {}
  }
  const packageDirectories = await readdir(join(workspaceRoot, 'packages'), { withFileTypes: true }).catch(() => [])
  for (const entry of packageDirectories) {
    if (!entry.isDirectory()) continue
    const candidate = join(workspaceRoot, 'packages', entry.name)
    try {
      const pkg = await packageJson(candidate)
      if (pkg.name === name) return candidate
    } catch {}
  }
  return null
}

async function downloadPackage(name, version, temporaryRoot) {
  if (!/^\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?$/.test(version)) {
    throw new Error(`Optional target package ${name} needs an exact version, got ${version}`)
  }
  const packageRoot = join(temporaryRoot, 'optional-packages', `${name.replaceAll('/', '+')}@${version}`)
  const source = join(packageRoot, 'package')
  if (await stat(source).then(value => value.isDirectory()).catch(() => false)) return source
  await mkdir(packageRoot, { recursive: true })
  const registryName = encodeURIComponent(name)
  const metadata = await fetch(`https://registry.npmjs.org/${registryName}/${version}`)
  if (!metadata.ok) throw new Error(`Unable to download ${name}@${version}: HTTP ${metadata.status}`)
  const packageInfo = await metadata.json()
  if (packageInfo.name !== name || packageInfo.version !== version || typeof packageInfo.dist?.tarball !== 'string') {
    throw new Error(`Invalid registry metadata for ${name}@${version}`)
  }
  const archivePath = join(packageRoot, 'package.tgz')
  const archive = await fetchBytes(packageInfo.dist.tarball)
  if (packageInfo.dist.integrity) {
    const [algorithm, digest] = packageInfo.dist.integrity.split('-', 2)
    if (algorithm !== 'sha512' || createHash(algorithm).update(archive).digest('base64') !== digest) {
      throw new Error(`Registry integrity mismatch for ${name}@${version}`)
    }
  }
  await writeFile(archivePath, archive)
  await mkdir(source, { recursive: true })
  extractArchive(archivePath, source, { stripComponents: 1 })
  await rm(archivePath, { force: true })
  return source
}

async function copyPackageFiles(source, destination) {
  await mkdir(destination, { recursive: true })
  const pkg = await packageJson(source)
  await writeFile(join(destination, 'package.json'), json(pkg))
  const entries = await readdir(source, { withFileTypes: true })
  const exportPaths = []
  const addExportPaths = value => {
    if (typeof value === 'string') exportPaths.push(value)
    else if (value && typeof value === 'object') for (const item of Object.values(value)) addExportPaths(item)
  }
  addExportPaths(pkg.exports)
  const requiredPaths = [pkg.main, pkg.module, ...exportPaths]
    .filter(value => typeof value === 'string'
      && !value.startsWith('../')
      && !value.startsWith('/')
      && !/[?*{}]/.test(value))
    .map(value => value.replace(/^\.\//, ''))
  const includePatterns = [...(pkg.files?.filter(file => !file.startsWith('!')) ?? []), ...requiredPaths]
  const excludePatterns = pkg.files?.filter(file => file.startsWith('!')).map(file => file.slice(1)) ?? []
  for (const entry of entries) {
    if (entry.name === 'node_modules' || entry.name === 'package.json') continue
    const sourceEntry = join(source, entry.name)
    const destinationEntry = join(destination, entry.name)
    if (!pkg.files?.length && (/^(?:\.github|\.turbo|bench(?:mark)?|e2e|test|tests|__tests__|coverage)$/i.test(entry.name)
      || entry.name.endsWith('.test.ts') || entry.name.endsWith('.test.mjs'))) continue
    await cp(sourceEntry, destinationEntry, {
      recursive: true,
      dereference: true,
      filter(path) {
        if (!pkg.files?.length) return true
        const relativePath = relative(source, path).split(sep).join('/')
        const included = includePatterns.length === 0 || includePatterns.some(pattern => {
          const normalized = pattern.replaceAll('\\', '/').replace(/^\.\//, '').replace(/\/+$/, '')
          const base = normalized.split('*')[0].replace(/\/+$/, '')
          return globMatches(relativePath, normalized)
            || normalized.startsWith(`${relativePath}/`)
            || relativePath.startsWith(`${normalized}/`)
            || (base === '' && lstatSync(path).isDirectory())
            || (relativePath.startsWith(`${base}/`) && lstatSync(path).isDirectory())
        })
        const excluded = excludePatterns.some(pattern => globMatches(relativePath, pattern))
        const notice = !relativePath.includes('/') && /^(?:readme|licen[cs]e|notice|copying)(?:\.|$)/i.test(relativePath)
        return (included && !excluded) || notice
      },
    })
  }
  return pkg
}

async function collectPackage({ name, version, from, sourceRoot, workspaceRoot, destinationRoot, importerDestination, target, temporaryRoot, seen }) {
  let source = await findInstalledPackage(name, from, workspaceRoot, sourceRoot)
  if (!source && version && isTargetNativePackage(name, target)) source = await downloadPackage(name, version, temporaryRoot)
  if (!source) throw new Error(`Unable to locate compiler dependency ${name}`)
  const pkg = await packageJson(source)
  if (!platformMatches(pkg, target)) return
  let destination = join(destinationRoot, name)
  let installedPackage
  try { installedPackage = await packageJson(destination) } catch {}
  if (installedPackage && installedPackage.version !== pkg.version) {
    destination = join(importerDestination, 'node_modules', name)
    try {
      installedPackage = await packageJson(destination)
      if (installedPackage.version !== pkg.version) throw new Error(`Conflicting dependency ${name}@${pkg.version}`)
    } catch (error) {
      if (error.message.startsWith('Conflicting dependency')) throw error
      installedPackage = undefined
    }
  }
  const identity = `${source}\0${destination}`
  if (seen.has(identity)) return
  seen.add(identity)
  if (!installedPackage) await copyPackageFiles(source, destination)
  for (const dependency of Object.keys(pkg.dependencies ?? {})) {
    await collectPackage({ name: dependency, from: source, sourceRoot, workspaceRoot, destinationRoot, importerDestination: destination, target, temporaryRoot, seen })
  }
  for (const [dependency, optionalVersion] of Object.entries(pkg.optionalDependencies ?? {})) {
    try {
      await collectPackage({ name: dependency, version: optionalVersion, from: source, sourceRoot, workspaceRoot, destinationRoot, importerDestination: destination, target, temporaryRoot, seen })
    } catch (error) {
      if (isTargetNativePackage(dependency, target)) throw error
    }
  }
}

export async function copyCompiler(targetRoot, target, temporaryRoot, sourceWorkspace = join(root, 'vendor/weapp-vite')) {
  const workspaceRoot = join(targetRoot, 'vendor/weapp-vite')
  const compilerSource = join(sourceWorkspace, 'packages/weapp-vite')
  const compilerEntry = join(compilerSource, 'dist/cli.mjs')
  if (!(await stat(compilerEntry).then(value => value.isFile()).catch(() => false))) {
    throw new Error(`Pinned weapp-vite compiler is not built: ${compilerEntry}; run corepack pnpm@12.11.2 --dir vendor/weapp-vite run build:pkgs`)
  }
  await mkdir(join(workspaceRoot, 'packages'), { recursive: true })
  const sourcePackageDestination = join(workspaceRoot, 'packages/weapp-vite')
  await copyPackageFiles(compilerSource, sourcePackageDestination)
  const packageManifest = await packageJson(compilerSource)
  const destinationRoot = join(workspaceRoot, 'node_modules')
  const seen = new Set()
  for (const dependency of Object.keys({ ...packageManifest.dependencies, ...packageManifest.optionalDependencies })) {
    await collectPackage({ name: dependency, from: compilerSource, sourceRoot: sourceWorkspace, workspaceRoot: sourceWorkspace, destinationRoot, importerDestination: join(destinationRoot, 'weapp-vite'), target, temporaryRoot, seen })
  }
  const installedPackageDestination = join(destinationRoot, 'weapp-vite')
  await mkdir(join(installedPackageDestination, 'bin'), { recursive: true })
  await copyPackageFiles(compilerSource, installedPackageDestination)
  for (const destination of [sourcePackageDestination, installedPackageDestination]) {
    const packagedEntry = join(destination, 'dist/cli.mjs')
    if (!(await stat(packagedEntry).then(value => value.isFile()).catch(() => false))) {
      throw new Error(`Packaged weapp-vite compiler is missing its CLI entry: ${packagedEntry}`)
    }
  }
  await writeFile(join(workspaceRoot, 'package.json'), json({ name: 'weapp-vite-runtime', private: true, packageManager: 'pnpm@12.11.2' }))
}

async function copyManifestPacker(targetRoot, target, temporaryRoot) {
  const sourcePackage = join(root, 'tools/container-manifest')
  const destination = join(targetRoot, 'tools/container-manifest')
  await mkdir(destination, { recursive: true })
  await cp(join(sourcePackage, 'compiler-compatibility.json'), join(destination, 'compiler-compatibility.json'))
  await mkdir(join(destination, 'bin'), { recursive: true })
  await cp(join(sourcePackage, 'dist'), join(destination, 'dist'), { recursive: true, dereference: true })
  await cp(join(sourcePackage, 'src/json-integrity.ts'), join(destination, 'src/json-integrity.ts'), { recursive: true, dereference: true })
  const manifest = await packageJson(sourcePackage)
  await writeFile(join(destination, 'package.json'), json(manifest))
  await writeFile(join(destination, 'bin/container-pack.mjs'), "#!/usr/bin/env node\nimport '../dist/cli.mjs'\n")
  const destinationRoot = join(targetRoot, 'node_modules')
  const seen = new Set()
  for (const dependency of Object.keys(manifest.dependencies ?? {})) {
    await collectPackage({ name: dependency, from: sourcePackage, sourceRoot: root, workspaceRoot: root, destinationRoot, importerDestination: destination, target, temporaryRoot, seen })
  }
  const qrcodeDestination = join(targetRoot, 'scripts/node_modules')
  const qrcodeSeen = new Set()
  await collectPackage({ name: 'qrcode', from: root, sourceRoot: root, workspaceRoot: root, destinationRoot: qrcodeDestination, importerDestination: join(targetRoot, 'scripts'), target, temporaryRoot, seen: qrcodeSeen })
}

const DOWNLOAD_ATTEMPTS = 5
const RETRYABLE_DOWNLOAD_STATUS = new Set([408, 429, 500, 502, 503, 504])
const wait = ms => new Promise(resolve => setTimeout(resolve, ms))

function retryDelayMs(attempt, response) {
  const header = response?.headers.get('retry-after')
  if (header) {
    const seconds = Number(header)
    if (Number.isFinite(seconds) && seconds >= 0) return Math.min(seconds * 1000, 30_000)
    const date = Date.parse(header)
    if (!Number.isNaN(date)) return Math.min(Math.max(date - Date.now(), 0), 30_000)
  }
  return Math.min(500 * 2 ** (attempt - 1), 8_000)
}

export async function fetchBytes(url) {
  let lastError
  for (let attempt = 1; attempt <= DOWNLOAD_ATTEMPTS; attempt++) {
    let response
    try {
      response = await fetch(url)
    } catch (error) {
      lastError = error
      if (attempt === DOWNLOAD_ATTEMPTS) throw error
      await wait(retryDelayMs(attempt))
      continue
    }
    if (response.ok) return Buffer.from(await response.arrayBuffer())
    lastError = new Error(`Download failed ${response.status}: ${url}`)
    if (!RETRYABLE_DOWNLOAD_STATUS.has(response.status) || attempt === DOWNLOAD_ATTEMPTS) throw lastError
    await wait(retryDelayMs(attempt, response))
  }
  throw lastError
}

export async function prepareRendererAssets(targetRoot, temporaryRoot, suppliedAssets) {
  const expectedAsset = key => ({
    url: `/renderer-assets/${CANVASKIT[key].path}`,
    sha256: CANVASKIT[key].sha256,
    size: CANVASKIT[key].size,
  })
  const expectedConfig = {
    schemaVersion: 1,
    renderer: 'canvaskit',
    fallback: 'error',
    canvaskit: {
      version: CANVASKIT_VERSION,
      variant: 'full',
      javascript: expectedAsset('javascript'),
      wasm: expectedAsset('wasm'),
      license: expectedAsset('license'),
      package: expectedAsset('package'),
    },
    font: { binary: expectedAsset('font'), license: expectedAsset('fontLicense') },
  }
  if (suppliedAssets) {
    await cp(resolve(suppliedAssets), join(targetRoot, 'artifacts/dual-renderer-dev-assets'), { recursive: true, dereference: true })
    const config = JSON.parse(await readFile(join(targetRoot, 'artifacts/dual-renderer-dev-assets/runtime-config.json'), 'utf8'))
    for (const value of Object.values(CANVASKIT)) {
      const bytes = await readFile(join(targetRoot, 'artifacts/dual-renderer-dev-assets', value.path))
      if (bytes.length !== value.size || sha256(bytes) !== value.sha256) throw new Error(`Renderer integrity mismatch: ${value.path}`)
    }
    if (!isDeepStrictEqual(config, expectedConfig)) {
      throw new Error('Renderer runtime-config.json does not match the bundled assets')
    }
    return
  }
  const archive = join(temporaryRoot, 'canvaskit.tgz')
  const archiveBytes = await fetchBytes(`https://registry.npmjs.org/canvaskit-wasm/-/canvaskit-wasm-${CANVASKIT_VERSION}.tgz`)
  await writeFile(archive, archiveBytes)
  extractArchive(archive, temporaryRoot)
  const output = join(targetRoot, 'artifacts/dual-renderer-dev-assets')
  for (const value of Object.values(CANVASKIT)) await mkdir(dirname(join(output, value.path)), { recursive: true })
  const canvasSource = join(temporaryRoot, 'package')
  for (const [name, value] of Object.entries(CANVASKIT)) {
    const source = name === 'font' || name === 'fontLicense'
      ? null
      : join(canvasSource, name === 'javascript' ? 'bin/full/canvaskit.js' : name === 'wasm' ? 'bin/full/canvaskit.wasm' : name === 'license' ? 'LICENSE' : 'package.json')
    if (source) await cp(source, join(output, value.path), { recursive: true, dereference: true })
  }
  const font = await fetchBytes('https://raw.githubusercontent.com/google/fonts/a85815a42757630ce188fdad368c2dfc444d4773/ofl/notosanssc/NotoSansSC%5Bwght%5D.ttf')
  const fontLicense = await fetchBytes('https://raw.githubusercontent.com/google/fonts/a85815a42757630ce188fdad368c2dfc444d4773/ofl/notosanssc/OFL.txt')
  await writeFile(join(output, CANVASKIT.font.path), font)
  await writeFile(join(output, CANVASKIT.fontLicense.path), fontLicense)
  await writeFile(join(output, 'runtime-config.json'), json(expectedConfig))
  for (const [name, value] of Object.entries(CANVASKIT)) {
    const bytes = await readFile(join(output, value.path))
    if (bytes.length !== value.size || sha256(bytes) !== value.sha256) throw new Error(`Renderer integrity mismatch: ${name}`)
  }
}

async function prepareNode(targetRoot, target, temporaryRoot, suppliedNode) {
  const info = NODE_TARGETS[target]
  const nodes = Array.isArray(info.node) ? info.node : [info.node]
  const destination = join(targetRoot, 'node')
  for (const [index, nodeTarget] of nodes.entries()) {
    let source
    if (suppliedNode && nodes.length === 1) {
      source = resolve(suppliedNode)
    } else {
      const archiveName = `node-v${NODE_VERSION}-${nodeTarget}.${info.archive}`
      const archive = join(temporaryRoot, archiveName)
      await writeFile(archive, await fetchBytes(`https://nodejs.org/dist/v${NODE_VERSION}/${archiveName}`))
      extractArchive(archive, temporaryRoot, { compressed: info.archive !== 'zip' })
      source = join(temporaryRoot, `node-v${NODE_VERSION}-${nodeTarget}`)
    }
    if (index === 0) await copyNodeRuntime(source, destination, info.archive === 'zip')
  }
  if (info.archive === 'zip') await writeFile(join(targetRoot, 'node-path.txt'), 'node.exe\n')
  else await writeFile(join(targetRoot, 'node-path.txt'), 'bin/node\n')
  await mkdir(join(targetRoot, 'LICENSES'), { recursive: true })
  const licenseNames = info.archive === 'zip'
    ? [['LICENSE', 'NODE.txt'], ['node_modules/corepack/LICENSE.md', 'COREPACK.txt'], ['node_modules/npm/LICENSE', 'NPM.txt']]
    : [['LICENSE', 'NODE.txt'], ['lib/node_modules/corepack/LICENSE.md', 'COREPACK.txt'], ['lib/node_modules/npm/LICENSE', 'NPM.txt']]
  for (const [sourcePath, destinationName] of licenseNames) {
    await cp(join(destination, sourcePath), join(targetRoot, 'LICENSES', destinationName))
  }
}

async function copyNodeRuntime(source, destination, windows) {
  await mkdir(destination, { recursive: true })
  const executable = windows ? 'node.exe' : 'bin/node'
  await mkdir(dirname(join(destination, executable)), { recursive: true })
  await cp(join(source, executable), join(destination, executable), { dereference: true })
  const moduleRoot = windows ? 'node_modules' : 'lib/node_modules'
  for (const name of ['corepack', 'npm']) {
    await cp(join(source, moduleRoot, name), join(destination, moduleRoot, name), { recursive: true, dereference: true })
  }
  if (windows) {
    for (const name of ['npm.cmd', 'npx.cmd']) {
      await cp(join(source, name), join(destination, name))
    }
  } else {
    for (const name of ['npm', 'npx']) {
      await cp(join(source, 'bin', name), join(destination, 'bin', name), { dereference: true })
    }
  }
  await cp(join(source, 'LICENSE'), join(destination, 'LICENSE'))
}

async function copyRuntimeSources(targetRoot) {
  const files = ['simulator-watch.ts', 'simulator-source-credit.ts', 'simulator-watch-diagnostics.ts', 'device-dev-server.ts', 'devtools-launcher.ts', 'devtools-launcher.html', 'devtools-compatibility.ts', 'devtools-renderer-pins.json', 'lib/devtools-update.ts', 'lib/devtools-launcher-state.ts']
  await mkdir(join(targetRoot, 'scripts'), { recursive: true })
  for (const file of files) {
    const destination = join(targetRoot, 'scripts', file)
    await mkdir(dirname(destination), { recursive: true })
    await cp(join(root, 'scripts', file), destination, { recursive: true, dereference: true })
  }
  const deviceHelpers = join(root, 'scripts/lib/device-dev')
  const helperFiles = (await readdir(deviceHelpers, { withFileTypes: true }))
    .filter(entry => entry.isFile() && entry.name.endsWith('.ts') && !entry.name.endsWith('.test.ts'))
  await mkdir(join(targetRoot, 'scripts/lib/device-dev'), { recursive: true })
  for (const entry of helperFiles) await cp(join(deviceHelpers, entry.name), join(targetRoot, 'scripts/lib/device-dev', entry.name))
  await cp(join(root, 'tools/devtools-release/README.md'), join(targetRoot, 'README.md'))
  await cp(join(root, 'tools/devtools-release/NOTICE.md'), join(targetRoot, 'NOTICE.md'))
  await cp(join(root, 'LICENSE'), join(targetRoot, 'LICENSE'))
  await mkdir(join(targetRoot, 'LICENSES'), { recursive: true })
  await cp(join(root, 'LICENSE'), join(targetRoot, 'LICENSES/WEAPP-CONTAINER-APACHE-2.0.txt'))
  await cp(join(targetRoot, 'artifacts/dual-renderer-dev-assets/vendor/canvaskit/LICENSE'), join(targetRoot, 'LICENSES/CANVASKIT.txt'))
  await cp(join(targetRoot, 'artifacts/dual-renderer-dev-assets/vendor/fonts/OFL.txt'), join(targetRoot, 'LICENSES/NOTO-SANS-SC-OFL.txt'))
}

async function writeLaunchers(targetRoot, target) {
  const windows = target.startsWith('windows-')
  await mkdir(join(targetRoot, 'bin'), { recursive: true })
  if (windows) {
    await writeFile(join(targetRoot, 'bin/weapp-devtools.cmd'), '@echo off\r\nif "%~1"=="" (\r\n  "%~dp0weapp-devtools-native.exe"\r\n  exit /b %errorlevel%\r\n)\r\nif "%~1"=="gui" (\r\n  "%~dp0weapp-devtools-native.exe"\r\n  exit /b %errorlevel%\r\n)\r\n"%~dp0..\\node\\node.exe" "%~dp0..\\scripts\\devtools-launcher.ts" %*\r\n')
    await writeFile(join(targetRoot, 'bin/pnpm.cmd'), '@echo off\r\n"%~dp0..\\node\\node.exe" "%~dp0..\\node\\node_modules\\corepack\\dist\\corepack.js" pnpm@12.11.2 %*\r\n')
    await writeFile(join(targetRoot, 'bin/weapp-devtools.vbs'), 'Set shell = CreateObject("WScript.Shell")\r\nroot = CreateObject("Scripting.FileSystemObject").GetParentFolderName(WScript.ScriptFullName)\r\ncommand = Chr(34) & root & "\\weapp-devtools-native.exe" & Chr(34)\r\nshell.Run command, 0, False\r\n')
  } else {
    const nodePath = target.startsWith('macos-') || target.startsWith('linux-') ? '../node/bin/node' : '../node/node'
    await writeFile(join(targetRoot, 'bin/weapp-devtools'), `#!/bin/sh\nset -eu\nHERE=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)\nif [ "$#" -eq 0 ] || [ "$1" = gui ]; then exec "$HERE/weapp-devtools-native"; fi\nexec "$HERE/${nodePath}" "$HERE/../scripts/devtools-launcher.ts" "$@"\n`, { mode: 0o755 })
    await writeFile(join(targetRoot, 'bin/pnpm'), '#!/bin/sh\nset -eu\nHERE=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)\nexec "$HERE/../node/bin/node" "$HERE/../node/lib/node_modules/corepack/dist/corepack.js" pnpm@12.11.2 "$@"\n', { mode: 0o755 })
  }
}

export async function collectLicenses(targetRoot) {
  const roots = ['node_modules', 'vendor/weapp-vite/node_modules']
  const copied = new Set()
  const visit = async directory => {
    let entries
    try { entries = await readdir(directory, { withFileTypes: true }) } catch { return }
    for (const entry of entries) {
      const path = join(directory, entry.name)
      if (!entry.isDirectory()) continue
      const manifestPath = join(path, 'package.json')
      try {
        const pkg = JSON.parse(await readFile(manifestPath, 'utf8'))
        if (pkg.name && !copied.has(path)) {
          copied.add(path)
          for (const file of await readdir(path, { withFileTypes: true })) {
            if (!file.isFile() || !/^(?:licen[cs]e|notice|copying)(?:\.|$)/i.test(file.name)) continue
            const relativePackage = relative(targetRoot, path).split(sep).join('/')
            const packageName = pkg.name.replaceAll('/', '+')
            const packageVersion = pkg.version || 'unknown'
            const packageHash = createHash('sha1').update(relativePackage).digest('hex').slice(0, 8)
            const destination = join(targetRoot, 'LICENSES/dependencies', `${packageName}-${packageVersion}-${packageHash}`, file.name)
            await mkdir(dirname(destination), { recursive: true })
            await cp(join(path, file.name), destination)
          }
        }
      } catch {}
      await visit(path)
    }
  }
  for (const directory of roots) await visit(join(targetRoot, directory))
}

async function inventory(targetRoot, metadata) {
  await writeFile(join(targetRoot, 'weapp-devtools.json'), json(metadata))
  const files = []
  const visit = async directory => {
    for (const entry of await readdir(directory, { withFileTypes: true })) {
      const path = join(directory, entry.name)
      if (entry.name === 'manifest.json' || entry.name === 'SHA256SUMS') continue
      if (entry.isDirectory()) await visit(path)
      else if (entry.isFile()) {
        const bytes = await readFile(path)
        files.push({ path: relative(targetRoot, path).split(sep).join('/'), size: bytes.length, sha256: sha256(bytes) })
      }
    }
  }
  await visit(targetRoot)
  files.sort((a, b) => a.path.localeCompare(b.path))
  const manifest = { schemaVersion: 1, ...metadata, files }
  await writeFile(join(targetRoot, 'manifest.json'), json(manifest))
  await writeFile(join(targetRoot, 'SHA256SUMS'), `${files.map(file => `${file.sha256}  ${file.path}`).join('\n')}\n`)
  return manifest
}

export async function createArchive(source, output, target) {
  const parent = dirname(output)
  await mkdir(parent, { recursive: true })
  if (target.startsWith('windows-')) {
    const quotePowerShell = value => `'${value.replaceAll("'", "''")}'`
    const sourcePath = join(parent, basename(source))
    const script = `Compress-Archive -LiteralPath ${quotePowerShell(sourcePath)} -DestinationPath ${quotePowerShell(resolve(output))} -CompressionLevel Optimal`
    run('powershell.exe', ['-NoProfile', '-NonInteractive', '-Command', script], parent)
  } else {
    run('tar', ['-czf', output, basename(source)], parent)
  }
}

export async function packageDevtools({ target, output, version = '0.1.0-preview.7.1', simulatorBinary, nativeLauncherBinary, nodeDistribution, rendererAssets }) {
  if (!NODE_TARGETS[target]) throw new Error(`Unsupported target ${target}`)
  const staging = resolve(output)
  const temporaryRoot = `${staging}.tmp`
  await rm(staging, { recursive: true, force: true })
  await rm(temporaryRoot, { recursive: true, force: true })
  await mkdir(staging, { recursive: true })
  await mkdir(temporaryRoot, { recursive: true })
  const windows = target.startsWith('windows-')
  const binaryName = windows ? 'weapp-simulator.exe' : 'weapp-simulator'
  const nativeLauncherName = windows ? 'weapp-devtools-native.exe' : 'weapp-devtools-native'
  if (!simulatorBinary) throw new Error('--simulator-bin is required')
  if (!nativeLauncherBinary) throw new Error('--native-launcher-bin is required')
  await mkdir(join(staging, 'bin'), { recursive: true })
  await cp(resolve(simulatorBinary), join(staging, 'bin', binaryName), { recursive: true, dereference: true })
  await cp(resolve(nativeLauncherBinary), join(staging, 'bin', nativeLauncherName), { recursive: true, dereference: true })
  if (!windows) {
    await run('chmod', ['755', join(staging, 'bin', binaryName)])
    await run('chmod', ['755', join(staging, 'bin', nativeLauncherName)])
  }
  await prepareRendererAssets(staging, temporaryRoot, rendererAssets)
  await copyRuntimeSources(staging)
  await copyManifestPacker(staging, NODE_TARGETS[target], temporaryRoot)
  await copyCompiler(staging, NODE_TARGETS[target], temporaryRoot)
  await collectLicenses(staging)
  await prepareNode(staging, target, temporaryRoot, nodeDistribution)
  await writeLaunchers(staging, target)
  const metadata = {
    schemaVersion: 1, name: 'weapp-container-devtools', version, target, arch: NODE_TARGETS[target].cpu,
    sourceCommit: run('git', ['rev-parse', 'HEAD']), weappViteCommit: COMPILER_COMMIT,
    weappViteVersion: DEVTOOLS_COMPATIBILITY.compiler.version, nodeVersion: NODE_VERSION, canvaskitVersion: CANVASKIT_VERSION,
    packageManager: 'pnpm@12.11.2',
    channel: version.includes('-preview') ? 'preview' : 'stable',
    compatibility: compatibilityMetadata(),
    update: {
      manifestUrl: process.env.WEAPP_DEVTOOLS_UPDATE_MANIFEST_URL || null,
      publicKey: process.env.WEAPP_DEVTOOLS_UPDATE_PUBLIC_KEY || null,
    },
    entrypoints: { gui: target.startsWith('windows-') ? 'bin/weapp-devtools.cmd' : 'bin/weapp-devtools', cli: 'bin/weapp-simulator' },
  }
  await preparePlatformPayload({ target, source: staging, version })
  const manifest = await inventory(staging, metadata)
  const archive = target.startsWith('windows-') ? `${staging}.zip` : `${staging}.tar.gz`
  const sourceDirectory = staging.endsWith('/') ? staging.slice(0, -1) : staging
  try {
    await createArchive(sourceDirectory, archive, target)
    const installer = await createPlatformInstaller({
      target,
      source: sourceDirectory,
      output: staging,
      version,
      iconPath: join(root, 'assets/brand/png/weapp-container-avatar-1024.png'),
    })
    return { archive, installer, directory: staging, manifest }
  } finally {
    await rm(temporaryRoot, { recursive: true, force: true })
  }
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const args = process.argv.slice(2)
  try {
    const result = await packageDevtools({
      target: option(args, '--target'), output: option(args, '--output', resolve(root, 'artifacts/devtools-release')), version: option(args, '--version', '0.1.0-preview.7.1'), simulatorBinary: option(args, '--simulator-bin'),
      nativeLauncherBinary: option(args, '--native-launcher-bin'), nodeDistribution: option(args, '--node-dist'), rendererAssets: option(args, '--renderer-assets'),
    })
    process.stdout.write(`${JSON.stringify({ archive: result.archive, installer: result.installer, directory: result.directory, files: result.manifest.files.length }, null, 2)}\n`)
  } catch (error) { console.error(error.message); process.exitCode = 1 }
}
