import { chmod, cp, mkdir, mkdtemp, lstat, readFile, readdir, realpath, rename, rm, rmdir, writeFile } from 'node:fs/promises'
import { basename, dirname, join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { makeProject } from '../../../sdk/ios/examples/consumer/make-project.mjs'
import { SDK_RELEASE_VERSION } from '../../../scripts/lib/sdk-current-release.mjs'
import { AgentError } from './errors.ts'
import { copyDirectory, digestArtifact, inside, readJson, writeJson } from './project-io.ts'
import { readVerifiedRelease, verifyReleasePack } from './release-artifacts.ts'

const templates = fileURLToPath(new URL('../templates/', import.meta.url))
const gradleWrapper = fileURLToPath(new URL(
  basename(dirname(fileURLToPath(import.meta.url))) === 'src' ? '../../../examples/hosts/android/' : './android-gradle-wrapper/',
  import.meta.url,
))
const sha256Pattern = /^[0-9a-f]{64}$/

export async function verifyPack(directory: string) {
  const { canonicalize, sha256 } = await import('@weapp-container/container-manifest/json-integrity')
  const manifest = await readJson(join(directory, 'manifest.json'))
  const integrityRoot = manifest.integrity?.root
  if (![1, 2, 3, 4].includes(manifest.schemaVersion) || manifest.integrity?.algorithm !== 'sha256' || !sha256Pattern.test(integrityRoot ?? '')) {
    throw new Error('Expected a supported SHA-256 portable manifest')
  }
  const bytes = canonicalize({ ...manifest, integrity: { ...manifest.integrity, root: '' } })
  if (sha256(Buffer.from(bytes)) !== integrityRoot) throw new Error('Portable manifest integrity root mismatch')

  const blobRoot = join(directory, 'blobs', 'sha256')
  const sizes = new Map<string, number>()
  for (const entry of await readdir(blobRoot, { withFileTypes: true })) {
    if (!entry.isFile() || !sha256Pattern.test(entry.name)) throw new Error(`Invalid portable blob entry: ${entry.name}`)
    const blob = await readFile(join(blobRoot, entry.name))
    if (sha256(blob) !== entry.name) throw new Error(`Portable blob integrity mismatch: ${entry.name}`)
    sizes.set(entry.name, blob.length)
  }
  function requireBlobs(value: unknown, field = '') {
    if (typeof value === 'string' && (value.startsWith('sha256:') || /sha256$/i.test(field))) {
      const hash = value.replace(/^sha256:/, '')
      if (!sizes.has(hash)) throw new Error(`Missing portable blob referenced by ${field}: ${hash}`)
    } else if (Array.isArray(value)) {
      for (const item of value) requireBlobs(item)
    } else if (value && typeof value === 'object') {
      for (const [key, item] of Object.entries(value)) requireBlobs(item, key)
    }
  }
  requireBlobs(manifest)
  for (const asset of manifest.assets ?? []) {
    if (sizes.get(asset.sha256.replace(/^sha256:/, '')) !== asset.size) throw new Error(`Portable asset size mismatch: ${asset.path}`)
  }
  return { integrityRoot, targetKind: manifest.schemaVersion === 4 ? 'minigame' : 'miniprogram' }
}

function escapeXml(value: string) {
  return value.replaceAll('&', '&amp;').replaceAll('<', '&lt;').replaceAll('>', '&gt;')
}

export type AppExportOptions = {
  platform: 'android' | 'ios'
  out: string
  bundleId: string
  name: string
  iosSdk?: string
  sdkVersion?: string
} & ({ pack: string, release?: never } | { pack?: never, release: { project: string, version: string } })

export async function exportApp(options: AppExportOptions) {
  const { platform, bundleId, iosSdk } = options
  const name = options.name?.trim()
  if (platform !== 'android' && platform !== 'ios') throw new AgentError('ERR_APP_PLATFORM', 'Use --platform android or ios.')
  if (!options.out) throw new AgentError('ERR_APP_PATH', 'Pass an App output directory with --out.')
  if (Boolean(options.pack) === Boolean(options.release)) {
    throw new AgentError('ERR_APP_SOURCE', 'Choose --pack or specify a release with --project and --version.')
  }
  const idPattern = platform === 'android' ? /^[a-zA-Z][a-zA-Z0-9_]*(\.[a-zA-Z][a-zA-Z0-9_]*)+$/ : /^[a-zA-Z0-9-]+(\.[a-zA-Z0-9-]+)+$/
  if (!idPattern.test(bundleId ?? '')) throw new AgentError('ERR_APP_BUNDLE_ID', 'Pass a valid reverse-domain identifier with --bundle-id.')
  if (!name || /[\u0000-\u001f\u007f]/u.test(options.name)) throw new AgentError('ERR_APP_NAME', 'Pass a non-empty, single-line display name with --name.')
  if (iosSdk && platform !== 'ios') throw new AgentError('ERR_APP_PLATFORM', '--ios-sdk requires --platform ios.')
  if (iosSdk && options.sdkVersion) throw new AgentError('ERR_APP_SDK', 'Choose --ios-sdk or --sdk-version.')
  const sdkVersion = options.sdkVersion ?? SDK_RELEASE_VERSION
  if (!/^\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?$/.test(sdkVersion)) throw new AgentError('ERR_APP_SDK', '--sdk-version must be an exact version.')
  const release = options.release && await readVerifiedRelease(await realpath(resolve(options.release.project)), options.release.version)
  const frozen = release && await verifyReleasePack(release.path, release)
  const releaseVersion = release?.version ?? '1.0.0'
  // CFBundleShortVersionString accepts only the three numeric version segments.
  const appVersion = platform === 'ios' ? releaseVersion.split(/[-+]/, 1)[0] : releaseVersion
  const pack = frozen?.packPath ?? await realpath(resolve(options.pack)).catch(() => null)
  if (!pack) throw new AgentError('ERR_APP_PACK', 'The portable pack directory does not exist.')
  const source = release ? await realpath(release.path) : pack
  const requested = resolve(options.out)
  if (inside(source, requested) || inside(requested, source)) throw new AgentError('ERR_APP_PATH', 'The App output and export source must be separate directories.')
  await mkdir(dirname(requested), { recursive: true })
  const parent = await realpath(dirname(requested))
  const output = join(parent, basename(requested))
  if (inside(source, output) || inside(output, source)) throw new AgentError('ERR_APP_PATH', 'The App output and export source must be separate directories.')
  const lock = join(parent, `.${basename(output)}.weapp-app-lock`)
  await mkdir(lock).catch(error => {
    if (error.code !== 'EEXIST') throw error
    throw new AgentError('ERR_APP_EXISTS', 'Another export owns this destination.')
  })
  let staging: string | undefined
  try {
    if (await lstat(output).catch(error => { if (error.code !== 'ENOENT') throw error })) {
      throw new AgentError('ERR_APP_EXISTS', 'Choose a new App output directory.')
    }
    staging = await mkdtemp(join(parent, '.weapp-app-'))
    await copyDirectory(join(templates, platform), staging, { rejectLinks: true })
    const packTarget = platform === 'android' ? join(staging, 'src', 'main', 'assets', 'portable-pack') : join(staging, 'portable-pack')
    const packEntries = new Set(['manifest.json', 'blobs', 'diagnostics.json', 'capability-matrix.json'])
    let identity
    try {
      await copyDirectory(pack, packTarget, {
        rejectLinks: true,
        filter: path => packEntries.has(path.split('/')[0]) || /^LICEN[CS]E[.\w-]*$|^NOTICE[.\w-]*$/i.test(path),
      })
      identity = await verifyPack(packTarget)
    } catch (error) {
      throw new AgentError('ERR_APP_PACK', `Cannot export portable pack: ${error.message}`, { cause: error })
    }
    if (frozen && await digestArtifact(packTarget) !== frozen.packArtifactDigest) {
      throw new AgentError('ERR_RELEASE_INTEGRITY', 'The exported portable pack differs from the frozen release.')
    }
    if (platform === 'android') {
      for (const entry of ['gradlew', 'gradlew.bat', 'gradle/wrapper']) {
        await cp(join(gradleWrapper, entry), join(staging, entry), { recursive: true })
      }
      await chmod(join(staging, 'gradlew'), 0o755)
      const gradle = join(staging, 'build.gradle.kts')
      const config = (await readFile(gradle, 'utf8'))
        .replace('__BUNDLE_ID__', bundleId)
        .replace('__SDK_VERSION__', sdkVersion)
        .replace('__APP_VERSION__', appVersion)
      await writeFile(gradle, config)
      const strings = join(staging, 'src', 'main', 'res', 'values')
      await mkdir(strings, { recursive: true })
      const label = escapeXml(name.replaceAll('\\', '\\\\').replaceAll('"', '\\"').replaceAll("'", "\\'"))
      await writeFile(join(strings, 'strings.xml'), `<resources><string name="app_name">"${label}"</string></resources>\n`)
    } else {
      const tests = join(staging, 'ConsumerUITests.swift')
      await writeFile(tests, (await readFile(tests, 'utf8')).replace('__BUNDLE_ID__', bundleId))
      const project = join(makeProject(staging, bundleId), 'project.pbxproj')
      let config: string = await readFile(project, 'utf8')
      config = config.replaceAll(`PRODUCT_BUNDLE_IDENTIFIER = "${bundleId}";`, `PRODUCT_BUNDLE_IDENTIFIER = "${bundleId}"; INFOPLIST_KEY_CFBundleDisplayName = ${JSON.stringify(name)}; CURRENT_PROJECT_VERSION = 1; MARKETING_VERSION = "${appVersion}";`)
      // Xcode derives simulator signing itself and accepts a caller-supplied team for device builds.
      config = config.replaceAll('CODE_SIGN_IDENTITY = "-"; ', '')
      if (iosSdk) {
        const localSdk = await realpath(resolve(iosSdk))
        if (inside(localSdk, staging)) throw new AgentError('ERR_APP_PATH', 'The SDK and App output must be separate directories.')
        await lstat(join(localSdk, 'Package.swift'))
        await copyDirectory(localSdk, join(staging, 'WeappContainer'), { rejectLinks: true })
      } else {
        config = config.replace('XCLocalSwiftPackageReference; relativePath = WeappContainer;', `XCRemoteSwiftPackageReference; repositoryURL = "https://github.com/weapp-container/sdk-ios.git"; requirement = { kind = exactVersion; version = "${sdkVersion}"; };`)
      }
      await writeFile(project, config)
    }
    const receipt = {
      schemaVersion: 1,
      platform,
      bundleId,
      name,
      appVersion,
      ...identity,
      sdk: iosSdk ? 'local' : sdkVersion,
      ...(frozen && { release: { version: release.version, packArtifactDigest: frozen.packArtifactDigest, wechatDigest: release.wechatDigest } }),
    }
    await writeJson(join(staging, 'app-export.json'), receipt)
    await rename(staging, output)
    return { ...receipt, path: output, projectFile: join(output, platform === 'android' ? 'build.gradle.kts' : 'SDKConsumer.xcodeproj') }
  } finally {
    try {
      if (staging) await rm(staging, { recursive: true, force: true })
    } finally {
      await rmdir(lock)
    }
  }
}
