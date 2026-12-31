import assert from 'node:assert/strict'
import { readFile } from 'node:fs/promises'
import { setImmediate as flush } from 'node:timers/promises'
import { pathToFileURL } from 'node:url'
import { createAppServiceTestRealm } from './app-service-test-realm.ts'

// Exercise the production guest fragments against an actual sandboxed browser
// candidate. This isolated transport uses a memory-backed store of real Blobs;
// the simulator owns its own file authorization and presentation handshake.
const source = new URL('../examples/hosts/web-wasm/', import.meta.url)
const playwright = process.env.WEAPP_CONTAINER_PLAYWRIGHT_MODULE
  ? pathToFileURL(process.env.WEAPP_CONTAINER_PLAYWRIGHT_MODULE)
  : new URL('../vendor/weapp-vite/node_modules/playwright/index.mjs', import.meta.url)
const { chromium } = await import(playwright.href)
const browser = await chromium.launch({ headless: true })
try {
  const page = await browser.newPage()
  const modules = new Set(['dom-presenter', 'dom-view-presenter', 'dom-browser-candidate', 'dom-presenter-support',
    'dom-animation-sample', 'preview-canvas', 'preview-media-metadata'].map(name => `/${name}.mjs`))
  await page.route('**/*', async route => {
    const { origin, pathname } = new URL(route.request().url())
    if (origin !== 'https://canvas.test') return route.abort()
    if (pathname === '/') return route.fulfill({ contentType: 'text/html', body: '<!doctype html><div id="surface"></div>' })
    if (!modules.has(pathname)) return route.abort()
    return route.fulfill({ contentType: 'text/javascript', body: await readFile(new URL(pathname.slice(1), source)) })
  })
  await page.goto('https://canvas.test/')
  await page.evaluate(async () => {
    // These imports must execute in the isolated browser realm, not Node.
    const { DomViewPresenter } = await import('/dom-presenter.mjs')
    const { previewCanvas, refreshPreviewCanvas, retirePreviewCanvas } = await import('/preview-canvas.mjs')
    const presenter = new DomViewPresenter(document.querySelector('#surface'))
    const node = (id, attrs, eventOwner) => ({ kind: 'element', occurrenceId: id, tag: 'canvas', attrs, typedAttrs: {}, children: [], events: [],
      ownership: { documentId: 'pages/chart.wxml', eventOwner } })
    const nodes = [node('page-board', { 'canvas-id': 'board', style: 'width:400px;height:250px' }),
      node('component-board', { 'canvas-id': 'board', width: '8', height: '6' }, 'chart')]
    const files = new Map(), controller = new AbortController()
    let frame, revision = 0
    window.present = async change => {
      if (change) nodes[0].attrs['canvas-id'] = change
      await presenter.submit({ version: '1.0', sessionId: 'canvas', pageId: 11, revision: ++revision, routePath: 'pages/chart',
        profile: 'webview', nodes, styleRoots: [], styles: [], resources: [] }, { viewport: { width: 420, height: 600 } })
      frame = document.querySelector('iframe[data-weapp-native-accepted="true"]:not([inert])')
      refreshPreviewCanvas(document, frame, '11')
    }
    window.pixel = (x, y, id = 'page-board') => Array.from(frame.contentDocument.querySelector(`[data-wc-id="${id}"]`).getContext('2d').getImageData(x, y, 1, 1).data)
    window.assets = []
    window.request = async ({ name, options }) => previewCanvas({ name, options, document, frame, pageId: '11', signal: controller.signal,
      asset: async src => { window.assets.push(src); return files.get(src) },
      store: async (blob, extension) => {
        const path = `wxfile://tmp/${files.size}.${extension}`
        files.set(path, blob)
        return path
      } })
    window.decoded = async path => {
      const blob = files.get(path), bitmap = await createImageBitmap(blob)
      try { return [blob.type, bitmap.width, bitmap.height] } finally { bitmap.close() }
    }
    window.retire = () => retirePreviewCanvas(document)
    await window.present()
  })

  const r = createAppServiceTestRealm('quickjs')
  const capabilities = Object.fromEntries(['createCanvasContext', 'canvasGetImageData', 'canvasPutImageData', 'canvasToTempFilePath'].map(key => [`wx.${key}`, 'partial']))
  assert.equal(r.transports.installHostEnvironment({ version: '1.0', domQuery: true, capabilities, files: null, storage: null,
    syncApiValues: { __previewWx: { browser: true, commands: [], audio: false, fixtures: {} } }, syncApiErrors: {} }), true)
  r.transports.dispatchLifecycleNotification('session', {})
  r.run(`Page({}); __container_set_current_pages([0],[{index:0,instanceId:11,route:'pages/chart'}]);
    const ctx=wx.createCanvasContext('board');const pixel={canvasId:'board',x:1,y:1,width:1,height:1};`)
  async function step() {
    await flush()
    const batch = r.json('__container_drain_events()')
    r.transports.installHostEnvironment({ kind: 'effects-ack', drainId: batch.__containerDrainId })
    const events = batch.events.filter(event => event.type === 'api.call')
    assert.equal(events.length, 1, 'one admitted canvas operation per exchange')
    const [event] = events
    assert.ok(Buffer.byteLength(JSON.stringify(event)) < 1024 * 1024)
    const result = await page.evaluate(event => window.request(event), event)
    assert.ok(Buffer.byteLength(JSON.stringify(result)) < 1024 * 1024)
    r.run(`__container_resolve_api(${event.id},${JSON.stringify(result)},null)`)
    return result
  }
  r.run(`ctx.fillStyle='#ff0000';ctx.fillRect(0,0,400,250);globalThis.draw=ctx.draw();globalThis.read=wx.canvasGetImageData(pixel)`)
  assert.deepEqual(await step(), { canvasId: 'board', width: 400, height: 250 })
  await step()
  assert.deepEqual(Array.from((await r.run('read')).data), [255, 0, 0, 255])
  assert.deepEqual(await page.evaluate(() => window.pixel(1, 1, 'component-board')), [0, 0, 0, 0])
  await page.evaluate(() => window.present())
  assert.deepEqual(await page.evaluate(() => window.pixel(1, 1)), [255, 0, 0, 255])

  r.run(`const rect={canvasId:'board',x:0,y:0,width:400,height:250};const bytes=new Uint8ClampedArray(400*250*4);
    bytes.set([0,255,0,255]);bytes.set([10,20,30,255],bytes.length-4);
    globalThis.write=wx.canvasPutImageData({...rect,data:bytes});bytes.fill(0);globalThis.copied=wx.canvasGetImageData(rect)`)
  assert.ok((await step()).transferId)
  assert.deepEqual(await page.evaluate(() => window.pixel(0, 0)), [255, 0, 0, 255], 'partial writes must not change the accepted canvas')
  await step()
  assert.equal((await r.run('write')).errMsg, 'canvasPutImageData:ok')
  assert.ok((await step()).transferId)
  await page.evaluate(() => document.querySelector('iframe').contentDocument.querySelector('canvas').getContext('2d').clearRect(399, 249, 1, 1))
  await step()
  const copy = await r.run('copied')
  assert.deepEqual(Array.from(copy.data.slice(0, 4)), [0, 255, 0, 255])
  assert.deepEqual(Array.from(copy.data.slice(-4)), [10, 20, 30, 255], 'one stable snapshot for all read chunks')

  for (const fileType of ['png', 'jpg']) {
    r.run(`globalThis.file=wx.canvasToTempFilePath({canvasId:'board',width:1,height:1,destWidth:4,destHeight:3,fileType:'${fileType}',quality:0.9})`)
    await step()
    const { tempFilePath } = await r.run('file')
    assert.deepEqual(await page.evaluate(path => window.decoded(path), tempFilePath), [fileType === 'jpg' ? 'image/jpeg' : 'image/png', 4, 3])
    if (fileType === 'png') {
      r.run(`ctx.drawImage(${JSON.stringify(tempFilePath)},5,5);globalThis.draw=ctx.draw(true)`)
      await step()
      await r.run('draw')
      assert.deepEqual(await page.evaluate(() => window.pixel(6, 6)), [0, 255, 0, 255])
    }
  }
  const addr = { pageId: '11', scopeId: null, canvasId: 'board' }
  const request = options => page.evaluate(options => window.request({ name: 'wx.previewCanvasDraw', options }), options)
  const scope = await request({ ...addr, scopeId: 'chart', reserve: false, commands: [{ op: 'fillRect', args: [0, 0, 1, 1] }] })
  assert.deepEqual([scope.width, scope.height], [8, 6])
  assert.deepEqual(await page.evaluate(() => window.pixel(0, 0, 'component-board')), [0, 0, 0, 255])
  for (const invalid of [{ op: 'drawImage', args: ['https://invalid.test/image', 0, 0] }, { op: 'constructor', args: [] }]) {
    await assert.rejects(request({ ...addr, reserve: false, commands: [{ op: 'clearRect', args: [0, 0, 10, 10] }, invalid] }), /canvas (image source|command)/)
  }
  assert.equal(await page.evaluate(() => window.assets.length), 1)
  assert.deepEqual(await page.evaluate(() => window.pixel(6, 6)), [0, 255, 0, 255], 'failed batches must be atomic')
  await page.evaluate(() => window.present('replacement'))
  assert.deepEqual(await page.evaluate(() => window.pixel(6, 6)), [0, 0, 0, 0])
  await assert.rejects(request({ ...addr, reserve: true, commands: [] }), /not found/)
  await page.evaluate(() => window.retire())
  await assert.rejects(request({ ...addr, canvasId: 'replacement', reserve: true, commands: [] }), /retired/)
  console.log('Preview Canvas: scoped draw, snapshots, chunked RGBA, real PNG/JPEG, atomic errors and retirement passed')
} finally { await browser.close() }
