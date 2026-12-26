import { aborted, canonical, DomViewError, record, unsupported } from './dom-presenter-support.mjs'
import { checkDimensions, imageMetadata, videoFormat } from './preview-media-metadata.mjs'

const dialogs = new WeakMap()
const maxBytes = 16 * 1024 * 1024
const formats = new Map([
  ['jpg', 'image/jpeg'], ['jpeg', 'image/jpeg'], ['png', 'image/png'], ['gif', 'image/gif'], ['webp', 'image/webp'],
  ['wav', 'audio/wav'], ['mp3', 'audio/mpeg'], ['m4a', 'audio/mp4'],
  ['mp4', 'video/mp4'], ['mov', 'video/quicktime'], ['webm', 'video/webm'],
  ['txt', 'text/plain'], ['json', 'application/json'], ['pdf', 'application/pdf'],
  // User-selected Office archives are opaque imports, never rendered or exported.
  ['docx', 'application/zip'], ['xlsx', 'application/zip'], ['pptx', 'application/zip'],
])
const check = (condition, message) => { if (!condition) throw new Error(message) }
const cancel = () => new DomViewError('ERR_CANCELLED', 'cancel')
const extensionOf = name => name.includes('.') ? name.slice(name.lastIndexOf('.') + 1).toLowerCase() : ''
const unsafeName = /[\u202a-\u202e\u2066-\u2069]/

function fileType(extension) {
  const mime = formats.get(extension)
  if (mime.startsWith('image/')) return 'image'
  if (mime.startsWith('video/')) return 'video'
  return 'file'
}

function selection({ count, type = 'all', extension }) {
  check(Number.isSafeInteger(count) && count >= 1 && count <= 100, 'count must be between 1 and 100')
  check(['all', 'image', 'video', 'file'].includes(type), 'invalid selection type')
  let filters
  if (extension !== undefined) {
    check(Array.isArray(extension) && extension.length > 0 && extension.length <= 100, 'invalid extension list')
    filters = new Set(extension.map(value => {
      check(typeof value === 'string' && /^\.?[a-z0-9]{1,16}$/i.test(value), 'invalid file extension')
      return value.replace(/^\./, '').toLowerCase()
    }))
  }
  const allowed = [...formats.keys()].filter(ext => (type === 'all' || type === fileType(ext)) && (!filters || filters.has(ext)))
  if (!allowed.length) unsupported('no supported file types in selection')
  return { count, allowed }
}

function source({ filePath, fileType: hint, showMenu }, viewer) {
  check(typeof filePath === 'string' && filePath.length <= 4096 && filePath.trim() === filePath
    && !unsafeName.test(filePath) && !filePath.includes('%') && canonical(filePath.replace(/^wxfile:\/\//, '')), 'invalid local file path')
  if (filePath.startsWith('wxfile://')) check(/^wxfile:\/\/(?:tmp|temp|user|saved)\//.test(filePath), 'invalid virtual file path')
  const name = filePath.slice(filePath.lastIndexOf('/') + 1)
  let extension = extensionOf(name)
  if (name.includes('.') && !formats.has(extension)) unsupported('unsupported file extension')
  if (viewer) {
    check(showMenu === undefined || typeof showMenu === 'boolean', 'invalid showMenu')
    if (hint !== undefined) {
      check(typeof hint === 'string' && formats.has(hint.toLowerCase()), 'invalid fileType')
      check(!extension || formats.get(extension) === formats.get(hint.toLowerCase()), 'fileType conflicts with file name')
      extension = hint.toLowerCase()
    }
  }
  if (formats.get(extension) === 'application/zip') unsupported('Office documents are import only')
  if (viewer && extension && /^(audio|video)\//.test(formats.get(extension))) unsupported('no safe viewer for this document')
  return { name, extension }
}

// Extensionless temp/<digest> files originate in the simulator's media picker
// and download service. Sniff only inert types and never reuse a supplied MIME.
async function inspect(view, blob, extension) {
  check(blob instanceof view.Blob && blob.size > 0 && blob.size <= maxBytes, 'empty or oversized file')
  if (extension && fileType(extension) === 'image') {
    const { format } = await imageMetadata(view, blob, false)
    check(formats.get(extension) === `image/${format}`, 'image type mismatch')
    return { extension }
  }
  if (extension === 'txt' || extension === 'json') return { extension, text: await readText(blob) }
  const bytes = await blob.slice(0, 16).arrayBuffer()
  const header = String.fromCharCode(...new Uint8Array(bytes))
  if (!extension && /^(?:\xff\xd8|\x89PNG|GIF8|RIFF....WEBP)/s.test(header)) {
    const { format } = await imageMetadata(view, blob, false)
    return { extension: format }
  }
  let actual
  if (header.startsWith('%PDF-')) {
    check(/^%PDF-\d\.\d/.test(header) && (await blob.slice(-1024).text()).includes('%%EOF'), 'invalid PDF')
    actual = 'pdf'
  } else if (header.startsWith('RIFF') && header.slice(8, 12) === 'WAVE') actual = 'wav'
  else if (header.startsWith('ID3') || /^\xff[\xe0-\xff]/.test(header)) actual = 'mp3'
  else if (header.slice(4, 8) === 'ftyp' && (extension === 'm4a' || header.slice(8, 12) === 'M4A ')) actual = 'm4a'
  else if (header.slice(4, 8) === 'ftyp' || header.startsWith('\x1aE\xdf\xa3')) actual = videoFormat(new view.DataView(bytes))
  else if (formats.get(extension) === 'application/zip' && header.startsWith('PK\x03\x04')) actual = extension
  else if (!extension) return { extension: 'txt', text: await readText(blob) }
  check(actual && (!extension || actual === extension), 'unsupported or mismatched file content')
  return { extension: actual }
}

async function readText(blob) {
  const text = new TextDecoder('utf-8', { fatal: true }).decode(await blob.arrayBuffer())
  check(!text.includes('\0'), 'binary file is not text')
  return text
}

export function retirePreviewFiles(document) {
  dialogs.get(document)?.controller.abort()
}

function dialog({ document, frame, signal: page }, title, viewer) {
  const surface = frame.closest('#surfaceViewport')
  check(surface, 'preview viewport unavailable')
  const prior = dialogs.get(document)
  check(!prior || prior.viewing, 'a file dialog is already open')
  retirePreviewFiles(document)
  const view = document.defaultView
  const controller = new view.AbortController()
  const signal = view.AbortSignal.any([page, controller.signal])
  const previous = document.activeElement
  function element(tag, text, style) {
    const node = document.createElement(tag)
    if (text) node.textContent = text
    if (style) node.style.cssText = style
    return node
  }
  function button(text) {
    const node = element('button', text, 'min-height:40px;min-width:40px;font:inherit')
    node.type = 'button'
    return node
  }
  const panel = element('div', '', 'position:absolute;inset:0;z-index:2;display:flex;flex-direction:column;overflow:auto;background:#080b10;color:white;overflow-wrap:anywhere')
  panel.setAttribute('role', 'dialog')
  panel.setAttribute('aria-label', title)
  const bar = element('div', '', 'display:flex;align-items:center;justify-content:space-between;flex-wrap:wrap;gap:4px;padding:4px 4px 4px 12px;background:#10141c')
  const close = button(viewer ? 'Close' : 'Cancel')
  close.style.background = 'transparent'
  close.onclick = () => controller.abort()
  bar.append(element('strong', title), close)
  const stage = element('div', '', 'display:flex;flex-direction:column;align-items:stretch;gap:12px;padding:12px;flex:1;min-height:0;overflow:auto')
  const status = element('div', 'Loading…', 'flex:none;max-height:4em;overflow:auto')
  status.setAttribute('role', 'status')
  stage.append(status)
  panel.append(bar, stage)
  panel.addEventListener('keydown', event => {
    if (event.key !== 'Escape') return
    event.stopPropagation()
    event.preventDefault()
    controller.abort()
  })
  const owner = { controller, signal, view, stage, status, element, button, viewing: false }
  dialogs.set(document, owner)
  signal.addEventListener('abort', () => {
    dialogs.delete(document)
    const focused = panel.contains(document.activeElement)
    panel.remove()
    if (focused && !page.aborted) (previous?.isConnected ? previous : frame).focus({ preventScroll: true })
  }, { once: true })
  surface.append(panel)
  close.focus({ preventScroll: true })
  return owner
}

// Call the picker directly in a trusted activation, not after an RPC or an
// awaited continuation. A detached/replaced panel cannot start another job.
function action(job, label, run) {
  const button = job.button(label)
  const pending = Promise.withResolvers()
  button.onclick = event => {
    if (!event.isTrusted || job.signal.aborted || button.disabled || !button.getClientRects().length || job.view.document.hidden) return
    button.disabled = true
    run().then(pending.resolve, pending.reject)
  }
  job.stage.append(button)
  return { button, promise: pending.promise }
}

async function importFiles(job, store, files, allowed, count) {
  check(files.length > 0 && files.length <= count, 'invalid number of selected files')
  let bytes = 0
  const batch = []
  for (const file of files) {
    const { name, size } = file
    check(canonical(name) && !name.includes('/') && !unsafeName.test(name) && name.length <= 255, 'invalid file name')
    const extension = extensionOf(name)
    check(allowed.includes(extension), 'file does not match selection')
    bytes += size
    check(bytes <= maxBytes, 'selection exceeds 16 MiB')
    batch.push({ file, extension })
  }
  // No part of an invalid selection is handed to the virtual file provider.
  for (const { file, extension } of batch) {
    await inspect(job.view, file, extension)
    job.signal.throwIfAborted()
  }
  const tempFiles = []
  for (const { file, extension } of batch) {
    const path = await store(file, extension)
    job.signal.throwIfAborted()
    check(typeof path === 'string' && /^wxfile:\/\/tmp\/[\w.-]+$/.test(path) && extensionOf(path) === extension, 'invalid temporary file path')
    tempFiles.push({ path, name: file.name, size: file.size, time: Math.floor(file.lastModified / 1000), type: fileType(extension) })
  }
  return { tempFiles }
}

function choose(job, store, { allowed, count }) {
  const { element, stage, status } = job
  status.textContent = `Share up to ${count} local ${count === 1 ? 'file' : 'files'} with this mini program (16 MiB total).`
  const input = element('input', '', 'max-width:100%;min-height:40px;font:inherit')
  input.type = 'file'
  input.multiple = count > 1
  input.accept = allowed.map(ext => `.${ext}`).join(',')
  input.setAttribute('aria-label', 'Choose local files')
  input.onclick = event => { if (!event.isTrusted) event.preventDefault() }
  input.oncancel = () => job.controller.abort()
  stage.append(element('div', allowed.join(', '), 'color:#acbbce'), input)
  const share = action(job, 'Share with mini program', async () => {
    input.disabled = true
    status.textContent = 'Importing files…'
    return importFiles(job, store, input.files, allowed, count)
  })
  share.button.disabled = true
  input.onchange = event => {
    if (!event.isTrusted || input.disabled) return
    const valid = input.files.length > 0 && input.files.length <= count
    share.button.disabled = !valid
    status.textContent = valid ? `${input.files.length} selected. Share these files with the mini program?` : `Select between 1 and ${count} files.`
  }
  return share.promise
}

function showText(job, text) {
  const { stage, element, button } = job
  const pre = element('pre', '', 'flex:1;max-height:none;min-height:0;white-space:pre-wrap;overflow:auto;overflow-wrap:anywhere')
  pre.tabIndex = 0
  pre.dir = 'auto'
  stage.append(pre)
  // Keep large text files out of a single layout pass without truncating them.
  const size = 32768
  if (text.length <= size) { pre.textContent = text; return }
  const bar = element('div', '', 'display:flex;align-items:center;justify-content:space-between;gap:4px;flex-wrap:wrap')
  const back = button('Previous'), next = button('Next'), page = element('span')
  page.setAttribute('aria-live', 'polite')
  const pages = Math.ceil(text.length / size)
  const offset = i => /[\udc00-\udfff]/.test(text[i * size]) ? i * size - 1 : i * size
  let index = 0
  function show(position) {
    index = position
    pre.textContent = text.slice(offset(index), offset(index + 1))
    pre.scrollTop = 0
    back.disabled = index === 0
    next.disabled = index === pages - 1
    page.textContent = `${index + 1} / ${pages}`
  }
  back.onclick = () => show(index - 1)
  next.onclick = () => show(index + 1)
  bar.append(back, page, next)
  stage.append(bar)
  show(0)
}

async function open(job, blob, { extension, text }, name, showMenu) {
  const { stage, status, element, view, signal } = job
  if (!showMenu) stage.addEventListener('contextmenu', event => event.preventDefault())
  status.textContent = name
  if (text !== undefined) return showText(job, text)
  const pdf = extension === 'pdf'
  if (!pdf && fileType(extension) !== 'image') unsupported('no safe viewer for this document')
  // Some WebKit hosts can rasterize a PDF's first page as a passive image.
  // Never load an untrusted document as HTML, an iframe, or a PDF plug-in.
  if (pdf) status.textContent = `PDF · First page only · ${name}`
  const image = element('img', '', 'display:block;object-fit:contain;min-height:0;min-width:0;flex:1;width:100%')
  image.alt = pdf ? `First page of ${name}` : name
  image.draggable = false
  const url = view.URL.createObjectURL(blob.slice(0, blob.size, formats.get(extension)))
  try {
    image.src = url
    await aborted(image.decode(), view.AbortSignal.any([signal, view.AbortSignal.timeout(15000)]))
    checkDimensions(image.naturalWidth, image.naturalHeight)
    signal.throwIfAborted()
    stage.append(image)
  } catch (error) {
    image.removeAttribute('src')
    if (pdf && !signal.aborted) unsupported('safe PDF raster preview unavailable')
    throw error
  } finally { view.URL.revokeObjectURL(url) }
}

function save(job, blob, extension, name) {
  const { view, signal, status } = job
  const suggestedName = /^[\p{L}\p{N} _-]{1,80}\.[a-z0-9]+$/iu.test(name) ? name : `preview.${extension}`
  status.textContent = `${suggestedName} · ${blob.size.toLocaleString()} bytes`
  return action(job, 'Save as…', async () => {
    let handle
    try {
      handle = await view.showSaveFilePicker({ suggestedName, excludeAcceptAllOption: true,
        types: [{ description: `${extension.toUpperCase()} file`, accept: { [formats.get(extension)]: [`.${extension}`] } }] })
    } catch (error) {
      if (error.name === 'AbortError') throw cancel()
      throw new Error('file picker unavailable or denied')
    }
    signal.throwIfAborted()
    check(extensionOf(handle.name) === extension, 'save destination type mismatch')
    status.textContent = 'Saving file…'
    try {
      const writable = await handle.createWritable()
      // pipeTo closes on success and aborts uncommitted writes on retirement.
      await blob.stream().pipeTo(writable, { signal })
    } catch {
      if (signal.aborted) throw cancel()
      throw new Error('could not save file')
    }
    return {}
  }).promise
}

export async function previewFiles(ctx) {
  const { document, name, options, signal } = ctx
  if (signal.aborted) throw cancel()
  check(record(options), 'invalid file options')
  const picker = name === 'wx.chooseMessageFile', viewer = name === 'wx.openDocument'
  if (!picker && !viewer && name !== 'wx.saveFileToDisk') unsupported('unknown file API')
  if (!picker && !viewer && typeof document.defaultView.showSaveFilePicker !== 'function') unsupported('save file picker unavailable')
  const request = picker ? selection(options) : source(options, viewer)
  const job = dialog(ctx, picker ? 'Choose local files' : viewer ? 'Document preview' : 'Save file to disk', viewer)
  try {
    if (picker) return await aborted(choose(job, ctx.store, request), job.signal)
    const blob = await aborted(ctx.asset(options.filePath), job.signal)
    job.signal.throwIfAborted()
    const details = await aborted(inspect(job.view, blob, request.extension), job.signal)
    job.signal.throwIfAborted()
    if (!viewer) return await aborted(save(job, blob, details.extension, request.name), job.signal)
    await open(job, blob, details, request.name, options.showMenu)
    job.signal.throwIfAborted()
    job.viewing = true
    return {}
  } catch (error) {
    if (job.signal.aborted) throw cancel()
    throw error
  } finally {
    if (!job.viewing) job.controller.abort()
  }
}
