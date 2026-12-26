import { imageMetadata } from './preview-media-metadata.mjs'

// A transfer owns a single ImageData, never a sequence of independently sampled
// rectangles. 384 KiB of RGBA occupies 512 KiB on the JSON transport.
const chunkBytes = 384 * 1024
const owners = new WeakMap()
let serial = 0n
const check = (condition, message) => { if (!condition) throw new Error(message) }
const cancelled = () => Object.assign(new Error('canvas presentation retired'), { code: 'ERR_CANCELLED' })

function releaseTransfer(owner) {
  if (!owner.transfer) return
  clearTimeout(owner.transfer.timer)
  owner.transfer = null
}

export function retirePreviewCanvas(document) {
  const owner = owners.get(document)
  if (!owner) return
  owners.delete(document)
  owner.controller.abort(cancelled())
  releaseTransfer(owner)
}

export function refreshPreviewCanvas(document, frame, pageId) {
  const previous = owners.get(document)
  if (previous?.frame === frame && previous.pageId === pageId) return
  retirePreviewCanvas(document)
  owners.set(document, { frame, pageId, controller: new AbortController(), transfer: null, busy: false })
}

function active(job) {
  const { document, frame, signal, canvas } = job
  signal.throwIfAborted()
  if (!frame.isConnected || frame.ownerDocument !== document || !frame.matches('iframe[data-weapp-native-accepted="true"]:not([inert])')
    || !frame.contentDocument || (canvas && (!canvas.isConnected || canvas.ownerDocument !== frame.contentDocument))) throw cancelled()
}

function dimensions(width, height) {
  check(Number.isSafeInteger(width) && width > 0 && width <= 4096 && Number.isSafeInteger(height) && height > 0 && height <= 4096
    && width * height <= 4194304, 'invalid or oversized canvas dimensions')
}

function target(job) {
  const { canvasId, scopeId, pageId } = job.options
  check(typeof canvasId === 'string' && canvasId && canvasId.length <= 256, 'invalid canvasId')
  if (pageId !== job.pageId || !(scopeId === null || typeof scopeId === 'string' && scopeId)) throw cancelled()
  let canvas
  // The selector is constant. No id, component selector or DOM reference is
  // accepted from the guest in lieu of a scoped WXML declaration.
  for (const node of job.frame.contentDocument.querySelectorAll('canvas[data-wc-tag="canvas"][canvas-id]')) {
    if (node.getAttribute('canvas-id') !== canvasId || node.getAttribute('data-wc-canvas-scope') !== scopeId) continue
    check(!canvas, 'ambiguous canvasId')
    canvas = node
  }
  check(canvas, 'canvasId not found in this scope')
  dimensions(canvas.width, canvas.height)
  return canvas
}

function rectangle(canvas, options, defaults) {
  const { x = defaults ? 0 : undefined, y = defaults ? 0 : undefined,
    width = defaults ? canvas.width - x : undefined, height = defaults ? canvas.height - y : undefined } = options
  dimensions(width, height)
  check(Number.isSafeInteger(x) && x >= 0 && Number.isSafeInteger(y) && y >= 0
    && x + width <= canvas.width && y + height <= canvas.height, 'canvas rectangle out of bounds')
  return { x, y, width, height }
}

function context(canvas) {
  const paint = canvas.getContext('2d')
  check(paint && !paint.isContextLost?.(), '2D canvas unavailable')
  return paint
}

function encode(view, data, start, end) {
  const parts = []
  for (let i = start; i < end; i += 8192) parts.push(String.fromCharCode(...data.subarray(i, Math.min(i + 8192, end))))
  return view.btoa(parts.join(''))
}

function transfer(job) {
  const { name, canvas, options, owner, view } = job
  const { x, y, width, height } = rectangle(canvas, options, false)
  const { offset = 0, transferId } = options
  const put = name === 'wx.canvasPutImageData'
  let part = owner.transfer
  if (offset === 0) {
    check(transferId === undefined, 'invalid initial canvas transfer')
    // Only one guest operation runs at a time. A new initial request also
    // drops a partial write whose caller was cancelled between chunks.
    releaseTransfer(owner)
    const paint = context(canvas)
    part = { canvas, name, x, y, width, height, offset, id: String(++serial),
      image: put ? paint.createImageData(width, height) : paint.getImageData(x, y, width, height) }
  } else if (!part || part.canvas !== canvas || part.id !== transferId || part.name !== name || part.offset !== offset
    || part.x !== x || part.y !== y || part.width !== width || part.height !== height) throw cancelled()
  const data = part.image.data, end = Math.min(offset + chunkBytes, data.length)
  const result = { offset: end }
  if (put) {
    check(typeof options.data === 'string' && options.data.length === Math.ceil((end - offset) / 3) * 4, 'invalid canvas data length')
    const bytes = view.atob(options.data)
    check(bytes.length === end - offset, 'invalid canvas RGBA bytes')
    for (let i = 0; i < bytes.length; i++) data[offset + i] = bytes.charCodeAt(i)
  } else {
    result.data = encode(view, data, offset, end)
    result.width = width
    result.height = height
  }
  if (end < data.length) {
    part.offset = end
    result.transferId = part.id
    clearTimeout(part.timer)
    part.timer = setTimeout(() => releaseTransfer(owner), 15000)
    owner.transfer = part
  } else {
    releaseTransfer(owner)
    if (put) context(canvas).putImageData(part.image, x, y)
  }
  return result
}

// Decoding and canvas encoding do not take AbortSignal. Stop the continuation
// on retirement, and run the caller's finally block even if a decoder hangs.
async function pending(job, promise) {
  const { signal } = job
  let stop
  const aborted = new Promise((_, reject) => {
    stop = () => reject(signal.reason)
    if (signal.aborted) stop()
    else signal.addEventListener('abort', stop, { once: true })
  })
  try {
    const value = await Promise.race([promise, aborted])
    active(job)
    return value
  } finally { signal.removeEventListener('abort', stop) }
}

function surface(document, width, height) {
  const canvas = document.createElement('canvas')
  canvas.width = width
  canvas.height = height
  return canvas
}

async function exportCanvas(job) {
  const { document, canvas, options } = job
  const { x, y, width, height } = rectangle(canvas, options, true)
  const { destWidth = width, destHeight = height, fileType = 'png', quality = 1 } = options
  dimensions(destWidth, destHeight)
  check((fileType === 'png' || fileType === 'jpg') && Number.isFinite(quality), 'invalid canvas export options')
  const mime = fileType === 'jpg' ? 'image/jpeg' : 'image/png'
  let output = canvas, blob
  try {
    if (width !== canvas.width || height !== canvas.height || destWidth !== width || destHeight !== height) {
      output = surface(document, destWidth, destHeight)
      context(output).drawImage(canvas, x, y, width, height, 0, 0, destWidth, destHeight)
    }
    blob = await pending(job, new Promise(resolve => output.toBlob(resolve, mime, quality > 0 && quality <= 1 ? quality : 1)))
    check(blob?.type === mime && blob.size > 0, 'canvas encoding failed')
  } finally {
    if (output !== canvas) output.width = output.height = 0
  }
  const tempFilePath = await pending(job, job.store(blob, fileType))
  check(typeof tempFilePath === 'string' && tempFilePath.startsWith('wxfile://tmp/'), 'invalid canvas temporary file')
  return { tempFilePath }
}

const paths = new Map([
  ['save', 0], ['restore', 0], ['beginPath', 0], ['closePath', 0], ['stroke', 0], ['fill', 0], ['clip', 0],
  ['moveTo', 2], ['lineTo', 2], ['quadraticCurveTo', 4], ['bezierCurveTo', 6], ['arcTo', 5],
  ['fillRect', 4], ['strokeRect', 4], ['clearRect', 4], ['rect', 4],
  ['translate', 2], ['rotate', 1], ['scale', 2], ['transform', 6], ['setTransform', 6],
])
const settings = new Map([
  ['setLineCap', 'lineCap'], ['setLineJoin', 'lineJoin'], ['setTextAlign', 'textAlign'], ['setTextBaseline', 'textBaseline'],
  ['setGlobalCompositeOperation', 'globalCompositeOperation'], ['setGlobalAlpha', 'globalAlpha'], ['setLineWidth', 'lineWidth'],
  ['setMiterLimit', 'miterLimit'], ['setImageSmoothing', 'imageSmoothingEnabled'],
])
const scalar = value => Number.isFinite(value) && Math.abs(value) <= 1000000
function numeric(args, start = 0, end = args.length) {
  for (let i = start; i < end; i++) check(scalar(args[i]), 'invalid canvas coordinate')
}
function color(paint, key, value) {
  check(typeof value === 'string' && value.length <= 128, 'invalid canvas color')
  // Browsers silently ignore unparseable paints. Distinguish a valid black
  // from an ignored assignment using two distinct initial values.
  paint[key] = '#000000'
  paint[key] = value
  if (paint[key] !== '#000000') return
  paint[key] = '#ffffff'
  paint[key] = value
  check(paint[key] !== '#ffffff', 'invalid canvas color')
}

function command(paint, op, args) {
  const value = args[0]
  if (paths.has(op)) {
    check(args.length === paths.get(op), 'invalid canvas path arguments')
    numeric(args)
    paint[op](...args)
  } else if (settings.has(op)) {
    const key = settings.get(op)
    check(args.length === 1 && typeof value === typeof paint[key], 'invalid canvas setting')
    // Numeric settings can round to native floats; compare enums exactly.
    if (typeof value === 'number') check(scalar(value) && (key === 'globalAlpha' ? value >= 0 && value <= 1 : value > 0), 'invalid canvas setting')
    paint[key] = value
    if (typeof value === 'string') check(paint[key] === value, 'unsupported canvas setting')
  } else if (op === 'arc') {
    check(args.length === 5 || (args.length === 6 && typeof args[5] === 'boolean'), 'invalid canvas arc')
    numeric(args, 0, 5)
    paint.arc(...args)
  } else if (op === 'setFillStyle' || op === 'setStrokeStyle') {
    check(args.length === 1, 'invalid canvas style')
    color(paint, op === 'setFillStyle' ? 'fillStyle' : 'strokeStyle', value)
  } else if (op === 'setFontSize') {
    check(args.length === 1 && scalar(value) && value > 0 && value <= 1024, 'invalid canvas font size')
    paint.font = `${value}px sans-serif`
  } else if (op === 'setLineDash') {
    check(args.length === 2 && Array.isArray(value) && value.length <= 1024 && value.every(n => scalar(n) && n >= 0)
      && scalar(args[1]), 'invalid canvas line dash')
    paint.setLineDash(value)
    paint.lineDashOffset = args[1]
  } else if (op === 'setShadow') {
    check(args.length === 4 && scalar(value) && scalar(args[1]) && scalar(args[2]) && args[2] >= 0 && args[2] <= 128, 'invalid canvas shadow')
    paint.shadowOffsetX = value
    paint.shadowOffsetY = args[1]
    paint.shadowBlur = args[2]
    color(paint, 'shadowColor', args[3])
  } else if (op === 'fillText' || op === 'strokeText') {
    check((args.length === 3 || args.length === 4) && typeof value === 'string' && value.length <= 8192, 'invalid canvas text')
    numeric(args, 1)
    paint[op](...args)
  } else throw new Error('unsupported canvas command')
}

async function drawImage(job, paint, args) {
  const [src, ...coordinates] = args
  check([2, 4, 8].includes(coordinates.length), 'invalid drawImage argument count')
  numeric(coordinates)
  check(typeof src === 'string' && src.length > 0 && src.length <= 4096 && src.trim() === src
    && !/[\\\x00-\x1f\x7f?#]/.test(src) && !src.startsWith('//')
    && (!src.includes(':') || src.startsWith('wxfile://')) && !src.split('/').includes('..'), 'invalid canvas image source')
  const { document, view } = job
  const blob = await pending(job, job.asset(src))
  check(blob instanceof view.Blob && blob.size > 0 && blob.size <= 16 * 1024 * 1024, 'invalid canvas image resource')
  const info = await pending(job, imageMetadata(view, blob, false))
  dimensions(info.width, info.height)
  // No application URL (including SVG, network or file URLs) reaches an image.
  const node = document.createElement('img')
  const url = view.URL.createObjectURL(blob.slice(0, blob.size, `image/${info.format}`))
  try {
    node.src = url
    await pending(job, node.decode())
    dimensions(node.naturalWidth, node.naturalHeight)
    paint.drawImage(node, ...coordinates)
  } finally {
    node.removeAttribute('src')
    view.URL.revokeObjectURL(url)
  }
}

async function draw(job) {
  const { canvas, options, document } = job
  const { commands, reserve } = options
  check(Array.isArray(commands) && commands.length <= 4096 && typeof reserve === 'boolean', 'invalid canvas batch')
  // A failed command or late decode cannot partially clear the visible bitmap.
  // The staging surface also starts each legacy draw with fresh path/style state.
  const stage = surface(document, canvas.width, canvas.height)
  try {
    const paint = context(stage)
    if (reserve) paint.drawImage(canvas, 0, 0)
    let images = 0, depth = 0
    for (const entry of commands) {
      check(typeof entry?.op === 'string' && Array.isArray(entry.args) && entry.args.length <= 9, 'invalid canvas command')
      if (entry.op === 'save') check(++depth <= 256, 'canvas save depth exceeded')
      if (entry.op === 'restore' && depth) depth--
      if (entry.op === 'drawImage') {
        check(++images <= 32, 'canvas image count exceeded')
        await drawImage(job, paint, entry.args)
      } else command(paint, entry.op, entry.args)
    }
    active(job)
    check(!paint.isContextLost?.(), 'canvas bitmap unavailable')
    const output = context(canvas)
    output.save()
    try {
      output.globalCompositeOperation = 'copy'
      output.drawImage(stage, 0, 0)
    } finally { output.restore() }
    return { canvasId: options.canvasId, width: canvas.width, height: canvas.height }
  } finally { stage.width = stage.height = 0 }
}

export async function previewCanvas(ctx) {
  const { document, frame, pageId, options, name } = ctx
  const owner = owners.get(document)
  if (!owner || owner.frame !== frame || owner.pageId !== pageId) throw cancelled()
  check(options && typeof options === 'object' && !Array.isArray(options), 'invalid canvas options')
  check(!owner.busy, 'concurrent canvas operation')
  const view = document.defaultView
  const job = { ...ctx, owner, view }
  active(job)
  job.canvas = target(job)
  if (name === 'wx.canvasGetImageData' || name === 'wx.canvasPutImageData') return transfer(job)
  job.signal = view.AbortSignal.any([ctx.signal, owner.controller.signal, view.AbortSignal.timeout(15000)])
  owner.busy = true
  try {
    if (name === 'wx.previewCanvasDraw') return await draw(job)
    if (name === 'wx.canvasToTempFilePath') return await exportCanvas(job)
    throw new Error('unsupported canvas operation')
  } finally { owner.busy = false }
}
