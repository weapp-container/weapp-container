import { createHash } from 'node:crypto'
import { mkdtemp, readFile, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { verifyUpdateManifest } from './devtools-update.mjs'

export const RELEASE_REPOSITORY = 'weapp-container/weapp-container'
export const STABLE_UPDATE_CHANNEL_TAG = 'devtools-stable'
export const STABLE_UPDATE_MANIFEST_NAME = 'updates.json'
export const STABLE_UPDATE_MANIFEST_URL = `https://github.com/${RELEASE_REPOSITORY}/releases/download/${STABLE_UPDATE_CHANNEL_TAG}/${STABLE_UPDATE_MANIFEST_NAME}`

const productStableTag = /^(?:devtools|runtime)-v\d+\.\d+\.\d+$/
const stableVersion = /^\d+\.\d+\.\d+$/
const commit = /^[a-f0-9]{40}$/

export function isProductStableReleaseTag(tag) {
  return productStableTag.test(tag || '')
}

function releaseId(release) {
  if (!release || !Number.isSafeInteger(release.id) || release.id <= 0) throw new Error('Release entry has no id')
  return release.id
}

export function releasesToUnpin(releases) {
  if (!Array.isArray(releases)) throw new Error('Release list is unavailable')
  return releases.filter(release => {
    if (!release || release.draft === true || release.prerelease === true) return false
    releaseId(release)
    return !isProductStableReleaseTag(release.tag_name)
  })
}

function isNotFound(error) {
  return /\(HTTP 404\)/.test(`${error?.stderr || ''}${error?.message || ''}`)
}

function unpin(invoke, repository, id) {
  invoke('gh', ['api', `repos/${repository}/releases/${id}`, '--method', 'PATCH', '-f', 'make_latest=false'])
}

export function clearNonProductLatest({ repository = RELEASE_REPOSITORY, invoke, releases, readLatest }) {
  if (repository !== RELEASE_REPOSITORY) throw new Error('Refusing to edit releases outside the core repository')
  const unpinnable = releasesToUnpin(releases)
  const hasProductRelease = releases.some(release =>
    release && release.draft !== true && release.prerelease !== true && isProductStableReleaseTag(release.tag_name),
  )
  if (!hasProductRelease) return { latest: null, unpinned: [], reason: 'no-product-release' }

  const unpinned = []
  for (const release of unpinnable) {
    unpin(invoke, repository, release.id)
    unpinned.push(release.tag_name)
  }
  const attempts = releases.length + 1
  for (let attempt = 0; attempt < attempts; attempt++) {
    let latest = null
    try {
      latest = readLatest()
    } catch (error) {
      if (isNotFound(error)) return { latest: null, unpinned }
      throw new Error('Cannot read the repository Latest release')
    }
    if (!latest) return { latest: null, unpinned }
    if (isProductStableReleaseTag(latest.tag_name) && latest.draft !== true && latest.prerelease !== true) {
      return { latest: latest.tag_name, unpinned }
    }
    unpin(invoke, repository, releaseId(latest))
    if (!unpinned.includes(latest.tag_name)) unpinned.push(latest.tag_name)
  }
  throw new Error('Repository Latest is still a non-product release')
}

export function assertStableDevtoolsRelease({ version, tag }) {
  if (!stableVersion.test(version || '')) throw new Error('Stable update channel requires a stable semantic version')
  if (tag !== `devtools-v${version}`) throw new Error('Stable update channel tag does not match the version')
}

function assertCoreRepository(repository) {
  if (repository !== RELEASE_REPOSITORY) throw new Error('Stable update channel only publishes to the core repository')
}

function manifestBytesMatchRelease(manifest, version, tag) {
  const prefix = `https://github.com/${RELEASE_REPOSITORY}/releases/download/${tag}/`
  return Array.isArray(manifest.releases)
    && manifest.releases.length > 0
    && manifest.releases.every(release => release.version === version && typeof release.url === 'string' && release.url.startsWith(prefix))
}

export async function publishStableUpdateChannel({
  assetsDirectory,
  version,
  tag,
  targetCommit,
  publicKey,
  repository = RELEASE_REPOSITORY,
  invoke,
}) {
  assertCoreRepository(repository)
  assertStableDevtoolsRelease({ version, tag })
  if (!commit.test(targetCommit || '')) throw new Error('Stable update channel requires the release commit')
  if (!publicKey) throw new Error('Stable update channel requires the update public key')
  const manifestPath = join(assetsDirectory, STABLE_UPDATE_MANIFEST_NAME)
  const bytes = await readFile(manifestPath)
  let manifest
  try {
    manifest = JSON.parse(bytes.toString('utf8'))
  } catch {
    throw new Error('Stable update manifest is not valid JSON')
  }
  verifyUpdateManifest(manifest, { publicKey })
  if (!manifestBytesMatchRelease(manifest, version, tag)) throw new Error('Update manifest does not match the stable DevTools release')

  const notesDirectory = await mkdtemp(join(tmpdir(), 'devtools-stable-notes-'))
  const notesFile = join(notesDirectory, 'notes.md')
  try {
    await writeFile(notesFile, [
      'This release only hosts the signed Weapp Container DevTools stable update manifest (`updates.json`).',
      '',
      'It is not a product version. Installers remain on the versioned `devtools-vX.Y.Z` release. Preview tags do not publish this manifest. This release must not be the repository Latest release.',
      '',
    ].join('\n'))
    let existing = null
    try {
      existing = JSON.parse(invoke('gh', ['api', `repos/${repository}/releases/tags/${STABLE_UPDATE_CHANNEL_TAG}`]))
    } catch (error) {
      if (!isNotFound(error)) throw new Error('Cannot confirm whether the stable update channel release exists')
    }
    if (existing && existing.tag_name !== STABLE_UPDATE_CHANNEL_TAG) throw new Error('Stable update channel tag resolved to a different release')
    const notesArgs = ['-f', 'name=Weapp Container DevTools stable updates', '-F', `body=@${notesFile}`, '-F', 'draft=false', '-F', 'prerelease=false', '-f', 'make_latest=false']
    const release = existing
      ? JSON.parse(invoke('gh', ['api', `repos/${repository}/releases/${releaseId(existing)}`, '--method', 'PATCH', ...notesArgs]))
      : JSON.parse(invoke('gh', ['api', `repos/${repository}/releases`, '--method', 'POST', '-f', `tag_name=${STABLE_UPDATE_CHANNEL_TAG}`, '-f', `target_commitish=${targetCommit}`, ...notesArgs]))
    const id = releaseId(release)
    if (release.draft !== false || release.prerelease !== false || release.tag_name !== STABLE_UPDATE_CHANNEL_TAG) {
      throw new Error('Stable update channel release was not published on its fixed tag')
    }
    invoke('gh', ['release', 'upload', STABLE_UPDATE_CHANNEL_TAG, manifestPath, '--repo', repository, '--clobber'])
    const published = JSON.parse(invoke('gh', ['api', `repos/${repository}/releases/${id}`]))
    const assets = (published.assets || []).filter(asset => asset.name === STABLE_UPDATE_MANIFEST_NAME)
    if (assets.length !== 1) throw new Error('Stable update channel is missing updates.json')
    const asset = assets[0]
    const digest = createHash('sha256').update(bytes).digest('hex')
    if (asset.state !== 'uploaded' || asset.size !== bytes.length || asset.digest !== `sha256:${digest}`) {
      throw new Error('Published update manifest does not match the signed file')
    }
    if (published.draft !== false || published.prerelease !== false || published.tag_name !== STABLE_UPDATE_CHANNEL_TAG) {
      throw new Error('Stable update channel release is not a published channel tag')
    }
    return { tag: STABLE_UPDATE_CHANNEL_TAG, url: STABLE_UPDATE_MANIFEST_URL, releaseId: published.id }
  } finally {
    await rm(notesDirectory, { recursive: true, force: true })
  }
}
