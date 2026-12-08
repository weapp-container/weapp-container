import assert from 'node:assert/strict'
import { test } from 'node:test'
import {
  BOOTSTRAP_VERSION, RUST_CRATES, assertArchiveMatch, bootstrapRateDelay, publicationMode,
  publicationStatus, releaseVersion, sparseIndex, waitForVersion,
} from './lib/rust-crates.ts'

const [ir, core, bridge] = RUST_CRATES
const version = BOOTSTRAP_VERSION
const digest = 'a'.repeat(64)
const entry = (name: string, options = {}) => ({ name, vers: version, cksum: digest, yanked: false, ...options })

test('all public crates and path dependencies use the release version', () => {
  const packages = [...RUST_CRATES, 'container-simulator'].map(name => ({
    id: name, name, version, publish: name === 'container-simulator' ? [] : ['crates-io'],
    dependencies: name === bridge ? [{ name: ir, path: '../container-ir', req: `=${version}` }] : [],
  }))
  const metadata = { packages, workspace_members: packages.map(pkg => pkg.id) }
  assert.equal(releaseVersion(metadata), version)

  const changed = (name: string, fields: Partial<typeof packages[number]>) =>
    ({ ...metadata, packages: packages.map(pkg => pkg.name === name ? { ...pkg, ...fields } : pkg) })
  assert.throws(() => releaseVersion(changed(core, { version: '0.1.0' })), /release version/)
  assert.throws(() => releaseVersion(changed('container-simulator', { publish: ['crates-io'] })), /package set/)
  assert.throws(() => releaseVersion(changed(bridge, {
    dependencies: [{ name: ir, path: '../container-ir', req: version }],
  })), /must pin/)
  assert.throws(() => releaseVersion(changed(bridge, {
    dependencies: [{ name: 'container-simulator', path: '../container-simulator', req: `=${version}` }],
  })), /unpublished dependency/)
})

test('only the matching tagged revision can enter a release mode', () => {
  const ref = `refs/tags/crates-v${version}`
  assert.equal(publicationMode(version, ref, 'push'), 'verify')
  assert.equal(publicationMode(version, ref, 'workflow_dispatch'), 'bootstrap')
  assert.equal(publicationMode('0.2.0', 'refs/tags/crates-v0.2.0', 'push'), 'oidc')
  assert.throws(() => publicationMode(version, 'refs/heads/main', 'workflow_dispatch'), /matching the Cargo/)
  assert.throws(() => publicationMode('0.2.0', ref, 'push'), /matching the Cargo/)
  assert.throws(() => publicationMode('0.2.0', 'refs/tags/crates-v0.2.0', 'workflow_dispatch'), /reserved/)
})

test('a rate-limited bootstrap can resume a partial publication with matching archives', async () => {
  const registry = async (name: string) => name === ir ? [entry(ir)] : []
  assert.deepEqual(await publicationStatus([ir, core], version, 'bootstrap', registry), [
    { name: ir, existing: entry(ir) }, { name: core, existing: undefined },
  ])
  assert.doesNotThrow(() => assertArchiveMatch(ir, digest, digest))
  assert.throws(() => assertArchiveMatch(ir, digest, 'b'.repeat(64)), /differs from the package/)
  assert.equal(bootstrapRateDelay('429 Too Many Requests: publish rate limit'), 610_000)
  assert.equal(bootstrapRateDelay('429 Too Many Requests\nRetry-After: 30'), 30_000)
  assert.equal(bootstrapRateDelay('401 Unauthorized'), undefined)
})

test('registration collisions, absent OIDC bootstrap, and yanked versions fail closed', async () => {
  await assert.rejects(publicationStatus([ir], version, 'bootstrap', async name =>
    name.includes('_') ? [entry(name)] : []), /already registered/)
  await assert.rejects(publicationStatus([ir], version, 'bootstrap', async name =>
    [entry(name, { vers: '0.1.0' })]), /already registered/)
  await assert.rejects(publicationStatus([ir], version, 'oidc', async () => []), /must be bootstrapped/)
  await assert.rejects(publicationStatus([ir], version, 'oidc', async name =>
    [entry(name, { yanked: true })]), /yanked/)
  assert.deepEqual(await publicationStatus([ir], version, 'oidc', async name =>
    [entry(name, { vers: '0.1.0' })]), [{ name: ir, existing: undefined }])
})

test('index propagation gates the next upload and a timeout gives a resumable error', async () => {
  let attempts = 0
  assert.deepEqual(await waitForVersion(ir, version, async () => ++attempts < 3 ? [] : [entry(ir)],
    async (delay) => { assert.equal(delay, 5000) }), entry(ir))
  await assert.rejects(waitForVersion(ir, version, async () => [], async () => {}), /Rerun the same release/)
})

test('only HTTP 404 means absence in the sparse index', async () => {
  assert.deepEqual(await sparseIndex(ir, async () => new Response(null, { status: 404 })), [])
  await assert.rejects(sparseIndex(ir, async () => new Response(null, { status: 503 })), /HTTP 503/)
  assert.deepEqual(await sparseIndex(ir, async input => {
    assert.equal(input, `https://index.crates.io/we/ap/${ir}`)
    return new Response(JSON.stringify(entry(ir)) + '\n')
  }), [entry(ir)])
  await assert.rejects(sparseIndex(ir, async () => new Response(JSON.stringify(entry(core)))), /identity/)
})
