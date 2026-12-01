#!/usr/bin/env node
import { execFileSync } from 'node:child_process'
import { existsSync, lstatSync, readdirSync, readFileSync } from 'node:fs'
import { basename, dirname, relative, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..')
const PACKAGE_ROOTS = ['packages/', 'tools/', 'sdk/']
const NOTICE_NAME = /^(?:licen[cs]e|copying|notice|copyright)(?:[._-][A-Z0-9._+-]+)?$/i

function packagePaths(root) {
  const listing = execFileSync('git', ['ls-files', '-z', '--cached', '--others', '--exclude-standard'], {
    cwd: root,
    encoding: 'utf8',
    maxBuffer: 32 * 1024 * 1024,
  })
  const paths = listing.split('\0').filter(path => path === 'package.json' || PACKAGE_ROOTS.some(prefix => path.startsWith(prefix)) && basename(path) === 'package.json')
  for (const path of ['sdk/contract/package.json', 'sdk/react-native/package.json']) {
    if (existsSync(resolve(root, path))) paths.push(path)
  }
  return [...new Set(paths)]
}

function packageFindings(root, paths = packagePaths(root)) {
  const findings = []
  for (const path of paths) {
    const file = resolve(root, path)
    let manifest
    try {
      manifest = JSON.parse(readFileSync(file, 'utf8'))
    } catch (error) {
      findings.push({ path, code: 'invalid-package-json', detail: error.message })
      continue
    }
    if (typeof manifest.license !== 'string' || !manifest.license.trim()) {
      findings.push({ path, code: 'missing-license-field' })
      continue
    }
    if (path === 'package.json' || manifest.private === true) continue
    if (!Array.isArray(manifest.files)) {
      findings.push({ path, code: 'missing-files-list' })
      continue
    }
    const required = path.startsWith('packages/runtime/')
      ? ['RUNTIME-LICENSE', 'THIRD_PARTY_NOTICES']
      : ['LICENSE']
    const generatedRuntimeNotice = path.startsWith('packages/runtime/')
    for (const entry of required) {
      const licensePath = resolve(dirname(file), entry)
      let regularFile = false
      try { regularFile = lstatSync(licensePath).isFile() } catch {}
      if (!generatedRuntimeNotice && !regularFile) findings.push({ path, code: 'missing-license-file', detail: entry })
      if (!manifest.files.includes(entry)) findings.push({ path, code: 'license-not-published', detail: entry })
    }
  }
  return findings
}

function cargoFindings(root, runner = execFileSync) {
  let metadata
  try {
    metadata = JSON.parse(runner('cargo', ['metadata', '--format-version', '1', '--locked'], {
      cwd: root,
      encoding: 'utf8',
      maxBuffer: 64 * 1024 * 1024,
    }))
  } catch (error) {
    return [{ path: 'Cargo.toml', code: 'cargo-metadata-failed', detail: error.message }]
  }
  const workspace = new Set(metadata.workspace_members)
  return metadata.packages.filter(pkg => workspace.has(pkg.id)).flatMap(pkg => {
    const path = relative(root, pkg.manifest_path)
    if (typeof pkg.license !== 'string' || !pkg.license.trim()) {
      const licenseFile = pkg.license_file && resolve(dirname(pkg.manifest_path), pkg.license_file)
      if (!licenseFile || !existsSync(licenseFile)) return [{ path, code: 'missing-cargo-license', detail: pkg.name }]
    }
    if (pkg.license === 'MIT OR Apache-2.0') {
      const crateRoot = dirname(pkg.manifest_path)
      for (const name of ['LICENSE-MIT', 'LICENSE-APACHE']) {
        if (!existsSync(resolve(crateRoot, name))) return [{ path, code: 'missing-cargo-license-text', detail: `${pkg.name}/${name}` }]
      }
    }
    return []
  })
}

function noticeFindings(root) {
  const findings = []
  for (const required of ['LICENSE', 'NOTICE', 'tools/runtime-artifacts/LICENSE-APACHE-2.0', 'tools/runtime-artifacts/NOTICE',
    'tools/runtime-artifacts/THIRD-PARTY-NOTICES.md', 'tools/runtime-artifacts/RUNTIME-LICENSE']) {
    if (!existsSync(resolve(root, required))) findings.push({ path: required, code: 'missing-root-notice' })
  }
  const licenses = resolve(root, 'sdk/licenses')
  for (const entry of readdirSync(licenses, { withFileTypes: true })) {
    if (!entry.isDirectory()) continue
    const directory = resolve(licenses, entry.name)
    const notices = readdirSync(directory).filter(name => NOTICE_NAME.test(name))
    if (!notices.length) findings.push({ path: relative(root, directory), code: 'missing-dependency-notice' })
    if (entry.name !== 'noto-sans-sc' && !existsSync(resolve(directory, 'source.json'))) {
      findings.push({ path: relative(root, directory), code: 'missing-dependency-provenance' })
    }
  }
  return findings
}

export function auditLicenseMetadata({ root = ROOT, cargoRunner = execFileSync, packageManifestPaths } = {}) {
  const packages = packageFindings(root, packageManifestPaths)
  const cargo = cargoFindings(root, cargoRunner)
  const notices = noticeFindings(root)
  return {
    schemaVersion: 1,
    status: packages.length || cargo.length || notices.length ? 'failed' : 'passed',
    checked: { packageManifests: packageManifestPaths?.length ?? packagePaths(root).length, workspaceCrates: true, noticeRoots: 6 },
    findings: [...packages, ...cargo, ...notices],
  }
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const report = auditLicenseMetadata()
  console.log(JSON.stringify(report, null, 2))
  if (report.status !== 'passed') process.exitCode = 1
}
