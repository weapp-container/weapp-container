import assert from 'node:assert/strict'
import { existsSync } from 'node:fs'
import test from 'node:test'
import { fileURLToPath, pathToFileURL } from 'node:url'
import { previewEdit } from './preview-edit.mjs'

test('image actions reject nonlocal paths before opening a viewport or resolving assets', async () => {
  const { signal } = new AbortController()
  for (const src of ['//example.com/i', 'https://example.com/i', 'file:///etc/passwd', 'data:image/png;base64,AAAA', 'wxfile://user/../other', 'a\\b', '']) {
    for (const name of ['wx.cropImage', 'wx.editImage', 'wx.showShareImageMenu']) {
      await assert.rejects(previewEdit({ name, options: { src, path: src, cropScale: '1:1' }, signal }), /local image path/)
    }
  }
  await assert.rejects(previewEdit({ name: 'wx.showShareImageMenu', options: { src: '/image.png' }, signal }), /local image path/)
})

test('cropImage refuses absent, malformed and unsupported ratios', async () => {
  for (const cropScale of [undefined, '3:0', '2:2', '1:1;2:1', [16, 9]]) {
    const options = { src: 'wxfile://tmp/input.png', cropScale }
    await assert.rejects(previewEdit({ name: 'wx.cropImage', options, signal: new AbortController().signal }), /invalid cropScale/)
  }
})

const modulePath = process.env.WEAPP_CONTAINER_PLAYWRIGHT_MODULE
const playwright = modulePath ? pathToFileURL(modulePath) : new URL('../../../vendor/weapp-vite/node_modules/playwright/index.mjs', import.meta.url)

test('real browser image actions', {
  skip: !modulePath && !existsSync(playwright) ? 'blocked: provide WEAPP_CONTAINER_PLAYWRIGHT_MODULE with Chromium' : false,
}, async t => {
  const { chromium } = await import(playwright.href)
  const browser = await chromium.launch({ headless: true })
  t.after(() => browser.close())
  const page = await browser.newPage()
  page.setDefaultTimeout(3000)
  await page.route('**/*', route => {
    const url = new URL(route.request().url())
    if (url.origin !== 'https://preview.invalid') return route.abort()
    if (url.pathname === '/') return route.fulfill({ contentType: 'text/html', body: `<!doctype html>
      <button id="start">Start</button><div id="surfaceViewport" style="position:relative;width:300px;height:460px"><iframe></iframe></div>` })
    if (!/^\/[\w-]+\.mjs$/.test(url.pathname)) return route.abort()
    return route.fulfill({ path: fileURLToPath(new URL(`.${url.pathname}`, import.meta.url)), contentType: 'text/javascript' })
  })
  await page.goto('https://preview.invalid/')
  await page.evaluate(async () => {
    const { previewEdit, retirePreviewEdit } = await import('/preview-edit.mjs')
    const canvas = document.createElement('canvas')
    canvas.width = 8
    canvas.height = 4
    const context = canvas.getContext('2d')
    context.fillStyle = 'red'
    context.fillRect(0, 0, 4, 4)
    context.fillStyle = 'blue'
    context.fillRect(4, 0, 4, 4)
    const input = await new Promise(resolve => canvas.toBlob(resolve))
    const files = new Map([['/picture.png', new Blob([input, 'private trailing data'])]])
    const frame = document.querySelector('iframe')
    window.begin = (name, options, pending = false) => {
      document.getElementById('start').focus()
      const controller = new AbortController()
      window.retire = () => retirePreviewEdit(document)
      window.abort = () => controller.abort()
      const source = Promise.withResolvers()
      window.release = () => source.resolve(input)
      window.outcome = previewEdit({ name, options, document, frame, signal: controller.signal,
        asset: async src => pending ? source.promise : files.get(src),
        async store(blob, extension) {
          const path = `wxfile://tmp/${files.size}.${extension}`
          files.set(path, blob)
          return path
        },
      }).catch(error => ({ code: error.code, message: error.message }))
    }
    window.stored = () => files.size - 1
    window.pixels = async () => {
      const { tempFilePath } = await window.outcome
      const blob = files.get(tempFilePath)
      const bitmap = await createImageBitmap(blob)
      canvas.width = bitmap.width
      canvas.height = bitmap.height
      context.drawImage(bitmap, 0, 0)
      bitmap.close()
      const pixel = (x, y) => [...context.getImageData(x, y, 1, 1).data]
      return [blob.type, canvas.width, canvas.height, pixel(0, 0), pixel(canvas.width - 1, canvas.height - 1)]
    }
  })
  const button = name => page.getByRole('button', { name, exact: true })
  const red = [255, 0, 0, 255], blue = [0, 0, 255, 255]
  await t.test('keyboard positioning crops only the selected pixels and returns focus', async () => {
    await page.evaluate(() => window.begin('wx.cropImage', { src: '/picture.png', cropScale: '1:1' }))
    await page.getByRole('slider', { name: 'Left' }).press('End')
    await button('Apply crop').click()
    assert.deepEqual(await page.evaluate(() => window.pixels()), ['image/png', 4, 4, blue, blue])
    assert.equal(await page.evaluate(() => document.activeElement.id), 'start')
  })
  await t.test('a smaller crop can reach the top left without including pixels outside the image', async () => {
    await page.evaluate(() => window.begin('wx.cropImage', { src: '/picture.png', cropScale: '1:1' }))
    for (const name of ['Crop size', 'Left', 'Top']) await page.getByRole('slider', { name }).press('Home')
    await button('Apply crop').click()
    assert.deepEqual(await page.evaluate(() => window.pixels()), ['image/png', 1, 1, red, red])
  })
  await t.test('clockwise rotation swaps axes without changing pixel order', async () => {
    await page.evaluate(() => window.begin('wx.editImage', { src: '/picture.png' }))
    await button('Rotate 90° clockwise').click()
    await button('Save edit').click()
    assert.deepEqual(await page.evaluate(() => window.pixels()), ['image/png', 4, 8, red, blue])
  })
  await t.test('reset discards the transform and a second request cannot replace an open editor', async () => {
    await page.evaluate(() => window.begin('wx.editImage', { src: '/picture.png' }))
    await button('Flip horizontally').click()
    await button('Rotate 90° clockwise').click()
    const conflict = await page.evaluate(async () => {
      const { previewEdit } = await import('/preview-edit.mjs')
      return previewEdit({ name: 'wx.editImage', document, frame: document.querySelector('iframe'),
        signal: new AbortController().signal, options: { src: '/picture.png' } }).catch(error => error.message)
    })
    assert.match(conflict, /in progress/)
    await button('Reset').click()
    await button('Save edit').click()
    assert.deepEqual(await page.evaluate(() => window.pixels()), ['image/png', 8, 4, red, blue])
  })
  await t.test('escape, page abort and retirement do not commit or revive a stale dialog', async () => {
    const writes = await page.evaluate(() => window.stored())
    for (const exit of ['escape', 'abort', 'retire']) {
      await page.evaluate(() => window.begin('wx.editImage', { src: '/picture.png' }, true))
      if (exit === 'escape') await page.keyboard.press('Escape')
      else await page.evaluate(exit => window[exit](), exit)
      assert.equal(await page.evaluate(async () => (await window.outcome).code), 'ERR_CANCELLED')
      await page.evaluate(() => window.release())
      assert.equal(await page.getByRole('dialog').count(), 0)
    }
    assert.equal(await page.evaluate(() => window.stored()), writes)
  })
  await t.test('a trusted download hands off PNG pixels, not trailing data or a guest path', async () => {
    await page.evaluate(() => window.begin('wx.showShareImageMenu', { path: '/picture.png' }))
    const download = button('Download image')
    await download.evaluate(node => node.click())
    const [file] = await Promise.all([page.waitForEvent('download'), download.click()])
    const chunks = []
    for await (const chunk of await file.createReadStream()) chunks.push(chunk)
    const png = Buffer.concat(chunks)
    assert.equal(file.suggestedFilename(), 'image.png')
    assert.equal(png.readUInt32BE(0), 0x89504e47)
    assert.deepEqual([png.readUInt32BE(16), png.readUInt32BE(20)], [8, 4])
    assert.equal(png.includes('private trailing data'), false)
    assert.deepEqual(await page.evaluate(() => window.outcome), {})
  })
})
