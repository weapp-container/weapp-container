import { createHash } from 'node:crypto';
import { readFile } from 'node:fs/promises';
const binary = await readFile(new URL('./bin/weapp-test-host.exe', import.meta.url));
const meta = JSON.parse(await readFile(new URL('./runtime.json', import.meta.url), 'utf8'));
if (meta.sha256 !== createHash('sha256').update(binary).digest('hex') || meta.target !== 'aarch64-pc-windows-msvc' || meta.engine !== 'quickjs' || !meta.testing) throw new Error('Run pnpm testing:package before packing the runtime');
await readFile(new URL('./THIRD_PARTY_NOTICES/licenses.json', import.meta.url));
