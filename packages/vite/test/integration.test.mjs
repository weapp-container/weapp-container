import assert from 'node:assert/strict'
import { createRequire } from 'node:module'
import { access, mkdir, mkdtemp, readFile, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { test } from 'node:test'
import { build } from 'vite'
import { createWeappViteArtifactFactory, weappContainer, weappViteRange } from '../dist/index.mjs'
import { disposeOwnedArtifact } from '@weapp-container/node/artifact'

async function artifactRoot(t, managed) {
  const root = await mkdtemp(join(tmpdir(), 'weapp-container-vite-'))
  await mkdir(join(root, 'pack'))
  await mkdir(join(root, 'source'))
  if (managed) await writeFile(join(root, '.weapp-container-test-artifact'), '1\n')
  t.after(() => rm(root, { recursive: true, force: true }))
  return { packPath: join(root, 'pack'), sourceRoot: join(root, 'source'), generationRoot: root }
}

function resolvedConfig(overrides = {}) {
  return {
    command: 'build',
    mode: 'test',
    root: '/project',
    configFile: '/project/vite.config.ts',
    plugins: [],
    build: { outDir: '/project/dist' },
    logger: { error() {} },
    ...overrides,
  }
}

test('build publishes a custom artifact and disposes owned generations', async t => {
  const artifact = await artifactRoot(t, true)
  const published = []
  const plugin = weappContainer({
    artifact: { build: async () => artifact },
    onArtifact: value => published.push(value),
  })

  plugin.configResolved(resolvedConfig())
  await plugin.writeBundle({})

  assert.equal(plugin.api.getArtifact(), artifact)
  assert.deepEqual(published, [artifact])
  await plugin.closeBundle()
  await assert.rejects(access(artifact.generationRoot), { code: 'ENOENT' })
})

test('runs through the Vite build lifecycle', async t => {
  const root = await mkdtemp(join(tmpdir(), 'weapp-container-vite-project-'))
  const artifact = await artifactRoot(t, true)
  const published = []
  await writeFile(join(root, 'index.html'), '<!doctype html><script type="module">export default 1</script>\n')
  t.after(() => rm(root, { recursive: true, force: true }))

  await build({
    root,
    configFile: false,
    logLevel: 'silent',
    plugins: [weappContainer({
      artifact: { build: async () => artifact },
      onArtifact: value => published.push(value),
    })],
    build: { outDir: join(root, 'dist'), emptyOutDir: true },
  })

  assert.deepEqual(published, [artifact])
  await assert.rejects(access(artifact.generationRoot), { code: 'ENOENT' })
})

test('default compiler resolves from the mini-program project and packs its output', async t => {
  const root = await mkdtemp(join(tmpdir(), 'weapp-container-compiler-project-'))
  const output = join(root, 'dist')
  const compilerPackage = join(root, 'node_modules/weapp-vite')
  const page = join(output, 'pages/index')
  await mkdir(compilerPackage, { recursive: true })
  await mkdir(page, { recursive: true })
  await writeFile(join(root, 'package.json'), JSON.stringify({ name: 'consumer-mini-program', private: true }))
  await writeFile(join(compilerPackage, 'package.json'), JSON.stringify({ name: 'weapp-vite', version: '7.16.0', exports: { './test': { import: './test.mjs' } } }))
  await writeFile(join(compilerPackage, 'test.mjs'), `export async function buildTestArtifact(options) {
  return { projectPath: options.cwd, miniprogramRootPath: ${JSON.stringify(output)}, appConfigPath: 'app.json', sourceRootPath: options.cwd }
}
`)
  await writeFile(join(output, 'app.json'), JSON.stringify({ pages: ['pages/index/index'] }))
  await writeFile(join(output, 'app.js'), 'App({})\n')
  await writeFile(join(page, 'index.json'), '{}')
  await writeFile(join(page, 'index.js'), 'Page({ data: { count: 0 } })\n')
  await writeFile(join(page, 'index.wxml'), '<view>{{count}}</view>\n')
  t.after(() => rm(root, { recursive: true, force: true }))

  const artifact = await createWeappViteArtifactFactory({ cwd: root }).build()
  try {
    await access(join(artifact.packPath, 'manifest.json'))
    assert.equal(artifact.sourceRoot.startsWith(artifact.generationRoot), true)
  } finally {
    await disposeOwnedArtifact(artifact)
  }
})

test('dev watch publishes rebuilt generations and closes the watcher', async t => {
  const initial = await artifactRoot(t, true)
  const rebuilt = await artifactRoot(t, true)
  const published = []
  const errors = []
  let hooks
  let watcherClosed = false
  const plugin = weappContainer({
    artifact: {
      build: async () => initial,
      watch: async value => {
        hooks = value
        return { artifact: initial, generations: [initial], close: async () => { watcherClosed = true } }
      },
    },
    onArtifact: value => published.push(value),
    onError: error => errors.push(error),
  })
  const server = {
    config: resolvedConfig({ command: 'serve' }),
    watcher: { on() {} },
  }

  plugin.configResolved(server.config)
  await plugin.configureServer(server)
  await hooks.onRebuilt(rebuilt)
  await hooks.onError(new Error('compile failed'))

  assert.equal(plugin.api.getArtifact(), rebuilt)
  assert.deepEqual(published, [initial, rebuilt])
  assert.equal(errors[0].message, 'compile failed')
  await plugin.api.close()
  assert.equal(watcherClosed, true)
  await assert.rejects(access(initial.generationRoot), { code: 'ENOENT' })
  await assert.rejects(access(rebuilt.generationRoot), { code: 'ENOENT' })
})

test('closing during watcher startup waits for and disposes its generations', async t => {
  const initial = await artifactRoot(t, true)
  const published = []
  let startWatch
  let watchStarted
  const started = new Promise(resolve => { watchStarted = resolve })
  const watcherResult = new Promise(resolve => { startWatch = resolve })
  let watcherClosed = false
  const plugin = weappContainer({
    artifact: {
      build: async () => initial,
      watch: async () => {
        watchStarted()
        return watcherResult
      },
    },
    onArtifact: value => published.push(value),
  })
  const server = {
    config: resolvedConfig({ command: 'serve' }),
    watcher: { on() {} },
  }

  plugin.configResolved(server.config)
  const startup = plugin.configureServer(server)
  await started
  let closeFinished = false
  const closing = plugin.api.close().then(() => { closeFinished = true })
  await Promise.resolve()
  assert.equal(closeFinished, false)
  startWatch({
    artifact: initial,
    generations: [initial],
    close: async () => { watcherClosed = true },
  })
  await Promise.all([startup, closing])

  assert.equal(watcherClosed, true)
  assert.deepEqual(published, [])
  await assert.rejects(access(initial.generationRoot), { code: 'ENOENT' })
})

test('disposeArtifacts false leaves custom generations for the factory', async t => {
  const artifact = await artifactRoot(t, true)
  const plugin = weappContainer({
    artifact: { build: async () => artifact },
    disposeArtifacts: false,
  })

  plugin.configResolved(resolvedConfig())
  await plugin.writeBundle({})
  await plugin.closeBundle()
  await access(artifact.generationRoot)
})

test('configureVitest injects artifacts and reruns only the owning project', async t => {
  const initial = await artifactRoot(t, true)
  const rebuilt = await artifactRoot(t, true)
  const provided = []
  const reruns = []
  const closeHandlers = []
  let hooks
  const project = { config: { watch: true }, provide: (key, value) => provided.push({ key, value }) }
  const plugin = weappContainer({
    artifact: {
      build: async () => initial,
      watch: async value => {
        hooks = value
        return { artifact: initial, generations: [initial], close() {} }
      },
    },
    container: { nowMs: 1234 },
  })

  await plugin.configureVitest({
    project,
    vitest: {
      config: { watch: true },
      onClose: handler => closeHandlers.push(handler),
      globTestSpecifications: async () => [{ project }, { project: {} }],
      rerunTestSpecifications: async specifications => reruns.push(specifications),
      state: { catchError() {} },
      logger: { printError() {} },
    },
  })
  await hooks.onRebuilt(rebuilt)

  assert.deepEqual(provided[0], {
    key: 'weappContainerArtifact',
    value: { artifact: initial, options: { nowMs: 1234 } },
  })
  assert.equal(provided.at(-1).value.artifact, rebuilt)
  assert.deepEqual(reruns, [[{ project }]])
  await closeHandlers[0]()
  await assert.rejects(access(initial.generationRoot), { code: 'ENOENT' })
  await assert.rejects(access(rebuilt.generationRoot), { code: 'ENOENT' })
  await t.test('close is idempotent', async () => closeHandlers[0]())
})

test('Vitest compilation errors publish an error context', async () => {
  const artifact = { packPath: '/pack', sourceRoot: '/source' }
  const provided = []
  const errors = []
  const closeHandlers = []
  let hooks
  const project = { config: { watch: true }, provide: (key, value) => provided.push({ key, value }) }
  const plugin = weappContainer({
    artifact: {
      build: async () => artifact,
      watch: async value => {
        hooks = value
        return { artifact, close() {} }
      },
    },
  })

  await plugin.configureVitest({
    project,
    vitest: {
      config: { watch: true },
      onClose: handler => closeHandlers.push(handler),
      globTestSpecifications: async () => [],
      rerunTestSpecifications: async () => {},
      state: { catchError: error => errors.push(error) },
      logger: { printError() {} },
    },
  })
  const error = new Error('compile failed')
  hooks.onError(error)

  assert.deepEqual(provided.at(-1), {
    key: 'weappContainerArtifact',
    value: { error: 'compile failed' },
  })
  assert.deepEqual(errors, [error])
  await closeHandlers[0]()
})

async function miniProgram(root) {
  await mkdir(join(root, 'pages/index'), { recursive: true })
  await writeFile(join(root, 'package.json'), JSON.stringify({ name: 'builtin-mini-program', private: true }))
  await writeFile(join(root, 'project.config.json'), JSON.stringify({
    compileType: 'miniprogram', miniprogramRoot: '.', appid: 'touristappid',
  }))
  await writeFile(join(root, 'app.js'), 'App({})\n')
  await writeFile(join(root, 'app.json'), JSON.stringify({ pages: ['pages/index/index'] }))
  await writeFile(join(root, 'pages/index/index.json'), '{}\n')
  await writeFile(join(root, 'pages/index/index.js'), 'Page({ data: { count: 0 }, increment() { this.setData({ count: this.data.count + 1 }) } })\n')
  await writeFile(join(root, 'pages/index/index.wxml'), '<button id="increment" bindtap="increment">{{count}}</button>\n')
}

async function miniGame(root) {
  await writeFile(join(root, 'package.json'), JSON.stringify({ name: 'builtin-mini-game', private: true }))
  await writeFile(join(root, 'project.config.json'), JSON.stringify({
    compileType: 'game', miniprogramRoot: '.', appid: 'touristappid',
  }))
  await writeFile(join(root, 'game.json'), JSON.stringify({ deviceOrientation: 'portrait' }))
  await writeFile(join(root, 'game.js'), 'const canvas = wx.createCanvas()\nconst context = canvas.getContext(\'2d\')\ncontext.fillRect(0, 0, 8, 8)\n')
}

async function projectCompiler(root, version) {
  const compilerPackage = join(root, 'node_modules/weapp-vite')
  await mkdir(compilerPackage, { recursive: true })
  await writeFile(join(root, 'package.json'), JSON.stringify({ name: 'consumer-mini-program', private: true }))
  await writeFile(join(compilerPackage, 'package.json'), JSON.stringify({
    name: 'weapp-vite',
    version,
    exports: { './test': { import: './test.mjs' } },
  }))
  await writeFile(join(compilerPackage, 'test.mjs'), 'throw new Error(\'incompatible compiler was loaded\')\n')
}

test('project weapp-vite outside the supported range asks to upgrade the plugin', async t => {
  assert.equal(weappViteRange, '7.16.0')
  for (const version of ['7.13.0', '7.14.0', '7.15.0', '7.16.1', '8.0.0']) {
    const root = await mkdtemp(join(tmpdir(), 'weapp-container-compiler-range-'))
    t.after(() => rm(root, { recursive: true, force: true }))
    await projectCompiler(root, version)
    await assert.rejects(
      createWeappViteArtifactFactory({ cwd: root }).build(),
      error => error instanceof Error
        && error.message.includes(`Project weapp-vite ${version}`)
        && error.message.includes(weappViteRange)
        && error.message.includes('Upgrade @weapp-container/vite'),
    )
  }
})

test('bundled weapp-vite compiles a mini-program and the test host runs a tap', async t => {
  const require = createRequire(new URL('../package.json', import.meta.url))
  assert.equal(require('weapp-vite/package.json').version, '7.16.0')
  const root = await mkdtemp(join(tmpdir(), 'weapp-container-builtin-compiler-'))
  t.after(() => rm(root, { recursive: true, force: true }))
  await miniProgram(root)

  const artifact = await createWeappViteArtifactFactory({ cwd: root, skipNpm: true }).build()
  t.after(() => disposeOwnedArtifact(artifact))
  const { createContainer } = await import('@weapp-container/node')
  const container = await createContainer({ pack: artifact.packPath, artifact, turnTimeoutMs: 5000 })
  try {
    const page = await container.renderPage('/pages/index/index')
    await (await page.query('#increment')).tap()
    assert.equal(await page.data('count'), 1)
  } finally {
    await container.dispose()
  }
})

test('raw mini-game packs schema 4 without invoking the mini-program compiler', async t => {
  const root = await mkdtemp(join(tmpdir(), 'weapp-container-builtin-game-'))
  t.after(() => rm(root, { recursive: true, force: true }))
  await miniGame(root)

  const artifact = await createWeappViteArtifactFactory({ cwd: root }).build()
  try {
    const manifest = JSON.parse(await readFile(join(artifact.packPath, 'manifest.json'), 'utf8'))
    assert.equal(manifest.schemaVersion, 4)
    assert.equal(manifest.app.appJson, 'game.json')
    assert.equal(manifest.app.entryModule, 'game.js')
    assert.deepEqual(manifest.routes, [])
  } finally {
    await disposeOwnedArtifact(artifact)
  }
})

test('vite build packs a game directory when the weapp-vite host plugin is present', async t => {
  const root = await mkdtemp(join(tmpdir(), 'weapp-container-host-game-'))
  t.after(() => rm(root, { recursive: true, force: true }))
  await miniGame(root)
  const plugin = weappContainer()
  plugin.configResolved(resolvedConfig({
    root,
    plugins: [{ name: 'weapp-vite:host' }],
    build: { outDir: root },
  }))
  await plugin.writeBundle({ dir: root })
  const artifact = plugin.api.getArtifact()
  const manifest = JSON.parse(await readFile(join(artifact.packPath, 'manifest.json'), 'utf8'))
  assert.equal(manifest.schemaVersion, 4)
  assert.equal(manifest.app.entryModule, 'game.js')
  await plugin.closeBundle()
})

test('native mini-program without compiler roots packs from the project directory', async t => {
  const root = await mkdtemp(join(tmpdir(), 'weapp-container-native-roots-'))
  t.after(() => rm(root, { recursive: true, force: true }))
  await miniProgram(root)
  await writeFile(join(root, 'project.config.json'), JSON.stringify({
    compileType: 'miniprogram', appid: 'touristappid',
  }))

  const artifact = await createWeappViteArtifactFactory({ cwd: root }).build()
  try {
    const manifest = JSON.parse(await readFile(join(artifact.packPath, 'manifest.json'), 'utf8'))
    assert.equal(manifest.app.appJson, 'app.json')
    assert.ok(manifest.routes.some(route => route.path === 'pages/index/index'))
  } finally {
    await disposeOwnedArtifact(artifact)
  }
})

test('source mini-game without game.js asks to build before packing', async t => {
  const root = await mkdtemp(join(tmpdir(), 'weapp-container-unbuilt-game-'))
  t.after(() => rm(root, { recursive: true, force: true }))
  await writeFile(join(root, 'package.json'), JSON.stringify({ name: 'unbuilt-mini-game', private: true }))
  await writeFile(join(root, 'project.config.json'), JSON.stringify({
    compileType: 'game', appid: 'touristappid',
  }))
  await writeFile(join(root, 'game.json'), JSON.stringify({ deviceOrientation: 'portrait' }))
  await assert.rejects(
    createWeappViteArtifactFactory({ cwd: root }).build(),
    error => error instanceof Error && error.message.includes('game.js') && error.message.includes('Build the game'),
  )
})

test('raw mini-game watch republishes after the source changes', async t => {
  const root = await mkdtemp(join(tmpdir(), 'weapp-container-game-watch-'))
  t.after(() => rm(root, { recursive: true, force: true }))
  await miniGame(root)
  const published = []
  const watcher = await createWeappViteArtifactFactory({ cwd: root }).watch({
    onRebuilt: artifact => { published.push(artifact) },
    onError: error => { throw error },
  })
  t.after(async () => {
    await watcher.close()
    await disposeOwnedArtifact(watcher.artifact)
    for (const artifact of published) await disposeOwnedArtifact(artifact)
  })

  const deadline = Date.now() + 4000
  while (published.length === 0 && Date.now() < deadline) {
    await writeFile(join(root, 'game.js'), `wx.createCanvas()\n// ${Date.now()}\n`)
    await new Promise(resolve => setTimeout(resolve, 100))
  }
  assert.ok(published.length >= 1)
  const manifest = JSON.parse(await readFile(join(published.at(-1).packPath, 'manifest.json'), 'utf8'))
  assert.equal(manifest.schemaVersion, 4)
  assert.equal(manifest.app.appJson, 'game.json')
})
