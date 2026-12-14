import type { SourceRange, Token } from '@weapp-vite/wxml'
import { DiagnosticSeverity } from 'vscode-languageserver/node'
import type { Position } from 'vscode-languageserver/node'
import type { Source } from './project.ts'
import type { QueryResult, Skipped } from './query.ts'
import type { MethodAnalysis } from './methods.ts'

const reasons = {
  'dynamic-event': 'The event value contains an interpolation, not a fixed method name.',
  'member-expression': 'A member expression may refer to WXS rather than a page method.',
  'unsupported-handler': 'The event value is not a literal handler identifier.',
  'missing-script': 'No same-stem JS or TS source is available.',
  'ambiguous-script': 'Both JS and TS siblings exist; the active script is unknown.',
  'missing-template': 'No same-stem WXML source is available.',
  'invalid-template': 'Fix WXML syntax before relying on binding navigation.',
  'invalid-script': 'The script contains syntax errors.',
  'unknown-registration': 'No direct Page or Component registration was found.',
  'ambiguous-registration': 'The registration is shadowed, reassigned or not unique.',
  'non-literal-options': 'The registration options or methods are not a direct object literal.',
  'has-behaviors': 'A behavior may supply the binding.',
  'has-spread': 'A spread may supply or replace the binding.',
  'computed-key': 'A computed property may supply or replace the binding.',
  'inherited-methods': 'The handler may be inherited from a prototype.',
  'indirect-handler': 'The property is not a statically identifiable method or function literal.',
}

export type Reason = keyof typeof reasons
export type Lookup = { operation: 'definition', position: Position }
  | { operation: 'references', position: Position, includeDeclaration: boolean }
  | { operation: 'diagnostics' }

export interface TemplateContext {
  template: Source
  tokens: readonly Token[]
  loadRegistration(): { script: Source, registration: MethodAnalysis } | Reason
}

export function range({ document }: Source, span: SourceRange) {
  return { start: document.positionAt(span.start), end: document.positionAt(span.end) }
}

export function skipped(source: Source, reason: Reason, span?: SourceRange): Skipped {
  const item: Skipped = { file: source.file, reason, message: reasons[reason] }
  if (span) item.range = range(source, span)
  return item
}

export function isEvent(name: string) {
  return /^(?:bind|catch|mut-bind|capture-bind|capture-catch):?[\w-]+$/u.test(name)
}

interface Binding extends SourceRange {
  name: string
  reason?: Reason
}

function* bindings({ template, tokens }: TemplateContext): Generator<Binding> {
  const source = template.document.getText()
  for (const token of tokens) {
    if (token.kind !== 'tag' || token.closing) continue
    for (const attr of token.attributes) {
      if (!isEvent(attr.name)) continue
      const { valueStart, valueEnd } = attr
      if (valueStart === undefined || valueEnd === undefined) continue
      // rawValue includes the outer quotes. Keep original UTF-16 offsets, not decoded lengths.
      const value = source.slice(valueStart, valueEnd)
      const name = value.trim()
      if (!name) continue
      const start = valueStart + value.indexOf(name)
      const binding: Binding = { name, start, end: start + name.length }
      if (name.includes('{{')) binding.reason = 'dynamic-event'
      else if (name.includes('.')) binding.reason = 'member-expression'
      else if (!/^[$_\p{ID_Start}][$\u200C\u200D\p{ID_Continue}]*$/u.test(name)) binding.reason = 'unsupported-handler'
      yield binding
    }
  }
}

function findReferences(ctx: TemplateContext, position: Position, includeDeclaration: boolean, result: QueryResult) {
  const resolved = ctx.loadRegistration()
  if (typeof resolved === 'string') return false
  const { script, registration } = resolved
  const offset = script.document.offsetAt(position)
  for (const [symbol, method] of registration.methods) {
    if (offset < method.start || offset >= method.end) continue
    if (method.reason) {
      result.skipped.push(skipped(script, method.reason, method))
      return true
    }
    if (includeDeclaration) result.locations.push({ file: script.file, range: range(script, method), symbol })
    for (const binding of bindings(ctx)) {
      if (binding.reason) result.skipped.push(skipped(ctx.template, binding.reason, binding))
      else if (binding.name === symbol) result.locations.push({ file: ctx.template.file, range: range(ctx.template, binding), symbol })
    }
    return true
  }
  return false
}

export function queryEvents(ctx: TemplateContext, request: Lookup, result: QueryResult) {
  if (request.operation === 'references') return findReferences(ctx, request.position, request.includeDeclaration, result)
  const { template } = ctx
  const offset = request.operation === 'definition' ? template.document.offsetAt(request.position) : undefined
  for (const binding of bindings(ctx)) {
    if (offset !== undefined && (offset < binding.start || offset >= binding.end)) continue
    const resolved = binding.reason ?? ctx.loadRegistration()
    if (typeof resolved === 'string') {
      result.skipped.push(skipped(template, resolved, binding))
      continue
    }
    const { registration, script } = resolved
    const method = registration.methods.get(binding.name)
    if (method && !method.reason) {
      if (offset !== undefined) result.locations.push({ file: script.file, range: range(script, method), symbol: binding.name })
      continue
    }
    const reason = method?.reason ?? registration.reason
    if (reason) {
      result.skipped.push(skipped(template, reason, binding))
      continue
    }
    result.diagnostics.push({
      file: template.file,
      range: range(template, binding),
      severity: DiagnosticSeverity.Error,
      code: 'missing-event-handler',
      message: `Event handler '${binding.name}' is missing from ${registration.owner}.`,
      hint: `Check the spelling of '${binding.name}' or define it in ${registration.owner} in ${script.file}.`,
    })
  }
  return Boolean(result.locations.length || result.skipped.length || result.diagnostics.length)
}
