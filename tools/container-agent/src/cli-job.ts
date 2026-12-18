import { AgentError } from './errors.ts'

export const DEFAULT_CLI_JOB_TIMEOUT_MS = 900_000

export async function waitForCliJob(job: { jobId: string }, request: (tool: string, args: { jobId: string }) => Promise<any>, timeoutMs = DEFAULT_CLI_JOB_TIMEOUT_MS) {
  const deadline = Date.now() + timeoutMs
  let active = true
  try {
    for (;;) {
      const current = await request('container_job_status', { jobId: job.jobId })
      if (!current) throw new AgentError('ERR_JOB_NOT_FOUND', `Unknown job ${job.jobId}`)
      if (!['queued', 'running'].includes(current.status)) {
        active = false
        if (current.status !== 'passed') throw new AgentError(current.error?.code ?? 'ERR_TEST_FAILED', current.error?.message ?? `Test ${current.status}`, { status: current.status })
        return current
      }
      if (Date.now() >= deadline) throw new AgentError('ERR_TIMEOUT', 'Test timed out')
      await new Promise(resolve => setTimeout(resolve, 100))
    }
  } catch (error) {
    if (active) {
      try { await request('container_job_cancel', { jobId: job.jobId }) } catch (cleanupError) {
        throw new AgentError(error?.code ?? 'ERR_JOB_FAILED', `${error?.message ?? error}. Job cancellation failed: ${cleanupError?.message ?? cleanupError}`, { cause: { error, cleanupError } })
      }
    }
    throw error
  }
}
