import { createRequire } from 'node:module'
import { dirname, join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { writeFile } from 'node:fs/promises'
import { resolveRuntimeTools } from '@weapp-container/node/runtime'

const packageRequire = createRequire(import.meta.url)
const packageRoot = resolve(dirname(fileURLToPath(import.meta.url)), '..')

/** Bind this preview to installed resources, independently of the application's ancestry. */
export async function installedToolchain(directory: string, compiler: string) {
  const runtime = resolveRuntimeTools()
  const manifestPath = join(directory, 'toolchain.json')
  await writeFile(manifestPath, JSON.stringify({
    schemaVersion: 1,
    packer: packageRequire.resolve('@weapp-container/container-manifest/cli'),
    watchAdapter: join(packageRoot, 'dist/toolchain/simulator-watch.mjs'),
    compiler,
    rendererAssets: runtime.rendererAssets,
  }, null, 2) + '\n', { mode: 0o600 })
  return { command: runtime.simulator, prefix: [], cwd: directory, manifestPath }
}
