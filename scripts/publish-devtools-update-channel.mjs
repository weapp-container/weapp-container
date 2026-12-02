#!/usr/bin/env node
import { execFileSync } from 'node:child_process'
import { resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { RELEASE_REPOSITORY, publishStableUpdateChannel } from './lib/github-release-channel.mjs'

const option = name => {
  const index = process.argv.indexOf(name)
  return index < 0 ? undefined : process.argv[index + 1]
}

function invoke(command, args) {
  return execFileSync(command, args, { encoding: 'utf8', maxBuffer: 16 * 1024 * 1024, stdio: ['ignore', 'pipe', 'pipe'] })
}

async function main() {
  const repository = process.env.GH_REPO || RELEASE_REPOSITORY
  const manifest = await publishStableUpdateChannel({
    assetsDirectory: resolve(option('--assets') || ''),
    version: option('--version'),
    tag: option('--tag'),
    targetCommit: option('--target'),
    publicKey: process.env.WEAPP_DEVTOOLS_UPDATE_PUBLIC_KEY,
    repository,
    invoke,
  })
  process.stdout.write(`${JSON.stringify(manifest)}\n`)
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  main().catch(error => {
    process.stderr.write(`publish-devtools-update-channel: ${error.message}\n`)
    process.exitCode = 1
  })
}
