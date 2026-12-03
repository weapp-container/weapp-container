import { readFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'

const repositoryRoot = join(dirname(fileURLToPath(import.meta.url)), '../..')

const SOURCE_PARTS = Object.freeze({
  legacy: ['view/module_runtime.js', 'view/document_evaluation.js', 'view/document_rendering.js'],
  modern: ['modern_view/module_runtime.js', 'modern_view/document_evaluation.js', 'modern_view/document_rendering.js'],
  webassembly: ['webassembly/binary_reader.js', 'webassembly/execution_engine.js', 'webassembly/api_wrappers.js'],
})

export function readCoreBootstrap(name) {
  const parts = SOURCE_PARTS[name]
  if (!parts) throw new Error(`unknown core bootstrap: ${name}`)
  return parts.map(part => readFileSync(join(repositoryRoot, 'crates/container-core/src', part), 'utf8')).join('')
}
