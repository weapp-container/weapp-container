import { readFile, realpath, stat } from 'node:fs/promises';
import { createHash } from 'node:crypto';
import { dirname, isAbsolute, relative, resolve, sep } from 'node:path';
import { fileURLToPath } from 'node:url';
const root = await realpath(dirname(fileURLToPath(import.meta.url)));
const meta = JSON.parse(await readFile(new URL('./runtime.json', import.meta.url), 'utf8'));
const pkg = JSON.parse(await readFile(new URL('./package.json', import.meta.url), 'utf8'));
if (meta.schemaVersion !== 1 || meta.packageName !== pkg.name || meta.version !== pkg.version ||
    meta.target !== 'aarch64-unknown-linux-musl' || meta.engine !== 'quickjs' || !meta.testing ||
    !/^[a-f0-9]{40}$/.test(meta.sourceCommit) || meta.sourceDirty !== false) {
  throw new Error('Run pnpm testing:package from a committed source revision before packing the runtime');
}
async function verify(entry, executable = false) {
  if (!entry || typeof entry.path !== 'string' || isAbsolute(entry.path)) throw new Error('Invalid runtime resource');
  const path = await realpath(resolve(root, entry.path));
  const suffix = relative(root, path);
  if (suffix === '..' || suffix.startsWith(`..${sep}`) || isAbsolute(suffix)) throw new Error('Runtime resource escapes package');
  const bytes = await readFile(path);
  if (entry.bytes !== bytes.length || entry.sha256 !== createHash('sha256').update(bytes).digest('hex')) throw new Error(`Runtime integrity mismatch for ${entry.path}`);
  if (executable && !meta.target.endsWith('-windows-msvc') && !((await stat(path)).mode & 0o111)) throw new Error('Runtime must be executable');
}
await verify(meta.executables?.testHost, true);
await verify(meta.executables?.simulator, true);
if (meta.sha256 !== meta.executables.testHost.sha256 || meta.bytes !== meta.executables.testHost.bytes) throw new Error('Test host metadata differs');
if (!Array.isArray(meta.resources) || meta.resources.length !== 7 || !meta.resources.some(entry => entry.path === `${meta.rendererAssets}/runtime-config.json`)) throw new Error('Renderer resource metadata missing');
for (const entry of meta.resources) await verify(entry);
await readFile(new URL('./THIRD_PARTY_NOTICES/licenses.json', import.meta.url));
await readFile(new URL('./THIRD_PARTY_NOTICES/simulator/licenses.json', import.meta.url));
