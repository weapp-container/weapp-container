import assert from 'node:assert/strict';
import test from 'node:test';
import { runtimePackageName } from '../src/runtime-package.ts';

test('selects the platform runtime package for each supported host', () => {
  assert.equal(runtimePackageName('darwin', 'arm64'), '@weapp-container/runtime-darwin-arm64');
  assert.equal(runtimePackageName('darwin', 'x64'), '@weapp-container/runtime-darwin-x64');
  assert.equal(runtimePackageName('linux', 'arm64'), '@weapp-container/runtime-linux-arm64');
  assert.equal(runtimePackageName('linux', 'x64'), '@weapp-container/runtime-linux-x64');
  assert.equal(runtimePackageName('win32', 'arm64'), '@weapp-container/runtime-win32-arm64');
  assert.equal(runtimePackageName('win32', 'x64'), '@weapp-container/runtime-win32-x64');
});

test('selects a musl runtime on Alpine Linux', () => {
  assert.equal(runtimePackageName('linux', 'arm64', 'musl'), '@weapp-container/runtime-linux-arm64-musl');
  assert.equal(runtimePackageName('linux', 'x64', 'musl'), '@weapp-container/runtime-linux-x64-musl');
});
