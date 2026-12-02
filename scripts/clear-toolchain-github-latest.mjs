#!/usr/bin/env node
import { execFileSync } from 'node:child_process'
import { resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { RELEASE_REPOSITORY, clearNonProductLatest } from './lib/github-release-channel.mjs'

function invoke(command, args) {
  return execFileSync(command, args, { encoding: 'utf8', maxBuffer: 16 * 1024 * 1024, stdio: ['ignore', 'pipe', 'pipe'] })
}

function listedReleases(repository) {
  const pages = JSON.parse(invoke('gh', ['api', '--paginate', '--slurp', `repos/${repository}/releases?per_page=100`]))
  if (!Array.isArray(pages) || !pages.every(Array.isArray)) throw new Error('Cannot list releases')
  return pages.flat()
}

function main() {
  const repository = process.env.GH_REPO || RELEASE_REPOSITORY
  if (repository !== RELEASE_REPOSITORY) throw new Error('Refusing to edit releases outside the core repository')
  const result = clearNonProductLatest({
    repository,
    invoke,
    releases: listedReleases(repository),
    readLatest: () => JSON.parse(invoke('gh', ['api', `repos/${repository}/releases/latest`])),
  })
  process.stdout.write(`${JSON.stringify(result)}\n`)
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try {
    main()
  } catch (error) {
    process.stderr.write(`clear-toolchain-github-latest: ${error.message}\n`)
    process.exitCode = 1
  }
}
