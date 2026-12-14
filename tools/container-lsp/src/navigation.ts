import { scan } from '@weapp-vite/wxml'
import { DiagnosticSeverity } from 'vscode-languageserver/node'
import { queryEvents, range, skipped } from './bindings.ts'
import type { Lookup, Reason, TemplateContext } from './bindings.ts'
import { queryComponents, queryConfig } from './components.ts'
import { queryData } from './data.ts'
import { analyzeMethods } from './methods.ts'
import type { MethodAnalysis } from './methods.ts'
import type { Project, Source, Sources } from './project.ts'
import type { QueryResult } from './query.ts'

function syntaxHint(code: string) {
  switch (code) {
    case 'template/mismatched-tag': return 'Match the closing tag to the innermost open element.'
    case 'template/unclosed-tag': return 'Close this element or use a self-closing tag.'
    case 'template/invalid-interpolation': return 'Check the expression and its {{ and }} delimiters.'
    default: return 'Check the tag, attribute quotes and interpolation delimiters at this location.'
  }
}

const severity = { error: DiagnosticSeverity.Error, warning: DiagnosticSeverity.Warning, info: DiagnosticSeverity.Information }

function inspect(project: Project, sources: Sources, request: Lookup, result: QueryResult) {
  const { template, requested } = sources
  if (!template) {
    result.skipped.push({ file: requested, reason: 'missing-template', message: 'No same-stem WXML source is available.' })
    return
  }
  const { tokens, diagnostics } = scan(template.document.getText())
  for (const item of diagnostics) {
    result.diagnostics.push({ file: template.file, range: range(template, item), code: item.code,
      severity: severity[item.severity], message: item.message, hint: syntaxHint(item.code) })
  }
  if (diagnostics.some(item => item.severity === 'error')) {
    result.skipped.push(skipped(template, 'invalid-template'))
    return
  }

  // Resolve once per request, never across document versions or separate clients.
  let resolved: { script: Source, registration: MethodAnalysis } | Reason | undefined
  const ctx: TemplateContext = {
    template, tokens,
    loadRegistration() {
      if (resolved) return resolved
      const script = sources.loadScript()
      if (typeof script === 'string') resolved = script
      else {
        const registration = analyzeMethods(script.file, script.document.getText())
        resolved = typeof registration === 'string' ? registration : { script, registration }
      }
      return resolved
    },
  }
  if (request.operation === 'references') {
    const target = ctx.loadRegistration()
    if (typeof target === 'string') {
      result.skipped.push({ ...skipped(template, target), file: requested })
      return
    }
    if (queryEvents(ctx, request, result) || queryData(ctx, request, result)) return
    if (target.registration.reason) result.skipped.push(skipped(target.script, target.registration.reason))
    return
  }
  const event = queryEvents(ctx, request, result)
  if (request.operation === 'definition' && event) return
  const component = queryComponents(project, ctx, request, result)
  if (request.operation === 'definition' && component) return
  queryData(ctx, request, result)
}

export function navigate(project: Project, uri: string, request: Lookup): QueryResult | undefined {
  const result: QueryResult = { status: 'ok', locations: [], diagnostics: [], skipped: [] }
  const file = project.documentPath(uri)
  if (file.endsWith('.json')) {
    const config = project.get(file)
    if (!config) return
    queryConfig(project, config, request, result)
  }
  else {
    const sources = project.sources(uri, request.operation === 'references' ? 'script' : 'template')
    if (!sources) return
    inspect(project, sources, request, result)
  }
  if (result.skipped.length) {
    result.status = result.locations.length || result.diagnostics.length ? 'partial' : 'skipped'
  }
  else if (request.operation !== 'diagnostics' && !result.locations.length) result.status = 'not-found'
  return result
}
