#!/usr/bin/env node
import { spawnSync } from 'node:child_process'
import { existsSync, readFileSync, readdirSync } from 'node:fs'
import { homedir } from 'node:os'
import { dirname, join, relative, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..')
const CONFIG_PATH = resolve(ROOT, 'dependency-audit.config.json')

export function sparseIndexPrefix(name) {
  const crate = String(name).toLowerCase()
  if (crate.length === 1) return `1/${crate}`
  if (crate.length === 2) return `2/${crate}`
  if (crate.length === 3) return `3/${crate[0]}/${crate}`
  return `${crate.slice(0, 2)}/${crate.slice(2, 4)}/${crate}`
}

export function parseSemver(value) {
  const match = String(value || '').trim().match(/^v?(\d+)\.(\d+)\.(\d+)(?:-([0-9A-Za-z.-]+))?(?:\+[0-9A-Za-z.-]+)?$/)
  if (!match) return null
  return { major: Number(match[1]), minor: Number(match[2]), patch: Number(match[3]), pre: match[4] ? match[4].split('.') : [] }
}

function compareIdentifiers(left, right) {
  const leftNumber = /^\d+$/.test(left)
  const rightNumber = /^\d+$/.test(right)
  if (leftNumber && rightNumber) return Number(left) - Number(right)
  if (leftNumber) return -1
  if (rightNumber) return 1
  return left < right ? -1 : left > right ? 1 : 0
}

export function compareSemver(left, right) {
  const a = parseSemver(left)
  const b = parseSemver(right)
  if (!a || !b) return null
  for (const key of ['major', 'minor', 'patch']) if (a[key] !== b[key]) return a[key] > b[key] ? 1 : -1
  if (!a.pre.length && !b.pre.length) return 0
  if (!a.pre.length) return 1
  if (!b.pre.length) return -1
  const length = Math.max(a.pre.length, b.pre.length)
  for (let index = 0; index < length; index += 1) {
    if (a.pre[index] === undefined) return -1
    if (b.pre[index] === undefined) return 1
    const compared = compareIdentifiers(a.pre[index], b.pre[index])
    if (compared) return compared
  }
  return 0
}

function isNewer(candidate, current) {
  return compareSemver(candidate, current) === 1
}

function versionParts(text) {
  const match = String(text).trim().match(/^(>=|<=|[\^~=><])?\s*v?(\d+)(?:\.(\d+))?(?:\.(\d+))?(?:-([0-9A-Za-z.-]+))?$/)
  if (!match) return null
  return { op: match[1] || '^', major: match[2], minor: match[3], patch: match[4], pre: match[5] ? match[5].split('.') : [] }
}

function numeric(part, fallback = 0) {
  return part === undefined || part === '*' ? fallback : Number(part)
}

function lowerBound(parts) {
  return { major: numeric(parts.major), minor: numeric(parts.minor), patch: numeric(parts.patch), pre: parts.pre }
}

function caretCeiling(parts) {
  const major = numeric(parts.major)
  const minor = numeric(parts.minor)
  const patch = numeric(parts.patch)
  if (parts.major !== '*' && major > 0) return { major: major + 1, minor: 0, patch: 0, pre: [] }
  if (parts.minor !== undefined && parts.minor !== '*' && minor > 0) return { major: 0, minor: minor + 1, patch: 0, pre: [] }
  if (parts.patch !== undefined && parts.patch !== '*') return { major: 0, minor: 0, patch: patch + 1, pre: [] }
  if (parts.minor === undefined) return { major: major + 1, minor: 0, patch: 0, pre: [] }
  return { major: 0, minor: minor + 1, patch: 0, pre: [] }
}

function tildeCeiling(parts) {
  const major = numeric(parts.major)
  const minor = numeric(parts.minor)
  if (parts.minor === undefined) return { major: major + 1, minor: 0, patch: 0, pre: [] }
  return { major, minor: minor + 1, patch: 0, pre: [] }
}

function compareCore(version, bound) {
  return compareSemver(`${version.major}.${version.minor}.${version.patch}${version.pre.length ? `-${version.pre.join('.')}` : ''}`, `${bound.major}.${bound.minor}.${bound.patch}${bound.pre?.length ? `-${bound.pre.join('.')}` : ''}`)
}

function allowsPrerelease(version, parts) {
  if (!version.pre.length) return true
  if (!parts.pre.length) return false
  return version.major === numeric(parts.major) && version.minor === numeric(parts.minor) && version.patch === numeric(parts.patch)
}

function satisfiesWildcard(version, text) {
  const match = String(text).trim().match(/^(\d+)(?:\.(\d+))?\.\*$/)
  if (!match || version.pre.length) return match ? false : null
  if (version.major !== Number(match[1])) return false
  return match[2] === undefined || version.minor === Number(match[2])
}

function satisfiesComparator(version, text) {
  const wildcard = satisfiesWildcard(version, text)
  if (wildcard !== null) return wildcard
  const parts = versionParts(text)
  if (!parts || !allowsPrerelease(version, parts)) return false
  const floor = lowerBound(parts)
  const ordering = compareCore(version, floor)
  if (parts.op === '=') return ordering === 0
  if (parts.op === '>') return ordering > 0
  if (parts.op === '>=') return ordering >= 0
  if (parts.op === '<') return ordering < 0
  if (parts.op === '<=') return ordering <= 0
  if (parts.op === '^') return ordering >= 0 && compareCore(version, caretCeiling(parts)) < 0
  if (parts.op === '~') return ordering >= 0 && compareCore(version, tildeCeiling(parts)) < 0
  return false
}

export function satisfiesCargoReq(version, requirement) {
  const parsed = parseSemver(version)
  if (!parsed || !requirement || requirement === '*') return Boolean(parsed)
  return String(requirement).split(',').map(part => part.trim()).filter(Boolean).every(part => satisfiesComparator(parsed, part))
}

export function parseIndexDocuments(body) {
  const versions = []
  for (const line of String(body || '').split(/\r?\n/)) {
    const text = line.trim()
    if (!text.startsWith('{')) continue
    try {
      const document = JSON.parse(text)
      if (typeof document.vers === 'string') versions.push({ vers: document.vers, yanked: Boolean(document.yanked) })
    } catch {}
  }
  return versions
}

export function parseCargoIndexCache(bytes) {
  const text = Buffer.isBuffer(bytes) ? bytes.toString('utf8') : String(bytes || '')
  return parseIndexDocuments(text.replaceAll('\0', '\n'))
}

export function selectLatest(versions, { allowPrerelease = false } = {}) {
  const published = (versions || []).filter(item => item?.vers && !item.yanked && parseSemver(item.vers))
  const stable = published.filter(item => !parseSemver(item.vers).pre.length)
  const pool = stable.length || !allowPrerelease ? stable : published
  return pool.reduce((best, item) => best && !isNewer(item.vers, best) ? best : item.vers, null)
}

export function highestMatching(versions, requirement) {
  return (versions || []).filter(item => !item.yanked && satisfiesCargoReq(item.vers, requirement)).reduce((best, item) => best && !isNewer(item.vers, best) ? best : item.vers, null)
}

export function parseCargoUpdateDryRun(output) {
  const updates = []
  const available = []
  for (const line of String(output || '').split(/\r?\n/)) {
    const updating = line.match(/Updating\s+(\S+)\s+v(\S+)\s+->\s+v(\S+)/)
    if (updating) updates.push({ name: updating[1], from: updating[2], to: updating[3] })
    const unchanged = line.match(/Unchanged\s+(\S+)\s+v(\S+)\s+\(available:\s+v(\S+)\)/)
    if (unchanged) available.push({ name: unchanged[1], current: unchanged[2], latest: unchanged[3] })
  }
  return { updates, available }
}

export function collectOutdated({ directs = [], lockUpdates = [], held = [], versionsByName = new Map(), directOnly = false } = {}) {
  const rows = []
  const seen = new Set()
  for (const dep of directs) {
    const versions = versionsByName.get(dep.name) || []
    const latest = selectLatest(versions)
    let compatible = highestMatching(versions, dep.requirement) || dep.current
    const locked = lockUpdates.find(update => update.name === dep.name && update.from === dep.current)
    if (locked && isNewer(locked.to, compatible)) compatible = locked.to
    seen.add(`${dep.name}@${dep.current}`)
    if (isNewer(latest, dep.current) || isNewer(compatible, dep.current)) {
      rows.push({ name: dep.name, current: dep.current, compatible, latest: latest || dep.current, requirement: dep.requirement, direct: true })
    }
  }
  if (!directOnly) {
    for (const update of lockUpdates) {
      if (seen.has(`${update.name}@${update.from}`)) continue
      const latest = selectLatest(versionsByName.get(update.name) || []) || update.to
      rows.push({ name: update.name, current: update.from, compatible: update.to, latest, requirement: null, direct: false, held: false })
    }
  }
  if (!directOnly) {
    for (const item of held) {
      if (seen.has(`${item.name}@${item.current}`) || !isNewer(item.latest, item.current)) continue
      seen.add(`${item.name}@${item.current}`)
      rows.push({ name: item.name, current: item.current, compatible: item.current, latest: item.latest, requirement: null, direct: false, held: true })
    }
  }
  return rows.sort((left, right) => left.name.localeCompare(right.name) || compareSemver(left.current, right.current) || 0)
}

export function formatOutdated(path, rows) {
  if (!rows.length) return `${path}: no Rust updates`
  const header = ['Package', 'Current', 'Compatible', 'Latest', 'Requirement']
  const records = rows.map(row => [row.name, row.current, row.compatible, row.latest, row.direct ? row.requirement : row.held ? 'held' : 'lock'])
  const widths = header.map((label, index) => Math.max(label.length, ...records.map(record => record[index].length)))
  const line = values => values.map((value, index) => value.padEnd(widths[index])).join('  ').trimEnd()
  return [`${path}:`, line(header), ...records.map(line)].join('\n')
}

function cargoHome() {
  return process.env.CARGO_HOME || join(homedir(), '.cargo')
}

function indexCacheRoot() {
  const index = join(cargoHome(), 'registry', 'index')
  if (!existsSync(index)) return null
  const entry = readdirSync(index).find(name => name.startsWith('index.crates.io-'))
  return entry ? join(index, entry, '.cache') : null
}

export function readCachedIndex(name, cacheRoot = indexCacheRoot()) {
  if (!cacheRoot) return []
  const path = join(cacheRoot, sparseIndexPrefix(name))
  if (!existsSync(path)) return []
  return parseCargoIndexCache(readFileSync(path))
}

async function fetchIndex(name) {
  const response = await fetch(`https://index.crates.io/${sparseIndexPrefix(name)}`, {
    headers: { 'user-agent': 'weapp-container rust:outdated', accept: 'text/plain' },
  })
  if (!response.ok) throw new Error(`${name}: crates.io index returned ${response.status}`)
  return parseIndexDocuments(await response.text())
}

async function versionsFor(names, { refresh = new Set() } = {}) {
  const versions = new Map()
  const missing = []
  for (const name of names) {
    const cached = refresh.has(name) ? [] : readCachedIndex(name)
    if (cached.length) versions.set(name, cached)
    else missing.push(name)
  }
  const queue = [...missing]
  async function worker() {
    while (queue.length) {
      const name = queue.shift()
      try { versions.set(name, await fetchIndex(name)) } catch { versions.set(name, []) }
    }
  }
  await Promise.all(Array.from({ length: Math.min(8, queue.length) }, worker))
  return versions
}

function runCommand(command, args, cwd) {
  const result = spawnSync(command, args, { cwd, encoding: 'utf8', maxBuffer: 64 * 1024 * 1024 })
  return { status: result.status ?? 1, stdout: result.stdout || '', stderr: result.stderr || '', error: result.error?.message || null }
}

function cargoProjects(manifests) {
  if (manifests.length) return manifests.map(path => resolve(ROOT, path))
  const config = JSON.parse(readFileSync(CONFIG_PATH, 'utf8'))
  return (config.scopes || []).filter(scope => scope.kind === 'cargo' && !scope.blocked).map(scope => resolve(ROOT, scope.path, 'Cargo.toml')).filter(path => existsSync(path))
}

function directDependencies(metadata) {
  const packages = new Map(metadata.packages.map(pkg => [pkg.id, pkg]))
  const nodes = new Map(metadata.resolve.nodes.map(node => [node.id, node]))
  const members = new Set(metadata.workspace_members)
  const found = new Map()
  for (const id of members) {
    const member = packages.get(id)
    const node = nodes.get(id)
    if (!member || !node) continue
    for (const dependency of member.dependencies || []) {
      if (!String(dependency.source || '').startsWith('registry+')) continue
      const lookup = dependency.rename || dependency.name
      const resolved = (node.deps || []).filter(item => item.name === lookup).map(item => packages.get(item.pkg)?.version).filter(Boolean)
      const current = resolved[0]
      if (!current) continue
      const key = `${dependency.name}@${current}`
      const existing = found.get(key)
      if (existing) {
        if (!existing.requirement.split(', ').includes(dependency.req)) existing.requirement = `${existing.requirement}, ${dependency.req}`
      } else found.set(key, { name: dependency.name, current, requirement: dependency.req })
    }
  }
  return [...found.values()]
}

export async function scanManifest(manifest, { directOnly = false, offline = false, commandRunner = runCommand } = {}) {
  const metadataRun = commandRunner('cargo', ['metadata', '--format-version', '1', '--locked', '--manifest-path', manifest], dirname(manifest))
  if (metadataRun.status !== 0) throw new Error(metadataRun.stderr || metadataRun.error || `cargo metadata failed for ${manifest}`)
  const start = metadataRun.stdout.indexOf('{')
  const metadata = JSON.parse(metadataRun.stdout.slice(start))
  const dryRun = commandRunner('cargo', ['update', '--dry-run', '--verbose', '--manifest-path', manifest], dirname(manifest))
  if (dryRun.error) throw new Error(dryRun.error)
  const parsed = parseCargoUpdateDryRun(`${dryRun.stdout}\n${dryRun.stderr}`)
  const directs = directDependencies(metadata)
  const names = new Set([...directs.map(dep => dep.name), ...parsed.updates.map(update => update.name)])
  const versionsByName = await versionsFor(names, { refresh: offline ? new Set() : new Set(directs.map(dep => dep.name)) })
  return collectOutdated({ directs, lockUpdates: parsed.updates, held: parsed.available, versionsByName, directOnly })
}

function parseArgs(argv) {
  const options = { manifests: [], directOnly: false, json: false, offline: false }
  for (let index = 0; index < argv.length; index += 1) {
    const arg = argv[index]
    if (arg === '--direct') options.directOnly = true
    else if (arg === '--offline') options.offline = true
    else if (arg === '--json') options.json = true
    else if (arg === '--manifest') options.manifests.push(argv[++index])
    else if (arg === '--help' || arg === '-h') options.help = true
    else throw new Error(`Unknown option: ${arg}`)
  }
  return options
}

function printHelp() {
  console.log(`Usage: pnpm rust:outdated [--direct] [--json] [--manifest Cargo.toml]

Lists Rust crates with a newer release. Compatible is the newest version \`cargo update\` can lock under the current requirement. Latest is the newest crates.io release, including breaking versions. A lock row can be applied with cargo update. A held row stays put because another crate pins it. The command only prints; it does not edit Cargo.toml or Cargo.lock.

--direct   hide transitive lockfile updates
--offline  use the local Cargo index cache instead of refreshing direct crates
--json     print the rows as JSON
--manifest scan one Cargo.toml instead of every configured Cargo project`)
}

export async function main(argv = process.argv.slice(2)) {
  const options = parseArgs(argv)
  if (options.help) { printHelp(); return 0 }
  const manifests = cargoProjects(options.manifests)
  const report = []
  for (const manifest of manifests) {
    const path = relative(ROOT, dirname(manifest)) || '.'
    const rows = await scanManifest(manifest, options)
    report.push({ path, rows })
  }
  if (options.json) console.log(JSON.stringify(report, null, 2))
  else {
    console.log('Rust updates. Compatible follows the current requirement; Latest includes breaking releases. lock can be applied with cargo update; held is pinned by another crate. Nothing is edited.')
    for (const scope of report) console.log(`\n${formatOutdated(scope.path, scope.rows)}`)
  }
  return 0
}

if (process.argv[1] && resolve(process.argv[1]) === resolve(fileURLToPath(import.meta.url))) {
  main().then(code => { process.exitCode = code }).catch(error => { console.error(error.stack || error.message); process.exitCode = 1 })
}
