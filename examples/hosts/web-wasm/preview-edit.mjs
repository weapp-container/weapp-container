import { aborted, cancelled, DomViewError, record, unsupported } from './dom-presenter-support.mjs'
import { checkDimensions, imageMetadata } from './preview-media-metadata.mjs'

const active = new WeakMap()
const maxBytes = 16 * 1024 * 1024
const previewEdge = 1024
const cropScales = ['16:9', '9:16', '4:3', '3:4', '5:4', '4:5', '1:1']

function imageRequest(name, options) {
  if (!record(options)) throw new TypeError('image options must be an object')
  const share = name === 'wx.showShareImageMenu', crop = name === 'wx.cropImage'
  if (!share && !crop && name !== 'wx.editImage') unsupported('unknown image action')
  const src = share ? options.path : options.src
  if (typeof src !== 'string' || !src || src.length > 4096 || src.trim() !== src || /[\\\x00-\x1f\x7f]/.test(src)
    || src.startsWith('//') || (/^[a-z][\w+.-]*:/i.test(src) && !src.startsWith('wxfile://')) || /(?:^|\/)\.\.(?:\/|$)/.test(src)) {
    throw new TypeError('a local image path is required')
  }
  if (crop && !cropScales.includes(options.cropScale)) throw new TypeError('invalid cropScale')
  return { src, share, ratio: crop ? options.cropScale : null }
}

async function loadImage(ctx, src, image, signal) {
  const view = ctx.document.defaultView
  const input = await aborted(ctx.asset(src), signal)
  if (!(input instanceof view.Blob) || !input.size || input.size > maxBytes) throw new Error('invalid image size')
  const { format } = await imageMetadata(view, input, false)
  signal.throwIfAborted()
  const mime = `image/${format}`
  const url = view.URL.createObjectURL(input.type === mime ? input : input.slice(0, input.size, mime))
  try {
    image.src = url
    await aborted(image.decode(), signal)
    checkDimensions(image.naturalWidth, image.naturalHeight)
  } finally { view.URL.revokeObjectURL(url) }
}

// The crop is in decoded image pixels, independent of simulator zoom. Only the
// live preview is downsampled; exporting always starts with the original image.
function paint(canvas, image, selection, full) {
  const { x, y, width, height, turns, flip } = selection
  const w = turns % 2 ? height : width, h = turns % 2 ? width : height
  const scale = full ? 1 : Math.min(1, previewEdge / Math.max(w, h))
  const cw = Math.max(1, Math.round(w * scale)), ch = Math.max(1, Math.round(h * scale))
  if (canvas.width !== cw) canvas.width = cw
  if (canvas.height !== ch) canvas.height = ch
  const context = canvas.getContext('2d')
  if (!context) unsupported('Canvas 2D is unavailable')
  context.resetTransform()
  context.clearRect(0, 0, cw, ch)
  context.setTransform((flip ? -cw : cw) / w, 0, 0, ch / h, cw / 2, ch / 2)
  context.rotate(turns * Math.PI / 2)
  context.drawImage(image, x, y, width, height, -width / 2, -height / 2, width, height)
  return `${w} × ${h} px`
}

async function png(canvas) {
  const blob = await new Promise(resolve => canvas.toBlob(resolve, 'image/png'))
  if (!blob?.size || blob.type !== 'image/png' || blob.size > maxBytes) throw new Error('invalid or oversized PNG output')
  return blob
}

function cropControls(controls, canvas, selection, ratio, update) {
  const { width, height } = selection
  const [rw, rh] = ratio.split(':').map(Number)
  // Integer multiples keep the promised ratio exact, even at the edges.
  const largest = Math.floor(Math.min(width / rw, height / rh))
  if (!largest) throw new Error('image is too small for the requested cropScale')
  function slider(text) {
    const label = controls.ownerDocument.createElement('label')
    label.textContent = text
    label.style.cssText = 'display:flex;flex-wrap:wrap;align-items:center;gap:0 8px;min-height:40px'
    const input = controls.ownerDocument.createElement('input')
    input.type = 'range'
    input.min = '0'
    input.style.cssText = 'flex:1;min-width:min(100%,64px);height:36px;margin:0;accent-color:#a8c5fa'
    label.append(input)
    controls.append(label)
    return input
  }
  const size = slider('Crop size'), left = slider('Left'), top = slider('Top')
  size.min = '1'
  size.max = String(largest)
  size.disabled = largest === 1
  function position() {
    selection.x = left.valueAsNumber
    selection.y = top.valueAsNumber
    update()
  }
  function resize(cx, cy) {
    selection.width = size.valueAsNumber * rw
    selection.height = size.valueAsNumber * rh
    size.setAttribute('aria-valuetext', `${selection.width} by ${selection.height} pixels`)
    left.max = String(width - selection.width)
    top.max = String(height - selection.height)
    left.disabled = width === selection.width
    top.disabled = height === selection.height
    // Native ranges clamp both the centred resize and a drag past an edge.
    left.valueAsNumber = Math.round(cx - selection.width / 2)
    top.valueAsNumber = Math.round(cy - selection.height / 2)
    position()
  }
  size.oninput = () => resize(selection.x + selection.width / 2, selection.y + selection.height / 2)
  left.oninput = top.oninput = position
  canvas.style.cursor = 'move'
  let drag
  canvas.onpointerdown = event => {
    if (event.button !== 0 || drag) return
    const rect = canvas.getBoundingClientRect()
    const scale = Math.min(rect.width / selection.width, rect.height / selection.height)
    if (!scale) return
    canvas.setPointerCapture(event.pointerId)
    drag = { id: event.pointerId, x: event.clientX, y: event.clientY, left: selection.x, top: selection.y, scale }
  }
  canvas.onpointermove = event => {
    if (drag?.id !== event.pointerId) return
    left.valueAsNumber = Math.round(drag.left - (event.clientX - drag.x) / drag.scale)
    top.valueAsNumber = Math.round(drag.top - (event.clientY - drag.y) / drag.scale)
    if (left.valueAsNumber !== selection.x || top.valueAsNumber !== selection.y) position()
  }
  canvas.onlostpointercapture = () => { drag = undefined }
  return () => {
    size.valueAsNumber = largest
    resize(width / 2, height / 2)
  }
}

function dialog(document, title, cancel) {
  const node = (tag, style, text = '') => {
    const el = document.createElement(tag)
    el.style.cssText = style
    el.textContent = text
    return el
  }
  const button = (text, primary = false) => {
    const el = node('button', `min-height:40px;min-width:0;max-width:100%;padding:6px 10px;font:inherit;color:white;background:${primary ? '#3867d6' : '#293342'}`, text)
    el.type = 'button'
    return el
  }
  const panel = node('div', 'position:absolute;inset:0;z-index:2;display:flex;flex-direction:column;overflow:auto;overscroll-behavior:contain;overflow-wrap:anywhere;background:#10141c;color:#e9eef6')
  panel.setAttribute('role', 'dialog')
  panel.setAttribute('aria-label', title)
  const bar = 'flex:none;display:flex;align-items:center;justify-content:space-between;flex-wrap:wrap;gap:6px;padding:8px'
  const header = node('div', bar)
  const dismiss = button('Cancel')
  dismiss.onclick = cancel
  header.append(node('strong', '', title), dismiss)
  const stage = node('div', 'position:relative;flex:1;min-height:96px;background:#080b10;overflow:hidden')
  const canvas = node('canvas', 'position:absolute;inset:0;width:100%;height:100%;object-fit:contain;touch-action:none;background:transparent')
  canvas.setAttribute('role', 'img')
  canvas.setAttribute('aria-label', `${title} preview`)
  stage.append(canvas)
  const status = node('div', 'padding:8px 8px 0;text-align:center;color:#c7d2e2;font-variant-numeric:tabular-nums', 'Loading image…')
  status.setAttribute('role', 'status')
  const controls = node('div', 'padding:0 8px;flex:none')
  const actions = node('div', bar)
  panel.append(header, stage, status, controls, actions)
  panel.onkeydown = event => {
    if (event.key === 'Escape') cancel()
    else if (event.key === 'Tab') {
      const items = actions.inert ? [dismiss] : panel.querySelectorAll('button:enabled,input:enabled')
      const first = items[0], last = items[items.length - 1]
      if (event.shiftKey && event.target === first) last.focus()
      else if (!event.shiftKey && event.target === last) first.focus()
      else return
    } else return
    event.preventDefault()
    event.stopPropagation()
  }
  return { panel, canvas, dismiss, status, controls, actions, button }
}

function editor(ctx, ui, image, selection, ratio, commit, signal) {
  const { canvas, controls, status, actions, button } = ui
  const update = () => {
    const dimensions = paint(canvas, image, selection, false)
    if (status.textContent !== dimensions) status.textContent = dimensions
  }
  const reset = button('Reset')
  if (ratio) {
    reset.onclick = cropControls(controls, canvas, selection, ratio, update)
  } else {
    const rotate = button('Rotate 90°'), flip = button('Flip')
    rotate.setAttribute('aria-label', 'Rotate 90° clockwise')
    flip.setAttribute('aria-label', 'Flip horizontally')
    rotate.onclick = () => {
      // Rotation is clockwise in displayed (possibly mirrored) coordinates.
      selection.turns = (selection.turns + (selection.flip ? 3 : 1)) % 4
      update()
    }
    flip.onclick = () => { selection.flip = !selection.flip; update() }
    reset.onclick = () => { selection.turns = 0; selection.flip = false; update() }
    actions.append(rotate, flip)
  }
  reset.onclick()
  actions.append(reset)
  commit(ratio ? 'Apply crop' : 'Save edit', async () => {
    status.textContent = 'Saving image…'
    if (Math.max(selection.width, selection.height) > previewEdge) paint(canvas, image, selection, true)
    const blob = await png(canvas)
    signal.throwIfAborted()
    const tempFilePath = await ctx.store(blob, 'png')
    if (typeof tempFilePath !== 'string' || !tempFilePath.startsWith('wxfile://')) throw new Error('invalid temporary image path')
    return { tempFilePath }
  })
}

async function shareMenu(view, ui, image, selection, commit, signal) {
  // Only hand off the displayed pixels, never a guest-supplied file name,
  // trailing bytes, EXIF location or a mini-program link.
  paint(ui.canvas, image, selection, true)
  const blob = await png(ui.canvas)
  signal.throwIfAborted()
  const { navigator } = view
  const link = ui.panel.ownerDocument.createElement('a')
  const download = 'download' in link
  let files
  if (navigator.share && navigator.canShare && view.File) {
    const candidate = [new view.File([blob], 'image.png', { type: 'image/png' })]
    if (navigator.canShare({ files: candidate })) files = candidate
  }
  if (!download && !files) unsupported('image sharing and downloads are unavailable')
  ui.status.textContent = 'Image only. Mini-program links are not included.'
  if (download) commit('Download image', () => {
    link.download = 'image.png'
    const url = view.URL.createObjectURL(blob)
    link.href = url
    try { link.click() }
    finally { view.setTimeout(() => view.URL.revokeObjectURL(url), 0) }
  }, !files)
  if (files) commit('Share…', () => navigator.share({ files }))
}

export function retirePreviewEdit(document) {
  active.get(document)?.abort()
}

export async function previewEdit(ctx) {
  const { document, frame } = ctx
  if (ctx.signal.aborted) throw cancelled()
  const { src, share, ratio } = imageRequest(ctx.name, ctx.options)
  const surface = frame.closest('#surfaceViewport')
  if (!surface || surface.ownerDocument !== document || !surface.isConnected) throw new Error('preview viewport unavailable')
  if (active.has(document)) throw new Error('another image action is in progress')
  const view = document.defaultView
  const owner = new view.AbortController()
  const signal = view.AbortSignal.any([ctx.signal, owner.signal])
  const ui = dialog(document, share ? 'Share image' : ratio ? `Crop image · ${ratio}` : 'Edit image', () => owner.abort())
  const image = document.createElement('img')
  const prior = document.activeElement
  function close() {
    if (active.get(document) !== owner) return
    active.delete(document)
    signal.removeEventListener('abort', close)
    const focused = ui.panel.contains(document.activeElement)
    ui.panel.remove()
    ui.canvas.width = ui.canvas.height = 0
    image.removeAttribute('src')
    if (focused && !ctx.signal.aborted && prior?.isConnected) prior.focus({ preventScroll: true })
  }
  active.set(document, owner)
  signal.addEventListener('abort', close, { once: true })
  try {
    surface.append(ui.panel)
    ui.dismiss.focus({ preventScroll: true })
    const deadline = view.AbortSignal.any([signal, view.AbortSignal.timeout(15000)])
    try { await loadImage(ctx, src, image, deadline) }
    catch (error) {
      if (deadline.reason?.name === 'TimeoutError') throw new DomViewError('ERR_TIMEOUT', 'image load timed out')
      throw error
    }
    signal.throwIfAborted()
    const selection = { x: 0, y: 0, width: image.naturalWidth, height: image.naturalHeight, turns: 0, flip: false }
    const choice = Promise.withResolvers()
    function commit(label, action, primary = true) {
      const button = ui.button(label, primary)
      button.onclick = async event => {
        if (!event.isTrusted || signal.aborted || ui.actions.inert) return
        ui.controls.inert = ui.actions.inert = ui.canvas.inert = true
        ui.dismiss.focus({ preventScroll: true })
        try { choice.resolve(await action()) }
        catch (error) { choice.reject(error) }
      }
      ui.actions.append(button)
    }
    if (share) await aborted(shareMenu(view, ui, image, selection, commit, signal), signal)
    else editor(ctx, ui, image, selection, ratio, commit, signal)
    const result = await aborted(choice.promise, signal)
    signal.throwIfAborted()
    return share ? {} : result
  } catch (error) {
    if (signal.aborted || error.name === 'AbortError') throw new DomViewError('ERR_CANCELLED', 'cancel')
    throw error
  } finally { close() }
}
