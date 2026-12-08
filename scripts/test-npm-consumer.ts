#!/usr/bin/env node
// Verify the public npm packages from a clean consumer project.
import assert from 'node:assert/strict'
import { access, cp, mkdir, mkdtemp, rm, writeFile } from 'node:fs/promises'
import { execFileSync } from 'node:child_process'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

const root = fileURLToPath(new URL('../', import.meta.url))
const temp = await mkdtemp(join(tmpdir(), 'weapp-container-npm-consumer-'))
const consumer = join(temp, 'consumer')
const project = join(consumer, 'mini-program')
const installer = option('--installer') ?? process.env.WEAPP_CONTAINER_CONSUMER_INSTALLER ?? 'npm'
const version = option('--version') ?? process.env.WEAPP_CONTAINER_CONSUMER_VERSION ?? 'latest'
const registry = option('--registry') ?? process.env.WEAPP_CONTAINER_CONSUMER_REGISTRY
  ?? 'https://registry.npmjs.org'

function option(name) {
  const index = process.argv.indexOf(name)
  return index >= 0 ? process.argv[index + 1] : undefined
}

function run(command, args, cwd, env = process.env) {
  return execFileSync(command, args, {
    cwd,
    env,
    encoding: 'utf8',
    stdio: ['ignore', 'pipe', 'pipe'],
    maxBuffer: 8 * 1024 * 1024,
  })
}

try {
  await mkdir(consumer, { recursive: true })
  await cp(resolve(root, 'packages/node/test/fixture'), project, { recursive: true })
  await writeFile(join(project, 'project.config.json'), JSON.stringify({
    appid: 'touristappid',
    compileType: 'miniprogram',
    miniprogramRoot: '.',
    srcMiniprogramRoot: '.',
    setting: { es6: true, minified: false },
  }, null, 2) + '\n')
  await writeFile(join(consumer, 'index.html'), '<!doctype html><html><body></body></html>\n')
  await writeFile(join(consumer, 'package.json'), JSON.stringify({
    name: 'weapp-container-external-consumer',
    private: true,
    type: 'module',
    dependencies: {
      '@weapp-container/node': version,
      '@weapp-container/vite': version,
      '@weapp-container/vitest': version,
      'vite': '^8.4.1',
      'vitest': '^5.1.2',
      'weapp-vite': '^7.13.0',
    },
  }, null, 2) + '\n')

  if (installer === 'pnpm') {
    const installArgs = [
      'install',
      '--allow-build', 'esbuild',
      '--allow-build', '@swc/core',
      '--allow-build', 'weapp-vite',
    ]
    if (registry) installArgs.push('--registry', registry)
    run('pnpm', installArgs, consumer)
  } else if (installer === 'npm') {
    const installArgs = ['install', '--no-audit', '--no-fund']
    if (registry) installArgs.push('--registry', registry)
    run('npm', installArgs, consumer)
  } else {
    throw new Error(`Unsupported installer ${installer}. Use npm or pnpm.`)
  }

  const nodeBinary = resolve(consumer, 'node_modules/@weapp-container/node')
  const viteBinary = resolve(consumer, 'node_modules/.bin/vite')
  const vitestEntry = resolve(consumer, 'node_modules/vitest/vitest.mjs')
  await access(nodeBinary)
  await access(viteBinary)
  await access(vitestEntry)

  await writeFile(join(consumer, 'run-node.mjs'), `
    import assert from 'node:assert/strict'
    import { fileURLToPath } from 'node:url'
    import { createContainer, resolveTestBinary } from '@weapp-container/node'
    import { disposeArtifact, packArtifact } from '@weapp-container/node/artifact'

    const artifact = await packArtifact({ projectPath: fileURLToPath(new URL('./mini-program', import.meta.url)) })
    assert.match(resolveTestBinary(), /node_modules[\\/]@weapp-container[\\/]runtime-/)
    const container = await createContainer({ pack: artifact.packPath, artifact })
    try {
      const page = await container.renderPage('/pages/counter/index')
      await (await page.query('#increment')).tap()
      assert.equal(await page.data('count'), 1)
    } finally {
      await container.dispose()
      await disposeArtifact(artifact)
    }
  `)
  run(process.execPath, ['run-node.mjs'], consumer)

  await writeFile(join(consumer, 'run-vite.mjs'), `
    import { access } from 'node:fs/promises'
    import { build } from 'vite'
    import { fileURLToPath } from 'node:url'
    import { weappContainer } from '@weapp-container/vite'

    const projectPath = fileURLToPath(new URL('./mini-program', import.meta.url))
    await build({
      root: fileURLToPath(new URL('.', import.meta.url)),
      configFile: false,
      logLevel: 'silent',
      plugins: [weappContainer({ weappVite: { cwd: projectPath, skipNpm: true } })],
      build: { outDir: fileURLToPath(new URL('./vite-dist', import.meta.url)) },
    })
    await access(new URL('./vite-dist/index.html', import.meta.url))
  `)
  run(process.execPath, ['run-vite.mjs'], consumer)

  await writeFile(join(consumer, 'vitest.config.mjs'), `
    import { defineConfig } from 'vitest/config'
    import { fileURLToPath } from 'node:url'
    import { packArtifact } from '@weapp-container/node/artifact'
    import { weappContainerTest } from '@weapp-container/vitest/config'

    const projectPath = fileURLToPath(new URL('./mini-program', import.meta.url))
    export default defineConfig({
      plugins: [weappContainerTest({ artifact: { build: () => packArtifact({ projectPath }) } })],
      test: { environment: 'node', include: ['consumer.test.mjs'] },
    })
  `)
  await writeFile(join(consumer, 'consumer.test.mjs'), `
    import { expect, test } from '@weapp-container/vitest'

    test('installed packages execute a real mini-program page', async ({ container }) => {
      const page = await container.renderPage('/pages/counter/index')
      await (await page.query('#increment')).tap()
      expect(await page.data('count')).toBe(1)
    })
  `)
  run(process.execPath, [vitestEntry, 'run', '--config', 'vitest.config.mjs'], consumer)

  process.stdout.write(JSON.stringify({
    passed: true,
    installer,
    version,
    registry,
    node: process.version,
    platform: `${process.platform}-${process.arch}`,
  }) + '\n')
} finally {
  await rm(temp, { recursive: true, force: true })
}
