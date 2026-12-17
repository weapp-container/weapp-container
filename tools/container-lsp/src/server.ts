#!/usr/bin/env node
import { createConnection, DocumentDiagnosticReportKind, ErrorCodes, PositionEncodingKind, ResponseError, TextDocumentSyncKind } from 'vscode-languageserver/node'
import { navigate } from './navigation.ts'
import { traceError } from './trace.ts'
import { queryMethod, querySchema } from './query.ts'
import { Project } from './project.ts'

const connection = createConnection(process.stdin, process.stdout)
let project: Project | undefined
let shutdown = false

function workspace() {
  if (shutdown) throw new ResponseError(ErrorCodes.InvalidRequest, 'Server has shut down')
  if (!project) throw new ResponseError(ErrorCodes.ServerNotInitialized, 'Initialize the project first')
  return project
}

connection.onInitialize(({ rootUri, workspaceFolders }) => {
  if (project || shutdown) throw new ResponseError(ErrorCodes.InvalidRequest, 'Already initialized')
  const root = rootUri ?? workspaceFolders?.[0]?.uri
  if (!root) throw new ResponseError(ErrorCodes.InvalidParams, 'A project root URI is required')
  project = new Project(root)
  return {
    capabilities: {
      positionEncoding: PositionEncodingKind.UTF16,
      textDocumentSync: TextDocumentSyncKind.Incremental,
      definitionProvider: true,
      referencesProvider: true,
      diagnosticProvider: { interFileDependencies: true, workspaceDiagnostics: false },
      experimental: { sourceQuery: queryMethod },
    },
  }
})
connection.onShutdown(() => { shutdown = true })
connection.onDidOpenTextDocument(({ textDocument }) => workspace().open(textDocument))
connection.onDidChangeTextDocument(params => workspace().change(params))
connection.onDidCloseTextDocument(({ textDocument }) => workspace().close(textDocument.uri))

connection.onDefinition(({ textDocument, position }) => {
  const project = workspace()
  const target = navigate(project, textDocument.uri, { operation: 'definition', position })?.locations[0]
  return target ? { uri: project.uri(target.file), range: target.range } : null
})
connection.onReferences(({ textDocument, position, context }) => {
  const project = workspace()
  const result = navigate(project, textDocument.uri, { operation: 'references', position, includeDeclaration: context.includeDeclaration })
  return result?.locations.map(({ file, range }) => ({ uri: project.uri(file), range })) ?? null
})
connection.languages.diagnostics.on(({ textDocument }) => {
  const findings = navigate(workspace(), textDocument.uri, { operation: 'diagnostics' })?.diagnostics ?? []
  return {
    kind: DocumentDiagnosticReportKind.Full,
    items: findings.map(({ code, message, severity, range, hint }) => ({
      source: 'weapp-container', code, message, severity, range, data: { hint },
    })),
  }
})

// Standard LSP null/[] cannot distinguish unknown from absent. The read-only
// extension preserves that distinction without treating uncertainty as an error.
connection.onRequest(queryMethod, (params: unknown) => {
  const project = workspace()
  const parsed = querySchema.safeParse(params)
  if (!parsed.success) throw new ResponseError(ErrorCodes.InvalidParams, parsed.error.message)
  const request = parsed.data
  if (request.operation === 'trace') return traceError(project, request)
  const result = navigate(project, project.uri(request.file), request.operation === 'diagnostics'
    ? request
    : { operation: request.operation, position: request, includeDeclaration: false })
  if (!result) throw new ResponseError(ErrorCodes.InvalidParams, 'Source document not found')
  return result
})
connection.listen()
