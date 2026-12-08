import { readFile, stat } from 'node:fs/promises'
import { glob } from 'node:fs/promises'
import { dirname, join, resolve } from 'node:path'
import process from 'node:process'
import { fileURLToPath, pathToFileURL } from 'node:url'

type PackageManifest = {
  name?: unknown
  private?: unknown
  version?: unknown
  main?: unknown
  module?: unknown
  types?: unknown
  exports?: unknown
  bin?: unknown
  files?: unknown
  scripts?: Record<string, unknown>
}

type PackageReport = {
  name: string
  path: string
  kind: 'tsdown' | 'cargo'
  errors: string[]
}

export type BuildBoundaryReport = {
  status: 'passed' | 'failed'
  packages: PackageReport[]
  cargoHelpers: Array<{ path: string; errors: string[] }>
  errors: string[]
}

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..')

async function exists(path: string): Promise<boolean> {
  try {
    await stat(path)
    return true
  } catch {
    return false
  }
}

async function isFile(path: string): Promise<boolean> {
  try {
    return (await stat(path)).isFile()
  } catch {
    return false
  }
}

async function json(path: string): Promise<PackageManifest> {
  return JSON.parse(await readFile(path, 'utf8')) as PackageManifest
}

async function packageManifests(root: string): Promise<Array<{ path: string; manifest: PackageManifest }>> {
  const paths: string[] = []
  for await (const pattern of ['packages/*/package.json', 'packages/runtime/*/package.json']) {
    for await (const path of glob(pattern, { cwd: root })) paths.push(path)
  }
  for await (const path of glob('tools/*/package.json', { cwd: root })) paths.push(path)
  return (await Promise.all([...new Set(paths)].sort().map(async path => ({ path, manifest: await json(join(root, path)) })))).sort((a, b) => a.path.localeCompare(b.path))
}

function isPublicPackage(manifest: PackageManifest): manifest is PackageManifest & { name: string } {
  return manifest.private !== true && typeof manifest.name === 'string' && manifest.name.startsWith('@weapp-container/')
}

function isRuntimePackage(name: string): boolean {
  return name.startsWith('@weapp-container/runtime-')
}

function strings(value: unknown): string[] {
  if (typeof value === 'string') return [value]
  if (Array.isArray(value)) return value.flatMap(strings)
  if (value && typeof value === 'object') return Object.values(value).flatMap(strings)
  return []
}

function hasTsdownCommand(command: unknown): boolean {
  if (typeof command !== 'string') return false
  return command.split(/\s*(?:&&|;)\s*/u).some(part => /^(?:pnpm\s+exec\s+)?tsdown(?:\s|$)/u.test(part.trim()))
}

async function sourceFiles(packageRoot: string): Promise<string[]> {
  const files: string[] = []
  for await (const path of glob('src/**/*.ts', { cwd: packageRoot })) files.push(path)
  for await (const path of glob('src/**/*.tsx', { cwd: packageRoot })) files.push(path)
  return files
}

async function inspectTsdownPackage(root: string, path: string, manifest: PackageManifest & { name: string }, built: boolean): Promise<PackageReport> {
  const packageRoot = join(root, dirname(path))
  const errors: string[] = []
  const scripts = manifest.scripts ?? {}
  const build = scripts.build
  const prepack = scripts.prepack
  const configPath = join(packageRoot, 'tsdown.config.ts')
  const config = await exists(configPath) ? await readFile(configPath, 'utf8') : ''
  const sources = await sourceFiles(packageRoot)

  if (!hasTsdownCommand(build)) errors.push('build script must invoke tsdown')
  if (typeof prepack !== 'string' || !/\bpnpm\s+(?:run\s+)?build\b/u.test(prepack)) errors.push('prepack must run the package build')
  if (!await exists(configPath)) errors.push('tsdown.config.ts is missing')
  if (config && !/from\s+['"]tsdown['"]/u.test(config)) errors.push('tsdown.config.ts must import tsdown')
  if (sources.length === 0) errors.push('publishable TypeScript package must contain src/**/*.ts')
  if (!Array.isArray(manifest.files) || !manifest.files.includes('dist')) errors.push('files must include dist')

  const entryPoints = strings([manifest.main, manifest.module, manifest.types, manifest.exports, manifest.bin])
  const invalidEntryPoints = entryPoints.filter(entry => !entry.startsWith('./dist/') && !entry.startsWith('dist/'))
  if (invalidEntryPoints.length > 0) errors.push(`package entry points must target dist: ${invalidEntryPoints.join(', ')}`)
  if (built) {
    for (const entry of entryPoints) {
      if (entry.startsWith('./dist/') || entry.startsWith('dist/')) {
        if (!await isFile(resolve(packageRoot, entry))) errors.push(`built package entry point is missing: ${entry}`)
      }
    }
  }

  if (config) {
    try {
      const imported = await import(pathToFileURL(configPath).href) as { default?: unknown }
      const configs = Array.isArray(imported.default) ? imported.default : [imported.default]
      const entries = configs.flatMap(value => {
        if (!value || typeof value !== 'object' || !('entry' in value)) return []
        return strings(value.entry)
      })
      if (entries.length === 0) errors.push('tsdown.config.ts must declare entry points')
      for (const entry of entries) {
        if (!/\.tsx?$/u.test(entry)) errors.push(`tsdown entry must be TypeScript: ${entry}`)
        if (!await isFile(resolve(packageRoot, entry))) errors.push(`tsdown entry is missing: ${entry}`)
      }
    } catch (error) {
      errors.push(`tsdown.config.ts cannot be loaded: ${error instanceof Error ? error.message : String(error)}`)
    }
  }

  return { name: manifest.name, path, kind: 'tsdown', errors }
}

async function inspectCargoPackage(path: string, manifest: PackageManifest & { name: string }): Promise<PackageReport> {
  const errors: string[] = []
  const scripts = manifest.scripts ?? {}
  if (typeof manifest.main !== 'string' || !manifest.main.startsWith('bin/')) errors.push('runtime main must target bin/')
  if (typeof scripts.prepack !== 'string' || !scripts.prepack.includes('check.mjs')) errors.push('runtime package must validate its binary in prepack')
  if (!Array.isArray(manifest.files) || !manifest.files.includes('bin') || !manifest.files.includes('runtime.json')) errors.push('runtime package files must include bin and runtime.json')
  return { name: manifest.name, path, kind: 'cargo', errors }
}

async function inspectCargoHelpers(root: string): Promise<Array<{ path: string; errors: string[] }>> {
  const reports: Array<{ path: string; errors: string[] }> = []
  for await (const path of glob('crates/**/build-support/*.ts', { cwd: root })) {
    const source = await readFile(join(root, path), 'utf8')
    const errors: string[] = []
    if (!/from\s+['"]tsdown['"]/u.test(source)) errors.push('Cargo TypeScript helper must import tsdown')
    if (!/\bbuild\s*\(/u.test(source)) errors.push('Cargo TypeScript helper must call tsdown build')
    reports.push({ path, errors })
  }
  return reports.sort((a, b) => a.path.localeCompare(b.path))
}

export async function inspectBuildBoundaries(root = ROOT, options: { built?: boolean } = {}): Promise<BuildBoundaryReport> {
  const packages: PackageReport[] = []
  const discoveryErrors: string[] = []
  for (const { path, manifest } of await packageManifests(root)) {
    if (!isPublicPackage(manifest)) continue
    try {
      packages.push(isRuntimePackage(manifest.name)
        ? await inspectCargoPackage(path, manifest)
        : await inspectTsdownPackage(root, path, manifest, options.built ?? false))
    } catch (error) {
      discoveryErrors.push(`${path}: ${error instanceof Error ? error.message : String(error)}`)
    }
  }

  const cargoHelpers = await inspectCargoHelpers(root)
  const errors = [
    ...discoveryErrors,
    ...packages.flatMap(report => report.errors.map(error => `${report.path}: ${error}`)),
    ...cargoHelpers.flatMap(report => report.errors.map(error => `${report.path}: ${error}`)),
  ]
  return { status: errors.length === 0 ? 'passed' : 'failed', packages, cargoHelpers, errors }
}

export async function runBuildBoundaryCheck(options: { root?: string; built?: boolean; json?: boolean } = {}): Promise<BuildBoundaryReport> {
  const report = await inspectBuildBoundaries(options.root, { built: options.built })
  const output = options.json
    ? JSON.stringify(report, null, 2)
    : report.status === 'passed'
      ? `Build boundaries accepted: ${report.packages.length} public packages and ${report.cargoHelpers.length} Cargo TypeScript helpers.\n`
      : `Build boundary violations:\n${report.errors.map(error => `- ${error}`).join('\n')}\n`
  process.stdout.write(output)
  return report
}

if (process.argv[1] && pathToFileURL(resolve(process.argv[1])).href === import.meta.url) {
  const report = await runBuildBoundaryCheck({ built: process.argv.includes('--built'), json: process.argv.includes('--json') })
  if (report.status !== 'passed') process.exitCode = 1
}
