import assert from 'node:assert/strict'
import { createHash } from 'node:crypto'
import { appendFileSync, mkdirSync, mkdtempSync, readFileSync, rmSync } from 'node:fs'
import { homedir, tmpdir } from 'node:os'
import { join } from 'node:path'
import { setTimeout as sleep } from 'node:timers/promises'
import { fileURLToPath } from 'node:url'
import { RELEASE_REPOSITORY, checksReady } from './lib/runtime-release.ts'
import { archivePath, run, verifyConsumers } from './lib/rust-crate-consumers.ts'
import {
  RUST_CRATES, assertArchiveMatch, bootstrapRateDelay, publicationMode, publicationStatus,
  releaseVersion, sparseIndex, waitForVersion,
} from './lib/rust-crates.ts'

const root = fileURLToPath(new URL('../', import.meta.url))
const [command, option, ...extra] = process.argv.slice(2)
assert(extra.length === 0 && (
  (command === 'verify' && (option === undefined || option === '--allow-dirty')) ||
  (command === 'publish' && (option === 'bootstrap' || option === 'oidc')) ||
  ((command === 'release-check' || command === 'registry-smoke') && option === undefined)
), 'Usage: rust-crates.ts verify [--allow-dirty] | release-check | publish bootstrap|oidc | registry-smoke')

const cleanEnv = { ...process.env }
delete cleanEnv.CARGO_REGISTRY_TOKEN
const atRoot = (program: string, args: string[]) => run(program, args, { cwd: root, env: cleanEnv, capture: true })
const metadata = JSON.parse(atRoot('cargo', ['metadata', '--locked', '--no-deps', '--format-version', '1']))
const version = releaseVersion(metadata)

function releaseContext() {
  assert.equal(process.env.GITHUB_REPOSITORY, RELEASE_REPOSITORY)
  const ref = process.env.GITHUB_REF ?? ''
  const mode = publicationMode(version, ref, process.env.GITHUB_EVENT_NAME ?? '')
  const commit = atRoot('git', ['rev-parse', 'HEAD']).trim()
  assert.equal(atRoot('git', ['rev-parse', `${ref}^{commit}`]).trim(), commit, 'The checkout must match the release tag')
  assert.match(process.env.GITHUB_SHA ?? '', /^[0-9a-f]{40}$/)
  assert.equal(atRoot('git', ['rev-parse', `${process.env.GITHUB_SHA}^{commit}`]).trim(), commit)
  atRoot('git', ['merge-base', '--is-ancestor', commit, 'origin/main'])
  assert.equal(atRoot('git', ['status', '--porcelain', '--ignore-submodules=none']).trim(), '', 'Release checkout must be clean')
  return { mode, commit }
}

function writeSummary(message: string) {
  console.log(message)
  if (process.env.GITHUB_STEP_SUMMARY) appendFileSync(process.env.GITHUB_STEP_SUMMARY, `${message}\n`)
}

async function publish(target: string, mode: 'bootstrap' | 'oidc') {
  const token = process.env.CARGO_REGISTRY_TOKEN
  assert(token, 'This publication job requires a crates.io token')
  assert.equal(releaseContext().mode, mode, 'This workflow event cannot use the requested publishing mode')

  // Inspect the entire registry set before changing any version.
  const statuses = await publicationStatus(RUST_CRATES, version, mode, sparseIndex)
  const common = ['--locked', '--no-verify', '--registry', 'crates-io', '--target-dir', target]
  const packageHash = (name: string) => {
    atRoot('cargo', ['package', ...common, '-p', name])
    return createHash('sha256').update(readFileSync(archivePath(target, name, version))).digest('hex')
  }
  for (const { name, existing } of statuses) {
    if (!existing) continue
    assertArchiveMatch(name, existing.cksum, packageHash(name))
    writeSummary(`- Verified existing ${name}@${version} (${existing.cksum})`)
  }

  const deadline = Date.now() + 100 * 60 * 1000
  for (const { name, existing } of statuses) {
    if (existing) continue
    const expected = packageHash(name)
    const args = ['publish', ...common, '-p', name]
    for (;;) {
      try {
        run('cargo', args, { cwd: root, env: { ...cleanEnv, CARGO_REGISTRY_TOKEN: token }, capture: true })
        break
      } catch (error) {
        const delay = mode === 'bootstrap' ? bootstrapRateDelay(String(error)) : undefined
        if (!delay || Date.now() + delay >= deadline) throw error
        console.log(`crates.io limited creation of ${name}. Retrying in ${delay / 1000}s.`)
        await sleep(delay)
      }
    }
    const entry = await waitForVersion(name, version, sparseIndex)
    assertArchiveMatch(name, entry.cksum, expected)
    writeSummary(`- Published ${name}@${version} (${entry.cksum})`)
  }
}

if (command === 'release-check') {
  const { mode, commit } = releaseContext()
  const route = `repos/${RELEASE_REPOSITORY}/actions/runs?head_sha=${commit}&branch=main&per_page=100`
  const pages: { workflow_runs: Record<string, unknown>[] }[] =
    JSON.parse(atRoot('gh', ['api', '--paginate', '--slurp', route]))
  assert(checksReady(pages.flatMap(page => page.workflow_runs), commit),
    'Checks and Publication security must succeed on this exact main commit. Rerun after both complete.')
  assert(process.env.GITHUB_OUTPUT, 'Expected a GitHub Actions preflight step')
  appendFileSync(process.env.GITHUB_OUTPUT, `mode=${mode}\n`)
} else {
  const scratch = process.env.RUST_CRATES_TMP ?? process.env.RUNNER_TEMP ??
    join(homedir() || tmpdir(), '.codex/private-validation/weapp-container')
  mkdirSync(scratch, { recursive: true })
  const directory = mkdtempSync(join(scratch, 'crates-'))
  const target = join(directory, 'target')
  try {
    if (command === 'verify') {
      const args = ['--locked', '--registry', 'crates-io', '--target-dir', target,
        ...RUST_CRATES.flatMap(name => ['-p', name])]
      if (option === '--allow-dirty') args.push(option)
      console.log(`Running Cargo publish dry run for ${version}.`)
      atRoot('cargo', ['publish', '--dry-run', ...args])
      atRoot('cargo', ['package', '--no-verify', ...args])
      verifyConsumers(directory, target, version, true)
      writeSummary(`Verified ${RUST_CRATES.length} Cargo archives and detached SDK and C ABI consumers for ${version}.`)
    } else if (command === 'registry-smoke') {
      assert.notEqual(releaseContext().mode, 'verify')
      const statuses = await publicationStatus(RUST_CRATES, version, 'oidc', sparseIndex)
      for (const { name, existing } of statuses) assert(existing, `${name}@${version} is missing from the registry`)
      verifyConsumers(directory, target, version, false)
      writeSummary(`Verified a fresh crates.io SDK and C ABI consumer for ${version}.`)
    } else {
      assert(option === 'bootstrap' || option === 'oidc')
      await publish(target, option)
    }
  } finally {
    rmSync(directory, { recursive: true, force: true })
  }
}
