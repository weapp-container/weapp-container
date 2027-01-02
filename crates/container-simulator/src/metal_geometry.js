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

  function boxInView(r, space) {
    return { left: space.x + r.left * space.sx, right: space.x + r.right * space.sx,
      top: space.y + r.top * space.sy, bottom: space.y + r.bottom * space.sy }
  }

  function supported(style, scale) {
    if (style.transform !== 'none') {
      if (!scale) return false
      const m = new DOMMatrixReadOnly(style.transform)
      if (!m.is2D || m.a <= 0 || m.d <= 0 || m.b !== 0 || m.c !== 0) return false
      scale.sx *= m.a
      scale.sy *= m.d
    }
    if (style.mixBlendMode !== 'normal' || style.clip && style.clip !== 'auto' || style.transformStyle === 'preserve-3d'
      || style.contain && style.contain !== 'none' || style.contentVisibility === 'auto'
      || style.zoom && style.zoom !== 'normal' && Number(style.zoom) !== 1) return false
    for (const name of ['filter', 'backdropFilter', 'webkitBackdropFilter', 'clipPath', 'maskImage', 'webkitMaskImage',
      'webkitMaskBoxImageSource', 'webkitBoxReflect', 'perspective', 'rotate', 'scale', 'translate', 'offsetPath']) {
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
    const bounds = boxInView(target.getBoundingClientRect(), space)
    if (!intersect(path.clip, bounds)) return
    // offsetWidth/Height round to integers. Their ratio to a fractional CSS
    // box must not turn the simulator's circular corners into an ellipse.
    const chain = [], scale = { sx: space.sx, sy: space.sy }
    for (let node = target; node; node = node.parentElement) {
      const style = styleOf(node)
      if (node.hidden || style.display === 'none' || style.contentVisibility === 'hidden' || Number(style.opacity) === 0
        || node === target && style.visibility !== 'visible') return
      // A positioned descendant can escape the overflow of ancestors
      // between it and its containing block. Let WebKit decide that clip.
      if (target.ownerDocument !== document && (style.position === 'fixed'
        || style.position === 'absolute' && node.offsetParent !== node.parentElement)) {
        path.eligible = false
        return bounds
      }
      chain.push({ node, style })
    }
    for (let i = chain.length - 1; i >= 0; i--) {
      const { node, style } = chain[i]
      if (style.display === 'contents' || Number(style.opacity) !== 1 || !supported(style, scale)
        || node.getAnimations().length) path.eligible = false
      if (style.display === 'contents') continue
      const x = style.overflowX !== 'visible', y = style.overflowY !== 'visible'
      if (node !== target && !x && !y) continue
      const box = node === target ? bounds : boxInView(node.getBoundingClientRect(), space)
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

  function generated(node) {
    for (const pseudo of ['::before', '::after']) {
      const content = node.ownerDocument.defaultView.getComputedStyle(node, pseudo).content
      if (content && content !== 'none' && content !== 'normal') return true
    }
    return false
  }

  // Neither hit-testing nor a border box bounds this ink.
  function spills(node, style) {
    return style.boxShadow !== 'none' || style.textShadow !== 'none' || style.outlineStyle !== 'none'
      || style.filter !== 'none' || style.webkitBoxReflect && style.webkitBoxReflect !== 'none'
      || style.borderImageSource !== 'none' || node.shadowRoot || generated(node)
  }

  // The supported paint phases are in-flow block canvases, then positioned
  // auto/zero siblings in tree order. Never reorder the native slots to guess
  // the effect of z-index, flex/grid ordering or a different stacking context.
  function simpleBox(node, style) {
    return style.display === 'block' && style.cssFloat === 'none' && style.order === '0'
      && (style.position === 'static' || style.position === 'relative' || style.position === 'absolute')
      && (style.zIndex === 'auto' || style.zIndex === '0') && style.transform === 'none'
      && style.willChange === 'auto' && style.isolation === 'auto' && node.getClientRects().length === 1
      && style.borderLeftWidth === '0px' && style.borderRightWidth === '0px'
      && style.borderTopWidth === '0px' && style.borderBottomWidth === '0px'
  }

  // CSSOM serializes legacy sRGB as rgb()/rgba(). Keep straight components;
  // the actual DOM fill remains behind the native layer, even for alpha < 1.
  function fillColor(node, style) {
    if (node.tagName !== 'WX-VIEW' && node.tagName !== 'DIV' || node.childNodes.length
      || style.position === 'static' || style.backgroundImage !== 'none' || style.backgroundClip !== 'border-box'
      || style.backgroundBlendMode !== 'normal' || style.content && !['none', 'normal'].includes(style.content)
      || style.appearance && style.appearance !== 'none' || style.overflowX === 'scroll' || style.overflowY === 'scroll'
      || !corners.every(name => style[name] === '0px')) return
    const rgb = /^(rgb|rgba)\((\d+),\s*(\d+),\s*(\d+)(?:,\s*(\d*\.?\d+))?\)$/.exec(style.backgroundColor)
    if (!rgb || (rgb[1] === 'rgba') !== (rgb[5] !== undefined) || rgb[2] > 255 || rgb[3] > 255 || rgb[4] > 255) return
    const alpha = Number(rgb[5] ?? 1) * Number(style.opacity)
    if (alpha >= 0 && alpha <= 1) return [rgb[2] / 255, rgb[3] / 255, rgb[4] / 255, alpha]
  }

  // A point hit alone misses thin and pointer-events:none overlays. Only
  // direct siblings in the accepted iframe can take part in native layering.
  function inspect(target, space, clip, slots, item) {
    const doc = target.ownerDocument
    const left = (clip.left - space.x) / space.sx, right = (clip.right - space.x) / space.sx
    const top = (clip.top - space.y) / space.sy, bottom = (clip.bottom - space.y) / space.sy
    const cx = (left + right) / 2, cy = (top + bottom) / 2
    const hit = doc.elementFromPoint(cx, cy)
    let knownHit = target.contains(hit), covers, targetStyle
    if (!slots && !knownHit) return false
    const crosses = rect => rect.left < right && rect.right > left && rect.top < bottom && rect.bottom > top
      && rect.right > rect.left && rect.bottom > rect.top

    function sibling(node, style, rect, after) {
      if (!targetStyle) {
        const parent = styleOf(target.parentElement)
        targetStyle = styleOf(target)
        if (parent.display !== 'block' || parent.columnCount !== 'auto' || parent.columnWidth !== 'auto'
          || !simpleBox(target, targetStyle) || spills(target, targetStyle)) return false
      }
      if (!simpleBox(node, style) || !supported(style)) return false
      const earlier = after ? targetStyle : style, later = after ? style : targetStyle
      if (earlier.position !== 'static' && later.position === 'static') return false
      if (node.tagName === 'CANVAS') {
        // Match the actual measured node, not its attributes: a fifth canvas,
        // a missing occurrence or a bitmap canvas cannot stand in for a slot.
        const peer = slots.find(slot => slot.canvas === node)
        if (!peer || Number(style.opacity) !== 1 || after && !peer.item.eligible && !peer.item.layered
          || later.backgroundImage !== 'none' || later.backgroundColor !== 'rgba(0, 0, 0, 0)') return false
        covers ??= []
      } else {
        const color = fillColor(node, style)
        if (!color) return false
        if (!after) return true
        if (color[3]) {
          covers ??= []
          if (covers.length === 8) return false
          const box = boxInView(rect, space)
          if (!intersect(box, clip)) return false
          covers.push({ x: box.left, y: box.top, width: box.right - box.left, height: box.bottom - box.top, color })
        }
      }
      if (after && style.pointerEvents !== 'none' && cx >= rect.left && cx < rect.right && cy >= rect.top && cy < rect.bottom) {
        knownHit = node.contains(hit)
      }
      return true
    }

    function clear(node, direct, after) {
      if (node.nodeType !== 1) {
        if (node.nodeType !== 3 || !/\S/.test(node.data)) return true
        const range = doc.createRange()
        range.selectNodeContents(node)
        return !crosses(range.getBoundingClientRect())
      }
      if (node.hidden) return true
      const rect = node.getBoundingClientRect()
      if (slots || crosses(rect)) {
        const style = styleOf(node)
        if (style.display === 'none') return true
        if (Number(style.opacity) === 0) {
          // Opacity does not affect pointer targeting.
          if (node.contains(hit)) knownHit = true
          return true
        }
        if (slots && (node.getAnimations().length || spills(node, style))) return false
        if (style.visibility === 'visible' && crosses(rect)) return direct && sibling(node, style, rect, after)
      }
      for (const child of slots ? node.childNodes : node.children) if (!clear(child, false, false)) return false
      return true
    }
    for (let branch = target; branch.parentElement; branch = branch.parentElement) {
      const parent = branch.parentElement
      let after = false
      for (const other of parent.childNodes) {
        if (other === branch) after = true
        else if (!clear(other, slots && branch === target, after)) return false
      }
      if (generated(parent)) return false
    }
    if (!knownHit) return false
    if (covers) {
      item.layered = true
      item.covers = covers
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
    const items = [], slots = []
    for (const canvas of targets) {
      const occurrence = frame ? canvas.getAttribute('data-wc-id') : 'game'
      if (!occurrence || !canvas.isConnected) continue
      const path = { clip: { ...base.clip }, rounded: base.rounded.slice(), eligible: base.eligible, radius: 0 }
      const bounds = measure(canvas, space, path, false)
      if (!bounds) continue
      const { clip } = path
      for (const mask of path.rounded) if (!mergeMask(path, mask, bounds)) path.eligible = false
      const item = { occurrence, x: bounds.left, y: bounds.top, width: bounds.right - bounds.left, height: bounds.bottom - bounds.top,
        clipX: clip.left, clipY: clip.top, clipWidth: clip.right - clip.left, clipHeight: clip.bottom - clip.top, radius: path.radius,
        eligible: path.eligible }
      slots.push({ canvas, clip, item })
      items.push(item)
      if (items.length === 4) break
    }
    // Resolve foreground first. A bitmap in front of a native slot would
    // otherwise appear behind it; propagate rejection through intersections.
    for (let i = slots.length - 1; i >= 0; i--) {
      const { canvas, clip, item } = slots[i]
      item.eligible = item.eligible && (!frame || inspect(frame, outer, clip))
        && inspect(canvas, space, clip, frame && slots, item) && !item.layered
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
    for (const type of ['scroll', 'load', 'animationstart', 'transitionrun', 'focusin', 'focusout',
      'pointerover', 'pointerout', 'pointerdown', 'pointerup', 'pointercancel']) {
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
