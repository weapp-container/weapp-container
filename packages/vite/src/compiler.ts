import type { ArtifactFactory, ArtifactWatcher, ContainerArtifact } from '@weapp-container/node/artifact'
import { disposeOwnedArtifact, packArtifact } from '@weapp-container/node/artifact'
import type { FSWatcher } from 'node:fs'
import { watch } from 'node:fs'
import { access, readFile } from 'node:fs/promises'
import { join, resolve } from 'node:path'
import { pathToFileURL } from 'node:url'
import { resolve as resolveImport } from 'import-meta-resolve'
import type { WeappViteArtifactWatcher, WeappViteBuildOptions, WeappViteCompiledArtifact, WeappViteTestCompiler } from './types.ts'

const compilerModule = 'weapp-vite/test'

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

export async function packCompiledOutput(input: {
  projectPath: string
  miniprogramRootPath: string
  appConfigPath?: string
}): Promise<ContainerArtifact> {
  const projectPath = resolve(input.projectPath)
  const miniprogramRootPath = resolve(projectPath, input.miniprogramRootPath)
  const mode = await packMode(projectPath, miniprogramRootPath)
  return packArtifact({
    projectPath,
    miniprogramRootPath,
    ...(input.appConfigPath === undefined ? {} : { appConfigPath: input.appConfigPath }),
  }, mode === 'game' ? { mode: 'game' } : {})
}

async function loadCompiler(options: WeappViteBuildOptions): Promise<WeappViteTestCompiler> {
  const cwd = resolve(options.cwd ?? process.cwd())
  const projectParent = pathToFileURL(resolve(cwd, 'package.json')).href
  let parent = import.meta.url
  try {
    resolveImport('weapp-vite/package.json', projectParent)
    parent = projectParent
  } catch (error) {
    // A project copy that omits the package.json subpath is still that project's compiler.
    if (errorCode(error) === 'ERR_PACKAGE_PATH_NOT_EXPORTED') parent = projectParent
    else if (errorCode(error) !== 'ERR_MODULE_NOT_FOUND') throw error
  }
  try {
    const compilerUrl = resolveImport(compilerModule, parent)
    return await import(compilerUrl) as WeappViteTestCompiler
  } catch (error) {
    throw new Error('The default artifact compiler requires weapp-vite with the "./test" export. @weapp-container/vite includes weapp-vite; a project installation is used when the mini-program depends on its own copy. Pass an artifact factory to use another compiler.', { cause: error })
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

async function watchGame(
  projectPath: string,
  hooks: { onRebuilt: (artifact: ContainerArtifact) => void | Promise<void>; onError: (error: unknown) => void },
): Promise<ArtifactWatcher> {
  const generations = new Set<ContainerArtifact>()
  const config = await readProjectConfig(projectPath)
  const source = sourceDirectory(projectPath, config)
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
    if (errors.length > 1) throw new AggregateError(errors, 'Mini-game artifact watcher startup failed')
    throw error
  }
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
      const artifactCompiler = await getCompiler()
      return pack(await artifactCompiler.buildTestArtifact(options))
    },
    async watch(hooks): Promise<ArtifactWatcher> {
      if (!compiler && await isMiniGameProject(projectPath())) return watchGame(projectPath(), hooks)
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
