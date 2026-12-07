import assert from 'node:assert/strict'
import { mkdtemp, readFile, readdir, rm, stat, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { test } from 'vitest'
import { buildNativeApp, buildProject, commitRelease, createProject, exportApp, inspectProject, prepareRelease } from '../src/index.ts'

test('builds a starter game and exports its verified pack to Android and iOS', async () => {
  const directory = await mkdtemp(join(tmpdir(), 'container-app-export-'))
  try {
    const root = join(directory, 'game')
    await createProject(root, 'Tap Counter', 'minigame')
    const inspected = await inspectProject(root)
    assert.equal(inspected.targetKind, 'minigame')
    assert.deepEqual(inspected.pages, [])
    const built = await buildProject(root)
    assert.ok('integrityRoot' in built)
    assert.equal(built.manifest.schemaVersion, 4)
    const shared = { pack: built.packDirectory, name: 'Game & "Friends"', bundleId: 'dev.weapp.game', sdkVersion: '0.1.0-preview.7.2' }
    const android = await exportApp({ ...shared, platform: 'android', out: join(directory, 'android') })
    const ios = await exportApp({ ...shared, platform: 'ios', out: join(directory, 'ios') })
    assert.equal(android.integrityRoot, built.integrityRoot)
    assert.equal(ios.integrityRoot, built.integrityRoot)
    assert.equal(android.appVersion, '1.0.0')
    assert.equal(ios.appVersion, '1.0.0')
    assert.match(await readFile(android.projectFile, 'utf8'), /applicationId = "dev.weapp.game"/)
    assert.match(await readFile(join(android.path, 'gradle/wrapper/gradle-wrapper.properties'), 'utf8'), /gradle-8\.13-bin\.zip/)
    assert.ok((await stat(join(android.path, 'gradle/wrapper/gradle-wrapper.jar'))).size > 0)
    assert.match(await readFile(join(android.path, 'src/main/res/values/strings.xml'), 'utf8'), /Game &amp;/)
    assert.match(await readFile(join(android.path, 'settings.gradle.kts'), 'utf8'), /exclusiveContent\s*\{.*includeModule\("io\.github\.weapp-container", "weapp-container-android"\)/s)
    const xcodeProject = await readFile(join(ios.projectFile, 'project.pbxproj'), 'utf8')
    assert.match(xcodeProject, /kind = exactVersion/)
    assert.match(xcodeProject, /name = Debug; buildSettings = \{CLANG_ENABLE_MODULES = YES;[^}]*ONLY_ACTIVE_ARCH = YES;/)
    assert.doesNotMatch(xcodeProject, /name = Release; buildSettings = \{[^}]*ONLY_ACTIVE_ARCH/)
    await assert.rejects(exportApp({ ...shared, platform: 'ios', out: ios.path }), /Choose a new App output directory/)
    for (const exported of [android, ios]) {
      const out = join(directory, `unsupported-${exported.platform}`)
      await assert.rejects(buildNativeApp({ project: exported.path, out }), {
        code: 'ERR_APP_SDK',
        status: 'blocked',
        message: /Public SDK 0\.1\.0-preview\.7\.2 cannot present a native mini-game/,
      })
      await assert.rejects(stat(out), { code: 'ENOENT' })
    }
    await assert.rejects(buildNativeApp({ project: android.path, out: join(directory, 'missing-sdk-app'), androidRepository: join(directory, 'missing-sdk') }), {
      code: 'ERR_APP_SDK',
      status: 'blocked',
      message: /must contain the POM and AAR/,
    })

    const builtApp = join(directory, 'android-delivery')
    const copiedBlobs = join(android.path, 'src/main/assets/portable-pack/blobs/sha256')
    await writeFile(join(copiedBlobs, (await readdir(copiedBlobs))[0]), 'tampered')
    await assert.rejects(buildNativeApp({ project: android.path, out: builtApp }), { code: 'ERR_APP_PACK' })
    await assert.rejects(readdir(builtApp), { code: 'ENOENT' })
    await assert.rejects(readdir(join(android.path, '.weapp-app-build-lock')), { code: 'ENOENT' })

    const blobs = join(built.packDirectory, 'blobs/sha256')
    await writeFile(join(blobs, (await readdir(blobs))[0]), 'tampered')
    const malformedOutput = join(directory, 'malformed')
    await assert.rejects(exportApp({ ...shared, platform: 'android', out: malformedOutput }), /blob integrity mismatch/)
    await assert.rejects(readdir(malformedOutput), { code: 'ENOENT' })
  } finally {
    await rm(directory, { recursive: true, force: true })
  }
})

test('exports the frozen release pair and rejects drift before native build', async () => {
  const directory = await mkdtemp(join(tmpdir(), 'container-app-release-'))
  try {
    const project = join(directory, 'game')
    const version = '2.0.0-rc.3'
    const out = join(directory, 'android')
    await createProject(project, 'Tap Counter', 'minigame')
    await prepareRelease(project, version, { evidence: [{ type: 'fixture', status: 'passed' }] })
    const committed = await commitRelease(project, version, { confirmed: true })
    const options = { platform: 'android' as const, name: 'Tap Counter', bundleId: 'dev.weapp.game', release: { project, version }, out }
    await writeFile(join(project, 'game.js'), '// A later source edit\n')
    const exported = await exportApp(options)
    const receipt = JSON.parse(await readFile(join(out, 'app-export.json'), 'utf8'))
    assert.deepEqual(exported.release, {
      version,
      packArtifactDigest: committed.packArtifactDigest,
      wechatDigest: committed.wechatDigest,
    })
    assert.deepEqual(receipt.release, exported.release)
    assert.equal(receipt.appVersion, version)
    assert.match(await readFile(exported.projectFile, 'utf8'), /versionName = "2\.0\.0-rc\.3"/)
    const ios = await exportApp({ ...options, platform: 'ios', out: join(directory, 'ios') })
    assert.equal(ios.appVersion, '2.0.0')
    assert.deepEqual(ios.release, exported.release)
    assert.match(await readFile(join(ios.projectFile, 'project.pbxproj'), 'utf8'), /MARKETING_VERSION = "2\.0\.0";/)

    const copiedDiagnostics = join(out, 'src/main/assets/portable-pack/diagnostics.json')
    await writeFile(copiedDiagnostics, '{}')
    const delivery = join(directory, 'delivery')
    await assert.rejects(buildNativeApp({ project: out, out: delivery }), { code: 'ERR_RELEASE_INTEGRITY' })
    await assert.rejects(readdir(delivery), { code: 'ENOENT' })

    await writeFile(join(committed.path, 'wechat/payload/game.js'), '// Changed frozen output\n')
    const secondOutput = join(directory, 'rejected-app')
    await assert.rejects(exportApp({ ...options, out: secondOutput }), { code: 'ERR_RELEASE_INTEGRITY' })
    await assert.rejects(readdir(secondOutput), { code: 'ENOENT' })
  } finally {
    await rm(directory, { recursive: true, force: true })
  }
})
