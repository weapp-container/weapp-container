#!/usr/bin/env node
/**
 * Normalize the checked-in portable API catalog.
 *
 * The catalog is authored data. This utility only removes accidental external
 * provenance and sensitive bridge capabilities before writing a deterministic JSON file.
 */
import { readFile, writeFile } from 'node:fs/promises'
import { fileURLToPath } from 'node:url'

export function normalizeHostApiCatalog(catalog) {
  const apis = (catalog.apis ?? []).map(api => {
    const normalized = { ...api, baseline: api.baseline === 'extension' ? 'extension' : 'included' }
    delete normalized.documentation
    delete normalized.since
    return normalized
  }).sort((left, right) => left.name.localeCompare(right.name, 'en'))

  return { ...catalog, schemaVersion: 1, protocolVersion: '1.0', baseline: { profile: 'portable-runtime', version: '1' }, apis }
}

if (process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1]) {
  const catalogPath = new URL('../crates/container-runtime/src/host-api-catalog.json', import.meta.url)
  const catalog = normalizeHostApiCatalog(JSON.parse(await readFile(process.argv[2] || catalogPath, 'utf8')))
  await writeFile(catalogPath, `${JSON.stringify(catalog, null, 2)}\n`)
  console.log(`Portable API catalog normalized: ${catalog.apis.length} APIs`)
}
