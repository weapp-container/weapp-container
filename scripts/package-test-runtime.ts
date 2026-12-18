#!/usr/bin/env node
import { execFileSync, spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { chmod, copyFile, cp, mkdir, mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { TEST_RUNTIME_TARGETS, runtimeTargetForHost } from './lib/test-runtime-targets.ts';
import { prepareRendererAssets } from './package-devtools-release.ts';
import rendererPins from './devtools-renderer-pins.json' with { type: 'json' };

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
run('cargo', ['build', '--locked', '--release', '--target', target, '--no-default-features', '-p', 'container-simulator', '--features', 'quickjs-native', '--bin', 'weapp-simulator']);
const destination = join(root, 'packages/runtime', runtime.directory);
await mkdir(join(destination, 'bin'), { recursive: true });
const binary = join(destination, 'bin', runtime.binary);
const simulatorName = target.endsWith('-pc-windows-msvc') ? 'weapp-simulator.exe' : 'weapp-simulator';
const simulator = join(destination, 'bin', simulatorName);
await copyFile(join(root, 'target', target, 'release', runtime.binary), binary);
await copyFile(join(root, 'target', target, 'release', simulatorName), simulator);
if (!target.endsWith('-pc-windows-msvc')) await chmod(binary, 0o755);
if (!target.endsWith('-pc-windows-msvc')) await chmod(simulator, 0o755);
await copyFile(join(root, 'LICENSE'), join(destination, 'RUNTIME-LICENSE'));
// The collector checks clean source identity. Its staging siblings must stay
// outside the checkout until collection has completed and been verified.
const notices = await mkdtemp(join(tmpdir(), 'weapp-test-notices-'));
try {
  const collected = join(notices, 'THIRD_PARTY_NOTICES');
  run(process.execPath, ['scripts/sdk-licenses.ts', '--package', 'container-sdk', '--target', target, '--features', 'testing', '--out', collected]);
  run(process.execPath, ['scripts/sdk-licenses.ts', '--package', 'container-simulator', '--target', target, '--features', 'quickjs-native', '--out', join(collected, 'simulator')]);
  await rm(join(destination, 'THIRD_PARTY_NOTICES'), { recursive: true, force: true });
  await cp(collected, join(destination, 'THIRD_PARTY_NOTICES'), { recursive: true });
  await prepareRendererAssets(destination, notices, process.env.WEAPP_CONTAINER_RENDERER_ASSETS);
} finally {
  await rm(notices, { recursive: true, force: true });
}
const bytes = await readFile(binary);
const pkg = JSON.parse(await readFile(join(destination, 'package.json'), 'utf8'));
const describe = async path => {
  const bytes = await readFile(join(destination, path));
  return { path, bytes: bytes.length, sha256: createHash('sha256').update(bytes).digest('hex') };
};
const rendererAssets = 'artifacts/dual-renderer-dev-assets';
const resources = await Promise.all(['runtime-config.json', ...Object.values(rendererPins.assets).map(value => value.path)]
  .map(path => describe(`${rendererAssets}/${path}`)));
const sourceCommit = execFileSync('git', ['rev-parse', 'HEAD'], { cwd: root, encoding: 'utf8' }).trim();
const sourceDirty = Boolean(execFileSync('git', ['status', '--porcelain=v1', '--untracked-files=all', '--ignore-submodules=all'], { cwd: root, encoding: 'utf8' }).trim());
await writeFile(join(destination, 'runtime.json'), JSON.stringify({
  schemaVersion: 1, packageName: pkg.name, version: pkg.version, sourceCommit, sourceDirty, target,
  protocolVersion: 1, engine: 'quickjs', testing: true, bytes: bytes.length, sha256: createHash('sha256').update(bytes).digest('hex'),
  executables: { testHost: await describe(`bin/${runtime.binary}`), simulator: await describe(`bin/${simulatorName}`) },
  rendererAssets, resources,
}, null, 2) + '\n');
console.log(`Prepared ${pkg.name} (${bytes.length} bytes)`);
