import { dirname, extname, join, normalize } from 'node:path/posix'
import { scan } from '@weapp-vite/wxml'
import type { SourceRange, TagToken, Token } from '@weapp-vite/wxml'
import ts from 'typescript'
import { DiagnosticSeverity } from 'vscode-languageserver/node'
import { range, skipped } from './bindings.ts'
import type { Lookup, TemplateContext } from './bindings.ts'
import { analyzeMethods, unwrap } from './methods.ts'
import type { Project, Source } from './project.ts'
import type { QueryResult } from './query.ts'

interface Mapping {
  name: string
  key: SourceRange
  target: SourceRange
  path: string | undefined
}

interface Config {
  source: Source
  root: ts.ObjectLiteralExpression
  entries: Map<string, Mapping>
}

const reasons = {
  'invalid-component-config': 'Fix the JSON object and usingComponents declarations before navigating components.',
  'ambiguous-component': 'More than one component declaration or source matches this name or path.',
  'external-component': 'Plugin and npm component locations are resolved by the host, not the project.',
  'invalid-component-path': 'Expected a component path inside the project root.',
  'unresolved-component': 'The registration does not identify a local component source.',
  'invalid-component-route': 'Expected a project-relative page route or subpackage root.',
}

type Reason = keyof typeof reasons

function skip(result: QueryResult, source: Source, reason: Reason, span?: SourceRange) {
  const item = { file: source.file, reason, message: reasons[reason] }
  result.skipped.push(span ? { ...item, range: range(source, span) } : item)
}

function hasSyntaxError(node: ts.Node): boolean {
  return !!(node.flags & ts.NodeFlags.ThisNodeHasError) || !!ts.forEachChild(node, child => hasSyntaxError(child) || undefined)
}

function jsonObject(source: Source) {
  const file = ts.parseJsonText(source.file, source.document.getText())
  const root = file.statements[0]?.expression
  if (root && ts.isObjectLiteralExpression(root) && !hasSyntaxError(file)) return { file, root }
}

function field(object: ts.ObjectLiteralExpression, name: string) {
  for (const member of object.properties) {
    if (ts.isPropertyAssignment(member) && ts.isStringLiteral(member.name) && member.name.text === name) return member
  }
}

function stringSpan(file: ts.SourceFile, node: ts.StringLiteral): SourceRange {
  // The decoded string can be shorter than its original JSON spelling.
  return { start: node.getStart(file) + 1, end: node.end - 1 }
}

function parseConfig(source: Source, result: QueryResult): Config | undefined {
  const object = jsonObject(source)
  if (!object) {
    skip(result, source, 'invalid-component-config')
    return
  }
  const { file, root } = object
  const entries = new Map<string, Mapping>()
  let found = false
  for (const member of root.properties) {
    if (!ts.isPropertyAssignment(member) || !ts.isStringLiteral(member.name)) {
      skip(result, source, 'invalid-component-config')
      return
    }
    if (member.name.text !== 'usingComponents') continue
    if (found || !ts.isObjectLiteralExpression(member.initializer)) {
      skip(result, source, found ? 'ambiguous-component' : 'invalid-component-config', stringSpan(file, member.name))
      return
    }
    found = true
    for (const entry of member.initializer.properties) {
      if (!ts.isPropertyAssignment(entry) || !ts.isStringLiteral(entry.name) || !entry.name.text) {
        skip(result, source, 'invalid-component-config')
        return
      }
      const name = entry.name.text
      const key = stringSpan(file, entry.name)
      if (entries.has(name)) {
        skip(result, source, 'ambiguous-component', key)
        return
      }
      const value = entry.initializer
      const path = ts.isStringLiteral(value) ? value.text : undefined
      const target = ts.isStringLiteral(value) ? stringSpan(file, value) : { start: value.getStart(file), end: value.end }
      entries.set(name, { name, key, path, target })
    }
  }
  return { source, root, entries }
}

type Resolution = Source | Reason | 'missing-component'

function candidate(project: Project, stem: string): Source | 'ambiguous-component' | undefined {
  const js = project.get(`${stem}.js`)
  const typed = project.get(`${stem}.ts`)
  if (js && typed) return 'ambiguous-component'
  return js ?? typed ?? project.get(`${stem}.json`) ?? project.get(`${stem}.wxml`)
}

function resolveTarget(project: Project, owner: string, path: string): Resolution {
  if (path.startsWith('plugin://') || path.startsWith('npm:') || path.startsWith('@')) return 'external-component'
  if (path.startsWith('//') || /[\\:\0?#]/u.test(path)) return 'invalid-component-path'
  const rooted = path.startsWith('/')
  const local = rooted || path.startsWith('./') || path.startsWith('../')
  const relative = rooted ? normalize(path.slice(1)) : join(dirname(owner), path)
  if (relative === '..' || relative.startsWith('../')) return 'invalid-component-path'
  const extension = extname(relative)
  // Bare names may be npm specifiers. They are not proof of a missing local file.
  const missing = local ? 'missing-component' : 'unresolved-component'
  if (extension === '.ts' || extension === '.js') return project.get(relative) ?? missing
  const explicit = extension === '.json' || extension === '.wxml'
  const stem = explicit ? relative.slice(0, -extension.length) : relative
  const direct = path.endsWith('/') || stem === '.' ? undefined : candidate(project, stem)
  const index = explicit ? undefined : candidate(project, join(stem, 'index'))
  if (direct && index) return 'ambiguous-component'
  return direct ?? index ?? (extension && !explicit ? 'unresolved-component' : missing)
}

function definition(project: Project, source: Source, symbol: string, result: QueryResult) {
  const extension = extname(source.file)
  const stem = source.file.slice(0, -extension.length)
  if (extension === '.js' || extension === '.ts') {
    const registration = analyzeMethods(source.file, source.document.getText())
    if (typeof registration !== 'string') {
      const call = ts.findAncestor(registration.options, ts.isCallExpression)
      if (registration.owner !== 'Component.methods' || !call) {
        skip(result, source, 'unresolved-component')
        return
      }
      const name = unwrap(call.expression)
      const span = { start: name.getStart(registration.file), end: name.end }
      result.locations.push({ file: source.file, range: range(source, span), symbol })
      return
    }
    if (registration === 'ambiguous-registration' || registration === 'invalid-script') {
      result.skipped.push(skipped(source, registration))
      return
    }
  }

  // A factory may hide the registration. Anchor on actual component metadata or a template tag instead.
  const metadata = extension === '.json' ? source : project.get(`${stem}.json`)
  const object = metadata && jsonObject(metadata)
  if (metadata && object) {
    const component = field(object.root, 'component')
    if (component?.initializer.kind === ts.SyntaxKind.TrueKeyword && ts.isStringLiteral(component.name)) {
      result.locations.push({ file: metadata.file, range: range(metadata, stringSpan(object.file, component.name)), symbol })
      return
    }
  }
  const template = extension === '.wxml' ? source : project.get(`${stem}.wxml`)
  if (template) {
    const { tokens, diagnostics } = scan(template.document.getText())
    if (diagnostics.some(item => item.severity === 'error')) {
      result.skipped.push(skipped(template, 'invalid-template'))
      return
    }
    const tag = tokens.find(token => token.kind === 'tag' && !token.closing && token.name !== 'wxs')
    if (tag?.kind === 'tag') {
      result.locations.push({ file: template.file, range: range(template, tagSpan(tag)), symbol })
      return
    }
  }
  skip(result, source, 'unresolved-component')
}

function pageRoutes(config: Config, result: QueryResult) {
  const routes = new Set<string>()
  function route(node: ts.Expression | undefined) {
    if (node && ts.isStringLiteral(node) && node.text && !node.text.startsWith('/')
      && !/[\\:\0]/u.test(node.text) && !node.text.split('/').includes('..')) return node.text
    skip(result, config.source, 'invalid-component-route')
  }
  function pages(owner: ts.ObjectLiteralExpression, root: string) {
    const list = field(owner, 'pages')?.initializer
    if (!list || !ts.isArrayLiteralExpression(list)) return
    for (const item of list.elements) {
      const page = route(item)
      if (page) routes.add(join(root, page))
    }
  }
  pages(config.root, '')
  const packages = (field(config.root, 'subpackages') ?? field(config.root, 'subPackages'))?.initializer
  if (packages && ts.isArrayLiteralExpression(packages)) {
    for (const item of packages.elements) {
      if (!ts.isObjectLiteralExpression(item)) continue
      const root = route(field(item, 'root')?.initializer)
      if (root) pages(item, root)
    }
  }
  return routes
}

function tagSpan(tag: TagToken): SourceRange {
  return { start: tag.nameStart, end: tag.nameEnd }
}

function addReferences(template: Source, tokens: readonly Token[], symbol: string, result: QueryResult) {
  for (const token of tokens) {
    if (token.kind === 'tag' && token.name === symbol) {
      result.locations.push({ file: template.file, range: range(template, tagSpan(token)), symbol })
    }
  }
}

function references(project: Project, config: Config, entry: Mapping, includeDeclaration: boolean,
  result: QueryResult, current?: TemplateContext) {
  const { source } = config
  const symbol = entry.name
  if (includeDeclaration) result.locations.push({ file: source.file, range: range(source, entry.key), symbol })
  const isApp = source.file === 'app.json'
  const routes = isApp ? pageRoutes(config, result) : new Set([source.file.slice(0, -5)])
  if (current) routes.add(current.template.file.slice(0, -5))
  for (const stem of routes) {
    const file = `${stem}.wxml`
    if (current?.template.file === file) {
      addReferences(current.template, current.tokens, symbol, result)
      continue
    }
    if (isApp) {
      const local = project.get(`${stem}.json`)
      if (local) {
        const overrides = parseConfig(local, result)
        if (!overrides || overrides.entries.has(symbol)) continue
      }
    }
    const template = project.get(file)
    if (!template) {
      result.skipped.push({ file, reason: 'missing-template', message: 'No WXML source is available for this registration.' })
      continue
    }
    const { tokens, diagnostics } = scan(template.document.getText())
    if (diagnostics.some(item => item.severity === 'error')) result.skipped.push(skipped(template, 'invalid-template'))
    else addReferences(template, tokens, symbol, result)
  }
}

type DiagnosticCache = Map<string, Reason | 'missing-component' | true>

function inspect(project: Project, config: Config, entry: Mapping, request: Lookup, result: QueryResult,
  cache: DiagnosticCache, span: SourceRange, current?: TemplateContext) {
  if (request.operation === 'references') {
    references(project, config, entry, request.includeDeclaration, result, current)
    return
  }
  const source = current?.template ?? config.source
  if (!entry.path) {
    skip(result, source, 'unresolved-component', span)
    return
  }
  let target: Resolution
  if (request.operation === 'diagnostics') {
    const key = `${config.source.file}\0${entry.path}`
    const cached = cache.get(key)
    if (cached === true) return
    target = cached ?? resolveTarget(project, config.source.file, entry.path)
    if (!cached) cache.set(key, typeof target === 'string' ? target : true)
  }
  else target = resolveTarget(project, config.source.file, entry.path)
  if (target === 'missing-component') {
    result.diagnostics.push({ file: source.file, range: range(source, span), code: target, severity: DiagnosticSeverity.Error,
      message: `No component source was found for '${entry.name}' at '${entry.path}'.`,
      hint: `Check the usingComponents path for '${entry.name}' in ${config.source.file} or add the missing component source.`,
    })
  }
  else if (typeof target === 'string') skip(result, source, target, span)
  else if (request.operation === 'definition') definition(project, target, entry.name, result)
}

export function queryComponents(project: Project, ctx: TemplateContext, request: Lookup, result: QueryResult): boolean {
  const { template, tokens } = ctx
  const offset = request.operation === 'diagnostics' ? undefined : template.document.offsetAt(request.position)
  const selected = offset === undefined ? undefined : tokens.find(token => token.kind === 'tag'
    && offset >= token.nameStart && offset < token.nameEnd)
  if (offset !== undefined && !selected) return false
  const file = `${template.file.slice(0, -5)}.json`
  const source = project.get(file)
  const local = source && parseConfig(source, result)
  if (source && !local) return false
  let app: Config | undefined
  let loaded = file === 'app.json'
  const cache: DiagnosticCache = new Map()
  for (const token of selected ? [selected] : tokens) {
    if (token.kind !== 'tag' || (!selected && token.closing)) continue
    let owner = local
    if (!local?.entries.has(token.name)) {
      if (!loaded) {
        const appSource = project.get('app.json')
        app = appSource && parseConfig(appSource, result)
        loaded = true
      }
      owner = app
    }
    const entry = owner?.entries.get(token.name)
    if (!owner || !entry) continue
    inspect(project, owner, entry, request, result, cache, tagSpan(token), ctx)
    if (selected) return true
  }
  return false
}

export function queryConfig(project: Project, config: Source, request: Lookup, result: QueryResult): void {
  const parsed = parseConfig(config, result)
  if (!parsed) return
  const offset = request.operation === 'diagnostics' ? undefined : config.document.offsetAt(request.position)
  const cache: DiagnosticCache = new Map()
  for (const entry of parsed.entries.values()) {
    const { key, target } = entry
    if (offset !== undefined && !(offset >= key.start && offset < key.end || offset >= target.start && offset < target.end)) continue
    inspect(project, parsed, entry, request, result, cache, target)
    if (offset !== undefined) return
  }
}
