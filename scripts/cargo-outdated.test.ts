import assert from 'node:assert/strict'
import test from 'node:test'
import { collectOutdated, formatOutdated, highestMatching, parseCargoIndexCache, parseCargoUpdateDryRun, parseIndexDocuments, satisfiesCargoReq, selectLatest, sparseIndexPrefix } from './cargo-outdated.ts'

test('builds the crates.io sparse index prefix', () => {
  assert.equal(sparseIndexPrefix('a'), '1/a')
  assert.equal(sparseIndexPrefix('ab'), '2/ab')
  assert.equal(sparseIndexPrefix('abc'), '3/a/abc')
  assert.equal(sparseIndexPrefix('rquickjs'), 'rq/ui/rquickjs')
})

test('selects the newest stable crate and the newest match for a Cargo requirement', () => {
  const versions = [
    { vers: '0.14.0', yanked: false },
    { vers: '0.14.2', yanked: false },
    { vers: '0.15.0-rc.1', yanked: false },
    { vers: '0.15.0', yanked: false },
    { vers: '0.16.0', yanked: true },
  ]
  assert.equal(selectLatest(versions), '0.15.0')
  assert.equal(highestMatching(versions, '^0.14.0'), '0.14.2')
  assert.equal(highestMatching(versions, '0.14.0'), '0.14.2')
  assert.equal(satisfiesCargoReq('0.15.0', '^0.14.0'), false)
  assert.equal(satisfiesCargoReq('1.9.0', '^1.2.3'), true)
  assert.equal(satisfiesCargoReq('2.0.0', '^1.2.3'), false)
  assert.equal(satisfiesCargoReq('0.0.3', '^0.0.3'), true)
  assert.equal(satisfiesCargoReq('0.0.4', '^0.0.3'), false)
  assert.equal(satisfiesCargoReq('1.2.9', '~1.2.3'), true)
  assert.equal(satisfiesCargoReq('1.3.0', '~1.2.3'), false)
  assert.equal(satisfiesCargoReq('1.2.4', '=1.2.3'), false)
  assert.equal(satisfiesCargoReq('1.2.3', '=1.2.3'), true)
  assert.equal(satisfiesCargoReq('1.5.0', '>=1.2.3, <2.0.0'), true)
  assert.equal(satisfiesCargoReq('1.2.9', '1.2.*'), true)
  assert.equal(satisfiesCargoReq('1.3.0', '1.2.*'), false)
  assert.equal(satisfiesCargoReq('0.15.0-rc.1', '^0.14.0'), false)
})

test('reads index documents from a Cargo sparse cache and from crates.io text', () => {
  const cache = Buffer.from('\x03\x02\x00\x00\x00etag: "abc"\x000.1.0\x00{"vers":"0.1.0","yanked":false}\x000.2.0-rc.1\x00{"vers":"0.2.0-rc.1","yanked":false}\x000.1.1\x00{"vers":"0.1.1","yanked":true}\x00')
  assert.deepEqual(parseCargoIndexCache(cache).map(item => item.vers), ['0.1.0', '0.2.0-rc.1', '0.1.1'])
  assert.equal(selectLatest(parseCargoIndexCache(cache)), '0.1.0')
  assert.equal(selectLatest(parseIndexDocuments('{"vers":"1.0.0","yanked":false}\n{"vers":"1.1.0","yanked":false}\n')), '1.1.0')
})

test('parses cargo update dry-run lines and keeps breaking direct upgrades visible', () => {
  const parsed = parseCargoUpdateDryRun(`
    Updating zune-jpeg v0.5.15 -> v0.5.17
    Unchanged target-lexicon v0.13.5 (available: v0.13.6)
  `)
  assert.deepEqual(parsed.updates, [{ name: 'zune-jpeg', from: '0.5.15', to: '0.5.17' }])
  const versions = new Map([
    ['rquickjs', [{ vers: '0.14.0', yanked: false }, { vers: '0.14.2', yanked: false }, { vers: '0.15.0', yanked: false }]],
    ['zune-jpeg', [{ vers: '0.5.15', yanked: false }, { vers: '0.5.17', yanked: false }]],
  ])
  const rows = collectOutdated({
    directs: [{ name: 'rquickjs', current: '0.14.0', requirement: '^0.14.0' }],
    lockUpdates: parsed.updates,
    held: parsed.available,
    versionsByName: versions,
  })
  assert.deepEqual(rows.map(row => [row.name, row.current, row.compatible, row.latest, row.direct, Boolean(row.held)]), [
    ['rquickjs', '0.14.0', '0.14.2', '0.15.0', true, false],
    ['target-lexicon', '0.13.5', '0.13.5', '0.13.6', false, true],
    ['zune-jpeg', '0.5.15', '0.5.17', '0.5.17', false, false],
  ])
  const direct = collectOutdated({ directs: [{ name: 'rquickjs', current: '0.14.0', requirement: '^0.14.0' }], lockUpdates: parsed.updates, versionsByName: versions, directOnly: true })
  assert.deepEqual(direct.map(row => row.name), ['rquickjs'])
  assert.match(formatOutdated('.', rows), /rquickjs\s+0\.14\.0\s+0\.14\.2\s+0\.15\.0\s+\^0\.14\.0/)
  assert.match(formatOutdated('.', rows), /zune-jpeg\s+0\.5\.15\s+0\.5\.17\s+0\.5\.17\s+lock/)
  assert.match(formatOutdated('.', rows), /target-lexicon\s+0\.13\.5\s+0\.13\.5\s+0\.13\.6\s+held/)
})
