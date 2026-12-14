import assert from 'node:assert/strict'
import { mkdir, symlink, writeFile } from 'node:fs/promises'
import { join } from 'node:path'
import { test } from 'node:test'
import { fileURLToPath } from 'node:url'
import { connect, location, temporaryDirectory, uri } from './support.ts'

test('Ant Design Mini tag names, JSON aliases and paths navigate to the Component registration', async (t) => {
  const root = fileURLToPath(new URL('../../../examples/apps/community/ant-design-button/', import.meta.url))
  const client = await connect(t, uri(root))
  const page = uri(root, 'pages/index/index.wxml')
  const config = uri(root, 'pages/index/index.json')
  const declaration = location(config, 2, 5, 'ant-button')
  const path = location(config, 2, 19, '../../components/ant-button/index')
  const target = location(uri(root, 'components/ant-button/index.js'), 12, 0, 'Component')
  const first = location(page, 5, 5, 'ant-button')
  assert.deepEqual(await client.definition(first), target)
  assert.deepEqual(await client.definition(declaration), target)
  assert.deepEqual(await client.definition(path), target)
  assert.equal(await client.definition(location(page, 5, 15, ' ')), null)
  assert.equal(await client.definition(location(page, 0, 1, 'view')), null)
  const uses = await client.references(path)
  assert.deepEqual(uses.map(use => use.range.start.line), [5, 5, 6, 6, 7, 7, 11, 11, 12, 12])
  assert.deepEqual(uses[0], first)
  assert.deepEqual(await client.references(declaration, true), [declaration, ...uses])
})

test('local aliases shadow app declarations; global references visit only declared pages and subpackages', async (t) => {
  const root = await temporaryDirectory(t)
  const client = await connect(t, uri(root))
  const app = uri(root, 'app.json')
  const appText = JSON.stringify({
    pages: ['pages/home', 'pages/local', 'pages/home'], subPackages: [{ root: 'pkg', pages: ['details'] }],
    usingComponents: { 'status-tag': '/ui/status' },
  })
  const globalKey = location(app, 0, appText.indexOf('status-tag'), 'status-tag')
  const local = uri(root, 'pages/local.json')
  const rawKey = 'status\\u002dtag'
  const config = `{"usingComponents":{"${rawKey}":"../ui/card","other":"../ui/card"}}`
  const localKey = location(local, 0, config.indexOf(rawKey), rawKey)
  const localPath = location(local, 0, config.indexOf('../ui/card'), '../ui/card')
  const template = uri(root, 'pages/local.wxml')
  const line = '\u{20000}<status-tag label="status-tag"></status-tag><other/>'
  const opening = location(template, 1, 3, 'status-tag')
  const closing = location(template, 1, line.lastIndexOf('status-tag'), 'status-tag')
  const home = location(uri(root, 'pages/home.wxml'), 0, 1, 'status-tag')
  const details = location(uri(root, 'pkg/details.wxml'), 0, 1, 'status-tag')
  const card = location(uri(root, 'ui/card/index.ts'), 1, 7, 'Component')
  const status = location(uri(root, 'ui/status.js'), 0, 0, 'Component')
  await client.open(app, 'json', appText)
  await client.open(local, 'json', config)
  await client.open(template, 'wxml', `<view>\r\n${line}\r\n<!--<status-tag/>--></view>`)
  for (const path of [home.uri, details.uri, uri(root, 'unlisted.wxml')]) await client.open(path, 'wxml', '<status-tag/>')
  await client.open(card.uri, 'typescript', '// Card\r\n/*\u{20000}*/ Component({})')
  await client.open(status.uri, 'javascript', 'Component({})')
  assert.deepEqual(await client.definition(closing), card)
  assert.deepEqual(await client.definition(localPath), card)
  assert.deepEqual(await client.definition(home), status)
  assert.deepEqual(await client.references(localKey), [opening, closing])
  assert.deepEqual(await client.references(localPath, true), [localKey, opening, closing])
  assert.deepEqual(await client.references(globalKey), [home, details])
  assert.equal(await client.definition(location(template, 1, line.indexOf('"') + 1, 'status-tag')), null)

  await client.change(local, 2, { text: '{}' })
  assert.deepEqual(await client.definition(opening), status)
  assert.deepEqual(await client.references(globalKey), [home, opening, closing, details])
  await client.change(template, 2, { text: '<view/>' })
  await client.change(app, 2, { text: appText.replace('subPackages', 'subpackages').replace('/ui/status', './ui/card') })
  assert.deepEqual(await client.references(globalKey), [home, details])
  assert.deepEqual(await client.definition(home), card)
  await client.change(card.uri, 2, { text: 'createWidget({})' })
  const metadata = uri(root, 'ui/card/index.json')
  await client.open(metadata, 'json', '{\n  "component": true\n}')
  assert.deepEqual(await client.definition(home), location(metadata, 1, 3, 'component'))
})

test('only definite local misses are diagnosed; external, ambiguous, escaping and linked targets never resolve', async (t) => {
  const base = await temporaryDirectory(t)
  const root = join(base, 'app')
  await mkdir(root)
  await writeFile(join(base, 'outside.js'), 'Component({})')
  await symlink(join(base, 'outside.js'), join(root, 'linked.js'))
  const client = await connect(t, uri(root))
  const file = 'home.wxml'
  const template = uri(root, file)
  const config = uri(root, 'home.json')
  const usingComponents = {
    plugin: 'plugin://vendor/widget', external: 'npm:vendor/widget', bare: 'vendor/widget',
    ambiguous: './widget', conflict: './panel', escape: '../outside', rooted: '/../outside',
    absent: './missing', linked: './linked',
  }
  await client.open(config, 'json', JSON.stringify({ usingComponents }))
  const names = Object.keys(usingComponents).filter(name => name !== 'linked')
  await client.open(template, 'wxml', names.map(name => `<${name}/>`).join('\n'))
  for (const path of ['widget.js', 'widget.ts', 'panel.js', 'panel/index.ts']) {
    await client.open(uri(root, path), 'javascript', 'Component({})')
  }
  const report = await client.query({ operation: 'diagnostics', file })
  assert.deepEqual(report.skipped.map(item => item.reason), [
    'external-component', 'external-component', 'unresolved-component', 'ambiguous-component',
    'ambiguous-component', 'invalid-component-path', 'invalid-component-path',
  ])
  const absent = location(template, names.indexOf('absent'), 1, 'absent')
  assert.equal(report.diagnostics.length, 1)
  assert.partialDeepStrictEqual(report.diagnostics[0], { code: 'missing-component', range: absent.range, severity: 1 })
  assert.match(report.diagnostics[0]!.hint, /usingComponents.*home\.json/u)
  for (const [line, item] of report.skipped.entries()) {
    const result = await client.query({ operation: 'definition', file, line, character: 1 })
    assert.deepEqual(result.locations, [])
    assert.equal(result.skipped[0]?.reason, item.reason)
  }
  await client.close(uri(root, 'widget.ts'))
  assert.deepEqual(await client.definition(location(template, names.indexOf('ambiguous'), 1, 'ambiguous')),
    location(uri(root, 'widget.js'), 0, 0, 'Component'))
  await client.change(template, 2, { text: '<linked/>' })
  await assert.rejects(client.definition(location(template, 0, 1, 'linked')), { code: -32602 })
})
