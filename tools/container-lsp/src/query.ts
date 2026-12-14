import type { DiagnosticSeverity, Range } from 'vscode-languageserver/node'
import { z } from 'zod'

export const queryMethod = 'weapp/sourceQuery'

const file = z.string().min(1).refine(
  value => !value.startsWith('/') && !/[\\:\0]/u.test(value) && !value.split('/').includes('..'),
  'Use a project-relative path with forward slashes',
)
const template = file.regex(/\.(?:wxml|json)$/u)
const position = {
  line: z.int().nonnegative().describe('Zero-based line'),
  character: z.int().nonnegative().describe('Zero-based UTF-16 column'),
}

export const inputs = {
  definition: z.strictObject({ file: template, ...position }),
  references: z.strictObject({ file: file.regex(/\.(?:[jt]s|json)$/u), ...position }),
  diagnostics: z.strictObject({ file: template }),
  trace: z.strictObject({
    kind: z.enum(['compile', 'runtime']),
    error: z.string().min(1).max(65536).describe('Compiler diagnostic JSON, a file:line:column error, a device report or a runtime stack'),
    pack: file.optional().describe('Project-relative portable pack directory containing manifest.json and blobs/sha256'),
  }),
}

export const querySchema = z.discriminatedUnion('operation', [
  inputs.definition.extend({ operation: z.literal('definition') }),
  inputs.references.extend({ operation: z.literal('references') }),
  inputs.diagnostics.extend({ operation: z.literal('diagnostics') }),
  inputs.trace.extend({ operation: z.literal('trace') }),
])
export type SourceQuery = z.infer<typeof querySchema>

export interface SourceLocation {
  file: string
  range: Range
  symbol?: string
  via?: 'compiler' | 'source-map' | 'mapped-frame'
  generated?: { file: string, line: number, column?: number }
}

export interface Finding {
  file: string
  range: Range
  code: string
  severity: DiagnosticSeverity
  message: string
  hint: string
}

export interface Skipped {
  file: string
  range?: Range
  reason: string
  message: string
}

export interface QueryResult {
  status: 'ok' | 'not-found' | 'skipped' | 'partial'
  locations: SourceLocation[]
  diagnostics: Finding[]
  skipped: Skipped[]
}
