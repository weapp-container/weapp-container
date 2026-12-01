import assert from 'node:assert/strict'
import { mkdtemp, mkdir, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import test from 'node:test'
import { auditLicenseMetadata } from './check-license-metadata.mjs'

async function fixture() {
  const root = await mkdtemp(join(tmpdir(), 'weapp-license-'))
  await mkdir(join(root, 'packages/demo'), { recursive: true })
  await mkdir(join(root, 'tools/runtime-artifacts'), { recursive: true })
  await mkdir(join(root, 'sdk/licenses/demo-1.0.0'), { recursive: true })
  for (const path of ['LICENSE', 'NOTICE', 'tools/runtime-artifacts/LICENSE-APACHE-2.0', 'tools/runtime-artifacts/NOTICE',
    'tools/runtime-artifacts/THIRD-PARTY-NOTICES.md', 'tools/runtime-artifacts/RUNTIME-LICENSE']) await writeFile(join(root, path), 'notice')
  await writeFile(join(root, 'packages/demo/LICENSE'), 'notice')
  await writeFile(join(root, 'sdk/licenses/demo-1.0.0/LICENSE'), 'notice')
  await writeFile(join(root, 'sdk/licenses/demo-1.0.0/source.json'), '{}')
  return root
}

test('accepts publishable package and workspace license metadata', async () => {
  const root = await fixture()
  try {
    await writeFile(join(root, 'packages/demo/package.json'), JSON.stringify({ name: 'demo', license: 'Apache-2.0', files: ['LICENSE'] }))
    const report = auditLicenseMetadata({
      root,
      packageManifestPaths: ['packages/demo/package.json'],
      cargoRunner: () => JSON.stringify({ workspace_members: ['demo 0.1.0 (path+file:///demo)'], packages: [{ id: 'demo 0.1.0 (path+file:///demo)', license: 'Apache-2.0', manifest_path: '/demo/Cargo.toml' }] }),
    })
    assert.equal(report.status, 'passed')
  } finally { await rm(root, { recursive: true, force: true }) }
})

test('rejects missing package publication notices and dependency provenance', async () => {
  const root = await fixture()
  try {
    await writeFile(join(root, 'packages/demo/package.json'), JSON.stringify({ name: 'demo', license: 'Apache-2.0', files: ['dist'] }))
    await rm(join(root, 'sdk/licenses/demo-1.0.0/source.json'))
    const report = auditLicenseMetadata({
      root,
      packageManifestPaths: ['packages/demo/package.json'],
      cargoRunner: () => JSON.stringify({ workspace_members: [], packages: [] }),
    })
    assert.deepEqual(report.findings.map(finding => finding.code).sort(), ['license-not-published', 'missing-dependency-provenance'])
  } finally { await rm(root, { recursive: true, force: true }) }
})
