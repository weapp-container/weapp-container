import { glob, readFile, stat } from 'node:fs/promises'
import { dirname, join, resolve } from 'node:path'
import process from 'node:process'
import { fileURLToPath, pathToFileURL } from 'node:url'
import { TEST_RUNTIME_TARGETS } from './lib/test-runtime-targets.ts'

type PackageManifest = {
  name?: unknown
  private?: unknown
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
  rustGuestGenerator?: { path: string; errors: string[] }
  errors: string[]
}

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..')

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
  const patterns = ['packages/*/package.json', 'packages/runtime/*/package.json', 'tools/*/package.json']
  for await (const path of glob(patterns, { cwd: root })) paths.push(path)
  return Promise.all(paths.sort().map(async path => ({ path, manifest: await json(join(root, path)) })))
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
  return /^(?:pnpm\s+exec\s+)?tsdown(?:\s|$)/u.test(command.trim())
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
  const config = await isFile(configPath) ? await readFile(configPath, 'utf8') : undefined
  const sources = await sourceFiles(packageRoot)

  if (!hasTsdownCommand(build)) errors.push('build script must invoke tsdown')
  if (prepack !== 'pnpm run build') errors.push('prepack must run the package build')
  if (config === undefined) errors.push('tsdown.config.ts is missing')
  else if (!/from\s+['"]tsdown['"]/u.test(config)) errors.push('tsdown.config.ts must import tsdown')
  if (sources.length === 0) errors.push('publishable TypeScript package must contain src/**/*.ts')
  if (!Array.isArray(manifest.files) || !manifest.files.includes('dist')) errors.push('files must include dist')

  const entryPoints = strings([manifest.main, manifest.module, manifest.types, manifest.exports, manifest.bin])
  if (entryPoints.length === 0) errors.push('package must declare a published entry point')
  const invalidEntryPoints = entryPoints.filter(entry => !/^(?:\.\/)?dist\//u.test(entry) || /\\|(?:^|\/)\.\.(?:\/|$)/u.test(entry))
  if (invalidEntryPoints.length > 0) errors.push(`package entry points must target dist: ${invalidEntryPoints.join(', ')}`)
  if (built) {
    for (const entry of new Set(entryPoints)) {
      if (!invalidEntryPoints.includes(entry) && !await isFile(resolve(packageRoot, entry))) errors.push(`built package entry point is missing: ${entry}`)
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

async function inspectCargoPackage(root: string, path: string, manifest: PackageManifest & { name: string }): Promise<PackageReport> {
  const errors: string[] = []
  const runtime = Object.values(TEST_RUNTIME_TARGETS).find(target => path === join('packages', 'runtime', target.directory, 'package.json'))
  if (!runtime || manifest.name !== `@weapp-container/runtime-${runtime.directory}`) errors.push('runtime package must match a Cargo packaging target')
  else {
    const binary = `bin/${runtime.binary}`
    const binaries = strings(manifest.bin)
    if (manifest.main !== binary || binaries.length === 0 || binaries.some(entry => entry !== binary)) errors.push(`runtime main and bin must target ${binary}`)
  }
  if (manifest.scripts?.prepack !== 'node check.mjs' || !await isFile(join(root, dirname(path), 'check.mjs'))) errors.push('runtime package must validate its binary in prepack')
  if (!Array.isArray(manifest.files) || !manifest.files.includes('bin') || !manifest.files.includes('runtime.json')) errors.push('runtime package files must include bin and runtime.json')
  return { name: manifest.name, path, kind: 'cargo', errors }
}

async function inspectTsdownHelper(root: string, path: string) {
  const source = await readFile(join(root, path), 'utf8')
  const errors: string[] = []
  if (!/from\s+['"]tsdown['"]/u.test(source)) errors.push('TypeScript helper must import tsdown')
  if (!/\bbuild\s*\(/u.test(source)) errors.push('TypeScript helper must call tsdown build')
  return { path, errors }
}

async function inspectCargoHelpers(root: string): Promise<Array<{ path: string; errors: string[] }>> {
  const reports: Array<{ path: string; errors: string[] }> = []
  for await (const path of glob('crates/**/build-support/*.ts', { cwd: root })) {
    reports.push(await inspectTsdownHelper(root, path))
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
        ? await inspectCargoPackage(root, path, manifest)
        : await inspectTsdownPackage(root, path, manifest, options.built ?? false))
    } catch (error) {
      discoveryErrors.push(`${path}: ${error instanceof Error ? error.message : String(error)}`)
    }
  }

  const cargoHelpers = await inspectCargoHelpers(root)
  const guestGeneratorPath = 'scripts/generate-rust-package-files.ts'
  const rustGuestGenerator = await isFile(join(root, guestGeneratorPath))
    ? await inspectTsdownHelper(root, guestGeneratorPath)
    : undefined
  const errors = [
    ...discoveryErrors,
    ...packages.flatMap(report => report.errors.map(error => `${report.path}: ${error}`)),
    ...cargoHelpers.flatMap(report => report.errors.map(error => `${report.path}: ${error}`)),
    ...rustGuestGenerator?.errors.map(error => `${rustGuestGenerator.path}: ${error}`) ?? [],
  ]
  return { status: errors.length === 0 ? 'passed' : 'failed', packages, cargoHelpers, rustGuestGenerator, errors }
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
