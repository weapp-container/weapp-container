import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import test from 'node:test'
import vm from 'node:vm'

const read = path => readFileSync(new URL(`../crates/${path}`, import.meta.url), 'utf8')
const core = name => read(`container-core/src/${name}.ts`)
const catalog = JSON.parse(read('container-runtime/src/host-api-catalog.json')).apis
const descriptors = new Map(catalog.map(api => [api.name, api]))

// Use the guest clock, owner stack and callback reporter, not host timers or
// a second implementation of their scheduling and error-delivery semantics.
const bootstrap = new vm.Script(`(function(records) {
  const __host_scheduler_clock = Date.now, __container_conformance_runtime_logs = null;
  const __receiver_weak = new WeakMap(), __receiver_pages = {}, __receiver_scopes = {};
  ${core('timer-tasks')}
  ${core('api-owner')}
  ${read('container-engine-v8/src/bootstrap/bootstrap_runtime.ts')}
  globalThis.wx = { canIUse: __container_capability };
  ${core('error-notifications')}
  ${core('turn-scheduler')}
  ${core('preview-fixtures')}
  __preview_install_fixtures(JSON.parse(records));
  return { dispose: __preview_dispose_fixtures, owned: __container_turn_scheduler.withCapturedOwner,
    owner: __container_turn_scheduler.captureOwner, canIUse: __container_capability };
})`)
function realm(fixtures) {
  const records = {}
  for (const [name, fixture] of Object.entries(fixtures)) {
    const row = descriptors.get(name)
    assert.ok(row, name)
    records[name] = { ...row, returns: row.signatures[0].returns, fixture }
  }
  let now = 1000
  const context = vm.createContext({ Date: class extends Date { static now() { return now } } })
  const hooks = bootstrap.runInContext(context)(JSON.stringify(records))
  const run = text => vm.runInContext(text, context)
  async function advance(ms = 0) {
    now += ms
    context.__container_timer_begin(now)
    while (context.__container_timer_task()) await Promise.resolve()
    return context.__container_timer_end().length
  }
  return { ...hooks, advance, run, wx: context.wx, errors: context.__container_errors }
}

const resolve = value => ({ resolve: value })
const events = (...values) => ({ events: values.map((value, index) => ({ value, delayMs: index * 10 })) })

test('only admitted methods, fresh JSON snapshots and key-filtered experiments', () => {
  const r = realm({
    'wx.getExptInfoSync': resolve(JSON.parse('{"a":{"n":4},"b":2,"__proto__":{"p":3}}')),
    'wx.getBatteryInfoSync': { reject: 'unavailable' },
    'wx.isVKSupport': resolve(false),
  })
  assert.equal(r.wx.canIUse, r.canIUse)
  assert.equal(r.wx.login, undefined)
  assert.equal(r.run('typeof __preview_install_fixtures'), 'undefined')
  assert.equal(r.wx.isVKSupport('v2'), false)
  assert.throws(() => r.wx.getBatteryInfoSync(), /getBatteryInfoSync:fail unavailable/)
  r.run('Object.prototype.toJSON = JSON.parse = JSON.stringify = () => { throw Error("poison") }')
  const first = r.wx.getExptInfoSync(['a', '__proto__', 'constructor', 'toString'])
  assert.deepEqual(Object.keys(first), ['a', '__proto__'])
  assert.equal(first.p, undefined)
  first.a.n = 99
  assert.equal(r.wx.getExptInfoSync().a.n, 4)
  assert.deepEqual(Object.keys(r.wx.getExptInfoSync([])), [])
})

test('Promise and callback modes use one result, report callback errors and still complete', async () => {
  const { wx, errors } = realm({
    'wx.login': resolve({ code: 'preview' }), 'wx.checkSession': { reject: 'expired' },
    'wx.getPrivacySetting': resolve({ needAuthorization: true }),
  })
  const trace = []
  const options = {
    success(value) { assert.equal(this, options); trace.push(value.code); throw Error('handler failed') },
    complete(value) { trace.push(value.errMsg) },
  }
  assert.equal(wx.login(options), undefined)
  options.success = null
  assert.equal(wx.checkSession({ fail: e => trace.push(e.errMsg), complete: () => trace.push('complete') }), undefined)
  assert.equal(wx.getPrivacySetting(), undefined)
  assert.deepEqual(trace, [])
  assert.equal((await wx.login()).code, 'preview')
  await assert.rejects(wx.checkSession(), /checkSession:fail expired/)
  assert.deepEqual(trace, ['preview', 'login:ok', 'checkSession:fail expired', 'complete'])
  assert.equal(errors[0].message, 'handler failed')
})

test('positional off, re-add, isolated event values and owner retirement cancel pending deliveries', async () => {
  const r = realm({ 'wx.onAccelerometerChange': events({ x: 1 }, { x: 2 }), 'wx.offAccelerometerChange': events() })
  const { wx } = r
  const trace = [], owner = { retired: false }
  function remove(value) { trace.push(value.x); value.x = 0; wx.offAccelerometerChange(remove) }
  function keep(value) { trace.push([value.x, r.owner() === owner]) }
  wx.onAccelerometerChange(keep)
  wx.offAccelerometerChange(keep)
  assert.throws(() => wx.offAccelerometerChange('not a listener'), /callback must be a function/)
  wx.onAccelerometerChange(remove)
  wx.onAccelerometerChange(remove)
  r.owned(owner, () => wx.onAccelerometerChange(keep))
  assert.equal(await r.advance(), 2)
  assert.deepEqual(trace, [1, [1, true]])
  owner.retired = true
  r.dispose(owner)
  assert.equal(await r.advance(10), 0)
  wx.onAccelerometerChange(remove)
  wx.offAccelerometerChange()
  assert.equal(await r.advance(10), 0)
})

test('nested factories expose only configured members and preserve per-instance property state', async () => {
  const { wx } = realm({
    'wx.getNFCAdapter': resolve({ properties: { tech: { ndef: 'NDEF' }, forged: true, getNdef: 42 } }),
    'object:NFCAdapter.tech': resolve({}), 'object:NFCAdapter.getNdef': resolve({}),
    'object:Ndef.connect': resolve({}), 'object:Ndef.close': { reject: 'no reader' },
    'wx.createBLEPeripheralServer': resolve({ server: { hidden: 1 } }),
    'object:BLEPeripheralServer.close': resolve({}),
  })
  const adapter = wx.getNFCAdapter()
  assert.equal(adapter.forged, undefined)
  assert.equal(adapter.getNfcA, undefined)
  assert.equal(adapter.tech.ndef, 'NDEF')
  adapter.tech = { ndef: 'other' }
  assert.equal(adapter.tech.ndef, 'other')
  assert.equal(wx.getNFCAdapter().tech.ndef, 'NDEF')
  const ndef = adapter.getNdef(), trace = []
  assert.equal(ndef.connect({ success: v => trace.push(v.errMsg) }), undefined)
  ndef.close({ fail: e => trace.push(e.errMsg) })
  const { server } = await wx.createBLEPeripheralServer()
  assert.deepEqual(trace, ['connect:ok', 'close:fail no reader'])
  assert.deepEqual(Object.keys(server), ['close'])
  server.close()
  assert.throws(() => server.close(), error => error.code === 'ERR_CANCELLED')
})

test('event names, receiver identity and destroy bound object subscriptions', async () => {
  const r = realm({
    'wx.createVKSession': resolve({}), 'object:VKSession.on': events(1, 2),
    'object:VKSession.off': events(), 'object:VKSession.destroy': resolve({}),
  })
  const a = r.wx.createVKSession(), b = r.wx.createVKSession(), trace = []
  const callback = n => trace.push(n)
  a.on('resize', callback)
  a.on('addAnchors', callback)
  b.on('resize', callback)
  a.off('resize', callback)
  b.destroy()
  assert.equal(await r.advance(), 1)
  a.off('addAnchors')
  assert.equal(await r.advance(10), 0)
  assert.deepEqual(trace, [1])
  assert.throws(() => b.on('resize', callback), error => error.code === 'ERR_CANCELLED')
})

test('event properties replace listeners, update admitted state, and stop on Promise-based close', async () => {
  const r = realm({
    'wx.createWebAudioContext': resolve({}),
    'object:WebAudioContext.state': resolve('suspended'),
    'object:WebAudioContext.onstatechange': events({ state: 'running' }, { state: 'suspended' }),
    'object:WebAudioContext.close': resolve(null),
    'object:WebAudioContext.resume': resolve(null),
    'object:WebAudioContext.suspend': { reject: 'not permitted' },
  })
  const audio = r.wx.createWebAudioContext(), trace = []
  audio.onstatechange = () => trace.push('stale')
  audio.onstatechange = () => trace.push(audio.state)
  assert.equal(await r.advance(), 1)
  await assert.rejects(audio.suspend(), /not permitted/)
  await audio.close()
  assert.equal(await r.advance(10), 0)
  await assert.rejects(audio.resume(), error => error.code === 'ERR_CANCELLED')
  assert.throws(() => audio.state, error => error.code === 'ERR_CANCELLED')
  assert.deepEqual(trace, ['running'])
})

test('frame handles remain dormant until started and cancel queued frames on stop', async () => {
  const r = realm({
    'wx.createCameraContext': resolve({}), 'object:CameraContext.onCameraFrame': events('first', 'next'),
    'object:CameraFrameListener.start': resolve({}), 'object:CameraFrameListener.stop': resolve({}),
  })
  const trace = []
  const frames = r.wx.createCameraContext().onCameraFrame(value => trace.push(value))
  assert.equal(await r.advance(), 0)
  frames.start()
  frames.start()
  await r.advance()
  frames.stop()
  assert.equal(await r.advance(10), 0)
  assert.deepEqual(trace, ['first'])
})

test('event budget rejects atomically and exact removal frees outstanding capacity', async () => {
  const r = realm({
    'wx.onAccelerometerChange': events(...Array.from({ length: 128 }, (_, i) => i)),
    'wx.offAccelerometerChange': events(),
  })
  const trace = []
  const register = () => r.wx.onAccelerometerChange(value => trace.push(value))
  for (let index = 0; index < 8; index++) register()
  assert.throws(register, /event budget exceeded/)
  r.wx.offAccelerometerChange()
  register()
  assert.equal(await r.advance(), 1)
  r.dispose()
  assert.equal(await r.advance(2000), 0)
  assert.deepEqual(trace, [0])
})

test('task cancellation and re-registration within a turn retains the replacement progress stream', async () => {
  const r = realm({
    'wx.downloadFile': resolve({ tempFilePath: 'wxfile://tmp/item' }),
    'object:DownloadTask.onProgressUpdate': events(1, 2), 'object:DownloadTask.offProgressUpdate': events(),
  })
  const trace = []
  const task = r.wx.downloadFile({ complete: () => trace.push('complete') })
  const progress = value => trace.push(value)
  task.onProgressUpdate(progress)
  task.offProgressUpdate(progress)
  task.onProgressUpdate(progress)
  await r.advance()
  assert.deepEqual(trace, [1])
  await r.advance(10)
  await task
  assert.deepEqual(trace, [1, 2, 'complete'])
})

test('task progress precedes completion; abort and retirement prevent stale callbacks', async () => {
  const r = realm({
    'wx.preDownloadSubpackage': resolve({}), 'object:PreDownloadSubpackageTask.onProgressUpdate': events(10, 80),
    'wx.downloadFile': resolve({ tempFilePath: 'wxfile://tmp/item' }), 'object:DownloadTask.abort': resolve({}),
    'wx.login': resolve({ code: 'expired' }),
  })
  const trace = []
  const task = r.wx.preDownloadSubpackage({ success: () => trace.push('ok'), complete: () => trace.push('complete') })
  task.onProgressUpdate(value => trace.push(value))
  await r.advance()
  assert.deepEqual(trace, [10])
  await r.advance(10)
  await task
  assert.deepEqual(trace, [10, 80, 'ok', 'complete'])
  const aborted = r.wx.downloadFile({ fail: e => trace.push(e.errMsg) })
  aborted.abort()
  await assert.rejects(aborted, e => e.code === 'ERR_CANCELLED')
  assert.equal(trace.at(-1), 'downloadFile:fail abort')
  r.wx.login({ success: () => trace.push('stale') })
  r.dispose()
  await Promise.resolve()
  assert.equal(trace.at(-1), 'downloadFile:fail abort')
})
