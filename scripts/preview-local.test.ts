import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import test from 'node:test'
import { createAppServiceTestRealm } from './app-service-test-realm.ts'

const catalog = JSON.parse(readFileSync(new URL('../crates/container-runtime/src/host-api-catalog.json', import.meta.url), 'utf8')).apis
const local = ['wx.getApiCategory', 'wx.getRealtimeLogManager', 'wx.reportAnalytics', 'wx.reportEvent',
  'wx.reportMonitor', 'wx.reportPerformance', 'wx.setBackgroundFetchToken', 'wx.getBackgroundFetchToken']
const members = catalog.filter(row => ['RealtimeLogManager', 'RealtimeTagLogManager'].includes(row.receiver))

// Use the retained production environment installer and the real console drain.
// The host supplies only capability grades and explicitly configured JSON.
function preview(engine, outcomes = {}, overrides = {}) {
  const r = createAppServiceTestRealm(engine)
  const fixtures = {}
  for (const [name, fixture] of Object.entries(outcomes)) {
    const row = catalog.find(entry => entry.name === name)
    fixtures[name] = { ...row, returns: row.signatures[0].returns, fixture }
  }
  const names = [...local, ...members.map(row => row.name), ...Object.keys(fixtures)]
  const capabilities = { ...Object.fromEntries(names.map(name => [name, 'partial'])), ...overrides }
  const config = { commands: [], fixtures, audio: false, apiCategory: 'default' }
  assert.equal(r.transports.installHostEnvironment({ version: '1.0', capabilities, domQuery: false,
    syncApiValues: { __previewWx: config }, syncApiErrors: {}, storage: null, files: null }), true)
  return { ...r, wx: r.context.wx }
}

for (const engine of ['quickjs', 'v8']) {
  test(`${engine}: reports and tagged logs share only the enabled simulator console`, () => {
    const r = preview(engine)
    assert.equal(r.run('typeof __preview_local_install'), 'undefined')
    assert.equal(r.wx.getApiCategory(), 'default')
    r.run(`const log = wx.getRealtimeLogManager(); log.info('disabled');
      __container_set_dev_console_enabled(true);
      let reads = 0;
      const data = {value:7, get detail(){ reads++ }, toJSON(){ reads++ }};
      globalThis.console = { get info(){ reads++ } };
      wx.reportAnalytics('open',data); wx.reportEvent('ready');
      wx.reportMonitor('metric',2); wx.reportPerformance(1101,680,['first']);
      log.in({route:'pages/product', get data(){ reads++ }});
      log.setFilterMsg('search'); log.addFilterMsg('card'); log.warn(data);
      const tagged = log.tag('widget'); tagged.setFilterMsg('isolated'); tagged.error('load',42);
      log.setFilterMsg('new'); log.info('done')`)
    assert.equal(r.run('reads'), 0)
    const state = r.json('log.getCurrentState()')
    const batch = r.json('__container_drain_events()')
    const entries = batch.console.entries
    assert.deepEqual(batch.events, [])
    assert.equal(state.logCount, 7)
    assert.equal(state.size, entries.reduce((n, row) => n + 2 * row.message.length, 0))
    assert.deepEqual(entries.map(row => row.level), ['info', 'info', 'info', 'info', 'warn', 'error', 'info'])
    assert.match(entries[0].message, /reportAnalytics open .*value: 7.*\[Accessor\]/)
    assert.match(entries[1].message, /reportEvent ready/)
    assert.match(entries[2].message, /reportMonitor metric 2/)
    assert.match(entries[3].message, /reportPerformance 1101 680 .*first/)
    assert.match(entries[4].message, /pages\/product search card .*value: 7/)
    assert.match(entries[5].message, /widget.*isolated load 42/)
    assert.doesNotMatch(entries[5].message, /search|product/)
    assert.match(entries[6].message, /new done/)
    assert.doesNotMatch(entries[6].message, /search|isolated/)
    assert.equal(r.run('log.getCurrentState().logCount'), 0)
  })

  test(`${engine}: log floods respect the shared queue and individual member policy`, () => {
    const r = preview(engine, {}, { 'object:RealtimeLogManager.error': 'unsupported', 'wx.reportAnalytics': 'unsupported' })
    assert.equal(r.wx.reportAnalytics, undefined)
    const log = r.wx.getRealtimeLogManager()
    assert.equal(log.error, undefined)
    assert.throws(() => log.setFilterMsg('界'.repeat(342)), /1 KiB/)
    r.run(`__container_set_dev_console_enabled(true);
      const log = wx.getRealtimeLogManager();
      for (let i = 0; i < 160; i++) log.info('z'.repeat(1000))`)
    const state = log.getCurrentState()
    const batch = r.json('__container_drain_events()').console
    assert.ok(state.size > 0 && state.size <= state.maxSize)
    assert.ok(state.logCount <= state.maxLogCount)
    assert.equal(state.logCount, batch.entries.length)
    assert.equal(batch.dropped, 160 - state.logCount)
    assert.ok(batch.dropped > 0)
  })

  test(`${engine}: background token is private, bounded and local to one session`, async () => {
    const r = preview(engine)
    r.run('__container_set_dev_console_enabled(true)')
    await assert.rejects(r.wx.getBackgroundFetchToken(), /token not set/)
    const trace = []
    const options = {
      token: 'session-one',
      success(value) { trace.push(this === options, value.errMsg) },
      complete(value) { trace.push(value.errMsg) },
    }
    assert.equal(r.wx.setBackgroundFetchToken(options), undefined)
    options.token = 'changed'
    options.success = null
    assert.deepEqual(trace, [])
    assert.equal((await r.wx.getBackgroundFetchToken()).token, 'session-one')
    assert.deepEqual(trace, [true, 'setBackgroundFetchToken:ok', 'setBackgroundFetchToken:ok'])
    let reads = 0
    assert.equal(r.wx.setBackgroundFetchToken({
      get token() { reads++; return 'wrong' }, get success() { reads++ },
      fail(error) { trace.push(error.errMsg) }, complete() { trace.push('complete') },
    }), undefined)
    await assert.rejects(r.wx.setBackgroundFetchToken({ token: 'x'.repeat(1025) }), /invalid token/)
    assert.deepEqual(trace.slice(-2), ['setBackgroundFetchToken:fail invalid token', 'complete'])
    assert.equal(reads, 0)
    assert.equal((await r.wx.getBackgroundFetchToken()).token, 'session-one')
    const batch = r.json('__container_drain_events()')
    assert.deepEqual(batch.events, [])
    assert.deepEqual(batch.console.entries, [])
    await assert.rejects(preview(engine).wx.getBackgroundFetchToken(), /token not set/)
  })

  test(`${engine}: only supplied background data is returned for its matching type`, async () => {
    const pre = { fetchedData: 'fresh', path: 'pages/main', query: 'x=1', scene: 1001, timeStamp: 9876 }
    const r = preview(engine, { 'wx.getBackgroundFetchData': { resolve: { pre } } })
    const value = await r.wx.getBackgroundFetchData({ fetchType: 'pre' })
    assert.deepEqual({ ...value }, { ...pre, errMsg: 'getBackgroundFetchData:ok' })
    value.fetchedData = 'mutated'
    assert.equal((await r.wx.getBackgroundFetchData({ fetchType: 'pre' })).fetchedData, 'fresh')
    await assert.rejects(r.wx.getBackgroundFetchData({ fetchType: 'periodic' }), /no cached data/)
    await assert.rejects(r.wx.getBackgroundFetchData({ fetchType: '__proto__' }), /invalid fetchType/)
    assert.deepEqual(r.json('__container_drain_events().events'), [])
  })

  test(`${engine}: experiments are opt-in, fresh and key-filtered even with hostile prototypes`, () => {
    const r = preview(engine, {
      'wx.getExptInfoSync': { resolve: JSON.parse('{"a":{"n":4},"b":2,"__proto__":{"p":3}}') },
    })
    r.run('Object.prototype.toJSON = JSON.parse = JSON.stringify = () => { throw Error("poison") }')
    const first = r.wx.getExptInfoSync(['a', '__proto__', 'constructor', 'toString'])
    assert.deepEqual(Object.keys(first), ['a', '__proto__'])
    assert.equal(first.p, undefined)
    first.a.n = 99
    assert.equal(r.wx.getExptInfoSync().a.n, 4)
    assert.deepEqual(Object.keys(r.wx.getExptInfoSync([])), [])
    let reads = 0
    const keys = Object.defineProperty([], 0, { get() { reads++ } })
    assert.throws(() => r.wx.getExptInfoSync(keys), /keys must be strings/)
    assert.equal(reads, 0)
  })

  test(`${engine}: common config reads only supplied values and respects experiment mode`, async () => {
    const r = preview(engine, {
      'wx.getCommonConfig': { resolve: { conf_type: 2, conf: '{"foo":3,"other":4}', errcode: 0, errmsg: '', expire_sec: 15 } },
      'wx.getExptInfoSync': { resolve: { foo: false, other: true } },
    })
    const trace = []
    const success = value => trace.push(value)
    const fail = error => trace.push(error.errMsg)
    assert.equal(r.wx.getCommonConfig({ mode: 0, keys: ['foo'], success, fail }), undefined)
    r.wx.getCommonConfig({ mode: 1, keys: ['foo'], success, fail })
    r.wx.getCommonConfig({ mode: 2, success, fail })
    assert.deepEqual(trace, [])
    await Promise.resolve()
    assert.deepEqual(JSON.parse(trace[0].conf), { foo: 3 })
    assert.equal(trace[0].expire_sec, 15)
    assert.deepEqual({ ...trace[1] }, { foo: false, errMsg: 'getCommonConfig:ok' })
    assert.match(trace[2], /invalid mode/)
    const empty = preview(engine)
    for (const name of ['getExptInfoSync', 'getCommonConfig', 'getBackgroundFetchData']) {
      assert.equal(empty.wx.canIUse(name), false)
      assert.equal(empty.wx[name], undefined)
    }
    const rejected = preview(engine, { 'wx.getExptInfoSync': { reject: 'disabled by host' } })
    assert.throws(() => rejected.wx.getExptInfoSync(), /disabled by host/)
  })
}
