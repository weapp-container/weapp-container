import assert from 'node:assert/strict';
import { mkdtemp, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { agentInstallPackagePaths, loadAgentInstallPackages } from './agent-install-packages.ts';

test('selects the build target independently of the packaging host', () => {
  assert.equal(agentInstallPackagePaths('aarch64-unknown-linux-musl')[1], 'packages/runtime/linux-arm64-musl');
  assert.equal(agentInstallPackagePaths('x86_64-unknown-linux-gnu')[1], 'packages/runtime/linux-x64');
  assert.throws(() => agentInstallPackagePaths('unknown'), /Unsupported runtime target/);
});

test('consumes detached archives only on the matching libc and architecture', async () => {
  const directory = await mkdtemp(join(tmpdir(), 'agent-install-bundle-'));
  const packages = {
    '@weapp-container/container-manifest': 'manifest.tgz',
    '@weapp-container/runtime-linux-arm64-musl': 'runtime.tgz',
    '@weapp-container/node': 'node.tgz',
    '@weapp-container/agent': 'agent.tgz',
  };
  const manifest = { schemaVersion: 1, target: 'aarch64-unknown-linux-musl', packages };
  const save = () => writeFile(join(directory, 'agent-install.json'), JSON.stringify(manifest));
  try {
    for (const archive of Object.values(packages)) await writeFile(join(directory, archive), 'test archive');
    await save();
    const dependencies = await loadAgentInstallPackages(directory, manifest.target);
    assert.equal(dependencies['@weapp-container/runtime-linux-arm64-musl'], `file:${join(directory, 'runtime.tgz')}`);
    await assert.rejects(loadAgentInstallPackages(directory, 'aarch64-unknown-linux-gnu'), /must match the consumer host/);
    await assert.rejects(loadAgentInstallPackages(directory, 'x86_64-unknown-linux-musl'), /must match the consumer host/);
    packages['@weapp-container/agent'] = '../agent.tgz';
    await save();
    await assert.rejects(loadAgentInstallPackages(directory, manifest.target), /Expected an archive filename/);
    delete packages['@weapp-container/agent'];
    await save();
    await assert.rejects(loadAgentInstallPackages(directory, manifest.target), /Incomplete Agent installation bundle/);
  } finally {
    await rm(directory, { recursive: true, force: true });
  }
});
