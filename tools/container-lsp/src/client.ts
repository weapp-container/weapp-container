import { spawn } from 'node:child_process'
import { once } from 'node:events'
import { fileURLToPath, pathToFileURL } from 'node:url'
import { createMessageConnection } from 'vscode-jsonrpc/node'
import { queryMethod } from './query.ts'
import type { QueryResult, SourceQuery } from './query.ts'

export interface SourceClient {
  query(input: SourceQuery): Promise<QueryResult>
  disconnected: Promise<Error>
}

export async function withSourceClient<T>(project: string, run: (client: SourceClient) => Promise<T>) {
  const serverEntry = import.meta.url.endsWith('.ts') ? './server.ts' : './server.mjs'
  const server = fileURLToPath(new URL(serverEntry, import.meta.url))
  const child = spawn(process.execPath, [server, '--stdio'], { stdio: ['pipe', 'pipe', 'inherit'] })
  await once(child, 'spawn')
  const { promise: closed, resolve: onClose } = Promise.withResolvers<number | null>()
  child.once('close', onClose)
  const rpc = createMessageConnection(child.stdout, child.stdin)
  const disconnected = Promise.withResolvers<Error>()
  function disconnect(error: Error) {
    disconnected.resolve(error)
    rpc.dispose()
  }
  child.on('error', disconnect)
  rpc.onError(([error]) => disconnect(error))
  rpc.onClose(() => disconnect(new Error('Language server disconnected')))

  // Bound individual requests, never the lifetime of an idle MCP session.
  function bounded<R>(response: Promise<R>, timeout = 15_000) {
    const timer = setTimeout(() => {
      disconnect(new Error(`Language server request exceeded ${timeout} ms`))
      child.kill()
    }, timeout)
    return response.finally(() => clearTimeout(timer))
  }

  async function shutdown() {
    await rpc.sendRequest('shutdown')
    await rpc.sendNotification('exit')
    if (await closed !== 0) throw new Error('Language server exited abnormally')
  }

  try {
    rpc.listen()
    await bounded(rpc.sendRequest('initialize', {
      processId: process.pid,
      rootUri: pathToFileURL(project).href,
      capabilities: { general: { positionEncodings: ['utf-16'] } },
    }))
    await rpc.sendNotification('initialized', {})
    const result = await run({
      query: input => bounded(rpc.sendRequest<QueryResult>(queryMethod, input)),
      disconnected: disconnected.promise,
    })
    await bounded(shutdown(), 2_000)
    return result
  }
  finally {
    rpc.dispose()
    if (child.exitCode === null && child.signalCode === null) child.kill()
    await closed
  }
}
