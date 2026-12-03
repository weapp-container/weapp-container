import test from 'node:test'
import assert from 'node:assert/strict'
import { countPhysicalLines, inspectSource, inspectSources, isSourcePath } from './check-source-size.mjs'

test('counts physical lines for LF, CRLF, CR, and empty files', () => {
  assert.equal(countPhysicalLines(''), 0)
  assert.equal(countPhysicalLines('one'), 1)
  assert.equal(countPhysicalLines('one\n'), 1)
  assert.equal(countPhysicalLines('one\ntwo\n'), 2)
  assert.equal(countPhysicalLines('one\r\ntwo\r\n'), 2)
  assert.equal(countPhysicalLines('one\rtwo'), 2)
})

test('classifies warning and error thresholds', () => {
  assert.equal(inspectSource('src/a.ts', 'x\n'.repeat(799)).level, 'ok')
  assert.equal(inspectSource('src/b.ts', 'x\n'.repeat(800)).level, 'warning')
  assert.equal(inspectSource('src/c.ts', 'x\n'.repeat(1201)).level, 'error')
})

test('checks hand-written source and excludes generated or test inputs', () => {
  assert.equal(isSourcePath('crates/container-runtime/src/lib.rs'), true)
  assert.equal(isSourcePath('vendor/weapp-vite/packages/weapp-vite/src/index.ts'), false)
  assert.equal(isSourcePath('scripts/worker-runtime.test.mjs'), false)
  assert.equal(isSourcePath('scripts/test-browser-dev-owner-manager.mjs'), false)
  assert.equal(isSourcePath('crates/container-sdk/src/tests.rs'), false)
  assert.equal(isSourcePath('scripts/browser-dev-loop-smoke.mjs'), false)
  assert.equal(isSourcePath('examples/apps/community/cocos2d-html5-lanterns/engine/cocos2d-html5.canvas.js'), false)
  assert.equal(isSourcePath('crates/container-runtime/src/host-api-catalog.json'), false)
})

test('sorts results by descending size', () => {
  const results = inspectSources([
    { path: 'a.ts', source: 'x\n'.repeat(10) },
    { path: 'b.ts', source: 'x\n'.repeat(20) },
  ])
  assert.deepEqual(results.map(result => result.path), ['b.ts', 'a.ts'])
})
