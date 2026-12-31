import assert from 'node:assert/strict'
import test from 'node:test'
import { createAppServiceTestRealm } from './app-service-test-realm.ts'

function setup(engine) {
  const r = createAppServiceTestRealm(engine)
  const capabilities = { 'wx.request': 'partial', 'wx.createCacheManager': 'partial', 'wx.createWorker': 'partial', 'wx.preDownloadSubpackage': 'partial' }
  const config = { browser: true, commands: [], fixtures: {}, workerBytes: 83 }
  r.transports.installHostEnvironment({ version: '1.0', domQuery: true, capabilities, files: null, storage: null,
    syncApiValues: { __previewWx: config }, syncApiErrors: {} })
  r.transports.dispatchLifecycleNotification('session', {})
  const events = () => {
    const drain = r.json('__container_drain_events()')
    r.transports.installHostEnvironment({kind:'effects-ack', drainId:drain.__containerDrainId})
    return drain.events.filter(event => event.type === 'api.call')
  }
  return { ...r, events, capabilities }
}

for (const engine of ['quickjs','v8']) {
  test(`${engine}: cache reads the provider response once, partitions principals and clears in-flight writes`, async () => {
    const r = setup(engine)
    const first = r.run(`const options = {url:'https://unit.invalid/cart/2?lang=zh',header:{Authorization:'a'},data:{count:1}};
      const cache = wx.createCacheManager({origin:'https://unit.invalid',mode:'always'});
      cache.addRule({id:'items',url:'GET /cart/:id?lang=zh',dataSchema:[{name:'count',schema:{type:'number'}}]});
      wx.request(options)`)
    const [call] = r.events()
    r.run(`__container_resolve_api(${call.id},{statusCode:200,data:{amount:17},header:{}},null)`)
    await first
    const cached = await r.run('wx.request(options)')
    assert.equal(cached.fromCache, true)
    assert.equal(cached.data.amount, 17)
    cached.data.amount = 3
    assert.equal(r.run('cache.match(options).data.data.amount'), 17)
    assert.deepEqual(r.events(), [])
    for (const change of ["header:{Authorization:'b'}", "url:'https://other.invalid/cart/2?lang=zh'", "method:'POST'", "data:{count:'1'}"]) {
      assert.deepEqual(r.json(`cache.match({...options,${change}})`), {})
    }
    const reload = r.run(`cache.deleteCache(cache.match(options).cacheId);wx.request(options)`)
    const [another] = r.events()
    r.run(`cache.clearCaches();__container_resolve_api(${another.id},{statusCode:200,data:{amount:99}},null)`)
    await reload
    assert.deepEqual(r.json('cache.match(options)'), {})
  })
  test(`${engine}: cache handler abort settles fail and complete once, without dispatch`, async () => {
    const r = setup(engine)
    const aborted = r.run(`const log=[], manager=wx.createCacheManager({mode:'none'});manager.start();
      manager.on('request',e=>e.request());const task=wx.request({url:'https://unit.invalid/test',
        success:()=>log.push('success'),fail:e=>log.push(e.code),complete:()=>log.push('complete')});task.abort();task.abort();task`)
    await assert.rejects(aborted, e => e.code === 'ERR_CANCELLED')
    assert.deepEqual(r.json('log'), ['ERR_CANCELLED','complete'])
    assert.deepEqual(r.events(), [])
  })
  test(`${engine}: a verified browser worker can start without the native thread hook and honors withdrawal`, () => {
    const r = setup(engine)
    assert.equal(r.run(`wx.canIUse('createWorker')`), true)
    r.run(`const startWorker = wx.createWorker; startWorker('workers/job.js')`)
    const [call] = r.events()
    assert.equal(call.name, 'wx.createWorker')
    assert.equal(call.options.command, 'create')
    assert.equal(call.options.scriptPath, 'workers/job.js')
    r.transports.installHostEnvironment({kind:'capabilities', capabilities:{...r.capabilities, 'wx.createWorker':'unsupported'}})
    assert.throws(() => r.run(`startWorker('workers/job.js')`), error => error.code === 'ERR_UNSUPPORTED_CAPABILITY')
    assert.deepEqual(r.events(), [])
  })
  test(`${engine}: worker preload reports verified local bytes and rejects unknown packages`, async () => {
    const r = setup(engine)
    r.run(`const progress=[];for(const packageType of ['workers','other']){
      wx.preDownloadSubpackage({packageType,success:()=>progress.push('ok'),fail:()=>progress.push('fail')})
        .onProgressUpdate(p=>progress.push([p.totalBytesWritten,p.totalBytesExpectedToWrite,p.progress]));}`)
    await Promise.resolve()
    assert.deepEqual(r.json('progress'), [[83,83,100],'ok','fail'])
  })
  test(`${engine}: a captured recorder cannot invoke after host withdrawal`, () => {
    const r = setup(engine)
    const enable = {...r.capabilities, 'wx.getRecorderManager':'partial','object:RecorderManager.start':'partial'}
    assert.equal(r.run('typeof wx.getRecorderManager'), 'undefined')
    r.transports.installHostEnvironment({kind:'capabilities',capabilities:enable,domQuery:true})
    r.run('const start = wx.getRecorderManager().start')
    r.transports.installHostEnvironment({kind:'capabilities',capabilities:r.capabilities,domQuery:true})
    assert.throws(() => r.run('start()'), error => error.code === 'ERR_UNSUPPORTED_CAPABILITY')
    assert.equal(r.run('typeof wx.getRecorderManager'), 'undefined')
    assert.deepEqual(r.events(), [])
  })
}
