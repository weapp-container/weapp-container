import ts from 'typescript'

type Limitation = 'has-behaviors' | 'has-spread' | 'computed-key' | 'non-literal-options' | 'inherited-methods'

export interface MethodAnalysis {
  file: ts.SourceFile
  options: ts.ObjectLiteralExpression
  owner: 'Page' | 'Component.methods'
  methods: Map<string, { start: number, end: number, reason?: Limitation | 'indirect-handler' }>
  reason?: Limitation
}

export function unwrap(expression: ts.Expression): ts.Expression {
  while (ts.isParenthesizedExpression(expression) || ts.isAsExpression(expression)
    || ts.isTypeAssertionExpression(expression) || ts.isSatisfiesExpression(expression)
    || ts.isNonNullExpression(expression)) {
    expression = expression.expression
  }
  return expression
}

function registrationName(call: ts.CallExpression) {
  const callee = unwrap(call.expression)
  if (ts.isIdentifier(callee) && (callee.text === 'Page' || callee.text === 'Component')) return callee.text
}

function globalObject(expression: ts.Expression) {
  const receiver = unwrap(expression)
  return ts.isIdentifier(receiver) && ['globalThis', 'global', 'window'].includes(receiver.text)
}

function writesGlobal(call: ts.CallExpression, name: string) {
  const [target, key] = call.arguments
  if (!target || !key || !globalObject(target)) return false
  const callee = unwrap(call.expression)
  if (!ts.isPropertyAccessExpression(callee) || !ts.isIdentifier(callee.expression)) return false
  const operation = `${callee.expression.text}.${callee.name.text}`
  if (operation === 'Object.assign' || operation === 'Object.defineProperties') {
    return call.arguments.some((arg, index) => {
      if (index === 0) return false
      const object = unwrap(arg)
      return !ts.isObjectLiteralExpression(object) || object.properties.some(member =>
        ts.isSpreadAssignment(member) || ts.isComputedPropertyName(member.name) || member.name.text === name)
    })
  }
  if (operation !== 'Object.defineProperty' && operation !== 'Reflect.set' && operation !== 'Reflect.defineProperty') return false
  const property = unwrap(key)
  return !ts.isStringLiteralLike(property) || property.text === name
}

function replacesRegistration(node: ts.BinaryExpression, name: string) {
  const operator = node.operatorToken.kind
  if (operator < ts.SyntaxKind.FirstAssignment || operator > ts.SyntaxKind.LastAssignment) return false
  const target = unwrap(node.left)
  if (ts.isIdentifier(target)) return target.text === name
  if (!ts.isPropertyAccessExpression(target) && !ts.isElementAccessExpression(target)) return false
  if (!globalObject(target.expression)) return false
  if (ts.isPropertyAccessExpression(target)) return target.name.text === name
  const key = unwrap(target.argumentExpression)
  return !ts.isStringLiteralLike(key) || key.text === name
}

function shadowsRegistration(id: ts.Identifier): boolean {
  const parent = id.parent
  if (ts.isImportClause(parent) || ts.isNamespaceImport(parent) || ts.isImportSpecifier(parent) || ts.isImportEqualsDeclaration(parent)) {
    return parent.name === id && !ts.isTypeOnlyImportDeclaration(parent)
  }
  if (ts.isVariableDeclaration(parent) || ts.isBindingElement(parent)) {
    if (parent.name !== id) return false
    const declaration = ts.findAncestor(parent, node => ts.isVariableDeclaration(node) || ts.isParameter(node))
    if (!declaration || !ts.isVariableDeclarationList(declaration.parent)) return false
    const list = declaration.parent
    if (list.flags & ts.NodeFlags.BlockScoped) {
      return ts.isVariableStatement(list.parent) && ts.isSourceFile(list.parent.parent)
    }
    // A var declared inside a top-level block still binds the registration name.
    return !ts.findAncestor(list, node => ts.isFunctionLike(node) || ts.isClassLike(node) || ts.isModuleBlock(node))
  }
  return (ts.isFunctionDeclaration(parent) || ts.isClassDeclaration(parent) || ts.isEnumDeclaration(parent)
    || ts.isModuleDeclaration(parent)) && parent.name === id && ts.isSourceFile(parent.parent)
}

function collect(file: ts.SourceFile, object: ts.ObjectLiteralExpression, result: MethodAnalysis, componentRoot: boolean) {
  // Read in overwrite order: a later spread or computed key can hide earlier definitions, never later ones.
  let override: Limitation | undefined
  let foundMethods = false
  for (let i = object.properties.length - 1; i >= 0; i--) {
    const member = object.properties[i]!
    if (ts.isSpreadAssignment(member) || ts.isComputedPropertyName(member.name)) {
      override = ts.isSpreadAssignment(member) ? 'has-spread' : 'computed-key'
      result.reason ??= override
      continue
    }
    const key = member.name.text
    if (key === '__proto__' && ts.isPropertyAssignment(member)) {
      result.reason ??= 'inherited-methods'
      continue
    }
    const value = ts.isPropertyAssignment(member) ? unwrap(member.initializer) : member
    if (key === 'behaviors' && (componentRoot || result.owner === 'Page')
      && !(ts.isArrayLiteralExpression(value) && value.elements.length === 0)) {
      result.reason ??= 'has-behaviors'
    }
    if (componentRoot) {
      if (key !== 'methods' || override || foundMethods) continue
      foundMethods = true
      if (ts.isObjectLiteralExpression(value)) collect(file, value, result, false)
      else result.reason ??= 'non-literal-options'
      continue
    }
    if (result.methods.has(key)) continue
    const callable = ts.isMethodDeclaration(value) && value.body || ts.isFunctionExpression(value) || ts.isArrowFunction(value)
    const quote = ts.isStringLiteral(member.name) ? 1 : 0
    const span = { start: member.name.getStart(file) + quote, end: member.name.end - quote }
    result.methods.set(key, !override && callable ? span : { ...span, reason: override ?? 'indirect-handler' })
  }
}

export type Registration = MethodAnalysis | 'non-literal-options' | 'ambiguous-registration' | 'unknown-registration' | 'invalid-script'

export function analyzeMethods(fileName: string, source: string): Registration {
  const file = ts.createSourceFile(fileName, source, ts.ScriptTarget.Latest, true)
  for (const statement of file.statements) {
    if (!ts.isExpressionStatement(statement) || !ts.isCallExpression(statement.expression)) continue
    const call = statement.expression
    const name = registrationName(call)
    if (!name) continue
    const argument = call.arguments[0]
    if (call.questionDotToken || !argument || call.arguments.length !== 1) return 'non-literal-options'
    const options = unwrap(argument)
    if (!ts.isObjectLiteralExpression(options)) return 'non-literal-options'

    const ambiguity = (node: ts.Node): 'invalid-script' | 'ambiguous-registration' | undefined => {
      if (node.flags & ts.NodeFlags.ThisNodeHasError) return 'invalid-script'
      if (node !== call && ts.isCallExpression(node) && (registrationName(node) || writesGlobal(node, name))) return 'ambiguous-registration'
      if (ts.isBinaryExpression(node) && replacesRegistration(node, name)) return 'ambiguous-registration'
      if (ts.isIdentifier(node) && node.text === name && shadowsRegistration(node)) return 'ambiguous-registration'
      return ts.forEachChild(node, ambiguity)
    }
    const reason = ambiguity(file)
    if (reason) return reason
    const result: MethodAnalysis = {
      file,
      options,
      owner: name === 'Page' ? 'Page' : 'Component.methods',
      methods: new Map(),
    }
    collect(file, options, result, name === 'Component')
    return result
  }
  return 'unknown-registration'
}
