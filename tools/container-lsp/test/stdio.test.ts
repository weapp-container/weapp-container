import assert from 'node:assert/strict'
import { mkdir, readFile, rename, stat, symlink, writeFile } from 'node:fs/promises'
import { join } from 'node:path'
import { test } from 'node:test'
import { fileURLToPath } from 'node:url'
import type { Diagnostic, Location } from 'vscode-languageserver'
import { connect, location, temporaryDirectory, uri } from './support.ts'

const samples = fileURLToPath(new URL('../../../examples/apps/', import.meta.url))

function assertMissing(items: Diagnostic[], binding: Location, name: string, owner: string) {
  const [item] = items
  assert.ok(item && items.length === 1)
  assert.partialDeepStrictEqual(item, { range: binding.range, code: 'missing-event-handler', severity: 1 })
  assert.ok(typeof item.message === 'string')
  assert.ok(item.message.includes(name) && item.message.includes(owner), item.message)
}

test('DevTools counter follows unsaved edits to both documents and restores the closed script from disk', async (t) => {
  const root = join(samples, 'devtools-loop-app')
  const client = await connect(t, uri(root))
  const { textDocumentSync, positionEncoding, definitionProvider, referencesProvider, diagnosticProvider } = client.capabilities
  assert.equal(typeof textDocumentSync === 'number' ? textDocumentSync : textDocumentSync?.change, 2)
  assert.equal(positionEncoding ?? 'utf-16', 'utf-16')
  assert.ok(definitionProvider && referencesProvider && diagnosticProvider)

  const binding = location(uri(root, 'pages/index/index.wxml'), 3, 47, 'onTap')
  const script = await readFile(new URL(uri(root, 'pages/index/index.js')), 'utf8')
  const scriptLines = script.split('\n')
  const methodLine = scriptLines.findIndex(line => line.includes('onTap('))
  const methodText = scriptLines[methodLine]
  assert.ok(methodText)
  const method = location(uri(root, 'pages/index/index.js'), methodLine, methodText.indexOf('onTap'), 'onTap')
  await client.open(binding.uri, 'wxml', await readFile(new URL(binding.uri), 'utf8'))
  assert.deepEqual(await client.definition(binding), method)
  assert.deepEqual(await client.references(method), [binding])
  assert.deepEqual(await client.diagnostics(binding.uri), [])

  const typo = location(binding.uri, 3, 47, 'onTapp')
  await client.change(binding.uri, 2, { range: binding.range, text: 'onTapp' })
  assertMissing(await client.diagnostics(binding.uri), typo, 'onTapp', 'Page')
  assert.equal(await client.definition(typo), null)
  assert.deepEqual(await client.references(method), [])

  await client.open(method.uri, 'javascript', script)
  await client.change(method.uri, 2, { range: method.range, text: 'onTapp' })
  const renamed = location(method.uri, methodLine, method.range.start.character, 'onTapp')
  assert.deepEqual(await client.definition(typo), renamed)
  assert.deepEqual(await client.references(renamed), [typo])
  assert.deepEqual(await client.diagnostics(binding.uri), [])

  await client.close(method.uri)
  await client.change(binding.uri, 3, { range: typo.range, text: 'onTap' })
  assert.deepEqual(await client.definition(binding), method)
  assert.deepEqual(await client.diagnostics(binding.uri), [])
})

test('Ant Design Mini resolves handleTap and all three bindings, including the declaration only on request', async (t) => {
  const root = join(samples, 'community/ant-design-button')
  const client = await connect(t, uri(root))
  const template = uri(root, 'pages/index/index.wxml')
  const method = location(uri(root, 'pages/index/index.js'), 5, 2, 'handleTap')
  const first = location(template, 5, 78, 'handleTap')
  const bindings = [first, location(template, 6, 78, 'handleTap'), location(template, 7, 75, 'handleTap')]
  assert.deepEqual(await client.definition(first), method)
  assert.deepEqual(new Set(await client.references(method)), new Set(bindings))
  assert.deepEqual(new Set(await client.references(method, true)), new Set([...bindings, method]))
  assert.deepEqual(await client.diagnostics(template), [])
})

test('Component.methods uses UTF-16 positions across CRLF and ignores dynamic bindings and unrelated pages', async (t) => {
  const root = await temporaryDirectory(t)
  const marker = join(root, 'executed')
  await writeFile(join(root, 'page.js'), `process.getBuiltinModule('node:fs').writeFileSync(${JSON.stringify(marker)}, 'ran')\nPage({ save() {}, other() {} })`)
  await writeFile(join(root, 'page.wxml'), '<view bindtap="save" />')
  await writeFile(join(root, 'button.wxml'), [
    '<view>',
    '\u{1F680}<view catchtap="save" />',
    '\u{1F680}<view bindtap="other" />',
    '<view bindtap="{{dynamic}}" />',
    '</view>',
  ].join('\r\n'))
  const script = 'Component({\r\n  methods: {\r\n    /*\u{1F680}*/ save(event: unknown) {},\r\n  },\r\n  other() {},\r\n})'
  await writeFile(join(root, 'button.ts'), script)
  const client = await connect(t, uri(root))
  const page = location(uri(root, 'page.wxml'), 0, 15, 'save')
  assert.deepEqual(await client.definition(page), location(uri(root, 'page.js'), 1, 7, 'save'))
  await assert.rejects(stat(marker), { code: 'ENOENT' })

  const binding = location(uri(root, 'button.wxml'), 1, 18, 'save')
  const method = location(uri(root, 'button.ts'), 2, 11, 'save')
  const missing = location(binding.uri, 2, 17, 'other')
  assert.deepEqual(await client.definition(binding), method)
  assert.deepEqual(await client.references(method), [binding])
  assert.equal(await client.definition(missing), null)
  assertMissing(await client.diagnostics(binding.uri), missing, 'other', 'Component.methods')

  await client.open(method.uri, 'typescript', script)
  const uncertain = [
    'const shared = Behavior({}); Component({ behaviors: [shared], methods: {} })',
    'Component({ methods: { ...shared } })',
    'Page({ ...shared })',
    'Page(wrap({}))',
    'const nativePage = Page; globalThis.Page = opts => nativePage({ save() {}, ...opts }); Page({})',
    'const original = Component; (Component as typeof Component) = wrap(original); Component({})',
    'globalThis["Component"] = wrap(Component); Component({})',
  ]
  for (const [index, text] of uncertain.entries()) {
    await client.change(method.uri, index + 2, { text })
    assert.deepEqual(await client.diagnostics(binding.uri), [], text)
  }
})

test('a second same-stem script makes a binding ambiguous until the unsaved file closes', async (t) => {
  const root = await temporaryDirectory(t)
  const client = await connect(t, uri(root))
  const binding = location(uri(root, 'counter.wxml'), 0, 16, 'save')
  const script = uri(root, 'counter.ts')
  await client.open(binding.uri, 'wxml', '<view bind:tap="save" />')
  await client.open(script, 'typescript', 'Page({ "save": () => {} })')
  await client.open(uri(root, 'counter.js'), 'javascript', 'Page({})')
  assert.equal(await client.definition(binding), null)
  assert.deepEqual(await client.diagnostics(binding.uri), [])
  await client.close(uri(root, 'counter.js'))
  assert.deepEqual(await client.definition(binding), location(script, 0, 8, 'save'))
})

test('extended events use exact UTF-16 ranges and distinguish partial, skipped and absent results', async (t) => {
  const root = await temporaryDirectory(t)
  const client = await connect(t, uri(root))
  const file = 'button.wxml'
  const wxml = uri(root, file)
  const ts = uri(root, 'button.ts')
  const attrs = ['mut-bind:tap', 'capture-bind:touchstart', 'capture-catch:touchend', 'bind:tap', 'catchtap']
  const lines = attrs.map(attr => `\u{1F680}<view ${attr}="save" />`)
  const template = [...lines, '<view bindtap="{{action}}" />', '<view bindtap="mod.tap" />', '<view bindtap="lost" />'].join('\r\n')
  const method = location(ts, 0, 23, 'save')
  await client.open(wxml, 'wxml', template)
  await client.open(ts, 'typescript', 'Component({ methods: { save() {} } })')
  const bindings = lines.map((text, line) => location(wxml, line, text.indexOf('save'), 'save'))
  for (const binding of bindings) assert.deepEqual(await client.definition(binding), method)
  assert.deepEqual(await client.references(method), bindings)

  const references = await client.query({ operation: 'references', file: 'button.ts', ...method.range.start })
  assert.equal(references.status, 'partial')
  assert.deepEqual(references.locations, bindings.map(({ range }) => ({ file, range, symbol: 'save' })))
  const result = await client.query({ operation: 'diagnostics', file })
  assert.equal(result.status, 'partial')
  assert.deepEqual(result.skipped.map(item => item.reason), ['dynamic-event', 'member-expression'])
  assert.deepEqual(result.skipped[0]?.range, location(wxml, 5, 15, '{{action}}').range)
  assertMissing(await client.diagnostics(wxml), location(wxml, 7, 15, 'lost'), 'lost', 'Component.methods')
  assert.match(result.diagnostics[0]!.hint, /Component\.methods.*button\.ts/u)

  const query = { operation: 'definition', file, character: 16 }
  const dynamic = await client.query({ ...query, line: 5 })
  assert.equal(dynamic.status, 'skipped')
  assert.equal(dynamic.skipped[0]?.reason, 'dynamic-event')
  const missing = await client.query({ ...query, line: 7 })
  assert.equal(missing.status, 'not-found')
  assert.deepEqual(missing.diagnostics, result.diagnostics)
  await assert.rejects(client.query({ ...query, line: 5, projectPath: '..' }), { code: -32602 })
})

test('an uncertain registration explains why a binding is skipped without emitting a missing error', async (t) => {
  const root = await temporaryDirectory(t)
  const client = await connect(t, uri(root))
  const file = 'x.wxml'
  const script = uri(root, 'x.js')
  const binding = location(uri(root, file), 0, 15, 'save')
  await client.open(binding.uri, 'wxml', '<view bindtap="save"/>')
  const query = { operation: 'definition', file, ...binding.range.start }
  assert.equal((await client.query(query)).skipped[0]?.reason, 'missing-script')
  await client.open(script, 'javascript', 'Page({})')
  const cases = [
    ['Component({ behaviors: [shared] })', 'has-behaviors'],
    ['Page({ ...shared })', 'has-spread'],
    ['Component({ methods: { [key]() {} } })', 'computed-key'],
    ['Page(wrap({}))', 'non-literal-options'],
    ['createPage({})', 'unknown-registration'],
    ['Page({ save: handler })', 'indirect-handler'],
    ['const original = Page; Object.assign(globalThis, { Page: o => original({ save() {}, ...o }) }); Page({})', 'ambiguous-registration'],
    ['Object.defineProperty(globalThis, "Component", { value: wrapped }); Component({})', 'ambiguous-registration'],
  ] as const
  for (const [i, [text, reason]] of cases.entries()) {
    await client.change(script, i + 2, { text })
    const result = await client.query(query)
    assert.equal(result.status, 'skipped', text)
    assert.partialDeepStrictEqual(result.skipped[0], { file, range: binding.range, reason })
    assert.ok(result.skipped[0]?.message)
    assert.deepEqual(await client.diagnostics(binding.uri), [])
  }
  await client.change(script, cases.length + 2, { text: 'Object.assign(globalThis, { theme: "light" }); Component({ behaviors: [], methods: {} })' })
  assertMissing(await client.diagnostics(binding.uri), binding, 'save', 'Component.methods')
})

test('syntax diagnostics survive a missing or ambiguous sibling and clear after an unsaved repair', async (t) => {
  const root = await temporaryDirectory(t)
  const client = await connect(t, uri(root))
  const file = 'broken.wxml'
  const template = uri(root, file)
  await client.open(template, 'wxml', '<view>\r\n\u{1F680}</text>')
  const mismatch = (await client.diagnostics(template)).find(item => item.code === 'template/mismatched-tag')
  assert.partialDeepStrictEqual(mismatch, { severity: 1, range: location(template, 1, 2, '</text>').range })
  const report = await client.query({ operation: 'diagnostics', file })
  const finding = report.diagnostics.find(item => item.code === 'template/mismatched-tag')
  assert.ok(finding && finding.hint && finding.file === file)
  assert.deepEqual(mismatch?.data, { hint: finding.hint })
  await client.open(uri(root, 'broken.js'), 'javascript', 'Page({})')
  await client.open(uri(root, 'broken.ts'), 'typescript', 'Page({})')
  await client.change(template, 2, { text: '<view>' })
  assert.equal((await client.diagnostics(template))[0]?.code, 'template/unclosed-tag')
  await client.change(template, 3, { text: '<view bindtap="missing" />' })
  assert.deepEqual(await client.diagnostics(template), [])
  assert.equal((await client.query({ operation: 'diagnostics', file })).skipped[0]?.reason, 'ambiguous-script')
})

test('initialize rejects non-file roots', async (t) => {
  await assert.rejects(connect(t, 'https://example.invalid/app'), { code: -32602 })
})

test('rejects outside documents and symlink escapes through parents and both directions of a pair', async (t) => {
  const base = await temporaryDirectory(t)
  const root = join(base, 'app')
  const outside = join(base, 'app-other')
  await mkdir(root)
  await mkdir(outside)
  await writeFile(join(outside, 'page.js'), 'Page({ save() {} })')
  await writeFile(join(outside, 'page.wxml'), '<view bindtap="save" />')
  await symlink(outside, join(root, 'linked'), 'dir')
  await writeFile(join(root, 'a.wxml'), '<view bindtap="save" />')
  await symlink(join(outside, 'page.js'), join(root, 'a.js'))
  await writeFile(join(root, 'b.js'), 'Page({ save() {} })')
  await symlink(join(outside, 'page.wxml'), join(root, 'b.wxml'))

  const client = await connect(t, uri(root))
  const invalid = { code: -32602 }
  for (const document of ['untitled:page.wxml', uri(outside, 'page.wxml'), uri(root, 'linked/page.wxml'), uri(root, 'b.wxml')]) {
    await assert.rejects(client.diagnostics(document), invalid, document)
  }
  await assert.rejects(client.definition(location(uri(root, 'a.wxml'), 0, 15, 'save')), invalid)
  await client.open(uri(root, 'a.wxml'), 'wxml', '<view></text>')
  const syntax = await client.query({ operation: 'diagnostics', file: 'a.wxml' })
  assert.equal(syntax.diagnostics[0]?.code, 'template/mismatched-tag')
  assert.equal(syntax.skipped[0]?.reason, 'invalid-template')
  await client.change(uri(root, 'a.wxml'), 2, { text: '<view bindtap="save" />' })
  await assert.rejects(client.diagnostics(uri(root, 'a.wxml')), invalid)
  await assert.rejects(client.references(location(uri(root, 'b.js'), 0, 7, 'save')), invalid)
})

test('a nested lookup cannot follow an initialized root replaced by a symlink', async (t) => {
  const base = await temporaryDirectory(t)
  const root = join(base, 'app')
  const outside = join(base, 'other')
  for (const directory of [root, outside]) {
    await mkdir(join(directory, 'nested'), { recursive: true })
    await writeFile(join(directory, 'nested/page.wxml'), '<view bindtap="save" />')
  }
  await writeFile(join(root, 'nested/page.js'), 'Page({})')
  await writeFile(join(outside, 'nested/page.js'), 'Page({ save() {} })')
  const client = await connect(t, uri(root))
  const binding = location(uri(root, 'nested/page.wxml'), 0, 15, 'save')
  assertMissing(await client.diagnostics(binding.uri), binding, 'save', 'Page')
  await rename(root, join(base, 'moved'))
  await symlink(outside, root, 'dir')
  await assert.rejects(client.definition(binding), { code: -32602 })
})
