import { decodeAttribute, interpolations } from '@weapp-vite/wxml'
import type { SourceRange } from '@weapp-vite/wxml'
import ts from 'typescript'
import { isEvent, range, skipped } from './bindings.ts'
import type { Lookup, Reason as RegistrationReason, TemplateContext } from './bindings.ts'
import { unwrap } from './methods.ts'
import type { MethodAnalysis } from './methods.ts'
import type { Source } from './project.ts'
import type { QueryResult } from './query.ts'

const reasons = {
  'unresolved-data': 'No static declaration was found. setData may supply this field at runtime.',
  'non-literal-data': 'The data value is not a direct object literal.',
  'ambiguous-data': 'Both data and properties declare this field.',
  'has-spread': 'A spread may supply or replace this data field.',
  'computed-key': 'A computed key may supply or replace this data field.',
  'has-behaviors': 'A behavior may supply this data field.',
  'dynamic-index': 'A runtime index prevents static lookup of this data path.',
  'template-scope': 'Named templates receive their own data from the caller.',
  'unsupported-expression': 'The interpolation is not a supported data expression.',
}

type Reason = keyof typeof reasons
interface Field {
  name: Exclude<ts.PropertyName, ts.ComputedPropertyName>
  value: ts.Node
  reason: Reason | undefined
  children?: Fields
}
interface Fields {
  entries: Map<string, Field>
  missing: Reason
}

function fields(object: ts.Node, override?: Reason): Fields {
  const entries = new Map<string, Field>()
  if (!ts.isObjectLiteralExpression(object)) return { entries, missing: override ?? 'non-literal-data' }
  // Only later writes can replace a literal key. Keep their uncertainty local to this object.
  for (let i = object.properties.length - 1; i >= 0; i--) {
    const member = object.properties[i]!
    if (ts.isSpreadAssignment(member) || ts.isComputedPropertyName(member.name)) {
      override ??= ts.isSpreadAssignment(member) ? 'has-spread' : 'computed-key'
      continue
    }
    const key = member.name.text
    if (entries.has(key) || (key === '__proto__' && ts.isPropertyAssignment(member))) continue
    const value = ts.isPropertyAssignment(member) ? unwrap(member.initializer) : member
    entries.set(key, { name: member.name, value, reason: override })
  }
  return { entries, missing: override ?? 'unresolved-data' }
}

function children(field: Field) {
  return field.children ??= fields(field.value, field.reason)
}

interface DataFields {
  root: Fields
  properties: Fields | undefined
}

function dataFields(registration: MethodAnalysis): DataFields {
  const options = fields(registration.options)
  const data = options.entries.get('data')
  const root: Fields = data ? children(data) : { entries: new Map(), missing: options.missing }
  const props = registration.owner === 'Page' ? undefined : options.entries.get('properties')
  const properties = props && children(props)
  // Component data and properties occupy one namespace. An unknown key in
  // either object can shadow an otherwise explicit key in the other.
  if (registration.owner === 'Component.methods') {
    const other = properties?.missing ?? options.missing
    if (other !== 'unresolved-data') {
      for (const field of root.entries.values()) field.reason ??= other
    }
  }
  if (properties) {
    const dataMissing = root.missing
    if (root.missing === 'unresolved-data') root.missing = properties.missing
    for (const [key, prop] of properties.entries) {
      const duplicate = root.entries.get(key)
      if (duplicate) {
        duplicate.reason = 'ambiguous-data'
        prop.reason = 'ambiguous-data'
      }
      else if (dataMissing !== 'unresolved-data') {
        prop.reason ??= dataMissing
      }
      // type, observer, etc. describe the property; only a literal default supplies nested fields.
      if (ts.isObjectLiteralExpression(prop.value)) {
        const initial = children(prop).entries.get('value')
        prop.children = initial ? children(initial) : { entries: new Map(), missing: 'non-literal-data' }
      }
    }
  }
  const behaviors = options.entries.get('behaviors')?.value
  if (behaviors && !(ts.isArrayLiteralExpression(behaviors) && !behaviors.elements.length)
    && root.missing === 'unresolved-data') root.missing = 'has-behaviors'
  return { root, properties }
}

function keyRange(name: ts.Node, file: ts.SourceFile) {
  const quote = ts.isStringLiteralLike(name) ? 1 : 0
  return { start: name.getStart(file) + quote, end: name.end - quote }
}

function contains(span: SourceRange, offset: number) {
  return offset >= span.start && offset < span.end
}

function declaration(object: Fields, file: ts.SourceFile, offset: number): Field | undefined {
  for (const field of object.entries.values()) {
    if (contains(keyRange(field.name, file), offset)) return field
    if (offset >= field.value.pos && offset < field.value.end && ts.isObjectLiteralExpression(field.value)) {
      return declaration(children(field), file, offset)
    }
  }
}

type Read = (name: string, span: SourceRange, parent?: Field | Reason) => Field | Reason | undefined
type Skip = (span: SourceRange, reason: Reason) => void

function invalid(node: ts.Node): boolean {
  return !!(node.flags & ts.NodeFlags.ThisNodeHasError) || ts.isFunctionLike(node) || ts.isClassLike(node)
    || !!ts.forEachChild(node, invalid)
}

function expression(raw: string, start: number, quote: string | undefined, cursor: number | undefined, read: Read, skip: Skip) {
  const code = decodeAttribute(raw, 'legacy', false, quote)
  // An escaped outer quote consumes two source units but only one JS unit.
  let offsets: number[] | undefined
  if (code.length !== raw.length) {
    offsets = []
    for (let i = 0; i < raw.length; i++) {
      offsets.push(i)
      if (raw[i] === '\\') i++
    }
    offsets.push(raw.length)
  }
  // Template arguments may omit braces around a list of object entries.
  const object = /^\s*(?:\.\.\.|[$_\p{ID_Start}][$\u200C\u200D\p{ID_Continue}]*\s*:)/u.test(code)
  const prefix = object ? '({' : '('
  const file = ts.createSourceFile('binding.js', prefix + code + (object ? '})' : ')'), ts.ScriptTarget.Latest)
  const statement = file.statements[0]
  if (!statement || file.statements.length !== 1 || !ts.isExpressionStatement(statement) || invalid(file)) {
    skip({ start, end: start + raw.length }, 'unsupported-expression')
    return
  }
  function original(pos: number) {
    const offset = pos - prefix.length
    return start + (offsets?.[offset] ?? offset)
  }
  function span(node: ts.Node) {
    const key = keyRange(node, file)
    return { start: original(key.start), end: original(key.end) }
  }
  function visit(node: ts.Node): Field | Reason | undefined {
    if (ts.isParenthesizedExpression(node)) return visit(node.expression)
    if (ts.isIdentifier(node)) return node.text === 'undefined' ? undefined : read(node.text, span(node))
    if (ts.isPropertyAssignment(node)) {
      if (ts.isComputedPropertyName(node.name)) visit(node.name.expression)
      visit(node.initializer)
      return
    }
    if (ts.isPropertyAccessExpression(node) || ts.isElementAccessExpression(node)) {
      const base = visit(node.expression)
      const key = ts.isPropertyAccessExpression(node) ? node.name : node.argumentExpression
      if (ts.isElementAccessExpression(node) && !ts.isStringLiteralLike(key) && !ts.isNumericLiteral(key)) {
        visit(key)
        if (!base) return
        if (cursor === undefined && typeof base !== 'string') skip(span(key), 'dynamic-index')
        return 'dynamic-index'
      }
      if (base && (ts.isIdentifier(key) || ts.isStringLiteralLike(key) || ts.isNumericLiteral(key))) {
        return read(key.text, span(key), base)
      }
      return
    }
    ts.forEachChild(node, child => {
      if (cursor === undefined || (cursor >= original(child.pos) && cursor < original(child.end))) visit(child)
    })
  }
  visit(statement.expression)
}

interface Scope {
  outer: Scope | undefined
  end: number | undefined
  item: string | undefined
  index: string | undefined
  named: boolean
}

function walkBindings({ template, tokens }: TemplateContext, offset: number | undefined, read: Read, skip: Skip) {
  const modules = new Set<string>()
  for (const token of tokens) {
    if (token.kind !== 'tag' || token.closing || token.name !== 'wxs') continue
    const name = token.attributes.find(attr => attr.name === 'module')?.value
    if (name) modules.add(name.trim())
  }
  let scope: Scope | undefined
  function scan(value: string, start: number, current: Scope | undefined, quote?: string) {
    if (offset !== undefined && (offset < start || offset >= start + value.length)) return
    for (const part of interpolations(value, 'legacy', quote)) {
      const from = start + part.start + 2
      if (offset !== undefined && (offset < from || offset >= start + part.end - 2)) continue
      expression(value.slice(part.start + 2, part.end - 2), from, quote, offset, (name, span, parent) => {
        if (!parent) {
          if (modules.has(name)) return
          for (let s = current; s; s = s.outer) {
            if (s.item === name || s.index === name) return
            if (s.named) {
              skip(span, 'template-scope')
              return
            }
          }
        }
        return read(name, span, parent)
      }, skip)
    }
  }
  const text = template.document.getText()
  for (const [i, token] of tokens.entries()) {
    if (offset !== undefined && token.start > offset) break
    if (token.kind === 'text') {
      if (offset === undefined || offset < token.end) scan(text.slice(token.start, token.end), token.start, scope)
      continue
    }
    if (token.kind !== 'tag') continue
    if (token.closing) {
      if (scope?.end === i) scope = scope.outer
      continue
    }
    const attrs = token.attributes
    const loop = attrs.find(attr => attr.name === 'wx:for' || attr.name === 'wx:for-items')
    const named = token.name === 'template' && attrs.some(attr => attr.name === 'name')
    const inner: Scope | undefined = loop || named ? {
      outer: scope, end: token.matching, named,
      item: loop && (attrs.find(attr => attr.name === 'wx:for-item')?.value?.trim() || 'item'),
      index: loop && (attrs.find(attr => attr.name === 'wx:for-index')?.value?.trim() || 'index'),
    } : scope
    for (const attr of attrs) {
      if (!attr.value || attr.valueStart === undefined || isEvent(attr.name)
        || attr.name === 'wx:for-item' || attr.name === 'wx:for-index') continue
      // The iteration source sees only enclosing loops, regardless of attribute order.
      scan(attr.value, attr.valueStart, attr === loop ? scope : inner, attr.quote)
    }
    if (!token.selfClosing) scope = inner
  }
}

export function queryData(ctx: TemplateContext, request: Lookup, result: QueryResult): boolean {
  const { template } = ctx
  const offset = request.operation === 'definition' ? template.document.offsetAt(request.position) : undefined
  let loaded: { script: Source, registration: MethodAnalysis } | RegistrationReason | undefined
  let fields: DataFields | undefined
  let target: Field | undefined
  let handled = false
  function report(source: Source, span: SourceRange, reason: Reason) {
    result.skipped.push({ file: source.file, range: range(source, span), reason, message: reasons[reason] })
  }
  function skip(span: SourceRange, reason: Reason) {
    if (request.operation === 'references' || (offset !== undefined && !contains(span, offset))) return
    handled = true
    report(template, span, reason)
  }
  if (request.operation === 'references') {
    loaded = ctx.loadRegistration()
    if (typeof loaded === 'string') return false
    const { script, registration } = loaded
    const position = script.document.offsetAt(request.position)
    fields = dataFields(registration)
    target = declaration(fields.root, registration.file, position)
      ?? (fields.properties && declaration(fields.properties, registration.file, position))
    if (!target) return false
    const span = keyRange(target.name, registration.file)
    if (target.reason) {
      report(script, span, target.reason)
      return true
    }
    if (request.includeDeclaration) result.locations.push({
      file: script.file, range: range(script, span), symbol: target.name.text,
    })
    handled = true
  }
  walkBindings(ctx, offset, (name, span, parent) => {
    const selected = offset === undefined || contains(span, offset)
    loaded ??= ctx.loadRegistration()
    if (typeof loaded === 'string') {
      if (selected && (!parent || offset !== undefined)) {
        handled = true
        result.skipped.push(skipped(template, loaded, span))
      }
      return 'unresolved-data'
    }
    fields ??= dataFields(loaded.registration)
    const object = !parent ? fields.root : typeof parent === 'string' ? undefined : children(parent)
    const field = object?.entries.get(name) ?? (parent ? undefined : fields.properties?.entries.get(name))
    const reason = typeof parent === 'string' ? parent : field ? field.reason : object?.missing
    if (reason) {
      if (typeof parent !== 'string' || offset !== undefined) skip(span, reason)
      return reason
    }
    if (!field || !selected) return field
    if (request.operation === 'definition') {
      const { script, registration } = loaded
      result.locations.push({ file: script.file, range: range(script, keyRange(field.name, registration.file)), symbol: name })
      handled = true
    }
    else if (field === target) result.locations.push({ file: template.file, range: range(template, span), symbol: name })
    return field
  }, skip)
  return handled
}
