import assert from 'node:assert/strict'
import { mkdtempSync, mkdirSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import test from 'node:test'
import { ReceiptPublisher, isMiniGameProject, publishGameSnapshot, runGameWatch } from './simulator-watch.ts'

async function waitFor(predicate, timeoutMs = 2000) {
  const deadline = Date.now() + timeoutMs
  while (!predicate() && Date.now() < deadline) await new Promise(resolveWait => setTimeout(resolveWait, 10))
  assert.ok(predicate())
}

test('mini-game watch publishes a source snapshot and republishes after an edit', async t => {
  const directory = mkdtempSync(join(tmpdir(), 'weapp-game-watch-'))
  t.after(() => rmSync(directory, { recursive: true, force: true }))
  const project = join(directory, 'game')
  const outputRoot = join(directory, 'output')
  const receiptRoot = join(directory, 'receipts')
  mkdirSync(project)
  writeFileSync(join(project, 'project.config.json'), JSON.stringify({ compileType: 'game', miniprogramRoot: './' }))
  writeFileSync(join(project, 'game.json'), JSON.stringify({ deviceOrientation: 'portrait' }))
  writeFileSync(join(project, 'game.js'), 'const title = "Tap Counter"\n')
  assert.equal(isMiniGameProject(project), true)

  publishGameSnapshot(project, outputRoot)
  assert.equal(readFileSync(join(outputRoot, 'game.js'), 'utf8'), 'const title = "Tap Counter"\n')

  const publisher = new ReceiptPublisher(receiptRoot, 'game-session')
  const abort = new AbortController()
  let release
  const watch = runGameWatch({
    project,
    outputRoot,
    publisher,
    signal: abort.signal,
    waitForChange: (_project, _ignored, signal) => new Promise(resolveWait => {
      release = resolveWait
      signal.addEventListener('abort', resolveWait, { once: true })
    }),
  })
  await waitFor(() => publisher.sequence >= 2 && typeof release === 'function')
  writeFileSync(join(project, 'game.js'), 'const title = "Tap Counter 2"\n')
  release()
  await waitFor(() => publisher.sequence >= 4)
  abort.abort()
  await watch
  const snapshots = readdirSync(join(receiptRoot, 'snapshots')).filter(name => !name.startsWith('.'))
  assert.ok(snapshots.length >= 2)
  const latest = snapshots.sort().at(-1)
  assert.equal(readFileSync(join(receiptRoot, 'snapshots', latest, 'game.js'), 'utf8'), 'const title = "Tap Counter 2"\n')
})
