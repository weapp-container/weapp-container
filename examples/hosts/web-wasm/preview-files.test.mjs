import assert from 'node:assert/strict'
import { resolveObjectURL } from 'node:buffer'
import test from 'node:test'
import { previewFiles, retirePreviewFiles } from './preview-files.mjs'

// Exercise the command boundary with real Files, Blobs, signals and writable
// streams. Native event trust, layout and picker UI require browser verification.
function preview() {
  const controller = new AbortController()
  const saved = new Map()
  const view = { AbortController, AbortSignal, Blob, DataView, URL }
  const document = view.document = { defaultView: view, createElement }
  function createElement(tag) {
    return Object.assign(new EventTarget(), {
      tag, children: [], style: {},
      setAttribute(key, value) { this[key] = value },
      removeAttribute(key) { delete this[key] },
      append(...children) { for (const child of children) { child.parent = this; this.children.push(child) } },
      remove() { this.parent.children.splice(this.parent.children.indexOf(this), 1) },
      contains(target) { return this === target || this.children.some(child => child.contains(target)) },
      focus() { document.activeElement = this },
      getClientRects() { return surface.contains(this) ? [{}] : [] },
    })
  }
  const surface = createElement('div')
  const frame = createElement('iframe')
  frame.closest = () => surface
  frame.focus()
  function find(tag, text, node = surface) {
    if (node.tag === tag && (!text || node.textContent === text)) return node
    for (const child of node.children) {
      const match = find(tag, text, child)
      if (match) return match
    }
  }
  const context = {
    frame, document, signal: controller.signal,
    async store(blob, ext) {
      const path = `wxfile://tmp/${saved.size}.${ext}`
      saved.set(path, blob)
      return path
    },
    async asset(path) {
      assert.ok(saved.has(path), 'unexpected asset read')
      return saved.get(path)
    },
  }
  return { context, view, controller, saved, find, surface,
    run: (name, options) => previewFiles({ ...context, name: `wx.${name}`, options }),
    select(...files) {
      const input = find('input')
      input.files = files
      input.onchange({ isTrusted: true })
      return find('button', 'Share with mini program')
    },
  }
}

const trusted = { isTrusted: true }
const cancelled = { code: 'ERR_CANCELLED' }
const unsupported = { code: 'ERR_UNSUPPORTED_CAPABILITY' }

test('rejects nonlocal, ambiguous and active content paths before resolving bytes', async () => {
  const p = preview()
  let reads = 0
  p.context.asset = () => { reads++; return new Blob(['<script>']) }
  for (const filePath of ['file:///secret', 'https://host/report.txt', '//host/file.txt', 'data:text/plain,hello',
    'C:\\file.txt', '/etc/passwd', 'wxfile://user/../secret', 'wxfile://tmp/%2e%2e/file.txt', 'wxfile://tmp/evil.svg', 'x.html', 'x.js']) {
    await assert.rejects(p.run('openDocument', { filePath }), /invalid|unsupported/)
  }
  await assert.rejects(p.run('openDocument', { filePath: 'wxfile://user/memo.txt', fileType: 'pdf' }), /conflicts/)
  await assert.rejects(p.run('saveFileToDisk', { filePath: 'wxfile://user/memo.txt' }), unsupported)
  await assert.rejects(p.run('chooseMessageFile', { count: 1, type: 'video', extension: ['.svg', 'txt'] }), unsupported)
  assert.equal(reads, 0)
})

test('selection needs explicit approval, preserves content and reports only temporary paths', async () => {
  const p = preview()
  const result = p.run('chooseMessageFile', { count: 2, type: 'file', extension: ['.TXT', 'json'] })
  const share = p.select(new File(['字'], '报告.TXT', { lastModified: 1234500 }), new File(['{}'], 'info.json', { lastModified: 4500 }))
  share.onclick(trusted)
  assert.deepEqual((await result).tempFiles, [
    { name: '报告.TXT', path: 'wxfile://tmp/0.txt', size: 3, time: 1234, type: 'file' },
    { name: 'info.json', path: 'wxfile://tmp/1.json', size: 2, time: 4, type: 'file' },
  ])
  assert.equal(await p.saved.get('wxfile://tmp/0.txt').text(), '字')
  assert.equal(p.surface.children.length, 0)
})

test('a synthetic share cannot start an import or bypass cancellation', async () => {
  const p = preview()
  const result = p.run('chooseMessageFile', { count: 1 })
  const button = p.select(new File(['hello'], 'greeting.txt'))
  button.onclick({ isTrusted: false })
  await new Promise(resolve => setImmediate(resolve))
  p.find('button', 'Cancel').onclick()
  await assert.rejects(result, cancelled)
  assert.equal(p.saved.size, 0)
})

test('mixed local media retain their actual extensions and WeChat file categories', async () => {
  const p = preview()
  const result = p.run('chooseMessageFile', { count: 2 })
  const gif = Buffer.from('R0lGODlhAQABAIAAAAAAAP///ywAAAAAAQABAAACAUwAOw==', 'base64')
  const wav = Buffer.from('524946462600000057415645666d74201000000001000100401f0000803e00000200100064617461020000000000', 'hex')
  p.select(new File([gif], 'pic.gif'), new File([wav], 'audio.wav')).onclick(trusted)
  const { tempFiles } = await result
  assert.deepEqual(tempFiles.map(({ path, type }) => [path, type]), [['wxfile://tmp/0.gif', 'image'], ['wxfile://tmp/1.wav', 'file']])
})

test('native accept hints are not authorization; validate the whole batch before storage', async () => {
  const p = preview()
  for (const [bad, reason] of [
    [new File(['html'], 'unsafe.html'), /match/],
    [new File(['bytes'], '../name.txt'), /name/],
    [new File(['<svg>'], 'fake.png'), /media/],
    [new File(['\0'], 'binary.txt'), /binary/],
    [{ name: 'large.txt', size: 16 * 1024 * 1024 }, /16 MiB/],
  ]) {
    const result = p.run('chooseMessageFile', { count: 2, extension: ['txt', 'png'] })
    p.select(new File(['first'], 'valid.txt'), bad).onclick(trusted)
    await assert.rejects(result, reason)
    assert.equal(p.saved.size, 0)
  }
})

test('navigation cancels a pending import and prevents the next write after a late reply', async () => {
  const p = preview(), started = Promise.withResolvers(), reply = Promise.withResolvers()
  let writes = 0
  p.context.store = () => { writes++; started.resolve(); return reply.promise }
  const result = p.run('chooseMessageFile', { count: 2 })
  p.select(new File(['one'], 'one.txt'), new File(['two'], 'two.txt')).onclick(trusted)
  await started.promise
  p.controller.abort()
  await assert.rejects(result, cancelled)
  reply.resolve('wxfile://tmp/one.txt')
  await reply.promise
  assert.equal(writes, 1)
  assert.equal(p.surface.children.length, 0)
})

test('plain text is never parsed as markup and pages do not split Unicode characters', async () => {
  const p = preview(), filePath = 'wxfile://user/report.txt'
  const first = '<img src="https://outside.invalid">'.padEnd(32767, 'x')
  p.saved.set(filePath, new Blob([first, '\u{20000}end'], { type: 'text/html' }))
  await p.run('openDocument', { filePath })
  assert.equal(p.find('pre').textContent, first)
  p.find('button', 'Next').onclick()
  assert.equal(p.find('pre').textContent, '\u{20000}end')
  retirePreviewFiles(p.context.document)
  assert.equal(p.surface.children.length, 0)
})

test('a failed PDF raster decode closes the viewer and releases its object URL', async () => {
  const p = preview(), filePath = 'wxfile://user/document.pdf'
  p.saved.set(filePath, new Blob(['%PDF-1.7\n%%EOF']))
  const create = p.context.document.createElement
  let url
  p.context.document.createElement = tag => {
    const node = create(tag)
    if (tag === 'img') node.decode = async () => {
      url = node.src
      throw new DOMException('unsupported image', 'EncodingError')
    }
    return node
  }
  await assert.rejects(p.run('openDocument', { filePath }), unsupported)
  assert.match(url, /^blob:/)
  assert.equal(resolveObjectURL(url), undefined)
  assert.equal(p.surface.children.length, 0)
})

async function exportDialog(p, picker) {
  const filePath = 'wxfile://user/notes.txt'
  p.saved.set(filePath, new Blob(['contents']))
  p.view.showSaveFilePicker = picker
  const result = p.run('saveFileToDisk', { filePath })
  await Promise.race([new Promise(resolve => setImmediate(resolve)), result])
  return { button: p.find('button', 'Save as…'), result }
}

test('save opens only on activation and acknowledges the actual bytes only after close', async () => {
  const p = preview(), closing = Promise.withResolvers(), commit = Promise.withResolvers()
  const chunks = []
  let picks = 0, finished = false
  const { button, result } = await exportDialog(p, async () => {
    picks++
    return { name: 'local.txt', createWritable: () => new WritableStream({
      write(chunk) { chunks.push(chunk) },
      close() { closing.resolve(); return commit.promise },
    }) }
  })
  button.onclick({ isTrusted: false })
  assert.equal(picks, 0)
  button.onclick(trusted)
  assert.equal(picks, 1)
  const observed = result.then(() => { finished = true })
  await closing.promise
  assert.equal(finished, false)
  assert.equal(await new Blob(chunks).text(), 'contents')
  commit.resolve()
  await observed
  assert.equal(finished, true)
})

test('a picker that resolves after navigation cannot open a writable destination', async () => {
  const p = preview(), picker = Promise.withResolvers()
  const { button, result } = await exportDialog(p, () => picker.promise)
  button.onclick(trusted)
  p.controller.abort()
  await assert.rejects(result, cancelled)
  let writes = 0
  picker.resolve({ name: 'file.txt', createWritable() { writes++; return new WritableStream() } })
  await picker.promise
  assert.equal(writes, 0)
})

test('rejects unsafe save suffixes, cancelled dialogs and failed writes without reporting native paths', async () => {
  for (const [picker, reason] of [
    [async () => ({ name: 'executable.js', createWritable: () => assert.fail('unsafe write') }), /destination type/],
    [async () => { throw new DOMException('private path', 'AbortError') }, cancelled],
    [async () => ({ name: 'file.txt', createWritable: () => new WritableStream({ close() { throw new Error('private path') } }) }), /^Error: could not save file$/],
  ]) {
    const { button, result } = await exportDialog(preview(), picker)
    button.onclick(trusted)
    await assert.rejects(result, reason)
  }
})
