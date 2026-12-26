import { previewCommand, retirePreviewCommands } from './preview-commands.mjs'
import { previewAudio, retirePreviewAudio } from './preview-audio.mjs'
import { previewMedia, refreshPreviewMedia, retirePreviewMedia } from './preview-media.mjs'
import { renderPreviewChrome } from './preview-chrome.mjs'

const media = new Set(['wx.getImageInfo', 'wx.compressImage', 'wx.getVideoInfo', 'wx.previewImage', 'wx.previewMedia', 'wx.loadFontFace', 'wx.preloadAssets'])
const maxMediaBytes = 16 * 1024 * 1024

async function loadAsset(src, request, signal) {
  if (typeof src !== 'string' || !src || src.length > 4096) throw new TypeError('invalid media source')
  if (/^https?:\/\//i.test(src)) {
    const url = new URL(src)
    if (url.username || url.password || url.origin === location.origin) throw new Error('invalid external media origin')
    const response = await fetch(url, { credentials: 'omit', redirect: 'error', referrerPolicy: 'no-referrer', signal })
    if (!response.ok || !response.body || Number(response.headers.get('content-length')) > maxMediaBytes) throw new Error('media response unavailable or too large')
    const reader = response.body.getReader(), chunks = []
    let size = 0
    for (;;) {
      const { done, value } = await reader.read()
      if (done) break
      size += value.byteLength
      if (size > maxMediaBytes) { await reader.cancel(); throw new Error('media exceeds preview limit') }
      chunks.push(value)
    }
    return new Blob(chunks, { type: response.headers.get('content-type') || '' })
  }
  // Only declared assets and the Session's virtual file provider are visible.
  const chunks = []
  let offset = 0, size, type
  do {
    const part = await request('asset', { src, offset })
    size ??= part.size
    type ??= part.mime
    if (size !== part.size || size > maxMediaBytes || type !== part.mime) throw new Error('media changed during read')
    const str = atob(part.data)
    if (!str.length || offset + str.length > size) throw new Error('invalid media range')
    const bytes = new Uint8Array(str.length)
    for (let i = 0; i < bytes.length; i++) bytes[i] = str.charCodeAt(i)
    chunks.push(bytes); offset += bytes.length
  } while (offset < size)
  return new Blob(chunks, { type })
}

async function saveAsset(blob, extension, request) {
  if (!blob.size || blob.size > 2304 * 1024) throw new Error('encoded image exceeds preview limit')
  const bytes = new Uint8Array(await blob.arrayBuffer())
  const parts = []
  for (let i = 0; i < bytes.length; i += 8192) parts.push(String.fromCharCode(...bytes.subarray(i, i + 8192)))
  return request('store', { extension, data: btoa(parts.join('')) })
}

// Hold commands until the local resource barrier has confirmed the same page
// as the native recipient. A mirror never executes a command or sends a reply.
export class PreviewWx {
  constructor(surface) {
    this.surface = surface
    this.document = surface.container.ownerDocument
    this.waiting = []
    this.sequence = 0n
  }
  update(state) {
    if (this.session !== state.sessionId || this.epoch !== state.preview?.epoch) {
      this.retire()
      this.session = state.sessionId
      this.epoch = state.preview?.epoch
      this.sequence = 0n
    }
    renderPreviewChrome(this.document, state)
    this.flush()
  }
  retire() {
    this.waiting.length = 0
    if (!this.owner) return
    this.page.abort(); this.owner.abort()
    this.page = this.owner = this.frame = null
    retirePreviewCommands(this.document)
    retirePreviewAudio(this.document)
    retirePreviewMedia(this.document)
  }
  receive(batch) {
    if (!this.surface.isOwner) return
    for (const message of batch?.messages ?? []) {
      if (message.op !== 'view.wx.request' || message.kind !== 'event' || message.sessionId !== this.session) continue
      const command = message.payload
      if (command?.key?.sessionId !== this.session || !command.callId?.startsWith(`${this.session}:`)) continue
      const suffix = command.callId.split(':').at(-1)
      if (!/^\d{1,20}$/.test(suffix) || BigInt(suffix) <= this.sequence) continue
      this.sequence = BigInt(suffix)
      if (this.waiting.length < 64) this.waiting.push(command)
    }
    if (this.waiting.length) this.flush()
  }
  flush() {
    const { surface } = this
    const accepted = surface.client.accepted
    if (!surface.isOwner || !accepted?.inputEnabled || accepted.key.sessionId !== this.session || this.epoch !== surface.preview?.epoch) return
    const frame = surface.container.querySelector('iframe[data-weapp-native-accepted="true"]:not([inert])')
    if (!frame?.contentDocument) return
    const pageId = accepted.key.pageId
    if (this.frame !== frame) {
      if (this.pageId !== pageId && this.page) {
        this.page.abort(); this.page = null
        retirePreviewCommands(this.document)
      }
      this.owner ??= new AbortController()
      this.page ??= new AbortController()
      this.frame = frame; this.pageId = pageId
      refreshPreviewMedia(this.document, frame, pageId)
      renderPreviewChrome(this.document, surface.source)
    }
    for (const command of this.waiting.splice(0)) {
      if (command.key.pageId !== pageId || command.key.surfaceGeneration !== accepted.key.surfaceGeneration) continue
      this.execute(command, frame, pageId).catch(failure => {
        if (!failure?.localCancellation && surface.isOwner) surface.report(failure)
      })
    }
  }
  async execute({ name, options, callId }, frame, pageId) {
    const { surface, session, epoch, document } = this
    const audio = name === 'wx.innerAudioContext'
    const signal = (audio ? this.owner : this.page).signal
    const request = async (operation, body) => {
      const result = await surface.transport.request(`view.wx.${operation}`, { ...body, callId, pageId: audio ? this.pageId : pageId },
        { sessionId: session, hostContext: { previewEpoch: epoch }, signal })
      return result.value
    }
    const context = { name, options, document, frame, pageId, signal,
      emit: (kind, event) => {
        if (audio && kind === 'audio' && !signal.aborted) request('audio', { event }).catch(error => { if (!signal.aborted) surface.report(error) })
      },
      asset: src => loadAsset(src, request, signal),
      store: (blob, ext) => saveAsset(blob, ext, request),
      resize: (width, height) => surface.resizeWindow(width, height, signal),
    }
    let outcome
    try {
      const handler = audio ? previewAudio : media.has(name) ? previewMedia : previewCommand
      const value = await handler(context)
      outcome = { result: typeof value === 'object' || value === undefined ? { errMsg: `${name.slice(3)}:ok`, ...value } : value }
    } catch (error) {
      outcome = { error: { code: error?.code, message: String(error?.message ?? error).slice(0, 2048) } }
    }
    if (!signal.aborted) await request('result', outcome)
  }
}
