import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { it } from 'vitest'
import { processRunning, waitForProcessesExit } from '../src/preview-process.ts'

it('distinguishes running, exited, inaccessible and zombie processes without terminating any', async () => {
  const calls: unknown[] = []
  const kill = ((pid, signal) => { calls.push([pid, signal]); return true }) as typeof process.kill
  assert.equal(await processRunning(123, { platform: 'linux', kill, read: async () => '123 (a name with ) parentheses) Z 1 2 3' }), false)
  assert.equal(await processRunning(123, { platform: 'linux', kill, read: async () => '123 (node) S 1 2 3' }), true)
  assert.equal(await processRunning(123, { platform: 'win32', kill: () => { throw Object.assign(new Error(), { code: 'EPERM' }) } }), true)
  assert.equal(await processRunning(123, { kill: () => { throw Object.assign(new Error(), { code: 'ESRCH' }) } }), false)
  assert.equal(await processRunning(undefined as unknown as number, { kill }), false)
  assert.deepEqual(calls, [[123, 0], [123, 0]])
  for (const code of ['ENOENT', 'ESRCH']) {
    assert.equal(await processRunning(123, { platform: 'linux', kill, read: async () => { throw Object.assign(new Error(), { code }) } }), false)
  }
  await assert.rejects(processRunning(123, { platform: 'linux', kill, read: async () => { throw Object.assign(new Error(), { code: 'EACCES' }) } }), { code: 'EACCES' })
})

it('waits for owned child process exit before returning', async () => {
  const child = spawn(process.execPath, ['-e', 'setTimeout(() => process.exit(0), 100)'], { stdio: 'ignore' })
  try {
    assert.equal(await processRunning(child.pid!), true)
    await waitForProcessesExit([child.pid!])
    assert.equal(await processRunning(child.pid!), false)
  } finally {
    if (child.exitCode === null) child.kill('SIGTERM')
  }
})
