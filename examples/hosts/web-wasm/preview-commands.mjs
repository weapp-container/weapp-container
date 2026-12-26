import { aborted, cancelled, record, scopeDomSelector, unsupported } from './dom-presenter-support.mjs'

// The simulator keeps its chrome across DOM publications. Never keep a child
// document in the chrome state after a scroll has finished.
const sessions = new WeakMap()

function session(document) {
  let state = sessions.get(document)
  if (!state) {
    state = {}
    sessions.set(document, state)
  }
  return state
}

function acceptedDocument({ document, frame, signal }) {
  if (signal.aborted || document.hidden || frame.ownerDocument !== document || !frame.isConnected || frame.inert
    || frame.hidden || frame.style.visibility === 'hidden' || frame.getAttribute('data-weapp-native-accepted') !== 'true'
    || !frame.contentDocument?.defaultView) throw cancelled()
  return frame.contentDocument
}

function scrollTarget(surface, start, { selector, scrollTop, offsetTop = 0 }) {
  if (selector === undefined) {
    if (!Number.isFinite(scrollTop)) throw new Error('pageScrollTo requires a finite scrollTop or a selector')
    return scrollTop
  }
  if (typeof selector !== 'string' || !selector.trim() || selector.length > 4096 || !Number.isFinite(offsetTop)) {
    throw new Error('invalid pageScrollTo selector or offsetTop')
  }
  const page = surface.querySelector('wx-page')
  const target = page?.querySelector(scopeDomSelector(selector, page.getAttribute('data-wc-owner')))
  if (!target?.getClientRects().length) throw new Error('pageScrollTo selector did not match a laid-out page node')
  // Browser rectangles already include nested scroll-view offsets. Only undo
  // viewport scrolling; scrolling an ancestor of the target would move it too.
  const top = start + target.getBoundingClientRect().top + offsetTop
  if (!Number.isFinite(top)) throw new Error('invalid pageScrollTo position')
  return top
}

async function scrollPage(ctx, surface) {
  const { document, options, signal } = ctx
  const { duration = 300 } = options
  if (!Number.isFinite(duration) || duration < 0) throw new Error('duration must be finite nonnegative milliseconds')
  const root = surface.scrollingElement
  if (!root) unsupported('page has no browser scroll viewport')
  const start = root.scrollTop
  const target = scrollTarget(surface, start, options)
  const end = Math.max(0, Math.min(target, root.scrollHeight - root.clientHeight))
  const view = document.defaultView
  const state = session(document)
  state.cancelScroll?.()
  if (start === end) return
  // Native document scroll events drive the presenter's geometry owner.
  if (duration === 0 || view.matchMedia('(prefers-reduced-motion: reduce)').matches) {
    root.scrollTop = end
    return
  }

  const started = view.performance.now()
  const pending = Promise.withResolvers()
  let frameId
  const cancel = () => {
    view.cancelAnimationFrame(frameId)
    pending.reject(cancelled())
  }
  const step = now => {
    try {
      if (acceptedDocument(ctx) !== surface) throw cancelled()
      const t = Math.max(0, Math.min(1, (now - started) / duration))
      root.scrollTop = start + (end - start) * t * t * (3 - 2 * t)
      if (t === 1) pending.resolve()
      else frameId = view.requestAnimationFrame(step)
    } catch (error) { pending.reject(error) }
  }
  state.cancelScroll = cancel
  signal.addEventListener('abort', cancel, { once: true })
  document.addEventListener('visibilitychange', cancel)
  try {
    frameId = view.requestAnimationFrame(step)
    await pending.promise
  } finally {
    signal.removeEventListener('abort', cancel)
    document.removeEventListener('visibilitychange', cancel)
    if (state.cancelScroll === cancel) delete state.cancelScroll
  }
}

function focusedEditor({ document, frame }, surface) {
  const editor = surface.activeElement
  if (document.activeElement !== frame || !editor?.matches('input[data-wc-id], textarea[data-wc-id]')) {
    throw new Error('no focused input or textarea in the preview')
  }
  return editor
}

function enableUnloadAlert(document, message) {
  if (typeof message !== 'string' || !message.trim()) throw new Error('message must be a nonempty string')
  const view = document.defaultView
  const state = session(document)
  state.unload?.abort()
  state.unload = new view.AbortController()
  const { signal } = state.unload
  // Browsers choose their own text for a native unload prompt. The simulator
  // back button can present the actual message before dispatching navigation.
  view.addEventListener('beforeunload', event => {
    event.preventDefault()
    event.returnValue = message
  }, { signal })
  document.getElementById('navBack').addEventListener('click', event => {
    if (!view.confirm(message)) {
      event.preventDefault()
      event.stopImmediatePropagation()
    }
  }, { capture: true, signal })
}

function setTopBar(document, text) {
  if (typeof text !== 'string') throw new Error('text must be a string')
  const state = session(document)
  if (!text) {
    state.topBar?.remove()
    delete state.topBar
    return
  }
  // The navigation title is owned by renderChrome and can change independently.
  if (!state.topBar) {
    const bar = document.createElement('div')
    bar.setAttribute('role', 'status')
    bar.dir = 'auto'
    bar.style.cssText = 'line-height:2;text-align:center;white-space:nowrap;overflow:hidden;text-overflow:ellipsis'
    document.getElementById('phoneChrome').prepend(bar)
    state.topBar = bar
  }
  state.topBar.textContent = text
}

function setDebug(document, enabled) {
  if (typeof enabled !== 'boolean') throw new Error('enableDebug must be a boolean')
  const state = session(document)
  if (!enabled) {
    state.removeDebug?.()
    delete state.removeDebug
    return
  }
  if (state.removeDebug) return
  const source = document.getElementById('console')
  if (!source) unsupported('preview console is unavailable')
  const panel = document.createElement('details')
  panel.className = 'card'
  panel.style.cssText = 'position:absolute;right:0;bottom:0;z-index:1;box-sizing:border-box;max-width:100%;max-height:60%;overflow:auto'
  const toggle = document.createElement('summary')
  toggle.textContent = 'Debug console'
  toggle.style.cursor = 'pointer'
  const output = document.createElement('pre')
  output.style.overflowWrap = 'anywhere'
  panel.append(toggle, output)
  // Keep the simulator's console authoritative, and mirror it only while open.
  const update = () => { output.textContent = source.textContent }
  const observer = new document.defaultView.MutationObserver(update)
  panel.ontoggle = () => {
    if (panel.open) {
      update()
      observer.observe(source, { childList: true, characterData: true, subtree: true })
    } else {
      observer.disconnect()
      output.textContent = ''
    }
  }
  document.getElementById('surfaceViewport').append(panel)
  state.removeDebug = () => {
    panel.ontoggle = null
    observer.disconnect()
    panel.remove()
  }
}

export function retirePreviewCommands(document) {
  const state = sessions.get(document)
  if (!state) return
  sessions.delete(document)
  state.cancelScroll?.()
  state.unload?.abort()
  state.topBar?.remove()
  state.removeDebug?.()
}

export async function previewCommand(ctx) {
  const { name, options, document, signal } = ctx
  const surface = acceptedDocument(ctx)
  if (!record(options)) throw new Error('preview command options must be an object')
  switch (name) {
    case 'wx.pageScrollTo':
      await scrollPage(ctx, surface)
      break
    case 'wx.getSelectedTextRange': {
      const { selectionStart: start, selectionEnd: end } = focusedEditor(ctx, surface)
      if (start === null || end === null) unsupported('focused control has no text selection')
      return { start, end }
    }
    case 'wx.hideKeyboard':
      focusedEditor(ctx, surface).blur()
      break
    case 'wx.setWindowSize': {
      const { width, height } = options
      if (!Number.isInteger(width) || width < 1 || width > 4096 || !Number.isInteger(height) || height < 1 || height > 4096) {
        throw new Error('width and height must be integers from 1 to 4096')
      }
      // A successful logical resize can replace the accepted iframe.
      await aborted(ctx.resize(width, height), signal)
      break
    }
    case 'wx.getRendererUserAgent': {
      const ua = surface.defaultView.navigator.userAgent
      if (!ua) unsupported('renderer user agent is unavailable')
      return ua
    }
    case 'wx.openAppAuthorizeSetting': {
      const card = document.getElementById('permissionCard')
      const control = card?.querySelector('input:not(:disabled)')
      if (!control || !card.getClientRects().length) unsupported('preview permission controls unavailable')
      card.scrollIntoView({ block: 'center' })
      control.focus({ preventScroll: true })
      if (document.activeElement !== control) unsupported('unable to open preview permissions')
      break
    }
    case 'wx.setEnableDebug':
      setDebug(document, options.enableDebug)
      break
    case 'wx.enableAlertBeforeUnload':
      enableUnloadAlert(document, options.message)
      break
    case 'wx.disableAlertBeforeUnload':
      sessions.get(document)?.unload?.abort()
      break
    case 'wx.setTopBarText':
      setTopBar(document, options.text)
      break
    default:
      unsupported('unknown preview command')
  }
  return {}
}
