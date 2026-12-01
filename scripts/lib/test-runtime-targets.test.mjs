import assert from 'node:assert/strict'
import test from 'node:test'
import { TEST_RUNTIME_TARGETS, runtimeTargetForHost } from './test-runtime-targets.mjs'

test('maps the supported Node hosts to matching Rust and npm runtime targets', () => {
  assert.deepEqual(Object.keys(TEST_RUNTIME_TARGETS).sort(), [
    'aarch64-apple-darwin',
    'aarch64-pc-windows-msvc',
    'aarch64-unknown-linux-gnu',
    'aarch64-unknown-linux-musl',
    'x86_64-apple-darwin',
    'x86_64-pc-windows-msvc',
    'x86_64-unknown-linux-gnu',
    'x86_64-unknown-linux-musl',
  ])
  assert.equal(runtimeTargetForHost('darwin', 'arm64'), 'aarch64-apple-darwin')
  assert.equal(runtimeTargetForHost('darwin', 'x64'), 'x86_64-apple-darwin')
  assert.equal(runtimeTargetForHost('linux', 'arm64'), 'aarch64-unknown-linux-gnu')
  assert.equal(runtimeTargetForHost('linux', 'x64'), 'x86_64-unknown-linux-gnu')
  assert.equal(runtimeTargetForHost('linux', 'arm64', 'musl'), 'aarch64-unknown-linux-musl')
  assert.equal(runtimeTargetForHost('linux', 'x64', 'musl'), 'x86_64-unknown-linux-musl')
  assert.equal(runtimeTargetForHost('win32', 'arm64'), 'aarch64-pc-windows-msvc')
  assert.equal(runtimeTargetForHost('win32', 'x64'), 'x86_64-pc-windows-msvc')
  assert.equal(TEST_RUNTIME_TARGETS['x86_64-pc-windows-msvc'].binary, 'weapp-test-host.exe')
  assert.throws(() => runtimeTargetForHost('linux', 'ia32', 'musl'), /Unsupported host/)
})
