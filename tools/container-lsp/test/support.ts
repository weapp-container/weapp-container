import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { once } from 'node:events'
import { mkdtemp, realpath, rm } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import type { TestContext } from 'node:test'
import { fileURLToPath, pathToFileURL } from 'node:url'
import { createMessageConnection } from 'vscode-jsonrpc/node'
import type { FullDocumentDiagnosticReport, InitializeResult, Location, TextDocumentContentChangeEvent } from 'vscode-languageserver'
import type { QueryResult } from '../src/query.ts'

const server = fileURLToPath(new URL('../src/server.ts', import.meta.url))
export const uri = (...parts: string[]) => pathToFileURL(join(...parts)).href

export async function temporaryDirectory(t: TestContext) {
  const path = await mkdtemp(join(tmpdir(), 'container-lsp-'))
  t.after(() => rm(path, { recursive: true, force: true }))
  return realpath(path)
}

export async function connect(t: TestContext, rootUri: string) {
  const child = spawn(process.execPath, [server, '--stdio'], { stdio: ['pipe', 'pipe', 'inherit'], timeout: 15_000 })
  const closed = once(child, 'close')
  const rpc = createMessageConnection(child.stdout, child.stdin)
  rpc.onClose(() => rpc.dispose())
  rpc.listen()
  let initialized = false
  t.after(async () => {
    if (initialized) await rpc.sendRequest('shutdown')
    await rpc.sendNotification('exit')
    const [code] = await closed
    if (initialized) assert.equal(code, 0)
  })

  const { capabilities } = await rpc.sendRequest<InitializeResult>('initialize', {
    processId: process.pid,
    rootUri,
    capabilities: { general: { positionEncodings: ['utf-16'] }, textDocument: { diagnostic: {} } },
  })
  initialized = true
  await rpc.sendNotification('initialized', {})
  return {
    capabilities,
    query: (params: object) => rpc.sendRequest<QueryResult>('weapp/sourceQuery', params),
    open: (uri: string, languageId: string, text: string) => rpc.sendNotification('textDocument/didOpen', {
      textDocument: { uri, languageId, version: 1, text },
    }),
    change: (uri: string, version: number, change: TextDocumentContentChangeEvent) => rpc.sendNotification('textDocument/didChange', {
      textDocument: { uri, version }, contentChanges: [change],
    }),
    close: (uri: string) => rpc.sendNotification('textDocument/didClose', { textDocument: { uri } }),
    definition: ({ uri, range }: Location) => rpc.sendRequest<Location | null>('textDocument/definition', {
      textDocument: { uri }, position: range.start,
    }),
    references: ({ uri, range }: Location, includeDeclaration = false) => rpc.sendRequest<Location[]>('textDocument/references', {
      textDocument: { uri }, position: range.start, context: { includeDeclaration },
    }),
    async diagnostics(uri: string) {
      const report = await rpc.sendRequest<FullDocumentDiagnosticReport>('textDocument/diagnostic', { textDocument: { uri } })
      assert.equal(report.kind, 'full')
      return report.items
    },
  }
}

export function location(uri: string, line: number, character: number, name: string): Location {
  return { uri, range: { start: { line, character }, end: { line, character: character + name.length } } }
}
