import { checkDimensions, imageMetadata, videoFormat, videoMetadata } from './preview-media-metadata.mjs'

const owners = new WeakMap()
const maxBytes = 16 * 1024 * 1024
const maxItems = 32
const record = value => value !== null && typeof value === 'object' && !Array.isArray(value)
const check = (condition, message) => { if (!condition) throw new Error(message) }
const list = value => Array.isArray(value) && value.length > 0 && value.length <= maxItems

function detachFonts(owner) {
  for (const { face } of owner.fonts.values()) owner.frame.contentDocument?.fonts.delete(face)
}

// Presentation commits can replace the accepted iframe without changing the
// page. Keep loaded faces in the session, never in the chrome's own FontFaceSet.
export function refreshPreviewMedia(document, frame, pageId) {
  const owner = owners.get(document)
  if (!owner || (owner.frame === frame && owner.pageId === pageId)) return
  detachFonts(owner)
  if (owner.pageId !== pageId) {
    owner.page.abort()
    owner.page = new document.defaultView.AbortController()
    owner.pageId = pageId
    owner.cache.clear()
    owner.cachedBytes = 0
  }
  owner.frame = frame
  for (const entry of owner.fonts.values()) {
    if (entry.global || entry.pageId === pageId) frame.contentDocument.fonts.add(entry.face)
  }
}

export function retirePreviewMedia(document) {
  const owner = owners.get(document)
  if (!owner) return
  owners.delete(document)
  owner.page.abort()
  detachFonts(owner)
  owner.fonts.clear()
  owner.cache.clear()
}

function operation({ document, frame, pageId, signal, options, asset, store }) {
  signal.throwIfAborted()
  check(record(options), 'invalid media options')
  const view = document.defaultView
  let owner = owners.get(document)
  if (!owner) {
    owner = { frame, pageId, page: new view.AbortController(), cache: new Map(), cachedBytes: 0, fonts: new Map(), fontBytes: 0 }
    owners.set(document, owner)
  } else refreshPreviewMedia(document, frame, pageId)
  return { owner, document, view, options, asset, store, signal: view.AbortSignal.any([signal, owner.page.signal]) }
}

// Browser decoders and FontFace.load have no cancellation argument. Stop this
// continuation immediately; callers release any owned URL/element in finally.
async function pending(signal, promise) {
  let stop
  const cancelled = new Promise((_, reject) => {
    stop = () => reject(signal.reason)
    if (signal.aborted) stop()
    else signal.addEventListener('abort', stop, { once: true })
  })
  try { return await Promise.race([promise, cancelled]) }
  finally { signal.removeEventListener('abort', stop) }
}

function source(value) {
  check(typeof value === 'string' && value.length > 0 && value.length <= 4096 && value.trim() === value && !/[\\\x00-\x1f\x7f]/.test(value), 'invalid media source')
  check(!value.startsWith('//') && (!/^[a-z][\w+.-]*:/i.test(value) || /^(?:https?|wxfile):\/\//i.test(value)), 'unsupported media source')
  return value
}

function fontSource(value) {
  check(typeof value === 'string' && value.length <= 8 * 1024 * 1024, 'invalid font source')
  let src = value.trim()
  if (/^url\(/i.test(src)) {
    check(src.endsWith(')'), 'invalid font URL')
    src = src.slice(4, -1).trim()
    if (src.startsWith('"') || src.startsWith("'")) {
      check(src.endsWith(src[0]), 'invalid quoted font URL')
      src = src.slice(1, -1)
    }
    check(!/["'()]/.test(src), 'a single font URL is required')
  }
  if (!/^data:/i.test(src)) return source(src)
  check(/^data:(?:font\/[\w.-]+|application\/(?:octet-stream|font-[\w.-]+|x-font-[\w.-]+));base64,/i.test(src), 'invalid font data URL')
  return src
}

async function resource(job, src, signal) {
  signal.throwIfAborted()
  const cached = job.owner.cache.get(src)
  if (cached) return cached
  let blob
  if (/^data:/i.test(src)) {
    const binary = job.view.atob(src.slice(src.indexOf(',') + 1))
    const bytes = new job.view.Uint8Array(binary.length)
    for (let i = 0; i < bytes.length; i++) bytes[i] = binary.charCodeAt(i)
    blob = new job.view.Blob([bytes])
  } else {
    if (/^https?:/i.test(src)) {
      const url = new job.view.URL(src)
      check(!url.username && !url.password, 'credentials are not allowed in media URLs')
    }
    // Only the authenticated owner resolver may open a path. In particular no
    // network src, CSS url(), local() or file URL is handed to the browser.
    blob = await pending(signal, job.asset(src))
  }
  check(blob instanceof job.view.Blob && blob.size > 0 && blob.size <= maxBytes, 'empty or oversized media resource')
  return blob
}

function deadline(view, signal) {
  return view.AbortSignal.any([signal, view.AbortSignal.timeout(15000)])
}

async function loadMedia(job, item, signal, inspect = false) {
  const { view, document } = job
  const input = await resource(job, item.url, signal)
  const video = item.type === 'video'
  let bytes, info, mime
  if (video) {
    bytes = new view.DataView(await (inspect ? input : input.slice(0, 12)).arrayBuffer())
    const type = videoFormat(bytes)
    mime = type === 'mov' ? 'video/quicktime' : `video/${type}`
    info = { type }
  } else {
    info = await imageMetadata(view, input, inspect)
    mime = `image/${info.format}`
  }
  signal.throwIfAborted()
  const node = document.createElement(video ? 'video' : 'img')
  const blob = input.type === mime ? input : input.slice(0, input.size, mime)
  const url = view.URL.createObjectURL(blob)
  let poster
  function release() {
    if (video) {
      node.pause()
      node.removeAttribute('poster')
      poster?.release()
    }
    node.removeAttribute('src')
    if (video) node.load()
    view.URL.revokeObjectURL(url)
  }
  try {
    if (video) {
      node.playsInline = true
      node.controls = !inspect
      node.muted = job.options.muted === true
      node.disablePictureInPicture = true
      node.disableRemotePlayback = true
      node.setAttribute('controlslist', 'nodownload nofullscreen noremoteplayback')
      node.preload = inspect ? 'metadata' : 'auto'
      if (item.poster) {
        poster = await loadMedia(job, { url: item.poster, type: 'image' }, signal)
        signal.throwIfAborted()
        node.poster = poster.url
      }
      const ready = new Promise((resolve, reject) => {
        node.onloadedmetadata = () => {
          try { checkDimensions(node.videoWidth, node.videoHeight) }
          catch (error) { reject(error); return }
          if (inspect) resolve()
        }
        if (!inspect) node.onloadeddata = resolve
        node.onerror = () => reject(new Error('video decode failed'))
        node.src = url
      })
      try { await pending(signal, ready) }
      finally { node.onloadedmetadata = node.onloadeddata = node.onerror = null }
      if (inspect) {
        info = videoMetadata(view, bytes, info.type, node.duration)
        info.width = node.videoWidth
        info.height = node.videoHeight
      }
    } else {
      node.draggable = false
      node.src = url
      await pending(signal, node.decode())
      checkDimensions(node.naturalWidth, node.naturalHeight)
    }
    signal.throwIfAborted()
    return { node, url, blob, info, release }
  } catch (error) {
    release()
    throw error
  }
}

async function storeFile(job, blob, extension) {
  check(blob?.size > 0 && blob.size <= maxBytes, 'invalid or oversized output file')
  job.signal.throwIfAborted()
  const path = await pending(job.signal, job.store(blob, extension))
  job.signal.throwIfAborted()
  check(typeof path === 'string' && path.startsWith('wxfile://'), 'invalid temporary file path')
  return path
}

async function compress(job, media) {
  const { compressedWidth, compressedHeight, quality = 80 } = job.options
  const { node, info } = media
  const width = compressedWidth ?? (compressedHeight === undefined ? node.naturalWidth : Math.max(1, Math.round(node.naturalWidth * compressedHeight / node.naturalHeight)))
  const height = compressedHeight ?? Math.max(1, Math.round(node.naturalHeight * width / node.naturalWidth))
  checkDimensions(width, height)
  const canvas = job.document.createElement('canvas')
  canvas.width = width
  canvas.height = height
  const jpeg = info.format === 'jpeg', mime = jpeg ? 'image/jpeg' : 'image/png'
  let output
  try {
    const context = canvas.getContext('2d')
    check(context, 'canvas encoding unavailable')
    context.imageSmoothingQuality = 'high'
    context.drawImage(node, 0, 0, width, height)
    output = await pending(job.signal, new Promise(resolve => canvas.toBlob(resolve, mime, quality / 100)))
    check(output?.type === mime, 'image encoding failed')
  } finally {
    canvas.width = canvas.height = 0
  }
  return { tempFilePath: await storeFile(job, output, jpeg ? 'jpg' : 'png') }
}

async function inspectMedia(job, name) {
  const { src, compressedWidth, compressedHeight, quality } = job.options
  const video = name === 'wx.getVideoInfo', encode = name === 'wx.compressImage'
  if (encode) {
    check(quality === undefined || (Number.isFinite(quality) && quality >= 0 && quality <= 100), 'quality must be between 0 and 100')
    for (const n of [compressedWidth, compressedHeight]) check(n === undefined || (Number.isSafeInteger(n) && n > 0 && n <= 8192), 'invalid compressed dimensions')
  }
  const item = { url: source(src), type: video ? 'video' : 'image' }
  const media = await loadMedia(job, item, deadline(job.view, job.signal), !encode)
  try {
    job.signal.throwIfAborted()
    if (video) return media.info
    if (encode) return await compress(job, media)
    const { width, height, orientation, format } = media.info
    const path = /^https?:/i.test(src) ? await storeFile(job, media.blob, format === 'jpeg' ? 'jpg' : format) : src
    return { width, height, orientation, path, type: format === 'webp' ? 'unknown' : format }
  } finally { media.release() }
}

async function readFont(job, src, family, descriptors, signal) {
  const blob = await resource(job, src, signal)
  const bytes = await blob.arrayBuffer()
  signal.throwIfAborted()
  const face = new job.view.FontFace(family, bytes, descriptors)
  await pending(signal, face.load())
  return { blob, face }
}

async function installFont(job) {
  const { family, desc = {}, global = false, scopes } = job.options
  check(typeof family === 'string' && family.trim() && /^[\p{L}\p{N} ._-]{1,128}$/u.test(family), 'invalid font family')
  check(typeof global === 'boolean' && record(desc), 'invalid font options')
  if (scopes !== undefined) {
    check(list(scopes) && scopes.every(scope => ['webview', 'native', 'skyline'].includes(scope)) && scopes.includes('webview'), 'webview font scope required')
  }
  const { style = 'normal', variant = 'normal', weight = 'normal' } = desc
  check(['normal', 'italic', 'oblique'].includes(style) && ['normal', 'small-caps', 'inherit'].includes(variant)
    && typeof weight === 'string' && /^(?:normal|bold|[1-9]00)$/.test(weight), 'invalid font descriptors')
  const { owner } = job
  const { blob, face } = await readFont(job, fontSource(job.options.source), family, { style, weight, variant }, deadline(job.view, job.signal))
  job.signal.throwIfAborted()
  const key = JSON.stringify([global ? null : owner.pageId, family, style, weight, variant])
  const previous = owner.fonts.get(key)
  const total = owner.fontBytes + blob.size - (previous?.size ?? 0)
  check(total <= maxBytes && (previous || owner.fonts.size < maxItems), 'font budget exceeded')
  const fonts = owner.frame.contentDocument.fonts
  fonts.add(face)
  if (previous) fonts.delete(previous.face)
  owner.fonts.set(key, { face, global, pageId: owner.pageId, size: blob.size })
  owner.fontBytes = total
  return { status: face.status }
}

async function preload(job) {
  const { data } = job.options
  check(list(data), 'invalid asset list')
  const items = data.map(item => {
    check(record(item) && (item.type === 'image' || item.type === 'font'), 'invalid asset type')
    return { type: item.type, url: item.type === 'font' ? fontSource(item.src) : source(item.src) }
  })
  const { owner } = job
  const loaded = new Map()
  let total = 0
  for (const item of items) {
    const signal = deadline(job.view, job.signal)
    let blob
    if (item.type === 'font') {
      const font = await readFont(job, item.url, 'PreviewPreload', {}, signal)
      blob = font.blob
    } else {
      const media = await loadMedia(job, item, signal)
      blob = media.blob
      media.release()
    }
    job.signal.throwIfAborted()
    total += blob.size
    check(total <= maxBytes, 'preload byte limit exceeded')
    // Virtual files are mutable; never let a preload mask a write or deletion.
    if (!/^wxfile:/i.test(item.url)) loaded.set(item.url, blob)
  }
  for (const [src, blob] of loaded) {
    if (owner.cache.has(src)) continue
    while (owner.cachedBytes + blob.size > maxBytes || owner.cache.size >= maxItems) {
      const oldest = owner.cache.keys().next().value
      owner.cachedBytes -= owner.cache.get(oldest).size
      owner.cache.delete(oldest)
    }
    owner.cache.set(src, blob)
    owner.cachedBytes += blob.size
  }
  return {}
}

function previewItems(options, images) {
  const values = images ? options.urls : options.sources
  check(list(values), 'invalid media list')
  for (const key of ['showmenu', 'showBottomActionBar', 'muted']) check(options[key] === undefined || typeof options[key] === 'boolean', `invalid ${key}`)
  check(options.referrerPolicy === undefined || ['origin', 'no-referrer'].includes(options.referrerPolicy), 'invalid referrer policy')
  const items = values.map(item => {
    if (images) return { type: 'image', url: source(item) }
    check(record(item), 'invalid preview item')
    const { type = 'image', url, poster } = item
    check(type === 'video' || type === 'image', 'invalid preview media type')
    return { type, url: source(url), poster: poster === undefined ? undefined : source(poster) }
  })
  let index = options.current
  if (index === undefined || (images && index === '')) index = 0
  else if (images) index = values.indexOf(index)
  check(Number.isSafeInteger(index) && index >= 0 && index < items.length, 'invalid preview selection')
  return { items, index }
}

async function preview(job, images) {
  const { document, view, owner, signal, options } = job
  const { items, index } = previewItems(options, images)
  const surface = owner.frame.closest('#surfaceViewport')
  check(surface, 'preview viewport unavailable')
  owner.close?.()
  const prior = document.activeElement
  const panel = document.createElement('div')
  panel.setAttribute('role', 'dialog')
  panel.setAttribute('aria-label', images ? 'Image preview' : 'Media preview')
  panel.style.cssText = 'position:absolute;inset:0;z-index:1;display:flex;flex-direction:column;overflow:hidden;background:#080b10;color:white'
  const bar = document.createElement('div')
  bar.style.cssText = 'display:flex;align-items:center;justify-content:space-between;flex-wrap:wrap;gap:4px;padding:4px;background:#10141c'
  const button = text => {
    const node = document.createElement('button')
    node.type = 'button'
    node.textContent = text
    node.style.cssText = 'min-height:40px;min-width:40px;padding:6px 10px;background:transparent;color:inherit;font:inherit'
    return node
  }
  const back = button('Previous'), next = button('Next'), dismiss = button('Close')
  const counter = document.createElement('span')
  counter.style.fontVariantNumeric = 'tabular-nums'
  counter.setAttribute('aria-live', 'polite')
  if (items.length > 1) bar.append(back, counter, next)
  bar.append(dismiss)
  const stage = document.createElement('div')
  stage.style.cssText = 'display:grid;place-items:center;grid-template:100% / 100%;flex:1;min-height:0;text-align:center;overflow:hidden'
  stage.setAttribute('aria-live', 'polite')
  panel.append(bar, stage)
  if (options.showmenu === false) panel.addEventListener('contextmenu', event => event.preventDefault())

  let current = index, media, loading = false
  const lifetime = new view.AbortController()
  function close() {
    if (owner.close !== close) return
    owner.close = undefined
    signal.removeEventListener('abort', close)
    lifetime.abort()
    media?.release()
    const focused = panel.contains(document.activeElement)
    panel.remove()
    if (focused && !signal.aborted) (prior?.isConnected ? prior : owner.frame).focus({ preventScroll: true })
  }
  async function show(position) {
    loading = true
    back.disabled = next.disabled = true
    current = position
    counter.textContent = `${current + 1} / ${items.length}`
    media?.release()
    media = undefined
    stage.textContent = 'Loading…'
    try {
      media = await loadMedia(job, items[current], deadline(view, lifetime.signal))
      if (lifetime.signal.aborted) {
        media.release()
        lifetime.signal.throwIfAborted()
      }
      const node = media.node
      if (items[current].type === 'image') node.alt = `Image ${current + 1} of ${items.length}`
      node.style.cssText = 'display:block;width:100%;height:100%;min-width:0;min-height:0;object-fit:contain'
      stage.replaceChildren(node)
    } finally {
      loading = false
      back.disabled = next.disabled = false
    }
  }
  function move(delta) {
    if (loading || items.length < 2) return
    show((current + delta + items.length) % items.length).catch(() => {
      if (!lifetime.signal.aborted) stage.textContent = 'Could not load this item.'
    })
  }
  back.onclick = () => move(-1)
  next.onclick = () => move(1)
  dismiss.onclick = close
  panel.addEventListener('keydown', event => {
    if (event.key === 'Escape') close()
    else if (event.target.tagName !== 'VIDEO' && (event.key === 'ArrowLeft' || event.key === 'ArrowRight')) move(event.key === 'ArrowLeft' ? -1 : 1)
    else return
    event.preventDefault()
    event.stopPropagation()
  })
  owner.close = close
  signal.addEventListener('abort', close, { once: true })
  surface.append(panel)
  dismiss.focus({ preventScroll: true })
  try { await show(index) }
  catch (error) { close(); throw error }
  return {}
}

export async function previewMedia(ctx) {
  const job = operation(ctx)
  switch (ctx.name) {
    case 'wx.getImageInfo':
    case 'wx.compressImage':
    case 'wx.getVideoInfo': return inspectMedia(job, ctx.name)
    case 'wx.previewImage': return preview(job, true)
    case 'wx.previewMedia': return preview(job, false)
    case 'wx.loadFontFace': return installFont(job)
    case 'wx.preloadAssets': return preload(job)
    default: throw new Error('unsupported preview media API')
  }
}
