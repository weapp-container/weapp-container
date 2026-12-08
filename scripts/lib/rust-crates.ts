import assert from 'node:assert/strict'
import { setTimeout as sleep } from 'node:timers/promises'
import { releaseChannel } from './runtime-release.ts'

export const BOOTSTRAP_VERSION = '0.1.0-preview.7.2'
export const CRATE_LIMIT = 10 * 1024 * 1024
export const RUST_CRATES = [
  'ir', 'core', 'bridge', 'engine-quickjs', 'engine-v8', 'render-skia', 'runtime', 'sdk', 'sdk-ffi',
].map(name => `weapp-container-${name}`)

type Package = {
  id: string
  name: string
  version: string
  publish: string[] | null
  dependencies: { name: string; req: string; path?: string; source?: string }[]
}

export function releaseVersion(metadata: { workspace_members: string[]; packages: Package[] }) {
  const workspace = metadata.packages.filter(pkg => metadata.workspace_members.includes(pkg.id))
  const publishable = workspace.filter(pkg => pkg.publish === null || pkg.publish.length > 0)
  assert.deepEqual(publishable.map(pkg => pkg.name).sort(), [...RUST_CRATES].sort(), 'Unexpected public Cargo package set')
  const version = publishable.find(pkg => pkg.name === 'weapp-container-sdk')!.version
  releaseChannel(version)

  for (const pkg of publishable) {
    assert.deepEqual(pkg.publish, ['crates-io'], `${pkg.name} must target crates.io`)
    assert.equal(pkg.version, version, `${pkg.name} must use the release version`)
    for (const dep of pkg.dependencies) {
      if (dep.path || RUST_CRATES.includes(dep.name)) {
        const index = RUST_CRATES.indexOf(dep.name)
        assert(index >= 0 && index < RUST_CRATES.indexOf(pkg.name),
          `${pkg.name} has an out-of-order or unpublished dependency ${dep.name}`)
        assert(dep.path, `${pkg.name} must keep ${dep.name} as a workspace path dependency`)
        assert.equal(dep.req, `=${version}`, `${pkg.name} must pin ${dep.name} to the release version`)
      }
      assert(!dep.source?.startsWith('git+'), `${pkg.name} has a Git dependency ${dep.name}`)
    }
  }
  return version
}

export function publicationMode(version: string, ref: string, event: string) {
  assert.equal(ref, `refs/tags/crates-v${version}`, 'Use the crates tag matching the Cargo manifests')
  if (event === 'push') return version === BOOTSTRAP_VERSION ? 'verify' : 'oidc'
  assert(event === 'workflow_dispatch' && version === BOOTSTRAP_VERSION,
    'Manual publication is reserved for the bootstrap tag')
  return 'bootstrap'
}

type IndexEntry = { name: string; vers: string; cksum: string; yanked: boolean }
type Registry = (name: string) => Promise<IndexEntry[]>

export async function sparseIndex(name: string, request = fetch): Promise<IndexEntry[]> {
  const url = `https://index.crates.io/${name.slice(0, 2)}/${name.slice(2, 4)}/${name}`
  const response = await request(url, {
    headers: { 'Cache-Control': 'no-cache' },
    signal: AbortSignal.timeout(15_000),
  })
  if (response.status === 404) return []
  assert(response.ok, `crates.io index returned HTTP ${response.status} for ${name}`)
  const body = (await response.text()).trim()
  assert(body, `Empty crates.io index entry for ${name}`)
  return body.split('\n').map(line => {
    const entry = JSON.parse(line) as IndexEntry
    assert.equal(entry.name, name, 'Unexpected crate identity in the index')
    assert(typeof entry.vers === 'string' && /^[a-f0-9]{64}$/.test(entry.cksum) &&
      typeof entry.yanked === 'boolean', `Malformed index entry for ${name}`)
    return entry
  })
}

export async function publicationStatus(names: string[], version: string, mode: 'bootstrap' | 'oidc', registry: Registry) {
  return Promise.all(names.map(async name => {
    const versions = await registry(name)
    const existing = versions.find(entry => entry.vers === version)
    assert(!existing?.yanked, `${name}@${version} has been yanked`)
    if (!existing && mode === 'bootstrap') {
      assert(versions.length === 0 && (await registry(name.replaceAll('-', '_'))).length === 0,
        `${name} is already registered under this name or its underscore spelling`)
    }
    if (mode === 'oidc') assert(versions.length > 0, `${name} must be bootstrapped before OIDC publication`)
    return { name, existing }
  }))
}

export function assertArchiveMatch(name: string, actual: string, expected: string) {
  assert.equal(actual, expected, `The registry archive for ${name} differs from the package built from this tag`)
}

export async function waitForVersion(name: string, version: string, registry: Registry,
  wait: (milliseconds: number) => Promise<void> = sleep) {
  for (let attempt = 0; attempt < 24; attempt++) {
    const entry = (await registry(name)).find(item => item.vers === version)
    if (entry) {
      assert(!entry.yanked, `${name}@${version} has been yanked`)
      return entry
    }
    await wait(5_000)
  }
  throw Error(`Timed out waiting for ${name}@${version} in the sparse index. Rerun the same release to resume.`)
}

export function bootstrapRateDelay(output: string) {
  if (!/\b429\b/.test(output) || !/rate.limit|too many requests/i.test(output)) return undefined
  const seconds = Number(output.match(/retry-after:\s*(\d+)/i)?.[1] ?? 610)
  return Math.max(seconds, 5) * 1000
}
