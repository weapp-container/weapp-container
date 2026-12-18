#!/usr/bin/env node
// @ts-nocheck
import process from 'node:process'
import { DEFAULT_CLI_JOB_TIMEOUT_MS, waitForCliJob } from './cli-job.ts'
import { buildNativeApp, callTool, createProject, exportApp, initProject, inspectProject, listReleases, prepareRelease, stageReleasePreview, commitRelease, rollbackRelease, publishRelease, runPreviewDaemon, serveMcp } from './index.ts'

function usage() {
  console.log(`Usage: weapp-container-agent <command> [options]

Commands:
  create --project <dir> --name <display-name> [--kind miniprogram|minigame]
  init --project <dir>
  inspect --project <dir>
  build --project <dir> [--platform weapp|alipay|swan|tt|jd|xhs] [--game-dir <dir>] [--out <pack-dir>] [--wv-bin <file>]
  app export --platform android|ios (--pack <dir>|--project <dir> --version <version>) --out <dir> --bundle-id <id> --name <name> [--sdk-version <version>|--ios-sdk <dir>]
  app build --project <exported-dir> --out <dir> [--android-keystore <file> --android-key-alias <alias>|--ios-export-options <plist> [--ios-team <id>] [--ios-archive-xcconfig <file>]]
  preview start|status|stop --project <dir> [--game-dir <dir>|--pack <dir>] [--host-fixtures <file>] [--simulator-bin <file>]
  test run --project <dir> --scenario <file> [--wait]
  release prepare|commit|list|rollback|publish --project <dir> [--version <version>] [--game-dir <dir>]
  release preview --project <dir> --version <version> --out <preview-dir>
  job status|events|cancel --project <dir> --job <id>
  mcp --project <dir>

All commands emit JSON when --json is supplied.`)
}

function value(args, name, fallback) {
  const index = args.indexOf(name)
  if (index < 0) return fallback
  const result = args[index + 1]
  if (!result || result.startsWith('--')) throw new Error(`${name} requires a value`)
  return result
}

function jsonOutput(valueToPrint, json) {
  process.stdout.write(`${json ? JSON.stringify(valueToPrint, null, 2) : JSON.stringify(valueToPrint, null, 2)}\n`)
}

const args = process.argv.slice(2)
const json = args.includes('--json')
const command = args[0]
const project = value(args, '--project', process.cwd())

try {
  if (command === '--preview-daemon') {
    const simulatorPrefix = value(args, '--simulator-prefix', '[]')
    await runPreviewDaemon({ projectRoot: project, token: value(args, '--token', undefined), surface: value(args, '--surface', 'web'), engine: value(args, '--engine', 'quickjs'), renderer: value(args, '--renderer', 'webview'), port: Number(value(args, '--port', '0')), packDirectory: value(args, '--pack', undefined), hostFixtures: value(args, '--host-fixtures', undefined), wvBin: value(args, '--wv-bin', undefined), logPath: value(args, '--log', undefined), errorPath: value(args, '--error', undefined), simulatorCommand: value(args, '--simulator-command', undefined), simulatorPrefix: JSON.parse(simulatorPrefix) })
    process.exitCode = 0
  } else if (!command || command === '--help' || command === '-h') {
    usage()
    process.exit(0)
  } else if (command === 'mcp') {
    await serveMcp(project)
  }
  if (command === '--preview-daemon' || !command || command === '--help' || command === '-h' || command === 'mcp') {
    // MCP and daemon lifetimes are owned by their streams and control server.
  } else {
    let result
    if (command === 'create') result = await createProject(project, value(args, '--name', undefined), value(args, '--kind', undefined))
    else if (command === 'init') result = await initProject(project)
    else if (command === 'inspect') result = await inspectProject(project)
    else if (command === 'build') result = await callTool('container_build', { projectPath: project, platform: value(args, '--platform', 'weapp'), gameDirectory: value(args, '--game-dir', undefined), wvBin: value(args, '--wv-bin', undefined), out: value(args, '--out', undefined) })
    else if (command === 'app' && args[1] === 'export') {
      const version = value(args, '--version', undefined)
      result = await exportApp({
        platform: value(args, '--platform', undefined),
        pack: value(args, '--pack', undefined),
        release: version ? { project, version } : undefined,
        out: value(args, '--out', undefined),
        bundleId: value(args, '--bundle-id', undefined),
        name: value(args, '--name', undefined),
        sdkVersion: value(args, '--sdk-version', undefined),
        iosSdk: value(args, '--ios-sdk', undefined),
      })
    }
    else if (command === 'app' && args[1] === 'build') result = await buildNativeApp({
      project, out: value(args, '--out', undefined),
      gradle: value(args, '--gradle', undefined), androidSdk: value(args, '--android-sdk', undefined),
      androidRepository: value(args, '--android-repository', undefined),
      androidKeystore: value(args, '--android-keystore', undefined), androidKeyAlias: value(args, '--android-key-alias', undefined),
      iosExportOptions: value(args, '--ios-export-options', undefined), iosTeam: value(args, '--ios-team', undefined),
      iosArchiveXcconfig: value(args, '--ios-archive-xcconfig', undefined),
    })
    else if (command === 'preview') {
    const action = args[1]
    if (action === 'start') result = await callTool('container_preview_start', { projectPath: project, packDirectory: value(args, '--pack', undefined), gameDirectory: value(args, '--game-dir', undefined), hostFixtures: value(args, '--host-fixtures', undefined), wvBin: value(args, '--wv-bin', undefined), surface: value(args, '--surface', 'web'), renderer: value(args, '--renderer', undefined), port: Number(value(args, '--port', '0')), timeoutMs: Number(value(args, '--timeout-ms', '120000')), simulatorCommand: value(args, '--simulator-bin', undefined), simulatorPrefix: JSON.parse(value(args, '--simulator-prefix', '[]')) })
    else if (action === 'status') result = await callTool('container_preview_status', { projectPath: project })
    else if (action === 'stop') result = await callTool('container_preview_stop', { projectPath: project })
    else throw new Error('preview requires start, status or stop')
    } else if (command === 'test') {
    if (args[1] !== 'run') throw new Error('test requires run')
    const scenario = JSON.parse(await (await import('node:fs/promises')).readFile(value(args, '--scenario', undefined), 'utf8'))
    result = await callTool('container_test_start', { projectPath: project, scenario })
    if (args.includes('--wait')) result = await waitForCliJob(result, (tool, args) => callTool(tool, { projectPath: project, ...args }), Number(value(args, '--timeout-ms', String(DEFAULT_CLI_JOB_TIMEOUT_MS))))
    } else if (command === 'release') {
    const action = args[1]
    const version = value(args, '--version', undefined)
    if (action === 'prepare') result = await prepareRelease(project, version, { gameDirectory: value(args, '--game-dir', undefined), wvBin: value(args, '--wv-bin', undefined) })
    else if (action === 'preview') result = await stageReleasePreview(project, version, { out: value(args, '--out', undefined) })
    else if (action === 'commit') result = await commitRelease(project, version, { confirmed: args.includes('--confirm') })
    else if (action === 'list') result = await listReleases(project)
    else if (action === 'rollback') result = await rollbackRelease(project, version, { confirmed: args.includes('--confirm') })
    else if (action === 'publish') result = await publishRelease(project, version, { confirmed: args.includes('--confirm'), platform: value(args, '--platform', 'weapp'), description: value(args, '--desc', undefined), privateKeyPath: value(args, '--private-key', undefined), wvBin: value(args, '--wv-bin', undefined), timeoutMs: Number(value(args, '--timeout-ms', '120000')) })
    else throw new Error('release requires prepare, preview, commit, list, rollback or publish')
    } else if (command === 'job') {
    const job = value(args, '--job', undefined)
    const action = args[1]
    const tool = action === 'status' ? 'container_job_status' : action === 'events' ? 'container_job_events' : action === 'cancel' ? 'container_job_cancel' : undefined
    if (!tool) throw new Error('job requires status, events or cancel')
    result = await callTool(tool, { projectPath: project, jobId: job })
    } else throw new Error(`Unknown command: ${command}`)
    jsonOutput(result, json)
  }
} catch (error) {
  process.stderr.write(`${JSON.stringify({ error: error.message, code: error.code ?? 'ERR_AGENT' })}\n`)
  process.exitCode = error.code === 'ERR_CANCELLED' ? 130 : 1
}
