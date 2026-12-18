import assert from 'node:assert/strict';
import { test } from 'node:test';
import { createHash } from 'node:crypto';
import { chmod, mkdir, mkdtemp, realpath, rm, symlink, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { resolveRuntimeTools } from '../dist/runtime.mjs';
import { runtimePackageName } from '../src/runtime-package.ts';

test('installed runtime resolves verified tools and rejects missing, changed and escaping resources', async () => {
  const root = await mkdtemp(join(tmpdir(), 'weapp-runtime-tools-'));
  try {
    const binary = join(root, 'simulator');
    await writeFile(binary, 'executable');
    await chmod(binary, 0o755);
    await mkdir(join(root, 'assets'));
    const asset = { url: '/renderer-assets/asset', size: 2, sha256: createHash('sha256').update('{}').digest('hex') };
    const config = JSON.stringify({ schemaVersion: 1, renderer: 'canvaskit', fallback: 'error', canvaskit: { javascript: asset, wasm: asset, license: asset, package: asset }, font: { binary: asset, license: asset } });
    await writeFile(join(root, 'assets/runtime-config.json'), config);
    await writeFile(join(root, 'assets/asset'), '{}');
    const entry = { path: 'simulator', bytes: 10, sha256: createHash('sha256').update('executable').digest('hex') };
    const report = process.report.getReport();
    const meta = {
      schemaVersion: 1, packageName: runtimePackageName(process.platform, process.arch, report.header.glibcVersionRuntime ? 'glibc' : 'musl'), version: '1.1.0', sourceCommit: 'a'.repeat(40), sourceDirty: false,
      executables: { testHost: entry, simulator: entry }, rendererAssets: 'assets',
      resources: [{ path: 'assets/runtime-config.json', bytes: Buffer.byteLength(config), sha256: createHash('sha256').update(config).digest('hex') }, { path: 'assets/asset', bytes: asset.size, sha256: asset.sha256 }],
    };
    const manifestPath = join(root, 'runtime.json');
    await writeFile(join(root, 'package.json'), JSON.stringify({ name: meta.packageName, version: meta.version }));
    const save = () => writeFile(manifestPath, JSON.stringify(meta));
    await save();
    // Resolve the expected path from the same canonical package root as the
    // implementation. Windows may expose a temporary directory through an
    // 8.3 alias in realpathSync, while the original mkdtemp path uses its long
    // name. Both paths identify the same file, but their strings differ.
    assert.equal(resolveRuntimeTools({ manifestPath }).simulator, join(await realpath(root), 'simulator'));
    meta.sourceDirty = true; await save();
    assert.throws(() => resolveRuntimeTools({ manifestPath }), { code: 'ERR_RUNTIME_INTEGRITY' });
    meta.sourceDirty = false; meta.version = '1.0.0'; await save();
    assert.throws(() => resolveRuntimeTools({ manifestPath }), { code: 'ERR_RUNTIME_INTEGRITY' });
    meta.version = '1.1.0';
    const resource = meta.resources.pop(); await save();
    assert.throws(() => resolveRuntimeTools({ manifestPath }), { code: 'ERR_RUNTIME_INTEGRITY' });
    meta.resources.push(resource);
    meta.sourceCommit = 'unknown'; await save();
    assert.throws(() => resolveRuntimeTools({ manifestPath }), { code: 'ERR_RUNTIME_INTEGRITY' });
    meta.sourceCommit = 'a'.repeat(40); await save();
    await writeFile(join(root, 'assets/asset'), 'changed');
    assert.throws(() => resolveRuntimeTools({ manifestPath }), { code: 'ERR_RUNTIME_INTEGRITY' });
    await writeFile(join(root, 'assets/asset'), '{}');
    entry.path = '../outside'; await save();
    assert.throws(() => resolveRuntimeTools({ manifestPath }), { code: 'ERR_RUNTIME_INTEGRITY' });
    entry.path = 'missing'; await save();
    assert.throws(() => resolveRuntimeTools({ manifestPath }), { code: 'ERR_RUNTIME_INTEGRITY' });
    if (process.platform !== 'win32') {
      await symlink(process.execPath, join(root, 'escape')); entry.path = 'escape'; await save();
      assert.throws(() => resolveRuntimeTools({ manifestPath }), { code: 'ERR_RUNTIME_INTEGRITY' });
      entry.path = 'simulator'; await save(); await chmod(binary, 0o644);
      assert.throws(() => resolveRuntimeTools({ manifestPath }), { code: 'ERR_RUNTIME_INTEGRITY' });
    }
  } finally { await rm(root, { recursive: true, force: true }); }
});
