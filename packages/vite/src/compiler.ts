import type { ArtifactFactory, ArtifactWatcher, ContainerArtifact } from '@weapp-container/node/artifact'
import { disposeOwnedArtifact, packArtifact } from '@weapp-container/node/artifact'
import type { FSWatcher } from 'node:fs'
import { watch } from 'node:fs'
import { access, readFile } from 'node:fs/promises'
import { dirname, join, resolve } from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'
import { resolve as resolveImport } from 'import-meta-resolve'
import type { WeappViteArtifactWatcher, WeappViteBuildOptions, WeappViteCompiledArtifact, WeappViteTestCompiler } from './types.ts'

const compilerModule = 'weapp-vite/test'

/** weapp-vite versions this release will load. The bundled compiler is the same version. */
export const weappViteRange = '7.14.0'

interface ProjectConfig {
  compileType?: string
  miniprogramRoot?: string
  srcMiniprogramRoot?: string
}

function errorCode(error: unknown) {
  return error && typeof error === 'object' && 'code' in error ? (error as { code?: unknown }).code : undefined
}

async function exists(path: string) {
  try {
    await access(path)
    return true
  } catch (error) {
    if (errorCode(error) === 'ENOENT') return false
    throw error
  }
}

async function readProjectConfig(projectPath: string): Promise<ProjectConfig> {
  try {
    return JSON.parse(await readFile(join(projectPath, 'project.config.json'), 'utf8')) as ProjectConfig
  } catch (error) {
    if (errorCode(error) === 'ENOENT') return {}
    throw error
  }
}

function sourceDirectory(projectPath: string, config: ProjectConfig) {
  return resolve(projectPath, config.srcMiniprogramRoot ?? config.miniprogramRoot ?? '.')
}

export async function isMiniGameProject(projectPath: string) {
  const root = resolve(projectPath)
  const config = await readProjectConfig(root)
  if (config.compileType === 'game') return true
  const source = sourceDirectory(root, config)
  return await exists(join(source, 'game.json')) && !await exists(join(source, 'app.json'))
}

async function packMode(projectPath: string, outputPath: string): Promise<'game' | 'app'> {
  if (await isMiniGameProject(projectPath)) return 'game'
  const output = resolve(outputPath)
  if (await exists(join(output, 'game.json')) && !await exists(join(output, 'app.json'))) return 'game'
  return 'app'
}

async function nativeMiniProgramRoot(projectPath: string) {
  const config = await readProjectConfig(projectPath)
  if (config.miniprogramRoot || config.srcMiniprogramRoot) return undefined
  if (await isMiniGameProject(projectPath)) return undefined
  const source = sourceDirectory(projectPath, config)
  if (await exists(join(source, 'app.json')) && await exists(join(source, 'app.js'))) return source
  return undefined
}

async function requireGameEntry(source: string) {
  if (!await exists(join(source, 'game.js'))) {
    throw new Error(`Mini-game entry game.js is missing in ${source}. Build the game before packing.`)
  }
}

export async function packCompiledOutput(input: {
  projectPath: string
  miniprogramRootPath: string
  appConfigPath?: string
}): Promise<ContainerArtifact> {
  const projectPath = resolve(input.projectPath)
  const miniprogramRootPath = resolve(projectPath, input.miniprogramRootPath)
  const mode = await packMode(projectPath, miniprogramRootPath)
  if (mode === 'game') await requireGameEntry(miniprogramRootPath)
  return packArtifact({
    projectPath,
    miniprogramRootPath,
    ...(input.appConfigPath === undefined ? {} : { appConfigPath: input.appConfigPath }),
  }, mode === 'game' ? { mode: 'game' } : {})
}

interface CompilerManifest {
  name?: string
  version?: string
}

function parseVersion(version: string) {
  const match = /^(\d+)\.(\d+)\.(\d+)$/u.exec(version)
  if (!match) return undefined
  return [Number(match[1]), Number(match[2]), Number(match[3])] as const
}

function compareVersion(left: readonly [number, number, number], right: readonly [number, number, number]) {
  for (let index = 0; index < 3; index++) {
    if (left[index] !== right[index]) return left[index]! - right[index]!
  }
  return 0
}

export function satisfiesWeappViteRange(version: string, range = weappViteRange) {
  const parsed = parseVersion(version)
  if (!parsed) return false
  if (/^\d+\.\d+\.\d+$/u.test(range)) return version === range
  for (const part of range.split(/\s+/u)) {
    const match = /^(>=|<=|>|<)(\d+\.\d+\.\d+)$/u.exec(part)
    const bound = match ? parseVersion(match[2]!) : undefined
    if (!match || !bound) return false
    const compared = compareVersion(parsed, bound)
    if (match[1] === '>=' && compared < 0) return false
    if (match[1] === '<=' && compared > 0) return false
    if (match[1] === '>' && compared <= 0) return false
    if (match[1] === '<' && compared >= 0) return false
  }
  return true
}

function incompatibleCompiler(version: string | undefined, source: 'project' | 'bundled') {
  const found = version && version.length > 0 ? version : 'an undeclared version'
  const subject = source === 'project' ? `Project weapp-vite ${found}` : `Bundled weapp-vite ${found}`
  return new Error(`${subject} is outside the weapp-vite range ${weappViteRange} supported by this @weapp-container/vite. Upgrade @weapp-container/vite to a release that supports this weapp-vite.`)
}

async function readManifest(packageJsonPath: string): Promise<CompilerManifest | undefined> {
  try {
    return JSON.parse(await readFile(packageJsonPath, 'utf8')) as CompilerManifest
  } catch (error) {
    if (errorCode(error) === 'ENOENT') return undefined
    throw error
  }
}

async function manifestFromEntry(entryUrl: string) {
  let directory = dirname(fileURLToPath(entryUrl))
  for (let depth = 0; depth < 6; depth++) {
    const manifest = await readManifest(join(directory, 'package.json'))
    if (manifest?.name === 'weapp-vite') return manifest
    const parent = dirname(directory)
    if (parent === directory) break
    directory = parent
  }
  return undefined
}

async function resolveCompilerManifest(parent: string) {
  try {
    const manifestUrl = resolveImport('weapp-vite/package.json', parent)
    return await readManifest(fileURLToPath(manifestUrl))
  } catch (error) {
    if (errorCode(error) === 'ERR_MODULE_NOT_FOUND') return undefined
    if (errorCode(error) !== 'ERR_PACKAGE_PATH_NOT_EXPORTED') throw error
  }
  try {
    return await manifestFromEntry(resolveImport(compilerModule, parent))
  } catch (error) {
    if (errorCode(error) === 'ERR_MODULE_NOT_FOUND' || errorCode(error) === 'ERR_PACKAGE_PATH_NOT_EXPORTED') return undefined
    throw error
  }
}

async function loadCompiler(options: WeappViteBuildOptions): Promise<WeappViteTestCompiler> {
  const cwd = resolve(options.cwd ?? process.cwd())
  const projectParent = pathToFileURL(resolve(cwd, 'package.json')).href
  const projectManifest = await resolveCompilerManifest(projectParent)
  const parent = projectManifest ? projectParent : import.meta.url
  const manifest = projectManifest ?? await resolveCompilerManifest(import.meta.url)
  if (!manifest || !satisfiesWeappViteRange(manifest.version ?? '')) {
    throw incompatibleCompiler(manifest?.version, projectManifest ? 'project' : 'bundled')
  }
  try {
    const compilerUrl = resolveImport(compilerModule, parent)
    return await import(compilerUrl) as WeappViteTestCompiler
  } catch (error) {
    throw new Error('The default artifact compiler requires weapp-vite with the "./test" export. @weapp-container/vite includes weapp-vite; a project installation is used when its version is inside the supported range. Pass an artifact factory to use another compiler.', { cause: error })
  }
}

async function pack(compiled: WeappViteCompiledArtifact): Promise<ContainerArtifact> {
  return packCompiledOutput({
    projectPath: compiled.projectPath,
    miniprogramRootPath: compiled.miniprogramRootPath,
    appConfigPath: compiled.appConfigPath,
  })
}

function ignoredWatchPath(filename: string | null) {
  if (!filename) return false
  return filename.replaceAll('\\', '/').split('/').some(segment =>
    segment === 'node_modules' || segment === '.git' || segment === '.weapp-vite' || segment === '.weapp-container')
}

async function watchPackedSource(
  projectPath: string,
  source: string,
  startupFailure: string,
  hooks: { onRebuilt: (artifact: ContainerArtifact) => void | Promise<void>; onError: (error: unknown) => void },
): Promise<ArtifactWatcher> {
  const generations = new Set<ContainerArtifact>()
  let closed = false
  let timer: ReturnType<typeof setTimeout> | undefined
  let watcher: FSWatcher | undefined
  const publish = async () => {
    const artifact = await packCompiledOutput({ projectPath, miniprogramRootPath: source })
    generations.add(artifact)
    if (!closed) await hooks.onRebuilt(artifact)
    return artifact
  }
  try {
    const artifact = await packCompiledOutput({ projectPath, miniprogramRootPath: source })
    generations.add(artifact)
    watcher = watch(source, { recursive: true }, (_event, filename) => {
      if (closed || ignoredWatchPath(filename)) return
      if (timer) clearTimeout(timer)
      timer = setTimeout(() => {
        timer = undefined
        publish().catch(error => { if (!closed) hooks.onError(error) })
      }, 20)
    })
    return {
      artifact,
      generations,
      close: () => {
        closed = true
        if (timer) clearTimeout(timer)
        watcher?.close()
      },
    }
  } catch (error) {
    const errors = [error]
    try { watcher?.close() }
    catch (closeError) { errors.push(closeError) }
    for (const artifact of generations) {
      try { await disposeOwnedArtifact(artifact) }
      catch (disposeError) { errors.push(disposeError) }
    }
    if (errors.length > 1) throw new AggregateError(errors, startupFailure)
    throw error
  }
}

async function watchGame(
  projectPath: string,
  hooks: { onRebuilt: (artifact: ContainerArtifact) => void | Promise<void>; onError: (error: unknown) => void },
): Promise<ArtifactWatcher> {
  const config = await readProjectConfig(projectPath)
  return watchPackedSource(
    projectPath,
    sourceDirectory(projectPath, config),
    'Mini-game artifact watcher startup failed',
    hooks,
  )
}

async function watchNativeMiniProgram(
  projectPath: string,
  source: string,
  hooks: { onRebuilt: (artifact: ContainerArtifact) => void | Promise<void>; onError: (error: unknown) => void },
): Promise<ArtifactWatcher> {
  return watchPackedSource(projectPath, source, 'Native mini-program artifact watcher startup failed', hooks)
}

export function createWeappViteArtifactFactory(
  options: WeappViteBuildOptions = {},
  compiler?: WeappViteTestCompiler,
): ArtifactFactory {
  let compilerPromise: Promise<WeappViteTestCompiler> | undefined
  const getCompiler = () => compilerPromise ??= compiler ? Promise.resolve(compiler) : loadCompiler(options)
  const projectPath = () => resolve(options.cwd ?? process.cwd())

  return {
    async build() {
      if (!compiler && await isMiniGameProject(projectPath())) {
        const config = await readProjectConfig(projectPath())
        return packCompiledOutput({
          projectPath: projectPath(),
          miniprogramRootPath: sourceDirectory(projectPath(), config),
        })
      }
      const nativeRoot = compiler ? undefined : await nativeMiniProgramRoot(projectPath())
      if (nativeRoot) {
        return packCompiledOutput({
          projectPath: projectPath(),
          miniprogramRootPath: nativeRoot,
        })
      }
      const artifactCompiler = await getCompiler()
      return pack(await artifactCompiler.buildTestArtifact(options))
    },
    async watch(hooks): Promise<ArtifactWatcher> {
      if (!compiler && await isMiniGameProject(projectPath())) return watchGame(projectPath(), hooks)
      const nativeRoot = compiler ? undefined : await nativeMiniProgramRoot(projectPath())
      if (nativeRoot) return watchNativeMiniProgram(projectPath(), nativeRoot, hooks)
      const artifactCompiler = await getCompiler()
      const generations = new Set<ContainerArtifact>()
      let watcher: WeappViteArtifactWatcher | undefined
      try {
        const compiledWatcher = await artifactCompiler.watchTestArtifact({
          ...options,
          onError: hooks.onError,
          onRebuilt: async compiled => {
            const artifact = await pack(compiled)
            generations.add(artifact)
            await hooks.onRebuilt(artifact)
          },
        })
        watcher = compiledWatcher
        const artifact = await pack(compiledWatcher.artifact)
        generations.add(artifact)
        return { artifact, generations, close: () => compiledWatcher.close() }
      } catch (error) {
        const errors = [error]
        try {
          await watcher?.close()
        } catch (closeError) {
          errors.push(closeError)
        }
        for (const artifact of generations) {
          try {
            await disposeOwnedArtifact(artifact)
          } catch (disposeError) {
            errors.push(disposeError)
          }
        }
        if (errors.length > 1) {
          throw new AggregateError(errors, 'Weapp Vite artifact watcher startup failed')
        }
        throw error
      }
    },
  }
}
