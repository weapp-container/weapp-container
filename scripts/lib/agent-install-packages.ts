import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { mkdir, readFile, writeFile } from 'node:fs/promises';
import { basename, join, resolve } from 'node:path';
import { TEST_RUNTIME_TARGETS } from './test-runtime-targets.ts';

export function agentInstallPackagePaths(target) {
  const runtime = TEST_RUNTIME_TARGETS[target];
  assert.ok(runtime, `Unsupported runtime target ${target}`);
  return ['tools/container-manifest', `packages/runtime/${runtime.directory}`, 'packages/node', 'tools/container-agent'];
}

export async function packAgentInstallPackages(root, target, destination) {
  const directory = resolve(destination);
  await mkdir(directory, { recursive: true });
  const packages = {};
  for (const path of agentInstallPackagePaths(target)) {
    const cwd = join(root, path);
    const pkg = JSON.parse(await readFile(join(cwd, 'package.json'), 'utf8'));
    const windows = process.platform === 'win32';
    const output = execFileSync(windows ? 'pnpm.cmd' : 'pnpm', ['pack', '--pack-destination', directory], {
      cwd, shell: windows, encoding: 'utf8', maxBuffer: 8 * 1024 * 1024, timeout: 900_000,
    });
    const archive = output.trim().split('\n').findLast(line => line.endsWith('.tgz'));
    assert.ok(archive, output);
    packages[pkg.name] = basename(archive);
  }
  await writeFile(join(directory, 'agent-install.json'), JSON.stringify({ schemaVersion: 1, target, packages }, null, 2) + '\n');
}

export async function loadAgentInstallPackages(directory, hostTarget) {
  const manifest = JSON.parse(await readFile(join(directory, 'agent-install.json'), 'utf8'));
  assert.equal(manifest.schemaVersion, 1, 'Unsupported Agent installation bundle');
  assert.equal(manifest.target, hostTarget, 'Agent installation bundle must match the consumer host');
  const runtime = TEST_RUNTIME_TARGETS[hostTarget];
  assert.ok(runtime, `Unsupported runtime target ${hostTarget}`);
  const names = ['@weapp-container/container-manifest', `@weapp-container/runtime-${runtime.directory}`, '@weapp-container/node', '@weapp-container/agent'];
  assert.deepEqual(Object.keys(manifest.packages).sort(), names.sort(), 'Incomplete Agent installation bundle');
  const dependencies = {};
  for (const [name, archive] of Object.entries(manifest.packages)) {
    assert.ok(typeof archive === 'string' && basename(archive) === archive && archive.endsWith('.tgz'), 'Expected an archive filename');
    const path = resolve(directory, archive);
    await readFile(path);
    dependencies[name] = `file:${path}`;
  }
  return dependencies;
}
