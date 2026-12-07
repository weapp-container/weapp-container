import { spawn } from 'node:child_process'
import { dirname, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { AgentError } from './errors.ts'

const REPOSITORY_ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '../../..')
const DEFAULT_TIMEOUT_MS = 120_000
const MAX_OUTPUT_BYTES = 2 * 1024 * 1024

interface CommandResult {
  code: number | null
  signal: NodeJS.Signals | null
  stdout: string
  stderr: string
}

interface CommandOptions {
  cwd?: string
  timeoutMs?: number
  env?: NodeJS.ProcessEnv
  signal?: AbortSignal
}

export function commandResult(command: string, args: string[], result: CommandResult) {
  return {
    command: [command, ...args].join(' '),
    code: result.code,
    signal: result.signal,
    stdout: result.stdout,
    stderr: result.stderr,
  }
}

export function runCommand(command: string, args: string[], options: CommandOptions = {}) {
  const cwd = options.cwd ?? REPOSITORY_ROOT
  const timeoutMs = options.timeoutMs ?? DEFAULT_TIMEOUT_MS
  const signal = options.signal
  return new Promise<ReturnType<typeof commandResult>>((resolvePromise, rejectPromise) => {
    const child = spawn(command, args, {
      cwd,
      env: { ...process.env, ...(options.env ?? {}) },
      stdio: ['ignore', 'pipe', 'pipe'],
      windowsHide: true,
    })
    let stdout = ''
    let stderr = ''
    let settled = false
    let timer
    const append = (current, chunk) => (current + chunk.toString()).slice(-MAX_OUTPUT_BYTES)
    const finish = (callback, value) => {
      if (settled) return
      settled = true
      clearTimeout(timer)
      signal?.removeEventListener('abort', abort)
      callback(value)
    }
    const abort = () => {
      child.kill('SIGTERM')
      finish(rejectPromise, signal.reason ?? new AgentError('ERR_CANCELLED', 'Command cancelled'))
    }
    child.stdout.on('data', chunk => { stdout = append(stdout, chunk) })
    child.stderr.on('data', chunk => { stderr = append(stderr, chunk) })
    child.once('error', error => finish(rejectPromise, error))
    child.once('close', (code, signalName) => finish(resolvePromise, commandResult(command, args, { code, signal: signalName, stdout, stderr })))
    if (signal) {
      if (signal.aborted) return abort()
      signal.addEventListener('abort', abort, { once: true })
    }
    timer = setTimeout(() => {
      child.kill('SIGTERM')
      finish(rejectPromise, new AgentError('ERR_TIMEOUT', `Command timed out after ${timeoutMs}ms`, { cause: { command, args } }))
    }, timeoutMs)
  })
}
