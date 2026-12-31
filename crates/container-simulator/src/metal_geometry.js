// Main-frame page world, installed at document start or by an embedded
// native view after the page's ready event. Only the simulator's accepted DOM
// candidate (or the game screen) can supply geometry. No frame data crosses JS.
(() => {
  'use strict'
  const bridge = globalThis.webkit?.messageHandlers?.weappMetal
  if (!bridge || window !== window.top) return
  globalThis.__weappMetalDetach?.()
  const lifetime = new AbortController()
  const { signal } = lifetime

  const fields = ['sessionId', 'pageId', 'documentRevision', 'presentationRevision', 'surfaceGeneration', 'profile']
  const selector = 'canvas[data-wc-canvas-type="webgl"]'
  const corners = ['borderTopLeftRadius', 'borderTopRightRadius', 'borderBottomLeftRadius', 'borderBottomRightRadius']
  const styleOf = node => node.ownerDocument.defaultView.getComputedStyle(node)
  const outer = { x: 0, y: 0, sx: 1, sy: 1 }
  let lastMessage, queued, suspended = false, child, childEvents, canvases

  function publish(key, items, paused = false) {
    const message = JSON.stringify(paused ? { key: null, items: [], paused: true } : { key, items })
    if (message === lastMessage) return
    bridge.postMessage(message)
    lastMessage = message
  }

  function acceptedFrame(surface, host) {
    const client = surface.client, accepted = client?.accepted
    if (!surface.online || !surface.isOwner || surface.closed || !client?.online || client.closed || !accepted?.inputEnabled
      || surface.container !== host || host.hidden || host.inert) return
    const { key } = accepted, { presenter } = client, entry = presenter.currentEntry
    if (!entry || entry.candidate !== presenter.current || !presenter.interactive(entry)
      || key.profile !== 'webview' || key.sessionId !== state.sessionId || key.pageId !== state.currentPageId
      || !fields.every(name => typeof key[name] === 'string' && key[name] === entry.key[name])) return
    const frame = entry.candidate.iframe
    if (!frame?.isConnected || frame.ownerDocument !== document || frame.parentElement !== host || frame.inert || frame.hidden
      || frame.getAttribute('data-weapp-native-accepted') !== 'true'
      || frame.style.visibility !== 'visible' || frame.style.pointerEvents !== 'auto') return
    return frame
  }

  function intersect(clip, box, x = true, y = true) {
    if (x) {
      clip.left = Math.max(clip.left, box.left)
      clip.right = Math.min(clip.right, box.right)
    }
    if (y) {
      clip.top = Math.max(clip.top, box.top)
      clip.bottom = Math.min(clip.bottom, box.bottom)
    }
    return clip.right > clip.left && clip.bottom > clip.top
  }

  function boxInView(node, space) {
    const r = node.getBoundingClientRect()
    return { left: space.x + r.left * space.sx, right: space.x + r.right * space.sx,
      top: space.y + r.top * space.sy, bottom: space.y + r.bottom * space.sy }
  }

  function supported(style, scale) {
    if (style.transform !== 'none') {
      const m = new DOMMatrixReadOnly(style.transform)
      if (!m.is2D || m.a <= 0 || m.d <= 0 || m.b !== 0 || m.c !== 0) return false
      scale.sx *= m.a
      scale.sy *= m.d
    }
    if (Number(style.opacity) !== 1 || style.mixBlendMode !== 'normal' || style.clip && style.clip !== 'auto'
      || style.zoom && style.zoom !== 'normal' && Number(style.zoom) !== 1) return false
    for (const name of ['filter', 'backdropFilter', 'webkitBackdropFilter', 'clipPath', 'maskImage', 'webkitMaskImage',
      'perspective', 'rotate', 'scale', 'offsetPath']) {
      if (style[name] && style[name] !== 'none') return false
    }
    return true
  }

  // The native mask rounds the full canvas, not the visible slice. A rounded
  // scrollport is harmless if none of the visible slice reaches its corners.
  function radiusOf(style, box, sx, sy) {
    const value = style.borderTopLeftRadius
    if (!corners.every(name => style[name] === value)) return null
    if (value === '0px') return 0
    if (!/^\d+(?:\.\d+)?(?:px|%)$/.test(value)) return null
    const w = box.right - box.left, h = box.bottom - box.top
    const size = parseFloat(value), percent = value.endsWith('%')
    const rx = percent ? w * size / 100 : size * sx, ry = percent ? h * size / 100 : size * sy
    if (Math.abs(rx - ry) > 0.001) return null
    return Math.min(rx, w / 2, h / 2)
  }

  function mergeMask(path, { box, radius }, bounds) {
    if (radius === null) return false
    if (box.left === bounds.left && box.right === bounds.right && box.top === bounds.top && box.bottom === bounds.bottom) {
      path.radius = Math.max(path.radius, radius)
      return true
    }
    const { clip } = path
    const dx = Math.max(0, radius - Math.min(clip.left - box.left, box.right - clip.right))
    const dy = Math.max(0, radius - Math.min(clip.top - box.top, box.bottom - clip.bottom))
    return dx * dx + dy * dy <= radius * radius
  }

  // Both documents use client coordinates, already adjusted for their own
  // scrolling. Only the iframe viewport introduces a coordinate conversion.
  function measure(target, space, path, frame) {
    const bounds = boxInView(target, space)
    if (!intersect(path.clip, bounds)) return
    // offsetWidth/Height round to integers. Their ratio to a fractional CSS
    // box must not turn the simulator's circular corners into an ellipse.
    const chain = [], scale = { sx: space.sx, sy: space.sy }
    for (let node = target; node; node = node.parentElement) chain.push(node)
    for (let i = chain.length - 1; i >= 0; i--) {
      const node = chain[i], style = styleOf(node)
      if (node.hidden || style.display === 'none' || style.contentVisibility === 'hidden' || Number(style.opacity) === 0
        || node === target && style.visibility !== 'visible') return
      if (style.display === 'contents') continue
      if (!supported(style, scale)) path.eligible = false
      const x = style.overflowX !== 'visible', y = style.overflowY !== 'visible'
      if (node !== target && !x && !y) continue
      const box = node === target ? bounds : boxInView(node, space)
      const { sx, sy } = scale
      let radius = radiusOf(style, box, sx, sy)
      if (node === target) {
        if (style.pointerEvents === 'none' || style.objectFit !== 'fill'
          || parseFloat(style.paddingLeft) || parseFloat(style.paddingRight) || parseFloat(style.paddingTop) || parseFloat(style.paddingBottom)
          || node.clientLeft || node.clientTop || node.clientWidth !== node.offsetWidth || node.clientHeight !== node.offsetHeight) path.eligible = false
        if (!frame) {
          if (radius === null) path.eligible = false
          path.radius = radius ?? 0
          continue
        }
      }
      const port = {
        left: box.left + node.clientLeft * sx,
        top: box.top + node.clientTop * sy,
        right: box.right - (node.offsetWidth - node.clientWidth - node.clientLeft) * sx,
        bottom: box.bottom - (node.offsetHeight - node.clientHeight - node.clientTop) * sy,
      }
      if (!intersect(path.clip, port, x, y)) return
      if (radius !== 0) {
        if (radius !== null) radius = Math.max(0, radius - Math.min(node.clientLeft * sx, node.clientTop * sy))
        path.rounded.push({ box: port, radius })
      }
    }
    return bounds
  }

  // Point hit-testing alone misses thin and pointer-events:none overlays.
  // A crossing sibling (including positioned descendants outside its box)
  // is conservatively left to WebKit, which knows the actual paint order.
  function uncovered(target, space, clip) {
    const doc = target.ownerDocument
    const left = (clip.left - space.x) / space.sx, right = (clip.right - space.x) / space.sx
    const top = (clip.top - space.y) / space.sy, bottom = (clip.bottom - space.y) / space.sy
    const hit = doc.elementFromPoint((left + right) / 2, (top + bottom) / 2)
    if (!target.contains(hit)) return false
    const crosses = rect => rect.left < right && rect.right > left && rect.top < bottom && rect.bottom > top
      && rect.right > rect.left && rect.bottom > rect.top
    function overlaps(node) {
      if (node.hidden) return false
      if (crosses(node.getBoundingClientRect())) {
        const style = styleOf(node)
        if (Number(style.opacity) === 0) return false
        if (style.visibility === 'visible') return true
      }
      for (const child of node.children) if (overlaps(child)) return true
      return false
    }
    for (let branch = target; branch.parentElement; branch = branch.parentElement) {
      const parent = branch.parentElement
      for (const other of parent.childNodes) {
        if (other === branch) continue
        if (other.nodeType === 1 && overlaps(other)) return false
        if (other.nodeType === 3 && /\S/.test(other.data)) {
          const range = doc.createRange()
          range.selectNodeContents(other)
          if (crosses(range.getBoundingClientRect())) return false
        }
      }
      for (const pseudo of ['::before', '::after']) {
        const content = doc.defaultView.getComputedStyle(parent, pseudo).content
        if (content && content !== 'none' && content !== 'normal') return false
      }
    }
    return true
  }

  function collect(frame, targets) {
    // The embedding shell owns shadow-DOM controls (device picker, annotations)
    // that cannot be resolved by traversing ordinary siblings of the canvas.
    const obscured = document.documentElement?.hasAttribute('data-wc-metal-obscured')
    const base = { clip: { left: 0, top: 0, right: innerWidth, bottom: innerHeight }, rounded: [], eligible: !obscured }
    let space = outer
    if (frame) {
      const box = measure(frame, outer, base, true)
      if (!box || !frame.clientWidth || !frame.clientHeight) return []
      space = { x: box.left, y: box.top, sx: (box.right - box.left) / frame.offsetWidth, sy: (box.bottom - box.top) / frame.offsetHeight }
    }
    const items = []
    for (const canvas of targets) {
      const occurrence = frame ? canvas.getAttribute('data-wc-id') : 'game'
      if (!occurrence || !canvas.isConnected) continue
      const path = { clip: { ...base.clip }, rounded: base.rounded.slice(), eligible: base.eligible }
      const bounds = measure(canvas, space, path, false)
      if (!bounds) continue
      const { clip } = path
      for (const mask of path.rounded) if (!mergeMask(path, mask, bounds)) path.eligible = false
      const eligible = path.eligible && uncovered(canvas, space, clip) && (!frame || uncovered(frame, outer, clip))
      items.push({ occurrence, x: bounds.left, y: bounds.top, width: bounds.right - bounds.left, height: bounds.bottom - bounds.top,
        clipX: clip.left, clipY: clip.top, clipWidth: clip.right - clip.left, clipHeight: clip.bottom - clip.top, radius: path.radius, eligible })
      if (items.length === 4) break
    }
    return items
  }

  function schedule() {
    if (queued == null && !suspended && !document.hidden) queued = requestAnimationFrame(refresh)
  }

  function layoutChanged() {
    if (canvases?.length || !child) schedule()
  }

  function watch(doc, signal) {
    const observer = new MutationObserver(records => {
      if (doc === child && records.some(record => record.type === 'childList' || record.attributeName === 'data-wc-canvas-type')) canvases = null
      schedule()
    })
    observer.observe(doc, { subtree: true, childList: true, characterData: true, attributes: true,
      attributeFilter: ['hidden', 'inert', 'class', 'style', 'width', 'height', 'data-wc-id', 'data-wc-canvas-type', 'data-weapp-native-accepted', 'data-wc-metal-obscured'] })
    signal?.addEventListener('abort', () => observer.disconnect(), { once: true })
    for (const type of ['scroll', 'load', 'animationstart', 'transitionrun', 'focusin', 'focusout', 'pointerover', 'pointerout']) {
      doc.addEventListener(type, layoutChanged, { capture: true, passive: true, signal })
    }
  }

  function bindChild(doc) {
    if (doc === child) return
    childEvents?.abort()
    child = doc
    canvases = null
    if (doc) {
      childEvents = new AbortController()
      watch(doc, childEvents.signal)
    }
  }

  function refresh() {
    queued = null
    const host = document.getElementById('domScreen'), surface = globalThis.__weappDomSurface
    // web-ui.html declares these as classic-script lexical bindings, not
    // properties of window. Read them only after the simulator has loaded.
    const active = host && !document.hidden && typeof state !== 'undefined' && state.lifecycleState === 'Active'
      && eventStreamOnline && !terminalShutdown
    const frame = active && surface && state.webRenderer === 'webview' && acceptedFrame(surface, host)
    bindChild(frame ? frame.contentDocument : null)
    let key = null, targets
    if (child) {
      const accepted = surface.client.accepted.key
      key = Object.fromEntries(fields.map(field => [field, accepted[field]]))
      targets = canvases ??= child.querySelectorAll(selector)
    } else if (active && !surface && host.hidden && state.gameSurface === true && state.webRenderer !== 'webview') {
      const screen = document.getElementById('screen')
      if (screen && !screen.hidden) targets = [screen]
    }
    if (!targets?.length) return publish(key, [])
    publish(key, collect(frame, targets))
    // CSS animations can move boxes without a mutation or resize. Otherwise
    // sleep until a surface, input, layout or ownership notification arrives.
    const running = animation => animation.playState === 'running'
    if (document.getAnimations().some(running) || child?.getAnimations().some(running)) schedule()
  }

  function hide(paused = false) {
    if (queued != null) cancelAnimationFrame(queued)
    queued = null
    bindChild(null)
    publish(null, [], paused)
  }
  // Another app covering this window suspends sampling, not ownership.
  // Retain the last composited picture in window thumbnails. A real pagehide
  // below still retires the layer, including during an existing suspension.
  document.addEventListener('visibilitychange', () => document.hidden ? hide(true) : schedule(), { signal })
  window.addEventListener('pagehide', () => { suspended = true; hide() }, { signal })
  window.addEventListener('pageshow', () => { suspended = false; schedule() }, { signal })
  window.addEventListener('resize', layoutChanged, { signal })
  document.addEventListener('weapp-native-surface', schedule, { signal })
  document.addEventListener('weapp-surface-replaced', schedule, { signal })
  globalThis.__weappMetalDetach = () => {
    suspended = true
    lifetime.abort()
    if (queued != null) cancelAnimationFrame(queued)
    bindChild(null)
    globalThis.reportNativeMetal?.(false)
    delete globalThis.__weappMetalDetach
  }
  function start() { watch(document, signal); schedule() }
  if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', start, { once: true, signal })
  else start()
})()
