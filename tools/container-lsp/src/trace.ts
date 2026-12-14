import { isAbsolute } from 'node:path'
import { pathToFileURL } from 'node:url'
import { DiagnosticSeverity } from 'vscode-languageserver/node'
import { z } from 'zod'
import { createSourceMapIndex, SOURCE_MAP_LIMITS } from '../../../scripts/lib/device-dev/source-maps.ts'
import { canonicalize, sha256 } from '../../container-manifest/src/json-integrity.ts'
import type { SourceMapLocation } from '../../../scripts/lib/device-dev/source-maps.ts'
import type { Project } from './project.ts'
import type { QueryResult, SourceLocation, SourceQuery } from './query.ts'

const number = z.int().nonnegative()
const point = z.object({ file: z.string(), line: number.positive(), column: number.positive().optional() })
const compilerPosition = z.object({ file: z.string().optional(), line: number.positive(), column: number })
const compilerError = z.object({
  path: z.string().optional(), file: z.string().optional(), id: z.string().optional(),
  code: z.string().optional(), message: z.string().optional(), severity: z.string().optional(),
  details: compilerPosition.optional(), loc: compilerPosition.optional(),
  line: number.positive().optional(), column: number.positive().optional(),
})
const deviceFrame = z.discriminatedUnion('status', [
  z.object({ status: z.literal('mapped'), original: point, generated: point }),
  z.object({ status: z.literal('unmapped'), generated: point, reason: z.string() }),
])
const deviceMapping = z.object({
  status: z.enum(['mapped', 'partial', 'unmapped']), reason: z.string().optional(),
  frames: z.array(deviceFrame).max(SOURCE_MAP_LIMITS.frames),
})
const runtimeError = z.object({
  stack: z.string().optional(),
  error: z.union([z.object({ stack: z.string() }), point]).optional(),
})
const digest = z.string().regex(/^[a-f0-9]{64}$/u)
const manifest = z.object({
  integrity: z.object({ algorithm: z.literal('sha256'), root: digest }),
  modules: z.array(z.object({ id: z.string() })).default([]),
  assets: z.array(z.object({ path: z.string(), sha256: digest })).default([]),
  modernView: z.object({ units: z.array(z.object({
    id: z.string(), sourceMapSha256: digest, sources: z.array(z.object({ path: z.string(), sha256: digest })),
  })) }).optional(),
})

type Point = z.infer<typeof point>
type Trace = Extract<SourceQuery, { operation: 'trace' }>

function parseJson(input: string): unknown {
  try { return JSON.parse(input) }
  catch (error) {
    if (error instanceof SyntaxError) return undefined
    throw error
  }
}

function skip(result: QueryResult, reason: string, file = '') {
  result.skipped.push({ file, reason, message: `Cannot verify the original source location (${reason}).` })
}

function locate(project: Project, result: QueryResult, original: Point, via: 'compiler' | 'mapped-frame' | 'source-map', generated?: Point, hash?: string) {
  let file = original.file
  if (via === 'compiler' && isAbsolute(file)) file = project.documentPath(pathToFileURL(file).href)
  if (!/\.(?:[cm]?[jt]s|wxml|wxss|wxs|json)$/u.test(file) || /[\\:\0?#]/u.test(file)) {
    return skip(result, 'unsupported-source')
  }
  const source = project.get(file)
  if (!source) return skip(result, 'source-unavailable', file)
  if (hash && sha256(source.document.getText()) !== hash) return skip(result, 'source-changed', file)
  if (!original.column) return skip(result, 'missing-column', file)
  const start = { line: original.line - 1, character: original.column - 1 }
  // offsetAt clamps invalid coordinates. Reject them rather than pointing at EOF.
  const actual = source.document.positionAt(source.document.offsetAt(start))
  if (start.line !== actual.line || start.character !== actual.character) return skip(result, 'position-out-of-range', file)
  const location: SourceLocation = { file: source.file, range: { start, end: start }, via }
  if (generated) {
    location.generated = { file: generated.file, line: generated.line }
    if (generated.column !== undefined) location.generated.column = generated.column
  }
  result.locations.push(location)
  return location
}

function compile(project: Project, result: QueryResult, raw: string, payload: unknown) {
  const report = z.object({ diagnostics: z.array(z.unknown()) }).safeParse(payload)
  const errors = report.success ? report.data.diagnostics : Array.isArray(payload) ? payload : [payload]
  if (payload === undefined) {
    // Compiler text positions and TypeScript's file(line,column) use one-based columns.
    const pattern = /^(.+?\.(?:[cm]?[jt]s|wxml|wxs|wxss|json))(?::(\d+):(\d+)|\((\d+),(\d+)\))(?=[:\s]|$)/u
    for (const line of raw.split('\n')) {
      const match = pattern.exec(line.trim())
      if (!match) continue
      if (result.locations.length + result.skipped.length >= SOURCE_MAP_LIMITS.frames) return skip(result, 'frame-budget')
      locate(project, result, { file: match[1]!, line: Number(match[2] ?? match[4]), column: Number(match[3] ?? match[5]) }, 'compiler')
    }
    return
  }
  if (errors.length > SOURCE_MAP_LIMITS.frames) return skip(result, 'frame-budget')
  for (const item of errors) {
    const parsed = compilerError.safeParse(item)
    if (!parsed.success) {
      skip(result, 'invalid-diagnostic')
      continue
    }
    const error = parsed.data
    const file = error.loc?.file ?? error.path ?? error.file ?? error.id
    const position = error.loc ?? error.details ?? error
    if (!file || !position.line || position.column === undefined) {
      skip(result, 'no-location')
      continue
    }
    // Embedded scripts/expressions are parsed in isolation, not at their document offsets.
    const modern = error.code === 'ERR_UNSUPPORTED_MODERN_VIEW_SYNTAX'
    if (file.endsWith('.wxml') && (modern || error.code?.includes('WXS'))) {
      skip(result, 'embedded-offset-unavailable', file)
      continue
    }
    const zeroBased = error.loc || modern
    const column = position.column + (zeroBased ? 1 : 0)
    const location = locate(project, result, { file, line: position.line, column }, 'compiler')
    if (location && error.message) {
      result.diagnostics.push({
        file: location.file, range: location.range, message: error.message, code: error.code ?? 'compile-error',
        severity: error.severity === 'warning' ? DiagnosticSeverity.Warning : DiagnosticSeverity.Error,
        hint: 'Inspect the reported source position and rerun the original build after editing.',
      })
    }
  }
}

async function resolvePack(project: Project, result: QueryResult, pack: string, frames: SourceMapLocation[]) {
  const bytes = project.packBytes(pack, undefined, 2 * 1024 * 1024)
  if (!bytes) return skip(result, 'missing-manifest')
  const raw = parseJson(bytes.toString('utf8'))
  const parsed = manifest.safeParse(raw)
  if (!parsed.success || !raw || typeof raw !== 'object') return skip(result, 'invalid-manifest')
  const { modules, assets, modernView, integrity } = parsed.data
  const canonical = canonicalize({ ...raw, integrity: { algorithm: 'sha256', root: '' } })
  if (sha256(canonical) !== integrity.root) return skip(result, 'manifest-integrity')
  // Index only units and module aliases present in the supplied stack.
  const files = new Set(frames.map(frame => frame.file))
  const units = modernView?.units.filter(unit => files.has(`weapp-view:///${unit.id}.js`)) ?? []
  const selected = modules.filter(({ id }) => files.has(id) || files.has(id.replace(/^module:/u, '')))
  const index = await createSourceMapIndex({ modules: selected, assets, modernView: { units } }, async (hash, limit) => {
    const blob = project.packBytes(pack, hash, limit)
    if (!blob || sha256(blob) !== hash) throw Object.assign(new Error('Unverified map'), { reason: blob ? 'map-integrity' : 'missing-map' })
    return blob
  }, { captureHashes: true })
  for (const generated of frames) {
    const mapped = index.resolve({ error: generated })
    const frame = mapped.frames[0]
    if (!frame || frame.status === 'unmapped') {
      skip(result, frame?.reason ?? mapped.reason ?? 'no-location', generated.file)
      continue
    }
    const unit = units.find(item => `weapp-view:///${item.id}.js` === generated.file)
    const hash = unit?.sources.find(item => item.path === frame.original.file)?.sha256 ?? frame.original.sha256
    locate(project, result, frame.original, 'source-map', generated, hash)
  }
}

function stackPoint(text: string): SourceMapLocation | undefined {
  const match = /^(.+?):([1-9]\d{0,8})(?::([1-9]\d{0,8}))?$/u.exec(text)
  if (!match) return
  return { file: match[1]!, line: Number(match[2]), ...(match[3] && { column: Number(match[3]) }) }
}

function stackFrames(stack: string) {
  const frames: { generated: SourceMapLocation, original?: SourceMapLocation }[] = []
  for (const line of stack.split('\n')) {
    const text = line.trim().replace(/^at\s+/u, '')
    // Parse the whole frame, never a whitespace-delimited filename suffix.
    const body = text.endsWith(')') ? text.slice(text.lastIndexOf('(') + 1, -1) : text
    const delimiter = ' [generated '
    const marker = body.endsWith(']') ? body.lastIndexOf(delimiter) : -1
    const generated = stackPoint(marker < 0 ? body : body.slice(marker + delimiter.length, -1))
    if (!generated) continue
    const original = marker < 0 ? undefined : stackPoint(body.slice(0, marker))
    frames.push(original ? { original, generated } : { generated })
    if (frames.length > SOURCE_MAP_LIMITS.frames) break
  }
  return frames
}

async function runtime(project: Project, result: QueryResult, request: Trace, payload: unknown) {
  if (payload && typeof payload === 'object' && ('sourceMapping' in payload || 'frames' in payload)) {
    const parsed = deviceMapping.safeParse('sourceMapping' in payload ? payload.sourceMapping : payload)
    if (!parsed.success) return skip(result, 'invalid-device-mapping')
    const { status, reason, frames } = parsed.data
    // Never remap a rejected device generation against a different pack.
    if (status === 'unmapped') return skip(result, reason ?? 'unmapped')
    for (const frame of frames) {
      if (frame.status === 'mapped') locate(project, result, frame.original, 'mapped-frame', frame.generated)
      else skip(result, frame.reason, frame.generated.file)
    }
    return
  }
  const parsed = runtimeError.safeParse(payload ?? { stack: request.error })
  if (!parsed.success) return skip(result, 'invalid-runtime-error')
  const { error } = parsed.data
  const stack = parsed.data.stack ?? (error && 'stack' in error ? error.stack : undefined)
  if (stack && Buffer.byteLength(stack) > SOURCE_MAP_LIMITS.stackBytes) return skip(result, 'stack-budget')
  const frames = stackFrames(stack ?? '')
  if (!stack && error && 'file' in error) {
    const { file, line, column } = error
    frames.push({ generated: { file, line, ...(column !== undefined && { column }) } })
  }
  if (frames.length > SOURCE_MAP_LIMITS.frames) return skip(result, 'frame-budget')
  if (request.pack && frames.length) return resolvePack(project, result, request.pack, frames.map(frame => frame.generated))
  for (const { original, generated } of frames) {
    if (original) locate(project, result, original, 'mapped-frame', generated)
    else skip(result, 'missing-map', generated.file)
  }
}

export async function traceError(project: Project, request: Trace): Promise<QueryResult> {
  const result: QueryResult = { status: 'ok', locations: [], diagnostics: [], skipped: [] }
  const payload = parseJson(request.error)
  if (request.kind === 'compile') compile(project, result, request.error, payload)
  else await runtime(project, result, request, payload)
  if (!result.locations.length && !result.skipped.length) skip(result, 'no-location')
  if (result.skipped.length) result.status = result.locations.length ? 'partial' : 'skipped'
  return result
}
