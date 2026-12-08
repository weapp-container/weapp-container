import assert from 'node:assert/strict'
import { mkdir, mkdtemp, readFile, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import test from 'node:test'
import { inspectBuildBoundaries } from './check-build-boundaries.ts'

async function fixture(options: { build?: string; config?: string; files?: string[] } = {}) {
  const root = await mkdtemp(join(tmpdir(), 'build-boundaries-'))
  const packageRoot = join(root, 'packages/demo')
  await mkdir(join(packageRoot, 'src'), { recursive: true })
  await writeFile(join(packageRoot, 'src/index.ts'), 'export const value = 1\n')
  await writeFile(join(packageRoot, 'package.json'), JSON.stringify({
    name: '@weapp-container/demo',
    version: '1.0.0',
    type: 'module',
    files: options.files ?? ['dist'],
    main: './dist/index.mjs',
    types: './dist/index.d.mts',
    scripts: { build: options.build ?? 'tsdown', prepack: 'pnpm run build' },
  }))
  if (options.config !== undefined) await writeFile(join(packageRoot, 'tsdown.config.ts'), options.config)
  return root
}

test('accepts the repository package and Cargo build boundaries', async () => {
  const report = await inspectBuildBoundaries()
  assert.equal(report.status, 'passed')
  assert.ok(report.packages.some(packageReport => packageReport.name === '@weapp-container/node' && packageReport.kind === 'tsdown'))
  assert.ok(report.packages.some(packageReport => packageReport.name === '@weapp-container/runtime-linux-x64' && packageReport.kind === 'cargo'))
  assert.ok(report.cargoHelpers.some(helper => helper.path === join('crates', 'container-simulator', 'build-support', 'compile-browser-control.ts')))
  assert.deepEqual(report.rustGuestGenerator, { path: 'scripts/generate-rust-package-files.ts', errors: [] })
})

test('rejects a publishable package without a tsdown build boundary', async () => {
  const root = await fixture({ build: 'tsc -p tsconfig.json', config: "export default {}\n" })
  try {
    const report = await inspectBuildBoundaries(root)
    assert.equal(report.status, 'failed')
    assert.match(report.errors.join('\n'), /build script must invoke tsdown/)
    assert.match(report.errors.join('\n'), /must import tsdown/)
  } finally {
    await rm(root, { recursive: true, force: true })
  }
})

test('rejects a publishable package that does not rebuild before packing', async () => {
  const root = await fixture({ config: "import { defineConfig } from 'tsdown'\nexport default defineConfig({ entry: 'src/index.ts' })\n" })
  try {
    const manifestPath = join(root, 'packages/demo/package.json')
    const manifest = JSON.parse(await readFile(manifestPath, 'utf8'))
    delete manifest.scripts.prepack
    await writeFile(manifestPath, JSON.stringify(manifest))
    const report = await inspectBuildBoundaries(root)
    assert.equal(report.status, 'failed')
    assert.match(report.errors.join('\n'), /prepack must run the package build/)
  } finally {
    await rm(root, { recursive: true, force: true })
  }
})

test('rejects a publishable package that omits the dist publish surface', async () => {
  const root = await fixture({ config: "import { defineConfig } from 'tsdown'\nexport default defineConfig({ entry: 'src/index.ts' })\n", files: ['README.md'] })
  try {
    const report = await inspectBuildBoundaries(root)
    assert.equal(report.status, 'failed')
    assert.match(report.errors.join('\n'), /files must include dist/)
  } finally {
    await rm(root, { recursive: true, force: true })
  }
})

test('built mode rejects package entry points missing from dist', async () => {
  const root = await fixture({ config: "import { defineConfig } from 'tsdown'\nexport default defineConfig({ entry: 'src/index.ts' })\n" })
  try {
    const report = await inspectBuildBoundaries(root, { built: true })
    assert.equal(report.status, 'failed')
    assert.match(report.errors.join('\n'), /built package entry point is missing: \.\/dist\/index\.mjs/)
  } finally {
    await rm(root, { recursive: true, force: true })
  }
})
