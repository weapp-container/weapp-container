// @ts-nocheck
import { randomUUID } from 'node:crypto'
import { appendFile, mkdir, readFile } from 'node:fs/promises'
import { join, resolve } from 'node:path'
import { AgentError } from './errors.ts'
import { now, readJson, writeJson } from './project-io.ts'

export class JobStore {
  constructor(root) {
    this.root = resolve(root)
    this.stateRoot = join(this.root, '.weapp-container', 'agent')
    this.jobsRoot = join(this.stateRoot, 'jobs')
    this.jobs = new Map()
    this.abortControllers = new Map()
    this.writePromises = new Map()
    this.executionPromises = new Map()
  }

  async init() {
    await mkdir(this.jobsRoot, { recursive: true })
  }

  async save(job) {
    const snapshot = structuredClone(job)
    this.jobs.set(job.jobId, snapshot)
    const previous = this.writePromises.get(job.jobId) ?? Promise.resolve()
    const current = previous.then(async () => {
      await writeJson(join(this.jobsRoot, `${job.jobId}.json`), snapshot)
    })
    this.writePromises.set(job.jobId, current)
    try { await current } finally { if (this.writePromises.get(job.jobId) === current) this.writePromises.delete(job.jobId) }
    return job
  }

  async create(kind, input = {}) {
    await this.init()
    const job = {
      schemaVersion: 1,
      jobId: randomUUID(),
      projectRoot: this.root,
      kind,
      status: 'queued',
      createdAt: now(),
      sourceDigest: input.sourceDigest ?? null,
      input,
      artifacts: [],
      diagnostics: [],
      events: [],
    }
    await this.save(job)
    return job
  }

  async update(job, patch, event) {
    Object.assign(job, patch)
    let record
    if (event) {
      record = { sequence: job.events.length + 1, timestamp: now(), ...event }
      job.events.push(record)
    }
    if (record) {
      const previous = this.writePromises.get(job.jobId) ?? Promise.resolve()
      const snapshot = structuredClone(job)
      this.jobs.set(job.jobId, snapshot)
      const current = previous.then(async () => {
        await appendFile(join(this.jobsRoot, `${job.jobId}.jsonl`), `${JSON.stringify(record)}\n`, { mode: 0o600 })
        await writeJson(join(this.jobsRoot, `${job.jobId}.json`), snapshot)
      })
      this.writePromises.set(job.jobId, current)
      try { await current } finally { if (this.writePromises.get(job.jobId) === current) this.writePromises.delete(job.jobId) }
    } else {
      await this.save(job)
    }
    return job
  }

  async start(kind, input, operation) {
    const job = await this.create(kind, input)
    const controller = new AbortController()
    this.abortControllers.set(job.jobId, controller)
    const execution = new Promise(resolvePromise => setImmediate(resolvePromise))
      .then(() => this.execute(job, controller, operation))
    this.executionPromises.set(job.jobId, execution)
    void execution.then(
      () => { if (this.executionPromises.get(job.jobId) === execution) this.executionPromises.delete(job.jobId) },
      () => { if (this.executionPromises.get(job.jobId) === execution) this.executionPromises.delete(job.jobId) },
    )
    return job
  }

  async execute(job, controller, operation) {
    try {
      if (controller.signal.aborted) throw controller.signal.reason
      await this.update(job, { status: 'running', startedAt: now() }, { type: 'job.started' })
      const result = await operation(job, controller.signal)
      const status = ['passed', 'failed', 'blocked'].includes(result?.status) ? result.status : 'passed'
      await this.update(job, { status, finishedAt: now(), result }, { type: `job.${status === 'passed' ? 'completed' : status}`, resultStatus: result?.status })
    } catch (error) {
      const cancelled = error?.code === 'ERR_CANCELLED' || controller.signal.aborted
      const status = cancelled ? 'cancelled' : error?.status === 'blocked' ? 'blocked' : 'failed'
      await this.update(job, {
        status,
        finishedAt: now(),
        error: { code: error?.code ?? 'ERR_JOB_FAILED', message: error?.message ?? String(error) },
      }, { type: `job.${status}`, error: error?.message ?? String(error) })
    } finally {
      this.abortControllers.delete(job.jobId)
    }
  }

  async status(jobId) {
    if (!/^[0-9a-f-]{36}$/i.test(jobId ?? '')) throw new AgentError('ERR_JOB_NOT_FOUND', `Unknown job: ${jobId}`)
    await this.writePromises.get(jobId)
    const inMemory = this.jobs.get(jobId)
    if (inMemory) return structuredClone(inMemory)
    return readJson(join(this.jobsRoot, `${jobId}.json`), null)
  }

  async cancel(jobId) {
    const controller = this.abortControllers.get(jobId)
    if (!controller) {
      const job = await this.status(jobId)
      if (!job) throw new AgentError('ERR_JOB_NOT_FOUND', `Unknown job: ${jobId}`)
      return job
    }
    controller.abort(new AgentError('ERR_CANCELLED', 'Job cancelled'))
    await this.executionPromises.get(jobId)
    return this.status(jobId)
  }

  async events(jobId) {
    await this.writePromises.get(jobId)
    if (!await this.status(jobId)) throw new AgentError('ERR_JOB_NOT_FOUND', `Unknown job: ${jobId}`)
    const path = join(this.jobsRoot, `${jobId}.jsonl`)
    try { return (await readFile(path, 'utf8')).trim().split('\n').filter(Boolean).map(line => JSON.parse(line)) } catch (error) { if (error?.code === 'ENOENT') return []; throw error }
  }
}

const jobStores = new Map()

export function jobStoreFor(root) {
  const projectRoot = resolve(root)
  let store = jobStores.get(projectRoot)
  if (!store) {
    store = new JobStore(projectRoot)
    jobStores.set(projectRoot, store)
  }
  return store
}
