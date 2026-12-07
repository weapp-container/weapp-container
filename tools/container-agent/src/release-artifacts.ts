import { join, resolve } from 'node:path'
import { AgentError } from './errors.ts'
import { copyDirectory, digestArtifact, digestDirectory, exists, readJson } from './project-io.ts'

export function validateReleaseVersion(version: string) {
  if (!/^\d+\.\d+\.\d+(?:[-+][0-9A-Za-z.-]+)?$/.test(version)) {
    throw new AgentError('ERR_INVALID_VERSION', `Invalid release version: ${version}`)
  }
}

export async function readVerifiedRelease(project: string, version: string) {
  validateReleaseVersion(version)
  const path = join(resolve(project), '.weapp-container/releases', version)
  const manifest = await readJson(join(path, 'release.json'), null)
  if (!manifest) throw new AgentError('ERR_RELEASE_NOT_FOUND', `Release does not exist: ${version}`)
  if (manifest.schemaVersion !== 1 || manifest.version !== version) {
    throw new AgentError('ERR_RELEASE_INTEGRITY', 'Release manifest does not match the selected version')
  }
  if (manifest.status !== 'verified' && manifest.status !== 'committed') {
    throw new AgentError('ERR_RELEASE_INVALID_STATE', `Release must be verified or committed. Current status: ${manifest.status}`)
  }
  return { ...manifest, path }
}

export async function verifyReleasePack(destination: string, manifest: { packArtifactDigest?: string, packDigest: string, wechatDigest?: string }) {
  const packPath = join(destination, 'pack')
  if (!await exists(join(packPath, 'manifest.json'))) throw new AgentError('ERR_RELEASE_INTEGRITY', 'Release pack manifest is missing')
  const packArtifactDigest = await digestArtifact(packPath).catch(() => null)
  const actualDigest = manifest.packArtifactDigest
    ? packArtifactDigest
    : await digestDirectory(packPath, { includeHidden: true, ignoredDirectories: new Set() })
  if (!packArtifactDigest || actualDigest !== (manifest.packArtifactDigest ?? manifest.packDigest)) {
    throw new AgentError('ERR_RELEASE_INTEGRITY', 'Release pack digest does not match its manifest')
  }
  if (manifest.wechatDigest) await verifyArtifactDigest(join(destination, 'wechat'), manifest.wechatDigest, 'Prepared WeChat artifact digest does not match its manifest')
  return { packPath, packArtifactDigest }
}

export async function verifyArtifactDigest(directory: string, expectedDigest: string, message: string) {
  if (await digestArtifact(directory).catch(() => null) !== expectedDigest) {
    throw new AgentError('ERR_RELEASE_INTEGRITY', message)
  }
}

export async function copyVerifiedArtifact(source: string, expectedDigest: string, destination: string) {
  await copyDirectory(source, destination, { rejectLinks: true })
  await verifyArtifactDigest(destination, expectedDigest, 'Copied artifact digest does not match the recorded version')
}
