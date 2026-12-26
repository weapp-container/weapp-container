import assert from 'node:assert/strict'
import test from 'node:test'
import { setImmediate as flush } from 'node:timers/promises'
import { prepareDomDocument } from '../examples/hosts/web-wasm/dom-presenter.mjs'
import { createAppServiceTestRealm } from './app-service-test-realm.ts'

function realm(engine) {
  const r = createAppServiceTestRealm(engine)
  const capabilities = Object.fromEntries(['createCanvasContext', 'canvasGetImageData', 'canvasPutImageData', 'canvasToTempFilePath'].map(k => [`wx.${k}`, 'partial']))
  const preview = { commands: [], fixtures: {}, audio: false, browser: true }
  assert.equal(r.transports.installHostEnvironment({ version: '1.0', domQuery: true, capabilities, files: null, storage: null,
    syncApiValues: { __previewWx: preview }, syncApiErrors: {} }), true)
  r.transports.dispatchLifecycleNotification('session', {})
  r.run(`Page({}); __container_set_current_pages([0], [{index:0,instanceId:11,route:'pages/chart'}]);
    __container_registration_module_id='module:chart.js'; __container_managed_component_modules[__container_registration_module_id]=true;
    const definition=Component({methods:{}}); __container_registration_module_id=null;
    const component=__container_clone_component_instance(definition,{scopeId:'chart',moduleId:'module:chart.js',pageId:11,parentScopeId:null,ownerScopeId:null});
    const pixel={canvasId:'board',x:0,y:1,width:1,height:1}; globalThis.trace=[];`)
  function events() {
    const batch = r.json('__container_drain_events()')
    assert.equal(r.transports.installHostEnvironment({ kind: 'effects-ack', drainId: batch.__containerDrainId }), true)
    return batch.events.filter(event => event.type === 'api.call')
  }
  return { ...r, events }
}

for (const engine of ['quickjs', 'v8']) {
  test(`${engine}: canvas captures a real component, protects callback ownership and strips private wire fields`, async () => {
    const r = realm(engine)
    r.run(`component.scopeId='wrong'; const opts={...pixel,pageId:'99',scopeId:'wrong',
      success(result){trace.push([this===opts,__container_capture_api_owner()===component,result.data instanceof Uint8ClampedArray,Array.from(result.data),Object.keys(result).sort()]);throw Error('callback');},
      complete(result){trace.push(result.errMsg)}}; wx.canvasGetImageData(opts,component);opts.success=()=>trace.push('late')`)
    const [event] = r.events()
    assert.deepEqual(event.options, { canvasId: 'board', pageId: '11', scopeId: 'chart', x: 0, y: 1, width: 1, height: 1, offset: 0 })
    r.run(`__container_resolve_api(${event.id},{offset:4,data:'AID//w==',width:1,height:1},null)`)
    await flush()
    assert.deepEqual(r.json('trace'), [[true, true, true, [0, 128, 255, 255], ['data', 'errMsg', 'height', 'width']], 'canvasGetImageData:ok'])
    assert.equal(r.run('typeof wx.previewCanvasDraw'), 'undefined')
  })

  test(`${engine}: invalid owners, dimensions and source lengths cannot enqueue a canvas operation`, async () => {
    const r = realm(engine)
    for (const expression of [
      `wx.canvasPutImageData({...pixel,data:new Uint8ClampedArray(3)})`,
      `wx.canvasGetImageData({...pixel,width:4096,height:4096})`,
      `wx.canvasGetImageData({...pixel,x:1.5})`,
      `wx.canvasToTempFilePath({...pixel,fileType:'svg'})`,
      `wx.canvasToTempFilePath(pixel,{scopeId:'chart'})`,
    ]) await assert.rejects(r.run(expression), error => /^ERR_(INVALID_REQUEST|CANCELLED|RESOURCE_LIMIT)$/.test(error.code))
    assert.deepEqual(r.events(), [])
  })

  test(`${engine}: no stale component paint or callback after retirement during a multi-chunk read`, async () => {
    const r = realm(engine)
    r.run(`const ctx=wx.createCanvasContext('board',component);ctx.fillRect(0,0,1,1);
      wx.canvasGetImageData({...pixel,width:400,height:250,success:()=>trace.push('stale'),complete:()=>trace.push('complete')},component)`)
    const [event] = r.events()
    r.run(`__container_unmount_component(component.__container_component_index);
      __container_resolve_api(${event.id},{offset:393216,width:400,height:250,transferId:'1'},null)`)
    await flush()
    assert.throws(() => r.run('ctx.draw()'), error => error.code === 'ERR_CANCELLED')
    assert.deepEqual(r.json('trace'), [])
    assert.deepEqual(r.events(), [])
  })

  test(`${engine}: malformed readback rejects once and does not poison a queued subview write`, async () => {
    const r = realm(engine)
    r.run(`wx.canvasGetImageData({...pixel,success:()=>trace.push('success'),fail:e=>trace.push(e.code),complete:()=>trace.push('complete')});
      const bytes=new Uint8ClampedArray([9,0,128,255,255,8]);globalThis.put=wx.canvasPutImageData({...pixel,data:bytes.subarray(1,5)});bytes.fill(0)`)
    const batch = r.events()
    assert.equal(batch.length, 1)
    r.run(`__container_resolve_api(${batch[0].id},{offset:4,width:1,height:1,data:'AA=='},null)`)
    await flush()
    assert.deepEqual(r.json('trace'), ['ERR_INVALID_RESPONSE', 'complete'])
    const [write] = r.events()
    assert.equal(write.name, 'wx.canvasPutImageData')
    assert.deepEqual([...Buffer.from(write.options.data, 'base64')], [0, 128, 255, 255])
    r.run(`__container_resolve_api(${write.id},{offset:4},null)`)
    assert.equal((await r.run('put')).errMsg, 'canvasPutImageData:ok')
  })
}

test('canvas DOM admission rejects spoofed metadata, unexpected browser attributes, children, invalid sizes and unimplemented contexts', async () => {
  const element = { kind: 'element', tag: 'canvas', occurrenceId: 'chart', ownership: { documentId: 'pages/chart.wxml' }, events: [], children: [] }
  const prepare = (attrs, children = []) => prepareDomDocument({ version: '1.0', sessionId: 'canvas', pageId: 11, profile: 'webview',
    revision: 1, routePath: 'pages/chart', styleRoots: [], styles: [], resources: [], nodes: [{ ...element, attrs, children }] }, { width: 375, height: 667 })
  for (const attrs of [{ 'data-wc-canvas-scope': 'other' }, { src: 'file:///tmp/image' }, { onload: 'alert(1)' }, { width: '1000000' }, { type: 'webgl' }]) {
    await assert.rejects(prepare(attrs), error => ['ERR_RENDER', 'ERR_UNSUPPORTED_CAPABILITY'].includes(error.code))
  }
  await assert.rejects(prepare({}, [{ kind: 'text', occurrenceId: 'child', value: 'hidden', ownership: element.ownership }]), /canvas children/)
})
