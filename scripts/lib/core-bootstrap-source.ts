import { readFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import ts from 'typescript'

const repositoryRoot = join(dirname(fileURLToPath(import.meta.url)), '../..')

const SOURCE_PARTS = Object.freeze({
  legacy: ['view/module_runtime.ts', 'view/document_evaluation.ts', 'view/document_rendering.ts'],
  modern: ['modern_view/module_runtime.ts', 'modern_view/document_evaluation.ts', 'modern_view/document_rendering.ts'],
  webassembly: ['webassembly/binary_reader.ts', 'webassembly/execution_engine.ts', 'webassembly/api_wrappers.ts'],
})

function stripTypes(source, sourceName) {
  const result = ts.transpileModule(source, {
    fileName: sourceName,
    compilerOptions: { target: ts.ScriptTarget.ESNext, module: ts.ModuleKind.ESNext },
    reportDiagnostics: true,
  })
  const errors = result.diagnostics?.filter(diagnostic => diagnostic.category === ts.DiagnosticCategory.Error) ?? []
  if (errors.length) throw new Error(ts.formatDiagnostics(errors, {
    getCurrentDirectory: () => repositoryRoot,
    getCanonicalFileName: file => file,
    getNewLine: () => '\n',
  }))
  return result.outputText
}

export function readCoreSource(name) {
  const sourcePath = join(repositoryRoot, 'crates/container-core/src', name)
  return stripTypes(readFileSync(sourcePath, 'utf8'), sourcePath)
}

export function readCoreBootstrap(name) {
  const parts = SOURCE_PARTS[name]
  if (!parts) throw new Error(`unknown core bootstrap: ${name}`)
  const source = parts.map(part => readFileSync(join(repositoryRoot, 'crates/container-core/src', part), 'utf8')).join('\n')
  return stripTypes(source, `core-bootstrap-${name}.ts`)
}
