import assert from 'node:assert/strict'
import { mkdir, mkdtemp, rm, stat, writeFile } from 'node:fs/promises'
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
