import assert from 'node:assert/strict'
import test from 'node:test'
import { setImmediate as flush } from 'node:timers/promises'
import { prepareDomDocument, replayCanvas2dCommands } from '../examples/hosts/web-wasm/dom-presenter.mjs'
import { createAppServiceTestRealm } from './app-service-test-realm.ts'
import { previewCanvas, refreshPreviewCanvas, retirePreviewCanvas } from '../examples/hosts/web-wasm/preview-canvas.mjs'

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

test('2D command replay paints paths, transformed ellipses, text, dashes and frame-owned RGBA images', () => {
  const calls = []
  const paint = { font: '', lineDashOffset: 0 }
  for (const method of ['save', 'restore', 'scale', 'translate', 'beginPath', 'arc', 'quadraticCurveTo', 'fill', 'stroke',
    'setLineDash', 'fillText', 'strokeText', 'drawImage']) paint[method] = (...args) => calls.push([method, ...args])
  const pixels = []
  const bitmap = { getContext: () => ({ createImageData: () => ({ data: new Uint8ClampedArray(4) }), putImageData: image => pixels.push(...image.data) }) }
  const canvas = { width: 300, height: 150, ownerDocument: { createElement: () => bitmap }, getContext: () => paint }
  const sequence = [
    ['setFontSize', 20], ['setLineDash', [6, 4], 2], ['beginPath'], ['save'], ['translate', 4, 4], ['scale', 5, 3],
    ['arc', 0, 0, 1, 0, Math.PI * 2, false], ['restore'], ['quadraticCurveTo', 120, 80, 160, 100],
    ['fill'], ['stroke'], ['fillText', 'Na+', 100, 100], ['strokeText', 'Cl-', 200, 100], ['drawImage', 'bitmap', 1, 0, 0, 1, 1, 3, 4, 5, 6],
  ]
  replayCanvas2dCommands(canvas, { width: 672, height: 464, reserve: false, commands: sequence.map(([op, ...args]) => ({ op, args })),
    bitmaps: [{ id: 1, width: 1, height: 1, rgba: 'AID//w==' }] })
  assert.equal(canvas.width, 672); assert.equal(canvas.height, 464)
  assert.equal(paint.font, '20px sans-serif'); assert.equal(paint.lineDashOffset, 2)
  assert.deepEqual(calls.slice(calls.findIndex(([op]) => op === 'setLineDash')),
    [['setLineDash', [6, 4]], ...sequence.slice(2, -1), ['drawImage', bitmap, 0, 0, 1, 1, 3, 4, 5, 6]])
  assert.deepEqual(pixels, [0, 128, 255, 255])
  const font = '900 20px "PingFang SC", sans-serif'
  replayCanvas2dCommands(canvas, { width: 672, height: 464, reserve: true, commands: [{ op: 'setFontSize', args: [20, font] }], bitmaps: [] })
  assert.equal(paint.font, font)
})

test('node replay rejects oversized frames, save stack overflow and nonlocal drawImage sources', () => {
  const canvas = { width: 300, height: 150, getContext: () => ({ save() {}, restore() {} }) }
  const replay = change => replayCanvas2dCommands(canvas, { width: 300, height: 150, reserve: true, commands: [], bitmaps: [], ...change }, 256)
  assert.throws(() => replay({ width: 4096, height: 4096 }), /dimensions/)
  assert.throws(() => replay({ commands: new Array(16385) }), /batch/)
  assert.throws(() => replay({ commands: [{ op: 'save', args: [] }] }), /depth/)
  assert.throws(() => replay({ bitmaps: [{ id: 1, width: 2048, height: 2048, rgba: '' }] }), /bitmap/)
  for (const source of ['https://example.org/leak', 'canvas', 'bitmap']) {
    assert.throws(() => replay({ commands: [{ op: 'drawImage', args: [source, 1, 0, 0, 1, 1, 0, 0, 1, 1] }] }), /bitmap reference/)
  }
})

test('legacy preview draw still uses a fresh scoped staging context and rejects partial paints', async t => {
  const published = []
  const document = { defaultView: { AbortSignal }, createElement() {
    const paint = { fillText(text) { this.text = text } }
    return { getContext: () => paint }
  } }
  const frame = { ownerDocument: document, isConnected: true, matches: () => true, contentDocument: { querySelectorAll: () => [canvas] } }
  const canvas = { isConnected: true, ownerDocument: frame.contentDocument, width: 300, height: 150,
    getAttribute: name => name === 'canvas-id' ? 'stage' : 'scope',
    getContext: () => ({ save() {}, restore() {}, drawImage(source) { const { font, text } = source.getContext('2d'); published.push([font, text]) } }) }
  refreshPreviewCanvas(document, frame, '11')
  t.after(() => retirePreviewCanvas(document))
  const draw = commands => previewCanvas({ name: 'wx.previewCanvasDraw', document, frame, pageId: '11', signal: new AbortController().signal,
    options: { canvasId: 'stage', scopeId: 'scope', pageId: '11', reserve: false, commands } })
  await draw([{ op: 'setFontSize', args: [15] }, { op: 'fillText', args: ['legacy', 5, 5] }])
  await assert.rejects(draw([{ op: 'fillText', args: ['invalid', 0, 0] }, { op: 'constructor', args: [] }]), /unsupported canvas command/)
  assert.deepEqual(published, [['15px sans-serif', 'legacy']])
})

test('canvas DOM admission rejects spoofed metadata, unexpected browser attributes, children, invalid sizes and unimplemented contexts', async () => {
  const element = { kind: 'element', tag: 'canvas', occurrenceId: 'chart', ownership: { documentId: 'pages/chart.wxml' }, events: [], children: [] }
  const prepare = (attrs, children = []) => prepareDomDocument({ version: '1.0', sessionId: 'canvas', pageId: 11, profile: 'webview',
    revision: 1, routePath: 'pages/chart', styleRoots: [], styles: [], resources: [], nodes: [{ ...element, attrs, children }] }, { width: 375, height: 667 })
  for (const attrs of [{ 'data-wc-canvas-scope': 'other' }, { src: 'file:///tmp/image' }, { onload: 'alert(1)' }, { width: '1000000' }, { type: 'webgpu' }]) {
    await assert.rejects(prepare(attrs), error => ['ERR_RENDER', 'ERR_UNSUPPORTED_CAPABILITY'].includes(error.code))
  }
  await assert.rejects(prepare({}, [{ kind: 'text', occurrenceId: 'child', value: 'hidden', ownership: element.ownership }]), /canvas children/)
})
