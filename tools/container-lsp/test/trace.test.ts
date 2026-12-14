import assert from 'node:assert/strict'
import { copyFile, mkdir, readFile, symlink, writeFile } from 'node:fs/promises'
import { join } from 'node:path'
import { test } from 'node:test'
import { canonicalize, sha256 } from '../../container-manifest/src/json-integrity.ts'
import { connect, temporaryDirectory, uri } from './support.ts'

const compile = { operation: 'trace', kind: 'compile' }
const runtime = { operation: 'trace', kind: 'runtime' }

test('compiler reports distinguish Babel columns from standalone WXS, inline offsets and missing positions', async (t) => {
  const root = await temporaryDirectory(t)
  const client = await connect(t, uri(root))
  await client.open(uri(root, 'main.view.ts'), 'typescript', '// header\r\nconst value = Promise.resolve(1)')
  await client.open(uri(root, 'helpers.wxs'), 'javascript', 'var a = 0;')
  const report = { diagnostics: [
    { path: 'main.view.ts', details: { line: 2, column: 14 }, message: 'Unsupported Promise', code: 'ERR_UNSUPPORTED_MODERN_VIEW_SYNTAX' },
    { path: 'helpers.wxs', details: { line: 1, column: 5 }, message: 'Invalid WXS', code: 'ERR_INVALID_WXS_SOURCE' },
    { path: 'page.wxml', details: { line: 1, column: 5 }, code: 'ERR_INVALID_WXS_SOURCE' },
    { path: 'page.wxml', loc: { line: 1, column: 1 }, code: 'ERR_UNSUPPORTED_MODERN_VIEW_SYNTAX' },
    { path: 'app.json', code: 'ERR_INVALID_MANIFEST' },
  ] }
  const result = await client.query({ ...compile, error: JSON.stringify(report) })
  assert.equal(result.status, 'partial')
  assert.deepEqual(result.locations.map(({ file, range }) => [file, range.start]), [
    ['main.view.ts', { line: 1, character: 14 }], ['helpers.wxs', { line: 0, character: 4 }],
  ])
  assert.equal(result.diagnostics[0]?.message, 'Unsupported Promise')
  assert.deepEqual(result.skipped.map(item => item.reason), ['embedded-offset-unavailable', 'embedded-offset-unavailable', 'no-location'])
  for (const error of ['main.view.ts(2,15): error TS1005', 'main.view.ts:2:15: error', JSON.stringify({ loc: { file: 'main.view.ts', line: 2, column: 14 } })]) {
    assert.deepEqual((await client.query({ ...compile, error })).locations[0], result.locations[0])
  }
  await client.change(uri(root, 'main.view.ts'), 2, { text: 'x' })
  const stale = await client.query({ ...compile, error: 'main.view.ts:2:15' })
  assert.equal(stale.skipped[0]?.reason, 'position-out-of-range')
  await assert.rejects(client.query({ ...compile, error: '../outside.js:1:1' }), { code: -32602 })
})

test('runtime preserves explicit mapped frames, rejects unaccepted generations and never guesses from JS names', async (t) => {
  const root = await temporaryDirectory(t)
  await writeFile(join(root, 'app.js'), 'Page({})')
  const client = await connect(t, uri(root))
  const original = { file: 'app.js', line: 1, column: 3 }
  const generated = { file: 'bundle.js', line: 5, column: 9 }
  const sourceMapping = { version: '1.0', status: 'mapped', frames: [{ status: 'mapped', original, generated }] }
  const result = await client.query({ ...runtime, error: JSON.stringify({ sourceMapping }) })
  const position = { line: 0, character: 2 }
  assert.deepEqual(result.locations, [{ file: 'app.js', range: { start: position, end: position }, via: 'mapped-frame', generated }])
  const stack = await client.query({ ...runtime, error: 'at call (app.js:1:3 [generated bundle.js:5:9])' })
  assert.deepEqual(stack.locations, result.locations)
  await client.open(uri(root, 'my app.js'), 'javascript', 'Page({})')
  const spaced = await client.query({ ...compile, error: 'my app.js:1:2: failed' })
  assert.equal(spaced.locations[0]?.file, 'my app.js')
  const mixed = await client.query({ ...runtime, error: 'at f (my app.js:1:2 [generated bundle.js:5:9])\n at x (missing.js:1:2)' })
  assert.equal(mixed.status, 'partial')
  assert.equal(mixed.locations[0]?.file, 'my app.js')
  assert.equal(mixed.skipped[0]?.file, 'missing.js')
  const unmapped = await client.query({ ...runtime, error: 'at call (app.js:1:3)' })
  assert.equal(unmapped.status, 'skipped')
  assert.deepEqual(unmapped.locations, [])
  const rejected = await client.query({ ...runtime, pack: 'pack', error: JSON.stringify({
    details: { stack: 'app.js:1:1' }, sourceMapping: { status: 'unmapped', frames: [], reason: 'unaccepted-generation' },
  }) })
  assert.equal(rejected.skipped[0]?.reason, 'unaccepted-generation')
})

test('ordinary source maps with embedded sources reject stale buffers and do not expose source text', async (t) => {
  const root = await temporaryDirectory(t)
  const client = await connect(t, uri(root))
  const source = 'const title = "original"'
  const blob = JSON.stringify({ version: 3, sources: ['../page.ts'], names: [], mappings: 'AAAA', sourcesContent: [source] })
  const hash = sha256(blob)
  const manifest = {
    modules: [{ id: 'module:dist/page.js' }], assets: [{ path: 'dist/page.js.map', sha256: hash }],
    integrity: { algorithm: 'sha256', root: '' },
  }
  manifest.integrity.root = sha256(canonicalize(manifest))
  await mkdir(join(root, 'blobs/sha256'), { recursive: true })
  await writeFile(join(root, 'manifest.json'), JSON.stringify(manifest))
  await writeFile(join(root, 'blobs/sha256', hash), blob)
  const script = uri(root, 'page.ts')
  await client.open(script, 'typescript', source)
  const query = { ...runtime, pack: '.', error: JSON.stringify({ error: { file: 'dist/page.js', line: 1, column: 1 } }) }
  const result = await client.query(query)
  assert.equal(result.locations[0]?.file, 'page.ts')
  assert.ok(!JSON.stringify(result).includes('const title'))
  await client.change(script, 2, { text: 'const title = "edited"' })
  const stale = await client.query(query)
  assert.deepEqual(stale.locations, [])
  assert.equal(stale.skipped[0]?.reason, 'source-changed')
})

test('real modern View map honors the wrapper offset, active source hash and CAS integrity', async (t) => {
  const root = await temporaryDirectory(t)
  const fixture = join(import.meta.dirname, '../../container-manifest/test/fixtures/modern-esm-conformance')
  const unit = JSON.parse(await readFile(join(fixture, 'unit-tdz.json'), 'utf8'))
  const pack = 'pack'
  const blobs = join(root, pack, 'blobs/sha256')
  await mkdir(blobs, { recursive: true })
  const map = join(blobs, unit.sourceMapSha256)
  await copyFile(join(fixture, 'compiled-tdz.cjs.map'), map)
  await copyFile(join(fixture, 'tdz-a.ts'), join(root, 'tdz-a.ts'))
  const manifest = { modernView: { units: [unit] }, integrity: { algorithm: 'sha256', root: '' } }
  manifest.integrity.root = sha256(canonicalize(manifest))
  const file = join(root, pack, 'manifest.json')
  await writeFile(file, JSON.stringify(manifest))
  const client = await connect(t, uri(root))
  const url = `weapp-view:///${unit.id}.js`
  const request = { ...runtime, pack, error: `at load (${url}:16:1)` }
  const mapped = await client.query(request)
  assert.equal(mapped.status, 'ok')
  assert.partialDeepStrictEqual(mapped.locations[0], {
    file: 'tdz-a.ts', via: 'source-map', range: { start: { line: 2, character: 0 } }, generated: { file: url, line: 16, column: 1 },
  })
  const mixed = await client.query({ ...request, error: `${url}:16:1\n${url}:2:1` })
  assert.equal(mixed.status, 'partial')
  assert.equal(mixed.skipped[0]?.reason, 'unmapped-segment')
  await client.open(uri(root, 'tdz-a.ts'), 'typescript', 'changed\n\nexport const a = 0')
  assert.equal((await client.query(request)).skipped[0]?.reason, 'source-changed')
  await client.close(uri(root, 'tdz-a.ts'))
  await writeFile(map, '{}')
  assert.equal((await client.query(request)).skipped[0]?.reason, 'map-integrity')
  await writeFile(file, JSON.stringify({ ...manifest, extra: 1 }))
  assert.equal((await client.query(request)).skipped[0]?.reason, 'manifest-integrity')
  await symlink(join(root, pack), join(root, 'linked'), 'dir')
  await assert.rejects(client.query({ ...request, pack: 'linked' }), { code: -32602 })
  await assert.rejects(client.query({ ...request, pack: '../outside' }), { code: -32602 })
})
