#!/usr/bin/env node
import { parseArgs } from 'node:util'
import { withSourceClient } from './client.ts'
import { serveMcp } from './mcp.ts'
import { inputs, querySchema } from './query.ts'

async function main() {
  const [operation, ...args] = process.argv.slice(2)
  if (!operation || (operation !== 'mcp' && !Object.hasOwn(inputs, operation))) {
    throw new Error(`Expected a command: ${Object.keys(inputs).join(', ')}, mcp`)
  }
  const { values, tokens } = parseArgs({
    args,
    tokens: true,
    options: {
      project: { type: 'string' },
      file: { type: 'string' },
      line: { type: 'string' },
      character: { type: 'string' },
      kind: { type: 'string' },
      error: { type: 'string' },
      pack: { type: 'string' },
      json: { type: 'boolean' },
    },
  })
  if (tokens.length !== Object.keys(values).length) throw new Error('Specify each option only once')
  if (!values.project?.trim()) throw new Error('--project <directory> is required')
  if (operation === 'mcp') {
    if (tokens.length !== 1) throw new Error('mcp accepts only --project <directory>')
    return withSourceClient(values.project, serveMcp)
  }

  const input: Record<string, unknown> = { operation }
  for (const key of ['file', 'kind', 'error', 'pack'] as const) {
    if (values[key] !== undefined) input[key] = values[key]
  }
  for (const key of ['line', 'character'] as const) {
    const value = values[key]
    if (value === undefined) continue
    if (!/^\d+$/u.test(value)) throw new Error(`--${key} must be a nonnegative integer`)
    input[key] = Number(value)
  }
  const parsed = querySchema.safeParse(input)
  if (!parsed.success) {
    throw new Error(parsed.error.issues.map(issue => `${issue.path.join('.') || operation}: ${issue.message}`).join('; '))
  }
  const result = await withSourceClient(values.project, client => client.query(parsed.data))
  process.stdout.write(`${JSON.stringify(result)}\n`)
}

try {
  await main()
}
catch (error) {
  process.stderr.write(`${JSON.stringify({ error: error instanceof Error ? error.message : String(error) })}\n`)
  process.exitCode = 1
}
