import assert from 'node:assert/strict'
import { execFile, spawn } from 'node:child_process'
import { once } from 'node:events'
import { mkdirSync, mkdtempSync, rmSync, symlinkSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { createInterface } from 'node:readline'
import { test } from 'node:test'
import type { TestContext } from 'node:test'
import { promisify } from 'node:util'
import type { QueryResult, SourceQuery } from '../src/query.ts'

const entry = join(import.meta.dirname, '../src/cli.ts')
const exec = promisify(execFile)
const template = 'pages/index.wxml'
const script = 'pages/index.ts'
const prefix = '<button data-label="\u{20000}" bindtap="'
const binding = { start: { line: 0, character: prefix.length }, end: { line: 0, character: prefix.length + 6 } }

function writeTemplate(project: string, value: string) {
  writeFileSync(join(project, template), `${prefix}${value}"></button>`)
}

function writePage(project: string) {
  mkdirSync(join(project, 'pages'), { recursive: true })
  writeFileSync(join(project, script), 'Page({\n  onSave() {},\n})\n')
  writeTemplate(project, 'onSave')
}

function fixture(t: TestContext) {
  const root = mkdtempSync(join(tmpdir(), 'container-source-'))
  t.after(() => rmSync(root, { recursive: true, force: true }))
  const project = join(root, 'app')
  writePage(project)
  return { root, project }
}

function cli(cwd: string, ...args: string[]) {
  return exec(process.execPath, [entry, ...args], { cwd, encoding: 'utf8', timeout: 10_000, killSignal: 'SIGKILL' })
}

async function connect(t: TestContext, project: string) {
  const child = spawn(process.execPath, [entry, 'mcp', '--project', project], {
    stdio: ['pipe', 'pipe', 'inherit'], timeout: 30_000, killSignal: 'SIGKILL',
  })
  t.after(async () => {
    assert.equal(child.exitCode, null, 'MCP exited before stdin EOF')
    const closed = once(child, 'close', { signal: AbortSignal.timeout(3_000) })
    child.stdin.end()
    try {
      assert.deepEqual(await closed, [0, null], 'MCP must exit cleanly on stdin EOF')
    } finally {
      if (child.exitCode === null && child.signalCode === null) child.kill('SIGKILL')
    }
  })
  const lines = createInterface({ input: child.stdout, crlfDelay: Infinity })[Symbol.asyncIterator]()
  let id = 0
  async function request(method: string, params: object) {
    child.stdin.write(`${JSON.stringify({ jsonrpc: '2.0', id: ++id, method, params })}\n`)
    const line = await lines.next()
    assert.ok(!line.done, `MCP closed before replying to ${method}`)
    const reply = JSON.parse(line.value)
    assert.equal(reply.jsonrpc, '2.0')
    assert.equal(reply.id, id)
    return reply
  }
  const init = await request('initialize', {
    protocolVersion: '2025-06-18', capabilities: {}, clientInfo: { name: 'source-test', version: '1' },
  })
  assert.ok(init.result?.capabilities.tools)
  child.stdin.write('{"jsonrpc":"2.0","method":"notifications/initialized"}\n')
  const call = (name: string, args: object) => request('tools/call', { name, arguments: args })
  return { request, call }
}

test('CLI and one live MCP session agree on UTF-16 navigation and diagnostics after disk edits', async (t) => {
  const { root, project } = fixture(t)
  const { call } = await connect(t, project)
  async function query({ operation, ...input }: SourceQuery): Promise<QueryResult> {
    const args = [operation, '--project', project]
    if ('file' in input) args.push('--file', input.file)
    if ('line' in input) args.push('--line', String(input.line), '--character', String(input.character), '--json')
    if ('error' in input) args.push('--kind', input.kind, '--error', input.error)
    if ('pack' in input && input.pack) args.push('--pack', input.pack)
    const { stdout } = await cli(root, ...args)
    const result = JSON.parse(stdout)
    const reply = await call(`container_source_${operation}`, input)
    assert.equal(reply.error, undefined)
    assert.notEqual(reply.result.isError, true)
    assert.deepEqual(reply.result.structuredContent, result)
    const [content] = reply.result.content
    assert.equal(content.type, 'text')
    assert.deepEqual(JSON.parse(content.text), result)
    return result
  }

  const definition = await query({ operation: 'definition', file: template, ...binding.start })
  assert.equal(definition.status, 'ok')
  assert.deepEqual(definition.locations, [{
    file: script, symbol: 'onSave', range: { start: { line: 1, character: 2 }, end: { line: 1, character: 8 } },
  }])
  const references = await query({ operation: 'references', file: script, line: 1, character: 3 })
  assert.equal(references.status, 'ok')
  assert.deepEqual(references.locations, [{ file: template, symbol: 'onSave', range: binding }])

  writeTemplate(project, 'onSava')
  const typo = await query({ operation: 'diagnostics', file: template })
  assert.equal(typo.status, 'ok')
  assert.equal(typo.diagnostics.length, 1)
  const [finding] = typo.diagnostics
  assert.ok(finding)
  assert.equal(finding.file, template)
  assert.deepEqual(finding.range, binding)
  assert.match(finding.hint, /\S/u)

  writeTemplate(project, '{{handler}}')
  const dynamic = await query({ operation: 'diagnostics', file: template })
  assert.equal(dynamic.status, 'skipped')
  assert.deepEqual(dynamic.diagnostics, [])
  assert.deepEqual(dynamic.skipped.map(item => item.file), [template])
  assert.equal(dynamic.skipped[0]?.reason, 'dynamic-event')

  writeFileSync(join(project, template), '<view></text>')
  const syntax = await query({ operation: 'diagnostics', file: template })
  assert.ok(syntax.diagnostics.some(item => item.code === 'template/mismatched-tag' && item.hint))
  writeTemplate(project, 'onSave')
  const repaired = await query({ operation: 'diagnostics', file: template })
  assert.deepEqual(repaired.diagnostics, [])
  assert.deepEqual(repaired.skipped, [])

  writeFileSync(join(project, script), 'Page({ data: { title: "ok" } })')
  writeFileSync(join(project, template), '<view>{{title}}</view>')
  const data = await query({ operation: 'definition', file: template, line: 0, character: 8 })
  assert.equal(data.locations[0]?.range.start.character, 15)
  const usages = await query({ operation: 'references', file: script, line: 0, character: 16 })
  assert.deepEqual(usages.locations.map(item => item.file), [template])
  writeFileSync(join(project, 'pages/index.json'), '{"usingComponents":{"my-card":"./card"}}')
  writeFileSync(join(project, 'pages/card.js'), 'Component({})')
  writeFileSync(join(project, 'pages/card.json'), '{"component":true}')
  writeFileSync(join(project, 'pages/card.wxml'), '<view/>')
  writeFileSync(join(project, template), '<my-card/>')
  const component = await query({ operation: 'definition', file: template, line: 0, character: 2 })
  assert.equal(component.locations[0]?.file, 'pages/card.js')
  const report = await query({ operation: 'trace', kind: 'compile', error: 'pages/index.ts:1:16: invalid field' })
  assert.equal(report.locations[0]?.range.start.character, 15)
  const unknown = await query({ operation: 'trace', kind: 'runtime', error: 'at render (dist/index.js:1:9)' })
  assert.equal(unknown.status, 'skipped')
  assert.deepEqual(unknown.locations, [])
})

test('MCP exposes only read-only source queries and both clients enforce the startup project', async (t) => {
  const { root, project } = fixture(t)
  const other = join(root, 'other')
  writePage(other)
  symlinkSync(other, join(project, 'link'), 'dir')
  const { request, call } = await connect(t, project)
  const list = await request('tools/list', {})
  const names: string[] = []
  for (const tool of list.result.tools) {
    names.push(tool.name)
    assert.equal(tool.annotations?.readOnlyHint, true)
    const trace = tool.name === 'container_source_trace'
    const fields = trace ? ['error', 'kind'] : tool.name === 'container_source_diagnostics' ? ['file'] : ['character', 'file', 'line']
    assert.deepEqual(Object.keys(tool.inputSchema.properties).sort(), trace ? [...fields, 'pack'] : fields)
    assert.deepEqual(tool.inputSchema.required.toSorted(), fields)
  }
  assert.deepEqual(names.sort(), ['container_source_definition', 'container_source_diagnostics', 'container_source_references', 'container_source_trace'])

  function rejected(reply: { error?: object, result?: { isError?: boolean } }) {
    assert.ok(reply.error || reply.result?.isError === true, JSON.stringify(reply))
  }
  async function invalid(...args: string[]) {
    await assert.rejects(cli(project, ...args), (error: unknown) =>
      error instanceof Error && 'code' in error && typeof error.code === 'number' && error.code !== 0, args.join(' '))
  }
  const diagnostics = 'container_source_diagnostics'
  rejected(await call(diagnostics, { file: template, projectPath: other }))
  rejected(await call('container_source_trace', { kind: 'runtime', error: 'app.js:1:2', pack: '../other' }))
  rejected(await call('container_source_trace', { kind: 'compile', error: 'app.js:1:2', projectPath: other }))
  rejected(await request('weapp/sourceQuery', { operation: 'diagnostics', file: template }))
  for (const file of [`../other/${template}`, `link/${template}`]) {
    rejected(await call(diagnostics, { file }))
    await invalid('diagnostics', '--project', project, '--file', file)
  }
  await invalid('diagnostics', '--file', template)
  await invalid('definition', '--project', project, '--file', template, '--line', '0.5', '--character', '0')
  const valid = await call(diagnostics, { file: template })
  assert.equal(valid.result.structuredContent.status, 'ok')
  assert.deepEqual(valid.result.structuredContent.diagnostics, [])
})
