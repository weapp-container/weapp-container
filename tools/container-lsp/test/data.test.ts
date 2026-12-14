import assert from 'node:assert/strict'
import { readFile } from 'node:fs/promises'
import { join } from 'node:path'
import { test } from 'node:test'
import { connect, location, temporaryDirectory, uri } from './support.ts'

test('DevTools data navigation follows unsaved changes in both directions', async (t) => {
  const root = join(import.meta.dirname, '../../../examples/apps/devtools-loop-app')
  const client = await connect(t, uri(root))
  const use = location(uri(root, 'pages/index/index.wxml'), 2, '  <text id="count" class="count">Count: {{'.length, 'count')
  const field = location(uri(root, 'pages/index/index.js'), 2, 4, 'count')
  assert.deepEqual(await client.definition(use), field)
  assert.deepEqual(await client.references(field), [use])
  await client.open(use.uri, 'wxml', await readFile(new URL(use.uri), 'utf8'))
  await client.change(use.uri, 2, { range: use.range, text: 'total' })
  assert.equal(await client.definition(use), null)
  assert.deepEqual(await client.references(field), [])
  await client.open(field.uri, 'javascript', await readFile(new URL(field.uri), 'utf8'))
  await client.change(field.uri, 2, { range: field.range, text: 'total' })
  assert.deepEqual(await client.definition(use), field)
  assert.deepEqual(await client.references(field, true), [field, use])
  await client.close(field.uri)
  assert.equal(await client.definition(use), null)
})

test('nested component data and property defaults use segment ranges, not identically named keys', async (t) => {
  const root = await temporaryDirectory(t)
  const client = await connect(t, uri(root))
  const script = uri(root, 'card.ts')
  const template = uri(root, 'card.wxml')
  const data = `  data: { name: '', profile: { ...shared, 'name': '' } } as const,`
  const props = `  properties: { show: Boolean, guest: { type: Object, value: { name: '' } } },`
  await client.open(script, 'typescript', ['Component({', data, props, '})'].join('\r\n'))
  const attr = '\u{20000}<view title="{{show ? profile[\\"name\\"] : guest.name}}">'
  const text = `{{ profile.name }} {{name}} {{'name'}} {{ {name: show} }}`
  await client.open(template, 'wxml', [attr, text, '</view>'].join('\r\n'))
  const field = location(script, 1, data.lastIndexOf('name'), 'name')
  const profile = location(script, 1, data.indexOf('profile'), 'profile')
  const first = location(template, 0, attr.indexOf('name'), 'name')
  const second = location(template, 1, text.indexOf('name'), 'name')
  assert.deepEqual(await client.definition(first), field)
  assert.deepEqual(await client.references(field), [first, second])
  assert.deepEqual(await client.references(profile), [
    location(template, 0, attr.indexOf('profile'), 'profile'), location(template, 1, text.indexOf('profile'), 'profile'),
  ])
  const guest = location(script, 2, props.indexOf('name'), 'name')
  const fallback = location(template, 0, attr.lastIndexOf('name'), 'name')
  assert.deepEqual(await client.definition(fallback), guest)
  assert.deepEqual(await client.references(guest), [fallback])
  assert.deepEqual(await client.references(location(script, 2, props.indexOf('show'), 'show')), [
    location(template, 0, attr.indexOf('show'), 'show'), location(template, 1, text.indexOf('show'), 'show'),
  ])
  assert.deepEqual(await client.references(location(script, 1, data.indexOf('name'), 'name')), [
    location(template, 1, text.indexOf('{{name}}') + 2, 'name'),
  ])
  assert.equal(await client.definition(location(template, 0, first.range.end.character, '')), null)
  assert.deepEqual((await client.query({ operation: 'diagnostics', file: 'card.wxml' })).skipped, [])
})

test('iteration sources use enclosing scope; aliases, WXS, comments and event values are not data reads', async (t) => {
  const root = await temporaryDirectory(t)
  const client = await connect(t, uri(root))
  const file = 'loop.wxml'
  const template = uri(root, file)
  const script = uri(root, 'loop.js')
  const page = 'Page({ data: { row: [], item: 0, index: 1, i: 2, fmt: 3, title: 4 } })'
  const lines = [
    '<block wx:if="{{row.ok}}" wx:for-item="row" wx:for-index="i" wx:for="{{row}}">',
    '  <view wx:for="{{row.children}}">{{item.title}} {{index}} {{row}} {{i}}</view>',
    '  <view wx:for="{{item}}" title="{{item}}"/>',
    '  {{fmt.text(title)}} {{item}}',
    '</block>',
    '{{row}} {{i}} {{index}} <!-- {{row}} -->',
    '<wxs module="fmt">module.exports = "{{title}}"</wxs>',
    '<view bindtap="{{title}}"/>',
  ]
  await client.open(template, 'wxml', lines.join('\n'))
  await client.open(script, 'javascript', page)
  const field = (key: string) => location(script, 0, page.indexOf(`${key}:`), key)
  const use = (line: number, key: string) => location(template, line, lines[line]!.indexOf(key), key)
  assert.deepEqual(await client.references(field('row')), [location(template, 0, lines[0]!.lastIndexOf('row'), 'row'), use(5, 'row')])
  assert.deepEqual(await client.references(field('i')), [use(5, 'i')])
  assert.deepEqual(await client.references(field('item')), [use(2, 'item'), use(3, 'item')])
  assert.deepEqual(await client.references(field('index')), [use(5, 'index')])
  assert.deepEqual(await client.references(field('title')), [use(3, 'title')])
  assert.deepEqual(await client.references(field('fmt')), [])
  assert.equal(await client.definition(use(1, 'title')), null)
  const report = await client.query({ operation: 'diagnostics', file })
  assert.deepEqual(report.diagnostics, [])
  assert.deepEqual(report.skipped.map(item => item.reason), ['dynamic-event'])
})

test('dynamic indices retain independent reads but cannot resolve trailing members statically', async (t) => {
  const root = await temporaryDirectory(t)
  const client = await connect(t, uri(root))
  const file = 'items.wxml'
  const markup = '{{items[which].name}}'
  const text = `Page({ data: { items: [], which: 0, name: '' } })`
  const template = uri(root, file)
  const script = uri(root, 'items.js')
  await client.open(template, 'wxml', markup)
  await client.open(script, 'javascript', text)
  for (const name of ['items', 'which']) {
    const field = location(script, 0, text.indexOf(name), name)
    const read = location(template, 0, markup.indexOf(name), name)
    const result = await client.query({ operation: 'definition', file, ...read.range.start })
    assert.equal(result.status, 'ok')
    assert.deepEqual(result.locations, [{ file: 'items.js', range: field.range, symbol: name }])
    assert.deepEqual(await client.references(field), [read])
  }
  const key = location(template, 0, markup.indexOf('name'), 'name')
  const result = await client.query({ operation: 'definition', file, ...key.range.start })
  assert.partialDeepStrictEqual(result.skipped[0], { reason: 'dynamic-index', range: key.range })
  assert.deepEqual(await client.references(location(script, 0, text.indexOf('name'), 'name')), [])
})

test('unknown component keys in either namespace prevent false navigation in both directions', async (t) => {
  const root = await temporaryDirectory(t)
  const client = await connect(t, uri(root))
  await client.open(uri(root, 'card.wxml'), 'wxml', '{{title}}')
  const script = uri(root, 'card.ts')
  await client.open(script, 'typescript', '')
  const variants = [
    'Component({ data: { title: 1 }, properties: { ...props } })',
    'Component({ data: { ...model }, properties: { title: String } })',
    'Component({ ...base, data: { title: 1 } })',
  ]
  for (const [i, text] of variants.entries()) {
    await client.change(script, i + 2, { text })
    for (const input of [
      { operation: 'definition', file: 'card.wxml', line: 0, character: 2 },
      { operation: 'references', file: 'card.ts', line: 0, character: text.indexOf('title') },
    ]) {
      const result = await client.query(input)
      assert.deepEqual(result.locations, [], text)
      assert.equal(result.skipped[0]?.reason, 'has-spread')
    }
  }
})

test('uncertain data carries a targeted explanation, never a missing-field error', async (t) => {
  const root = await temporaryDirectory(t)
  const client = await connect(t, uri(root))
  const file = 'dynamic.wxml'
  const script = uri(root, 'dynamic.js')
  const binding = location(uri(root, file), 0, 2, 'title')
  const query = { operation: 'definition', file, ...binding.range.start }
  await client.open(binding.uri, 'wxml', '{{title}}')
  await client.open(script, 'javascript', 'Page({})')
  const cases = [
    ['Page({ onLoad() { this.setData({ title: 1 }) } })', 'unresolved-data'],
    ['Page({ data: model })', 'non-literal-data'],
    ['Page({ data: { title: 1, ...shared } })', 'has-spread'],
    ['Page({ data: { title: 1 }, [key]: options })', 'computed-key'],
    ['Component({ data: { title: 1 }, properties: { title: String } })', 'ambiguous-data'],
    ['Page({ data: { title: 1 } }); Page({})', 'ambiguous-registration'],
  ] as const
  for (const [i, [text, reason]] of cases.entries()) {
    await client.change(script, i + 2, { text })
    const result = await client.query(query)
    assert.equal(result.status, 'skipped', text)
    assert.partialDeepStrictEqual(result.skipped[0], { file, range: binding.range, reason })
    assert.ok(result.skipped[0]?.message)
    assert.deepEqual(result.locations, [])
    assert.deepEqual(await client.diagnostics(binding.uri), [])
  }
  const text = 'Page({ ...options, data: { ...shared, title: 1 } })'
  await client.change(script, cases.length + 2, { text })
  assert.deepEqual(await client.definition(binding), location(script, 0, text.indexOf('title'), 'title'))
})
