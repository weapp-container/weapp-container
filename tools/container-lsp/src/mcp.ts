import { McpServer } from '@modelcontextprotocol/server'
import { StdioServerTransport } from '@modelcontextprotocol/server/stdio'
import type { SourceClient } from './client.ts'
import { inputs } from './query.ts'
import type { SourceQuery } from './query.ts'

export async function serveMcp(client: SourceClient) {
  const server = new McpServer({ name: 'container-source', version: '1.0.0' })
  const annotations = { readOnlyHint: true }
  const coordinates = 'Use a project-relative file, zero-based line and UTF-16 character. Saved content only.'

  async function call(input: SourceQuery) {
    const structuredContent = await client.query(input)
    return { structuredContent, content: [{ type: 'text' as const, text: JSON.stringify(structuredContent) }] }
  }

  server.registerTool('container_source_definition', {
    description: `Locate a WXML event or data binding, component tag or JSON usingComponents target in source. ${coordinates}`,
    inputSchema: inputs.definition,
    annotations,
  }, args => call({ ...args, operation: 'definition' }))
  server.registerTool('container_source_references', {
    description: `Find WXML references to a JS/TS method, data field or JSON usingComponents alias, excluding the declaration. ${coordinates}`,
    inputSchema: inputs.references,
    annotations,
  }, args => call({ ...args, operation: 'references' }))
  server.registerTool('container_source_diagnostics', {
    description: 'Check WXML bindings, syntax and JSON component registrations. Use a project-relative file. Includes hints and skipped reasons. Saved content only. Ranges use zero-based lines and UTF-16 characters.',
    inputSchema: inputs.diagnostics,
    annotations,
  }, args => call({ ...args, operation: 'diagnostics' }))
  server.registerTool('container_source_trace', {
    description: 'Trace a compile or runtime error to verified project sources. Supply a saved pack for generated frames. Does not execute code. Output ranges use zero-based UTF-16 positions.',
    inputSchema: inputs.trace,
    annotations,
  }, args => call({ ...args, operation: 'trace' }))

  const done = Promise.withResolvers<void>()
  server.server.onclose = done.resolve
  server.server.onerror = done.reject
  void client.disconnected.then(done.reject)
  try {
    await server.connect(new StdioServerTransport())
    await done.promise
  }
  finally {
    await server.close()
  }
}
