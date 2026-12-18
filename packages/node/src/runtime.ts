import { createHash } from 'node:crypto'
import { readFileSync, realpathSync, statSync } from 'node:fs'
import { createRequire } from 'node:module'
import { dirname, isAbsolute, relative, resolve, sep } from 'node:path'
import { runtimePackageName } from './runtime-package.ts'

export interface RuntimeTools {
  packageName: string
  sourceCommit: string
  testHost: string
  simulator: string
  rendererAssets: string
}

interface RuntimeFile {
  path: string
  bytes: number
  sha256: string
}

/** Resolve the installed, platform-specific tools without consulting a checkout or PATH. */
export function resolveRuntimeTools(options: { manifestPath?: string } = {}): RuntimeTools {
  const report = process.report?.getReport?.() as { header?: { glibcVersionRuntime?: string } } | undefined
  const libc = process.platform === 'linux' && !report?.header?.glibcVersionRuntime ? 'musl' : 'glibc'
  const packageName = runtimePackageName(process.platform, process.arch, libc)
  let manifestPath: string
  try {
    manifestPath = options.manifestPath ?? createRequire(import.meta.url).resolve(`${packageName}/runtime.json`)
  } catch (cause) {
    throw Object.assign(new Error(`Install ${packageName} with optional dependencies enabled to use preview.`, { cause }), { code: 'ERR_RUNTIME_UNAVAILABLE' })
  }
  try {
    const root = realpathSync(dirname(manifestPath))
    const manifest = JSON.parse(readFileSync(manifestPath, 'utf8'))
    const pkg = JSON.parse(readFileSync(resolve(root, 'package.json'), 'utf8'))
    if (manifest.schemaVersion !== 1 || manifest.packageName !== packageName || pkg.name !== packageName ||
      manifest.version !== pkg.version || manifest.sourceDirty !== false || !/^[a-f0-9]{40}$/.test(manifest.sourceCommit)) {
      throw new Error('Unsupported runtime metadata or source identity')
    }
    const pathInPackage = (value: unknown) => {
      if (typeof value !== 'string' || !value || isAbsolute(value)) throw new Error('Invalid runtime resource path')
      const path = realpathSync(resolve(root, value))
      const suffix = relative(root, path)
      if (suffix === '..' || suffix.startsWith(`..${sep}`) || isAbsolute(suffix)) throw new Error('Runtime resource escapes its package')
      return path
    }
    const verifiedFile = (entry: RuntimeFile) => {
      const path = pathInPackage(entry?.path)
      const bytes = readFileSync(path)
      if (!Number.isSafeInteger(entry.bytes) || bytes.length !== entry.bytes || createHash('sha256').update(bytes).digest('hex') !== entry.sha256) {
        throw new Error(`Runtime integrity mismatch for ${entry.path}`)
      }
      return path
    }
    const executable = (name: string) => {
      const path = verifiedFile(manifest.executables?.[name])
      if (process.platform !== 'win32' && !(statSync(path).mode & 0o111)) throw new Error(`Runtime executable permission missing for ${name}`)
      return path
    }
    const rendererAssets = pathInPackage(manifest.rendererAssets)
    if (!statSync(rendererAssets).isDirectory()) throw new Error('Renderer assets are unavailable')
    if (!Array.isArray(manifest.resources) || manifest.resources.length === 0) throw new Error('Runtime resource integrity metadata is missing')
    const resources: RuntimeFile[] = manifest.resources
    for (const resource of resources) verifiedFile(resource)
    const configEntry = resources.find(resource => pathInPackage(resource.path) === resolve(rendererAssets, 'runtime-config.json'))
    if (!configEntry) throw new Error('Renderer configuration metadata is missing')
    const config = JSON.parse(readFileSync(verifiedFile(configEntry), 'utf8'))
    if (config.schemaVersion !== 1 || config.renderer !== 'canvaskit' || config.fallback !== 'error') throw new Error('Unsupported renderer configuration')
    for (const asset of [config.canvaskit?.javascript, config.canvaskit?.wasm, config.canvaskit?.license, config.canvaskit?.package, config.font?.binary, config.font?.license]) {
      if (!asset || typeof asset.url !== 'string' || !asset.url.startsWith('/renderer-assets/')) throw new Error('Renderer asset metadata is missing')
      const expected = resolve(rendererAssets, asset.url.slice('/renderer-assets/'.length))
      const resource = resources.find(entry => pathInPackage(entry.path) === expected)
      if (!resource || resource.bytes !== asset.size || resource.sha256 !== asset.sha256) throw new Error('Renderer asset is absent from integrity metadata')
    }
    return { packageName, sourceCommit: manifest.sourceCommit, testHost: executable('testHost'), simulator: executable('simulator'), rendererAssets }
  } catch (cause) {
    throw Object.assign(new Error(`Invalid ${packageName} installation. Reinstall the package. ${cause instanceof Error ? cause.message : cause}`, { cause }), { code: 'ERR_RUNTIME_INTEGRITY' })
  }
}
