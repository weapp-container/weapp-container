import assert from 'node:assert/strict'
import { createHash, generateKeyPairSync } from 'node:crypto'
import { mkdtemp, readFile, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import test from 'node:test'
import { createUpdateManifest } from './create-devtools-update-manifest.mjs'
import {
  RELEASE_REPOSITORY, STABLE_UPDATE_MANIFEST_URL, clearNonProductLatest, isProductStableReleaseTag,
  publishStableUpdateChannel, releasesToUnpin,
} from './lib/github-release-channel.mjs'

const repository = RELEASE_REPOSITORY
const targetCommit = 'a'.repeat(40)

function notFound() {
  const error = new Error('HTTP 404')
  error.stderr = 'gh: Not Found (HTTP 404)'
  return error
}

async function signedManifest(t, { version = '1.0.0', tag = 'devtools-v1.0.0' } = {}) {
  const directory = await mkdtemp(join(tmpdir(), 'devtools-channel-'))
  t.after(() => rm(directory, { recursive: true, force: true }))
  for (const filename of [
    'weapp-container-devtools-macos-arm64.dmg',
    'weapp-container-devtools-macos-x86_64.dmg',
    'weapp-container-devtools-linux-x86_64.deb',
    'weapp-container-devtools-windows-x86_64.msi',
  ]) await writeFile(join(directory, filename), `${filename}\n`)
  const { privateKey, publicKey } = generateKeyPairSync('ed25519')
  const publicPem = publicKey.export({ type: 'spki', format: 'pem' })
  const manifest = await createUpdateManifest({
    assetsDirectory: directory, version, tag, privateKey, publicKey: publicPem,
  })
  const bytes = Buffer.from(`${JSON.stringify(manifest, null, 2)}\n`)
  await writeFile(join(directory, 'updates.json'), bytes)
  return { directory, publicPem, bytes, digest: createHash('sha256').update(bytes).digest('hex') }
}

test('only stable DevTools and runtime tags may be the repository Latest release', () => {
  assert.equal(isProductStableReleaseTag('devtools-v1.2.3'), true)
  assert.equal(isProductStableReleaseTag('runtime-v1.0.0'), true)
  for (const tag of [
    'devtools-v0.1.0-preview.7.4',
    'runtime-v0.1.0-preview.7.1',
    'devtools-stable',
    '@weapp-container/container-manifest@0.2.0',
    '@weapp-container/runtime-darwin-arm64@0.1.1',
    'devtools-v1.2',
  ]) assert.equal(isProductStableReleaseTag(tag), false, tag)

  const releases = [
    { id: 1, tag_name: '@weapp-container/container-manifest@0.2.0', draft: false, prerelease: false },
    { id: 2, tag_name: 'devtools-stable', draft: false, prerelease: false },
    { id: 3, tag_name: 'devtools-v0.1.0-preview.7.4', draft: false, prerelease: true },
    { id: 4, tag_name: 'runtime-v1.0.0', draft: false, prerelease: false },
    { id: 5, tag_name: 'devtools-v1.0.0', draft: true, prerelease: false },
  ]
  assert.deepEqual(releasesToUnpin(releases).map(release => release.tag_name), [
    '@weapp-container/container-manifest@0.2.0',
    'devtools-stable',
  ])
})

test('clearing Latest unpins toolchain tags and keeps a stable runtime release', () => {
  const releases = [
    { id: 1, tag_name: '@weapp-container/container-manifest@0.2.0', draft: false, prerelease: false },
    { id: 2, tag_name: '@weapp-container/agent@0.1.1', draft: false, prerelease: false },
    { id: 3, tag_name: 'devtools-v0.1.0-preview.7.4', draft: false, prerelease: true },
    { id: 4, tag_name: 'runtime-v1.0.0', draft: false, prerelease: false },
    { id: 5, tag_name: 'devtools-stable', draft: false, prerelease: false },
  ]
  let latest = releases[0]
  const calls = []
  const invoke = (_command, args) => {
    calls.push(args)
    assert.equal(args.at(-1), 'make_latest=false')
    const id = Number(args[1].split('/').at(-1))
    if (latest?.id === id) latest = releases.find(release => release.id === 4)
    return '{}'
  }
  const result = clearNonProductLatest({
    invoke,
    releases,
    readLatest: () => latest,
  })
  assert.equal(result.latest, 'runtime-v1.0.0')
  assert.deepEqual(calls.map(args => args[1]), [
    `repos/${repository}/releases/1`,
    `repos/${repository}/releases/2`,
    `repos/${repository}/releases/5`,
  ])
  assert.equal(calls.some(args => args[1].endsWith('/3') || args[1].endsWith('/4')), false)
})

test('clearing Latest is a no-op until a stable product release exists', () => {
  const releases = [
    { id: 8, tag_name: '@weapp-container/node@0.2.0', draft: false, prerelease: false },
  ]
  let calls = 0
  assert.deepEqual(clearNonProductLatest({
    invoke: () => { calls += 1; return '{}' },
    releases,
    readLatest: () => releases[0],
  }), { latest: null, unpinned: [], reason: 'no-product-release' })
  assert.equal(calls, 0)
  assert.throws(() => clearNonProductLatest({
    repository: 'example/fork',
    invoke: () => '{}',
    releases,
    readLatest: () => null,
  }), /core repository/)
})

test('the stable update channel is created without becoming Latest and rejects preview input', async t => {
  const { directory, publicPem, bytes, digest } = await signedManifest(t)
  const calls = []
  const invoke = (_command, args) => {
    calls.push(args)
    if (args[1] === `repos/${repository}/releases/tags/devtools-stable`) throw notFound()
    if (args.includes('--method') && args.includes('POST')) {
      assert.ok(args.includes('make_latest=false'))
      assert.ok(args.includes('prerelease=false'))
      assert.ok(args.includes('draft=false'))
      assert.ok(args.includes('tag_name=devtools-stable'))
      assert.ok(args.includes(`target_commitish=${targetCommit}`))
      return JSON.stringify({ id: 9, tag_name: 'devtools-stable', draft: false, prerelease: false })
    }
    if (args[0] === 'release') {
      assert.deepEqual(args.slice(1, 5), ['upload', 'devtools-stable', join(directory, 'updates.json'), '--repo'])
      assert.equal(args.at(-1), '--clobber')
      return ''
    }
    if (args[1] === `repos/${repository}/releases/9`) {
      return JSON.stringify({
        id: 9, tag_name: 'devtools-stable', draft: false, prerelease: false,
        assets: [{ name: 'updates.json', state: 'uploaded', size: bytes.length, digest: `sha256:${digest}` }],
      })
    }
    throw new Error(`unexpected ${args.join(' ')}`)
  }
  const published = await publishStableUpdateChannel({
    assetsDirectory: directory, version: '1.0.0', tag: 'devtools-v1.0.0', targetCommit, publicKey: publicPem, invoke,
  })
  assert.equal(published.url, STABLE_UPDATE_MANIFEST_URL)
  assert.equal(published.releaseId, 9)
  assert.equal(calls.some(args => args.includes('make_latest=true') || args.includes('releases/latest')), false)

  const callsBeforeReject = calls.length
  await assert.rejects(() => publishStableUpdateChannel({
    assetsDirectory: directory, version: '0.1.0-preview.7.4', tag: 'devtools-v0.1.0-preview.7.4', targetCommit, publicKey: publicPem, invoke,
  }), /stable semantic version/)
  assert.equal(calls.length, callsBeforeReject)
  await assert.rejects(() => publishStableUpdateChannel({
    assetsDirectory: directory, version: '1.0.0', tag: 'devtools-v1.0.0', targetCommit, publicKey: publicPem, repository: 'example/fork', invoke,
  }), /core repository/)
})

test('the stable update channel refuses an unsigned manifest before any release write', async t => {
  const { directory, publicPem } = await signedManifest(t)
  const manifest = JSON.parse(await readFile(join(directory, 'updates.json'), 'utf8'))
  manifest.signature = 'invalid'
  await writeFile(join(directory, 'updates.json'), `${JSON.stringify(manifest)}\n`)
  let calls = 0
  await assert.rejects(() => publishStableUpdateChannel({
    assetsDirectory: directory, version: '1.0.0', tag: 'devtools-v1.0.0', targetCommit, publicKey: publicPem,
    invoke: () => { calls += 1; return '{}' },
  }), /signature/)
  assert.equal(calls, 0)
})

test('DevTools release workflow keeps signing fail-closed and stops using GitHub Latest', async () => {
  const workflow = await readFile(new URL('../.github/workflows/devtools-release.yml', import.meta.url), 'utf8')
  const guard = await readFile(new URL('../.github/workflows/github-latest-channel.yml', import.meta.url), 'utf8')
  assert.equal(workflow.includes('releases/latest'), false)
  assert.match(workflow, new RegExp(STABLE_UPDATE_MANIFEST_URL.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')))
  assert.match(workflow, /test -n "\$WEAPP_DEVTOOLS_MACOS_CERTIFICATE_BASE64"/)
  assert.match(workflow, /test -n "\$WEAPP_DEVTOOLS_MACOS_NOTARY_ISSUER"/)
  assert.match(workflow, /test -n "\$WEAPP_DEVTOOLS_UPDATE_PRIVATE_KEY"/)
  assert.match(workflow, /test -n "\$WEAPP_DEVTOOLS_UPDATE_PUBLIC_KEY"/)
  assert.match(workflow, /WEAPP_DEVTOOLS_WINDOWS_SIGNING_CERTIFICATE_BASE64 is required for stable releases/)
  assert.match(workflow, /codesign --verify --deep --strict --verbose=2/)
  assert.match(workflow, /spctl --assess --type open --verbose=2/)
  assert.match(workflow, /verify \/pa \/all/)
  const channel = workflow.split('- name: Publish signed stable update channel')[1]
  assert.ok(channel)
  assert.match(channel, /if: \$\{\{ !contains\(github\.ref_name, '-preview\.'\) \}\}/)
  assert.match(channel, /publish-devtools-update-channel\.mjs/)
  assert.match(guard, /types: \[published\]/)
  assert.match(guard, /workflow_dispatch:/)
  assert.match(guard, /clear-toolchain-github-latest\.mjs/)
  assert.equal(guard.includes('secrets.'), false)
})
