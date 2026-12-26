// The embedding document owns the device observations. Only its current,
// accepted WXML document may contribute keyboard input.
const sessions = new WeakMap()
const displays = new WeakMap()

// The presenter refreshes features on each state update. Use the same live
// query lists for probing and observing instead of creating more per frame.
function displaySources(view) {
  let sources = displays.get(view)
  if (sources) return sources
  sources = {}
  if (typeof view.matchMedia === 'function') {
    const states = [['normal', 'normalize'], ['minimized', 'minimize'], ['maximized', 'maximize']]
      .map(([display, state]) => ({ media: view.matchMedia(`(display-state: ${display})`), state }))
    if (states.every(({ media }) => typeof media.addEventListener === 'function')
      && (states.some(({ media }) => media.matches) || view.matchMedia('(display-state: fullscreen)').matches)) sources.states = states
    const dark = view.matchMedia('(prefers-color-scheme: dark)')
    if (typeof dark.addEventListener === 'function' && (dark.matches || view.matchMedia('(prefers-color-scheme: light)').matches)) sources.dark = dark
  }
  displays.set(view, sources)
  return sources
}

export function previewEventFeatures(view) {
  const features = []
  const { states, dark } = displaySources(view)
  if (states) features.push('windowState')
  if (dark) features.push('theme')
  const { virtualKeyboard, connection, audioSession } = view.navigator
  if (typeof virtualKeyboard?.addEventListener === 'function' && Number.isFinite(virtualKeyboard.boundingRect?.height)) features.push('keyboard')
  if (typeof connection?.addEventListener === 'function' && ['slow-2g', '2g', '3g', '4g'].includes(connection.effectiveType)) features.push('networkWeak')
  if (typeof audioSession?.addEventListener === 'function' && ['inactive', 'active', 'interrupted'].includes(audioSession.state)) features.push('audioSession')
  return features
}

function accepted({ document, frame, surface, signal }) {
  return !signal.aborted && frame.ownerDocument === document && frame.isConnected && !frame.inert
    && !frame.hidden && frame.style.visibility !== 'hidden'
    && frame.getAttribute('data-weapp-native-accepted') === 'true' && frame.contentDocument === surface
}

function send(session, api, value) {
  if (sessions.get(session.document) === session && accepted(session)) session.emit('events', { api, value })
}

function observeDisplay(session, view, signal) {
  const { states, dark } = displaySources(view)
  if (dark) {
    let isDark = dark.matches
    dark.addEventListener('change', () => {
      if (dark.matches === isDark) return
      isDark = dark.matches
      send(session, 'wx.onThemeChange', { theme: isDark ? 'dark' : 'light' })
    }, { signal })
  }

  // A hidden tab, loss of focus, ordinary resize or fullscreen video does not
  // prove the OS window has been minimized or maximized.
  if (!states) return
  let previous
  for (const { media, state } of states) {
    if (media.matches) previous = state
    media.addEventListener('change', () => {
      if (!media.matches || previous === state) return
      previous = state
      send(session, 'wx.onWindowStateChange', { state })
    }, { signal })
  }
}

function observeAudio(session, audio, signal) {
  if (!audio?.addEventListener) return
  // Only the browser's AudioSession distinguishes an interruption from pause,
  // buffering, ending playback, or moving the page into the background.
  let interrupted = false
  audio.addEventListener('statechange', () => {
    if (!interrupted && audio.state === 'interrupted') {
      interrupted = true
      send(session, 'wx.onAudioInterruptionBegin', { errMsg: 'onAudioInterruptionBegin:ok' })
    } else if (interrupted && (audio.state === 'active' || audio.state === 'inactive')) {
      interrupted = false
      send(session, 'wx.onAudioInterruptionEnd', { errMsg: 'onAudioInterruptionEnd:ok' })
    }
  }, { signal })
}

function weakNetwork(navigator) {
  // A simulated network label (or offline status) is not a measurement of
  // throughput. Use only the browser's observed effective-speed class.
  const { connection } = navigator
  if (navigator.onLine === false || connection.type === 'none') return
  switch (connection.effectiveType) {
    case 'slow-2g': case '2g': return true
    case '3g': case '4g': return false
  }
}

function observeNetwork(session, navigator, signal) {
  const { connection } = navigator
  if (!connection?.addEventListener) return
  let previous = weakNetwork(navigator)
  connection.addEventListener('change', () => {
    const weakNet = weakNetwork(navigator), old = previous
    previous = weakNet
    if (!session.deviceAllowed || old === undefined || weakNet === undefined || weakNet === old) return
    const networkType = connection.type === 'wifi' ? 'wifi' : connection.type === 'cellular'
      ? (weakNet ? '2g' : connection.effectiveType) : 'unknown'
    send(session, 'wx.onNetworkWeakChange', { networkType, weakNet })
  }, { signal })
}

function focused(session) {
  const { document, frame, surface } = session
  if (!session.deviceAllowed || !accepted(session) || document.hidden || document.activeElement !== frame) return
  const control = surface.activeElement
  if (control?.ownerDocument !== surface || !control.isConnected || control.disabled || control.hidden
    || !control.matches('[data-wc-id][data-wc-tag]') || !control.closest('wx-page:not([data-wc-preparing])')) return
  return control
}

function observeKeyboard(session, keyboard, signal) {
  if (!keyboard?.addEventListener || !keyboard.boundingRect) return
  keyboard.addEventListener('geometrychange', () => {
    const height = keyboard.boundingRect.height
    if (!Number.isFinite(height) || height < 0 || height === session.height) return
    // Closing can follow blur. Only report zero for a keyboard previously
    // observed on this page, never for an editor in the host controls.
    if (height > 0 && !focused(session)?.matches('input, textarea')) return
    session.height = height
    send(session, 'wx.onKeyboardHeightChange', { height })
  }, { signal })
}

function observeKeys(session) {
  const { surface } = session
  const controller = new surface.defaultView.AbortController()
  session.keys = controller
  function key(event) {
    if (!event.isTrusted || event.isComposing || event.keyCode === 229 || event.repeat || event.metaKey || event.ctrlKey
      || !event.key || !event.code || event.key.length > 64 || event.code.length > 64) return
    const target = focused(session)
    // Global wx key listeners deliberately exclude text entry, including
    // passwords, IME composition, rich text editors and embedded web views.
    if (!target || target !== event.target || target.isContentEditable
      || target.closest('input, textarea, select, [contenteditable], [data-wc-tag="editor"], [data-wc-tag="web-view"]')) return
    const { key, code, altKey, shiftKey, timeStamp } = event
    send(session, event.type === 'keydown' ? 'wx.onKeyDown' : 'wx.onKeyUp', { key, code, altKey, shiftKey, timeStamp })
  }
  for (const type of ['keydown', 'keyup']) surface.addEventListener(type, key, { signal: controller.signal })
}

function updateBattery(session, device) {
  const level = device?.batteryLevel, isCharging = device?.batteryCharging, power = device?.isLowPowerModeEnabled
  if (!session.deviceAllowed || !Number.isInteger(level) || level < 0 || level > 100 || typeof isCharging !== 'boolean') {
    session.level = undefined
    return
  }
  const changed = session.level !== undefined && (session.level !== level || session.charging !== isCharging || session.power !== power)
  session.level = level
  session.charging = isCharging
  session.power = power
  if (changed) {
    // Power saving is an independent mode, not a battery percentage threshold.
    const value = { level, isCharging }
    if (typeof power === 'boolean') value.isLowPowerModeEnabled = power
    send(session, 'wx.onBatteryInfoChange', value)
  }
}

export function updatePreviewEvents({ document, frame, pageId, signal, emit, state }) {
  if (signal.aborted) return
  let session = sessions.get(document)
  const surface = frame?.contentDocument
  if (session && session.signal !== signal) {
    retirePreviewEvents(document)
    session = null
  }
  if (!surface?.defaultView || state.currentPageId !== pageId || !accepted({ document, frame, surface, signal })) {
    retirePreviewEvents(document)
    return
  }
  if (!session) {
    const view = document.defaultView, observers = new view.AbortController()
    const stop = () => retirePreviewEvents(document)
    session = { document, signal, observers, stop }
    sessions.set(document, session)
    signal.addEventListener('abort', stop, { once: true })
    observeDisplay(session, view, observers.signal)
    observeAudio(session, view.navigator.audioSession, observers.signal)
    observeNetwork(session, view.navigator, observers.signal)
    observeKeyboard(session, view.navigator.virtualKeyboard, observers.signal)
  }
  session.emit = emit
  session.deviceAllowed = state.permissions?.device === true
  if (!session.deviceAllowed || session.pageId !== pageId) session.height = 0
  if (session.surface !== surface || session.pageId !== pageId) {
    session.keys?.abort()
    session.pageId = pageId
    session.frame = frame
    session.surface = surface
    observeKeys(session)
  }
  updateBattery(session, state.device)
}

export function retirePreviewEvents(document) {
  const session = sessions.get(document)
  if (!session) return
  sessions.delete(document)
  displays.delete(document.defaultView)
  session.signal.removeEventListener('abort', session.stop)
  session.observers.abort()
  session.keys.abort()
}
