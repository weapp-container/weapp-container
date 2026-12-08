#!/usr/bin/env node
import { spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { chmod, copyFile, cp, mkdir, mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { TEST_RUNTIME_TARGETS, runtimeTargetForHost } from './lib/test-runtime-targets.ts';

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const args = process.argv.slice(2);
const index = args.indexOf('--target');
const libc = process.report?.getReport?.().header?.glibcVersionRuntime ? 'glibc' : 'musl';
const target = index < 0 ? runtimeTargetForHost(process.platform, process.arch, libc) : args[index + 1];
const runtime = TEST_RUNTIME_TARGETS[target];
if (!runtime) throw new Error(`Unsupported Rust target ${target}; supported targets: ${Object.keys(TEST_RUNTIME_TARGETS).join(', ')}`);
if (target.endsWith('-linux-musl')) {
  const targetKey = target.replaceAll('-', '_');
  process.env[`CARGO_TARGET_${targetKey.toUpperCase()}_LINKER`] = 'musl-gcc';
  process.env[`CC_${targetKey}`] = 'musl-gcc';
}
function run(command, args) {
  const result = spawnSync(command, args, { cwd: root, stdio: 'inherit' });
  if (result.error || result.status !== 0) throw result.error ?? new Error(`${command} exited ${result.status}`);
}
run('cargo', ['build', '--locked', '--release', '--target', target, '--no-default-features', '-p', 'weapp-container-sdk', '--features', 'testing', '--bin', 'weapp-test-host']);
const destination = join(root, 'packages/runtime', runtime.directory);
await mkdir(join(destination, 'bin'), { recursive: true });
const binary = join(destination, 'bin', runtime.binary);
await copyFile(join(root, 'target', target, 'release', runtime.binary), binary);
if (!target.endsWith('-pc-windows-msvc')) await chmod(binary, 0o755);
await copyFile(join(root, 'LICENSE'), join(destination, 'RUNTIME-LICENSE'));
// The collector checks clean source identity. Its staging siblings must stay
// outside the checkout until collection has completed and been verified.
const notices = await mkdtemp(join(tmpdir(), 'weapp-test-notices-'));
try {
  const collected = join(notices, 'THIRD_PARTY_NOTICES');
  run(process.execPath, ['scripts/sdk-licenses.ts', '--package', 'container-sdk', '--target', target, '--features', 'testing', '--out', collected]);
  await rm(join(destination, 'THIRD_PARTY_NOTICES'), { recursive: true, force: true });
  await cp(collected, join(destination, 'THIRD_PARTY_NOTICES'), { recursive: true });
} finally {
  await rm(notices, { recursive: true, force: true });
}
const bytes = await readFile(binary);
const pkg = JSON.parse(await readFile(join(destination, 'package.json'), 'utf8'));
await writeFile(join(destination, 'runtime.json'), JSON.stringify({ schemaVersion: 1, version: pkg.version, target, protocolVersion: 1, engine: 'quickjs', testing: true, bytes: bytes.length, sha256: createHash('sha256').update(bytes).digest('hex') }, null, 2) + '\n');
console.log(`Prepared ${pkg.name} (${bytes.length} bytes)`);
