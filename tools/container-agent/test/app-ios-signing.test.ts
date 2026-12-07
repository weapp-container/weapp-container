import assert from 'node:assert/strict'
import { cp, mkdir, mkdtemp, realpath, rm, stat, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { test, vi } from 'vitest'
import * as commands from '../src/command.ts'
import { buildNativeApp, buildProject, createProject, exportApp } from '../src/index.ts'

test.skipIf(process.platform !== 'darwin')('validates iOS signing options and passes archive settings to Xcode', async () => {
  const directory = await mkdtemp(join(tmpdir(), 'container-ios-signing-'))
  const realCommand = commands.runCommand
  const archives: string[][] = []
  const run = vi.spyOn(commands, 'runCommand').mockImplementation(async (command, args, options) => {
    if (command !== 'xcodebuild') return realCommand(command, args, options)
    archives.push(args)
    return commands.commandResult(command, args, { code: 1, signal: null, stderr: '** ARCHIVE FAILED **', stdout: 'fixture stops before signing' })
  })
  try {
    const source = join(directory, 'game')
    await createProject(source, 'Tap Counter', 'minigame')
    const built = await buildProject(source)
    const project = join(directory, 'ios')
    const iosSdk = join(directory, 'WeappContainer')
    await mkdir(iosSdk)
    await writeFile(join(iosSdk, 'Package.swift'), '// Fixture SDK. The archive command is mocked.\n')
    await exportApp({ platform: 'ios', pack: built.packDirectory, out: project, bundleId: 'dev.weapp.game', name: 'Tap Counter', iosSdk })
    const out = join(directory, 'delivery')
    const iosExportOptions = join(directory, 'Export Options.plist')
    const iosArchiveXcconfig = join(directory, 'Archive Signing.xcconfig')
    await writeFile(iosExportOptions, 'invalid plist')
    await assert.rejects(buildNativeApp({ project, out, iosExportOptions }), { code: 'ERR_APP_SIGNING', message: /readable ExportOptions/ })

    await writeFile(iosExportOptions, `<plist version="1.0"><dict>
      <key>teamID</key><string>ABCDE12345</string>
      <key>method</key><string>debugging</string>
    </dict></plist>`)
    await assert.rejects(buildNativeApp({ project, out, iosExportOptions, iosArchiveXcconfig }), { code: 'ERR_APP_SIGNING', message: /existing Xcode configuration/ })
    assert.deepEqual(archives, [])

    await writeFile(iosArchiveXcconfig, 'CODE_SIGN_STYLE = Manual\n')
    const inputs = { project, out, iosExportOptions, iosArchiveXcconfig }
    await assert.rejects(buildNativeApp(inputs), { code: 'ERR_APP_BUILD', message: /fixture stops before signing/ })
    assert.deepEqual(archives[0].slice(-4), ['archive', '-xcconfig', iosArchiveXcconfig, 'DEVELOPMENT_TEAM=ABCDE12345'])
    await assert.rejects(buildNativeApp({ ...inputs, iosTeam: 'FGHIJ67890' }), { code: 'ERR_APP_BUILD' })
    assert.equal(archives[1].at(-1), 'DEVELOPMENT_TEAM=FGHIJ67890')
    await assert.rejects(stat(out), { code: 'ENOENT' })
    await assert.rejects(stat(join(project, '.weapp-app-build-lock')), { code: 'ENOENT' })
  } finally {
    run.mockRestore()
    await rm(directory, { recursive: true, force: true })
  }
})

test.skipIf(process.platform !== 'darwin')('verifies provisioning and Apple signing before publishing a test IPA', async () => {
  const directory = await mkdtemp(join(tmpdir(), 'container-ios-device-ipa-'))
  const realCommand = commands.runCommand
  const bundleId = 'dev.weapp.game'
  const applicationId = `ABCDE12345.${bundleId}`
  const plist = (body: string) => `<plist version="1.0"><dict>${body}</dict></plist>`
  const future = new Date(Date.now() + 24 * 60 * 60_000).toISOString().replace(/\.\d+Z$/, 'Z')
  const issued = {
    expiration: future,
    devices: '<key>ProvisionedDevices</key><array><string>test-device</string></array>',
    applicationId: 'ABCDE12345.dev.weapp.*',
    appleSigned: true,
    authorizedCertificate: 'fixture signer',
  }
  let profile = issued
  const fixture = join(directory, 'fixture', 'Payload', 'Host.app')
  const run = vi.spyOn(commands, 'runCommand').mockImplementation(async (command, args, options) => {
    if (!['xcodebuild', 'ditto', 'security', 'codesign'].includes(command)) return realCommand(command, args, options)
    let code = 0
    if (command === 'xcodebuild' && args.includes('-exportArchive')) {
      const destination = args[args.indexOf('-exportPath') + 1]
      await mkdir(destination)
      await writeFile(join(destination, 'Host.ipa'), 'fixture IPA')
    } else if (command === 'ditto') {
      await cp(join(directory, 'fixture'), args.at(-1)!, { recursive: true })
    } else if (command === 'security') {
      await writeFile(args[args.indexOf('-o') + 1], plist(`
        <key>ExpirationDate</key><date>${profile.expiration}</date>
        ${profile.devices}
        <key>Entitlements</key><dict><key>application-identifier</key><string>${profile.applicationId}</string></dict>
        <key>DeveloperCertificates</key><array><data>${Buffer.from(profile.authorizedCertificate).toString('base64')}</data></array>
      `))
    } else if (command === 'codesign') {
      const extraction = args.find(arg => arg.startsWith('--extract-certificates='))
      if (extraction) {
        await writeFile(`${extraction.slice('--extract-certificates='.length)}0`, 'fixture signer')
      }
      const requirement = args.find(arg => arg.startsWith('-R='))
      if (requirement) {
        assert.ok(requirement.includes('anchor apple generic'))
        assert.ok(requirement.includes(`entitlement["application-identifier"] = "${applicationId}"`))
        if (!profile.appleSigned) code = 1
      }
    }
    return commands.commandResult(command, args, { code, signal: null, stderr: '', stdout: '' })
  })
  try {
    const source = join(directory, 'game')
    await createProject(source, 'Tap Counter', 'minigame')
    const built = await buildProject(source)
    const project = join(directory, 'ios')
    const iosSdk = join(directory, 'WeappContainer')
    await mkdir(iosSdk)
    await writeFile(join(iosSdk, 'Package.swift'), '// Fixture SDK\n')
    await exportApp({ platform: 'ios', pack: built.packDirectory, out: project, bundleId, name: 'Tap Counter', iosSdk })
    await mkdir(fixture, { recursive: true })
    await cp(built.packDirectory, join(fixture, 'portable-pack'), { recursive: true })
    await writeFile(join(fixture, 'Info.plist'), plist(`<key>CFBundleIdentifier</key><string>${bundleId}</string>`))
    await writeFile(join(fixture, 'embedded.mobileprovision'), 'fixture CMS envelope')
    const iosExportOptions = join(directory, 'ExportOptions.plist')
    await writeFile(iosExportOptions, plist('<key>method</key><string>debugging</string>'))
    const out = join(directory, 'delivery')
    const inputs = { project, out, iosExportOptions }

    for (const [changes, message] of [
      [{ expiration: '2020-01-01T00:00:00Z' }, /expired/],
      [{ devices: '' }, /device installation/],
      [{ applicationId: 'ABCDE12345.dev.other' }, /does not cover/],
      [{ appleSigned: false }, /Apple signature and application identifier/],
      [{ authorizedCertificate: 'other signer' }, /does not authorize/],
    ] as const) {
      profile = { ...issued, ...changes }
      await assert.rejects(buildNativeApp(inputs), { code: 'ERR_APP_SIGNING', message })
      await assert.rejects(stat(out), { code: 'ENOENT' })
    }
    profile = issued
    const delivery = await buildNativeApp(inputs)
    assert.equal(delivery.signing, 'verified')
    assert.equal(delivery.path, await realpath(join(out, 'app.ipa')))
    assert.ok((await stat(delivery.path)).isFile())
  } finally {
    run.mockRestore()
    await rm(directory, { recursive: true, force: true })
  }
})
