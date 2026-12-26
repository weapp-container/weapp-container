import { strict as assert } from 'node:assert'
import { readFileSync } from 'node:fs'
import { it } from 'vitest'
import { prepareChromium, systemBrowser } from '../src/browser-install.ts'
import { waitForCliJob } from '../src/cli-job.ts'
import { gameStarterFiles, starterFiles } from '../src/starter.ts'
import compiler from '@weapp-container/container-manifest/compiler-compatibility' with { type: 'json' }

it('templates install the local agent and the supported compiler with runnable commands', () => {
  for (const files of [starterFiles('Example'), gameStarterFiles('Example')]) {
    const pkg = JSON.parse(files['package.json'])
    assert.match(pkg.devDependencies['@weapp-container/agent'], /^\d+\.\d+\.\d+$/)
    assert.ok(pkg.scripts.preview)
    assert.ok(pkg.scripts['preview:stop'])
    assert.match(pkg.scripts.test, /test run .* --wait$/)
    assert.ok(JSON.parse(files['preview/scenario.json']).steps.length)
    assert.ok(!files['README.md'].includes('--simulator-bin'))
  }
  assert.equal(JSON.parse(starterFiles('Example')['package.json']).devDependencies['weapp-vite'], compiler.installedCompiler.version)
  const agent = JSON.parse(readFileSync(new URL('../package.json', import.meta.url), 'utf8'))
  assert.equal(agent.dependencies['weapp-vite'], compiler.installedCompiler.version)
  assert.deepEqual(compiler.installedCompiler, { name: compiler.name, version: compiler.version, commit: compiler.commit })
  assert.match(compiler.installedCompiler.commit, /^[a-f0-9]{40}$/)
})

it('browser preparation skips an installed binary and shares an in-flight download', async () => {
  let installed = false, runs = 0
  const messages: string[] = []
  const options = {
    exists: async () => installed,
    progress: (message: string) => { messages.push(message) },
    run: async (_command, args) => {
      assert.deepEqual(args, ['playwright-cli', 'install', 'chromium'])
      runs++
      await new Promise(resolve => setTimeout(resolve, 10))
      installed = true
      return { code: 0, stdout: '', stderr: '', signal: null, command: '' }
    },
  }
  await Promise.all([prepareChromium('browser', 'playwright-cli', options), prepareChromium('browser', 'playwright-cli', options)])
  await prepareChromium('browser', 'playwright-cli', options)
  assert.equal(runs, 1)
  assert.equal(messages.length, 2)
})

it('uses system Chromium on Linux including Alpine without downloading a glibc browser', async () => {
  assert.deepEqual(await systemBrowser('linux', async path => path === '/usr/bin/chromium'), { executablePath: '/usr/bin/chromium' })
  assert.deepEqual(await systemBrowser('linux', async path => path === '/usr/bin/chromium-browser'), { executablePath: '/usr/bin/chromium-browser' })
  assert.deepEqual(await systemBrowser('linux', async () => true), { channel: 'chrome' })
  assert.deepEqual(await systemBrowser('linux', async () => false), {})
  assert.deepEqual(await systemBrowser('darwin', async path => path === '/usr/bin/chromium'), {})
})

it('browser download failures remain blocked and can be retried', async () => {
  const options = { exists: async () => false, progress: () => {}, run: async () => { throw new Error('network unavailable') } }
  for (let attempt = 0; attempt < 2; attempt++) {
    await assert.rejects(prepareChromium('browser', 'failing-cli', options), (error: any) => error.code === 'ERR_BROWSER_UNAVAILABLE' && error.status === 'blocked' && /网络/.test(error.message))
  }
})

it('CLI waiting reports failures and cancels timed out work', async () => {
  assert.equal((await waitForCliJob({ jobId: 'job' }, async () => ({ status: 'passed' }))).status, 'passed')
  await assert.rejects(waitForCliJob({ jobId: 'job' }, async () => ({ status: 'failed', error: { code: 'ERR_SCENARIO_ASSERTION', message: 'Mismatch' } })), (error: any) => error.code === 'ERR_SCENARIO_ASSERTION')
  const calls: string[] = []
  await assert.rejects(waitForCliJob({ jobId: 'job' }, async tool => { calls.push(tool); return { status: 'running' } }, 0), (error: any) => error.code === 'ERR_TIMEOUT')
  assert.deepEqual(calls, ['container_job_status', 'container_job_cancel'])
})

it('CLI waiting preserves the polling failure when cancellation also fails', async () => {
  await assert.rejects(waitForCliJob({ jobId: 'job' }, async tool => {
    if (tool === 'container_job_status') throw new Error('status unavailable')
    throw new Error('cancel unavailable')
  }), (error: any) => /status unavailable/.test(error.message) && /cancel unavailable/.test(error.message))
  const calls: string[] = []
  await assert.rejects(waitForCliJob({ jobId: 'job' }, async tool => {
    calls.push(tool)
    return { status: 'failed', error: { code: 'ERR_SCENARIO_ASSERTION', message: 'Mismatch' } }
  }), (error: any) => error.code === 'ERR_SCENARIO_ASSERTION')
  assert.deepEqual(calls, ['container_job_status'])
})
