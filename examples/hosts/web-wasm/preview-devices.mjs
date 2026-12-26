import { BrowserWavRecorder } from './browser-wav-recorder.mjs'

const owners = new WeakMap()
const cancel = reason => Object.assign(new Error(reason), { code: 'ERR_CANCELLED' })
const unavailable = reason => Object.assign(new Error(reason), { code: 'ERR_UNSUPPORTED_CAPABILITY' })
function requireValue(ok, reason) { if (!ok) throw new TypeError(reason) }

// Existence of a constructor does not imply a working sensor. A start call
// additionally waits for the first complete sample from the foreground page.
export function previewFeatures(view, allowDevice) {
  const features = [], nav = view.navigator
  if (typeof view.VideoEncoder?.isConfigSupported === 'function') features.push('videoEncoder')
  if ('pictureInPictureElement' in view.document || 'webkitPresentationMode' in view.HTMLVideoElement.prototype) features.push('pip')
  if (typeof view.showSaveFilePicker === 'function') features.push('save')
  if (typeof nav.share === 'function' && typeof nav.canShare === 'function' && view.File) features.push('share')
  if (!allowDevice || !view.isSecureContext) return features
  if (typeof nav.contacts?.select === 'function' && view.top === view) features.push('contact')
  if (view.AudioWorkletNode && (view.AudioContext || view.webkitAudioContext) && nav.mediaDevices?.getUserMedia) features.push('recorder')
  if (nav.maxTouchPoints > 0) {
    if (view.DeviceMotionEvent) features.push('motion')
    if (view.DeviceOrientationEvent) features.push('orientation')
  }
  return features
}

export function retirePreviewDevices(document) {
  const owner = owners.get(document)
  if (!owner) return
  owners.delete(document)
  owner.controller.abort()
  for (const sensor of owner.sensors.values()) sensor.abort()
  owner.record?.release()
}

function acquire(ctx) {
  const { document, signal } = ctx
  if (signal.aborted || document.hidden) throw cancel('a foreground preview is required')
  let owner = owners.get(document)
  if (owner?.parent !== signal) {
    retirePreviewDevices(document)
    const controller = new AbortController()
    owner = { controller, parent: signal, signal: controller.signal, sensors: new Map() }
    owners.set(document, owner)
    signal.addEventListener('abort', () => retirePreviewDevices(document), { once: true, signal: controller.signal })
    document.addEventListener('visibilitychange', () => {
      if (!document.hidden) return
      if (owner.record) ctx.emit('device', { api: 'wx.getRecorderManager', kind: 'interrupted' })
      retirePreviewDevices(document)
    }, { signal: controller.signal })
  }
  return owner
}

// A request from a guest page is never itself a user gesture. Keep the
// confirmation outside the WXML iframe and invoke the native API in the click.
function confirm(owner, document, title, action) {
  if (owner.prompt) throw cancel('another device prompt is open')
  return new Promise((resolve, reject) => {
    const dialog = document.createElement('dialog'), allow = document.createElement('button'), deny = document.createElement('button')
    const label = document.createElement('p')
    label.textContent = title; allow.textContent = '继续'; deny.textContent = '取消'
    dialog.append(label, deny, allow)
    document.body.append(dialog)
    owner.prompt = dialog
    const timer = setTimeout(() => finish(false), 20000)
    const abort = () => finish(false)
    function finish(grant) {
      if (owner.prompt !== dialog) return
      owner.prompt = null
      clearTimeout(timer)
      owner.signal.removeEventListener('abort', abort)
      dialog.close(); dialog.remove()
      if (!grant || owner.signal.aborted || document.hidden) return reject(cancel('permission denied'))
      try { resolve(action()) } catch (error) { reject(error) }
    }
    allow.onclick = event => { if (event.isTrusted) finish(true) }
    deny.onclick = dialog.oncancel = abort
    owner.signal.addEventListener('abort', abort, { once: true })
    try { dialog.showModal() } catch { finish(false) }
  })
}

const sensors = {
  Accelerometer: ['devicemotion', event => {
    const { x, y, z } = event.accelerationIncludingGravity ?? {}
    return [x, y, z].every(Number.isFinite) && { x: x / 9.80665, y: y / 9.80665, z: z / 9.80665 }
  }],
  Gyroscope: ['devicemotion', event => {
    const { beta, gamma, alpha } = event.rotationRate ?? {}, factor = Math.PI / 180
    return [beta, gamma, alpha].every(Number.isFinite) && { x: beta * factor, y: gamma * factor, z: alpha * factor }
  }],
  DeviceMotionListening: ['deviceorientation', ({ alpha, beta, gamma }) => [alpha, beta, gamma].every(Number.isFinite) && { alpha, beta, gamma }],
  Compass: ['deviceorientation', event => {
    if (Number.isFinite(event.webkitCompassHeading)) return { direction: event.webkitCompassHeading, accuracy: event.webkitCompassAccuracy }
    if (event.absolute && Number.isFinite(event.alpha)) return { direction: (360 - event.alpha) % 360 }
  }],
}

async function observe(ctx, owner, operation, name) {
  const { options, document, emit } = ctx, view = document.defaultView
  const [event, sample] = sensors[name]
  const api = 'wx.on' + name.replace('Listening', '') + 'Change'
  owner.sensors.get(name)?.abort()
  if (operation === 'stop') return
  const interval = new Map([['game', 20], ['ui', 60], ['normal', 200]]).get(options.interval ?? 'normal')
  requireValue(interval, 'invalid sensor interval')
  const sensor = new view.AbortController()
  owner.sensors.set(name, sensor)
  const source = event === 'devicemotion' ? view.DeviceMotionEvent : view.DeviceOrientationEvent
  try {
    const permission = await confirm(owner, document, '允许当前预览读取运动传感器？', () =>
      typeof source.requestPermission === 'function' ? source.requestPermission() : 'granted')
    if (permission !== 'granted' || sensor.signal.aborted) throw cancel('sensor access denied')
    await new Promise((resolve, reject) => {
      let last = -Infinity, busy = false
      const timeout = setTimeout(() => reject(unavailable('sensor supplied no readings')), 3500)
      sensor.signal.addEventListener('abort', () => { clearTimeout(timeout); reject(cancel('sensor stopped')) }, { once: true })
      view.addEventListener(event, reading => {
        if (!reading.isTrusted || document.hidden || busy || reading.timeStamp - last < interval) return
        const value = sample(reading)
        if (!value) return
        clearTimeout(timeout); resolve(); last = reading.timeStamp; busy = true
        Promise.resolve(emit('device', { api, value })).finally(() => { busy = false })
      }, { signal: sensor.signal })
    })
  } catch (error) {
    sensor.abort()
    throw error
  }
}

async function recorder(ctx, owner) {
  const { document, options, store, emit } = ctx, view = document.defaultView
  const { action } = options, api = 'wx.getRecorderManager'
  if (action !== 'start') {
    const record = owner.record
    requireValue(record?.native, 'recording not started')
    const native = record.native
    if (action !== 'stop') {
      requireValue(action === 'pause' ? native.state === 'recording' : action === 'resume' && native.state === 'paused', 'invalid recorder state')
      native[action]()
      return
    }
    if (!record.final) {
      if (record.stopping) throw cancel('recording already stopping')
      record.stopping = true
      native.stop()
      await record.done
    }
    try {
      if (!record.blob || owner.signal.aborted) throw cancel('no recorded audio')
      return { tempFilePath: await store(record.blob, 'wav'), duration: Math.round(native.recordedDurationMs), fileSize: record.blob.size }
    } finally { record.release() }
  }
  if (owner.record) throw cancel('recording already active')
  const { sampleRate = 16000, numberOfChannels: channels = 1, duration = 60000, format = 'wav', audioSource = 'auto' } = options
  if (format !== 'wav' || audioSource !== 'auto' || options.frameSize !== undefined || options.encodeBitRate !== undefined) throw unavailable('only WAV microphone recording without framing is available')
  requireValue([8000,11025,12000,16000,22050,24000,32000,44100,48000].includes(sampleRate) && [1,2].includes(channels)
    && Number.isInteger(duration) && duration > 0 && duration <= 600000 && duration * sampleRate * channels * 2 / 1000 + 44 <= 16777216, 'invalid WAV extent')
  const record = { release() {
    if (owner.record === record) owner.record = null
    clearTimeout(record.timer)
    record.stream?.getTracks().forEach(track => track.stop())
    record.native?.release().catch(error => view.console.error(error))
    record.finish?.()
  } }
  owner.record = record
  try {
    const stream = await confirm(owner, document, '允许当前预览使用麦克风录制 WAV 音频？', () => {
      record.timer = setTimeout(() => record.release(), 8000)
      return view.navigator.mediaDevices.getUserMedia({ audio: true, video: false })
    })
    record.stream = stream
    if (owner.record !== record || owner.signal.aborted || document.hidden) throw cancel('recording cancelled')
    const native = record.native = new BrowserWavRecorder(view, stream, {sampleRate, channels, duration, maxBytes: 16777216})
    record.done = new Promise(resolve => { record.finish = resolve })
    await native.initialize(owner.signal)
    if (owner.record !== record) throw cancel('recorder expired')
    for (const kind of ['start','pause','resume']) native['on' + kind] = () => {
      if (kind === 'start') clearTimeout(record.timer)
      emit('device', { api, kind })
    }
    native.ondataavailable = event => { record.blob = event.data }
    native.onerror = event => {
      if (!record.stopping) emit('device', {api, kind: 'error', value: {errMsg: 'recorder:fail ' + event.error.message}})
      record.release()
    }
    native.onstop = () => {
      record.final = true; record.finish()
      stream.getTracks().forEach(track => track.stop())
      if (record.blob && !record.stopping && owner.record === record) emit('device', {api, kind: 'finished'})
    }
    native.start()
  } catch (error) { record.release(); throw error }
}

export async function previewDevice(ctx) {
  const { document, name, options } = ctx, view = document.defaultView, nav = view.navigator
  if (name === 'wx.checkDeviceSupportHevc') {
    const encoder = view.VideoEncoder
    if (!encoder?.isConfigSupported) throw unavailable('HEVC encoder query unavailable')
    const info = await encoder.isConfigSupported({codec:'hvc1.1.6.L93.B0', width:1280, height:720, bitrate:2000000, framerate:30})
    return { supportHevc: info.supported }
  }
  if (ctx.signal.aborted) throw cancel('retired device operation')
  const owner = acquire(ctx)
  const sensor = /^wx\.(start|stop)(Accelerometer|Gyroscope|Compass|DeviceMotionListening)$/.exec(name)
  if (sensor) return observe(ctx, owner, sensor[1], sensor[2])
  if (name === 'wx.previewRecorder') return recorder(ctx, owner)
  if (name === 'wx.getAvailableAudioSources') {
    const devices = await nav.mediaDevices.enumerateDevices()
    return { audioSources: devices.some(d => d.kind === 'audioinput') ? ['auto'] : [] }
  }
  if (name === 'wx.chooseContact') {
    const contacts = await confirm(owner, document, '从通讯录选择一位联系人？', () => nav.contacts.select(['name','tel'], {multiple:false}))
    const contact = contacts[0]
    if (!contact?.tel?.[0] || owner.signal.aborted) throw cancel('no phone selected')
    return { displayName: contact.name?.[0] ?? '', phoneNumber: contact.tel[0] }
  }
  if (name === 'wx.shareFileMessage' || name === 'wx.shareVideoMessage') {
    const path = name === 'wx.shareVideoMessage' ? options.videoPath : options.filePath
    if (options.thumbPath) throw unavailable('custom video thumbnails require a native share provider')
    requireValue(typeof path === 'string' && !/^https?:/i.test(path), 'local share source required')
    const blob = await ctx.asset(path)
    const filename = options.fileName ?? path.split('/').at(-1)
    requireValue(typeof filename === 'string' && /^[^\\/\x00-\x1f]{1,128}$/.test(filename), 'invalid file name')
    if (name === 'wx.shareVideoMessage') requireValue(/\.(mp4|mov|webm)$/i.test(path), 'video file required')
    const files = [new view.File([blob], filename, {type:blob.type})]
    if (!nav.canShare({files})) throw unavailable('native file sharing unavailable')
    await confirm(owner, document, `通过系统分享 ${filename}？`, () => nav.share({ files }))
    return
  }
  throw unavailable('invalid device command')
}
