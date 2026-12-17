import assert from 'node:assert/strict'
import { execFile as execFileCallback } from 'node:child_process'
import { mkdtemp, mkdir, readFile, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { test } from 'node:test'
import { promisify } from 'node:util'

const dist = join(import.meta.dirname, '../dist')
const execFile = promisify(execFileCallback)

test('published command entry points include a Node.js shebang', async () => {
  for (const entry of ['server.mjs', 'cli.mjs']) {
    const content = await readFile(join(dist, entry), 'utf8')
    assert.ok(content.startsWith('#!/usr/bin/env node\n'), `${entry} must be directly executable by npm bin links`)
  }
})

test('built source CLI starts the sibling built language server', async (t) => {
  const root = await mkdtemp(join(tmpdir(), 'container-lsp-package-'))
  t.after(() => rm(root, { recursive: true, force: true }))
  const project = join(root, 'app')
  await mkdir(join(project, 'pages'), { recursive: true })
  await writeFile(join(project, 'pages/index.wxml'), '<view></view>')

  const { stdout } = await execFile(process.execPath, [
    join(dist, 'cli.mjs'), 'diagnostics', '--project', project, '--file', 'pages/index.wxml', '--json',
  ], { encoding: 'utf8', timeout: 15_000, killSignal: 'SIGKILL' })
  const result = JSON.parse(stdout)
  assert.equal(result.status, 'ok')
  assert.deepEqual(result.diagnostics, [])
})
