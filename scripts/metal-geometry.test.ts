import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import test from 'node:test'
import vm from 'node:vm'

const source = readFileSync(new URL('../crates/container-simulator/src/metal_geometry.js', import.meta.url), 'utf8')
const key = { sessionId: 'session', pageId: '123', documentRevision: '1', presentationRevision: '9007199254740993',
  surfaceGeneration: '2', profile: 'webview' }

function element(doc, parent, left, top, width, height, radius = '0px') {
  const children = [], attributes = new Map()
  const node = {
    ownerDocument: doc, parentElement: parent, tagName: 'WX-VIEW', nodeType: 1, children, childNodes: children, isConnected: true,
    rect: { left, top, right: left + width, bottom: top + height },
    offsetWidth: width, offsetHeight: height, clientLeft: 0, clientTop: 0, clientWidth: width, clientHeight: height,
    style: { visibility: 'visible', pointerEvents: 'auto', opacity: '1', mixBlendMode: 'normal', transform: 'none', clip: 'auto',
      position: 'static', display: 'block', zIndex: 'auto', order: '0', cssFloat: 'none', isolation: 'auto', willChange: 'auto',
      columnCount: 'auto', columnWidth: 'auto', filter: 'none', outlineStyle: 'none', boxShadow: 'none', textShadow: 'none',
      borderImageSource: 'none', borderLeftWidth: '0px', borderTopWidth: '0px', borderRightWidth: '0px', borderBottomWidth: '0px',
      backgroundImage: 'none', backgroundColor: 'rgba(0, 0, 0, 0)', backgroundBlendMode: 'normal', backgroundClip: 'border-box',
      overflowX: 'visible', overflowY: 'visible', objectFit: 'fill', borderTopLeftRadius: radius, borderTopRightRadius: radius,
      borderBottomLeftRadius: radius, borderBottomRightRadius: radius },
    getBoundingClientRect() { return this.rect },
    getClientRects() { return [this.rect] },
    get offsetParent() { return this.parentElement?.style.position === 'static' ? null : this.parentElement },
    getAnimations() { return [] },
    contains(other) { return other === this || children.some(child => child.contains(other)) },
    getAttribute(name) { return attributes.get(name) ?? null },
    setAttribute(name, value) { attributes.set(name, value) },
  }
  parent?.children.push(node)
  return node
}

function page() {
  return Object.assign(new EventTarget(), {
    defaultView: { getComputedStyle: (node, pseudo) => pseudo ? { content: node[pseudo] ?? 'none' } : node.style },
    elementFromPoint(x, y) { return typeof this.hit === 'function' ? this.hit(x, y) : this.hit },
    createRange() {
      return { selectNodeContents(node) { this.node = node }, getBoundingClientRect() { return this.node.rect } }
    },
    getAnimations() { return [] },
  })
}

function preview(loaded = false) {
  const document = page(), child = page(), window = new EventTarget(), messages = [], queue = new Map()
  document.readyState = loaded ? 'complete' : 'loading'
  window.top = window
  const port = element(document, null, 104, 80, 185, 122, '8px')
  Object.assign(port, { clientLeft: 1, clientTop: 1, clientWidth: 183, clientHeight: 120 })
  port.style.overflowX = port.style.overflowY = 'auto'
  port.rect.bottom += 0.375 // 76vh is fractional; offsetHeight is always integral
  const screen = element(document, port, 120, 100, 100, 80)
  screen.hidden = true
  const host = element(document, port, 100, 60, 200, 150)
  host.style.transform = 'matrix(0.5, 0, 0, 0.5, 0, 0)'
  const frame = element(document, host, 100, 60, 200, 150)
  frame.setAttribute('data-weapp-native-accepted', 'true')
  Object.assign(frame, { offsetWidth: 400, clientWidth: 400, offsetHeight: 300, clientHeight: 300, contentDocument: child })
  const scroller = element(child, null, 40, 14, 350, 216)
  scroller.style.overflowX = scroller.style.overflowY = 'hidden'
  scroller.style.position = 'relative'
  const canvas = element(child, scroller, -20, -10, 420, 320, '12px')
  canvas.tagName = 'CANVAS'
  canvas.setAttribute('data-wc-id', 'occurrence-1')
  canvas.setAttribute('data-wc-canvas-type', 'webgl')
  document.getElementById = id => ({ domScreen: host, screen })[id]
  child.querySelectorAll = selector => {
    assert.equal(selector, 'canvas[data-wc-canvas-type="webgl"]')
    return scroller.children.filter(node => node.tagName === 'CANVAS' && node.getAttribute('data-wc-canvas-type') === 'webgl')
  }
  document.hit = frame
  child.hit = canvas
  const entry = { candidate: { iframe: frame }, key: { ...key }, state: 'confirmed' }
  const presenter = { currentEntry: entry, current: entry.candidate, interactive: value => value.state === 'confirmed' }
  const client = { presenter, online: true, accepted: { key: { ...key }, inputEnabled: true } }
  const surface = { client, container: host, online: true, isOwner: true }
  let next = 0
  const context = vm.createContext({
    document, window, innerWidth: 280, innerHeight: 190, AbortController,
    __weappDomSurface: surface, webkit: { messageHandlers: { weappMetal: { postMessage: value => messages.push(JSON.parse(value)) } } },
    requestAnimationFrame(callback) { queue.set(++next, callback); return next },
    cancelAnimationFrame(id) { queue.delete(id) },
    MutationObserver: class {
      constructor(callback) { this.callback = callback }
      observe(doc) { this.doc = doc; doc.notify = this.callback }
      disconnect() { delete this.doc.notify }
    },
    DOMMatrixReadOnly: class {
      constructor(css) {
        const [a, b, c, d] = css.slice(7, -1).split(',').map(Number)
        Object.assign(this, { a, b, c, d, is2D: true })
      }
    },
  })
  vm.runInContext(source, context)
  const state = vm.runInContext(`const state = { sessionId: 'session', currentPageId: '123', lifecycleState: 'Active', webRenderer: 'webview' };
    let eventStreamOnline = true, terminalShutdown = false; state`, context)
  if (!loaded) document.dispatchEvent(new Event('DOMContentLoaded'))
  function flush() {
    assert.equal(queue.size, 1)
    const [callback] = queue.values()
    queue.clear()
    callback()
    return messages.at(-1)
  }
  function changed() {
    document.dispatchEvent(new Event('weapp-native-surface'))
    return flush()
  }
  return { messages, flush, changed, window, document, child, context, surface, entry, state, frame, host, screen, canvas, scroller, port, queue }
}

test('projects a scaled iframe through both scrollports and the viewport, without cropping the source', () => {
  const h = preview()
  const item = { occurrence: 'occurrence-1', x: 90, y: 55, width: 210, height: 160, radius: 6,
    clipX: 120, clipY: 81, clipWidth: 160, clipHeight: 94, eligible: true }
  assert.deepEqual(h.flush(), { key, items: [item] })
  h.child.dispatchEvent(new Event('scroll'))
  h.window.dispatchEvent(new Event('resize'))
  h.flush()
  assert.equal(h.messages.length, 1)
  h.canvas.rect.top += 40
  h.canvas.rect.bottom += 40
  h.child.dispatchEvent(new Event('scroll'))
  assert.deepEqual(h.flush().items, [{ ...item, y: 75 }])
  h.canvas.rect.top = 300
  h.canvas.rect.bottom = 620
  assert.deepEqual(h.changed(), { key, items: [] })
})

test('retains identity for unsupported effects and occlusion, even a thin non-hit-testable sibling', () => {
  const h = preview()
  const [visible] = h.flush().items
  const fallback = { ...visible, eligible: false }
  const badge = element(h.child, h.scroller, 61, 51, 5, 2)
  badge.style.pointerEvents = 'none'
  assert.deepEqual(h.changed().items, [fallback])
  badge.hidden = true
  h.scroller.style.transform = 'matrix(0, 1, -1, 0, 0, 0)'
  assert.deepEqual(h.changed().items, [fallback])
  h.scroller.style.transform = 'none'
  h.document.hit = h.port
  assert.deepEqual(h.changed().items, [fallback])
  h.document.hit = h.frame
  assert.deepEqual(h.changed().items, [visible])
})

function fill(h, color = 'rgb(0, 0, 255)', left = 100, top = 80, width = 90, height = 72) {
  const node = element(h.child, h.scroller, left, top, width, height)
  Object.assign(node.style, { position: 'absolute', backgroundColor: color })
  return node
}

function webgl(h, id, left = 120, top = 60, width = 160, height = 140) {
  const node = element(h.child, h.scroller, left, top, width, height)
  node.tagName = 'CANVAS'
  node.style.position = 'absolute'
  node.setAttribute('data-wc-id', id)
  node.setAttribute('data-wc-canvas-type', 'webgl')
  return node
}

test('adds and retires only the clipped foreground fills in paint order across scrolling and scaled frame changes', () => {
  const h = preview(), [bare] = h.flush().items
  const blue = fill(h)
  const first = { x: 150, y: 100, width: 45, height: 36, color: [0, 0, 1, 1] }
  const layered = { ...bare, eligible: false, layered: true, covers: [first] }
  for (let i = 0; i < 11; i++) {
    blue.hidden = false
    h.child.notify([{ attributeName: 'hidden' }])
    assert.deepEqual(h.flush().items, [layered])
    blue.hidden = true
    h.child.notify([{ attributeName: 'hidden' }])
    assert.deepEqual(h.flush().items, [bare])
  }
  blue.hidden = false
  const red = fill(h, 'rgba(255, 51, 0, 0.5)', 0, 0, 265, 160)
  red.style.opacity = '0.5'
  h.child.hit = red
  const green = fill(h, 'rgb(0, 255, 0)', 160, 120, 280, 200)
  Object.assign(green.style, { opacity: '0.4', pointerEvents: 'none' })
  const second = { x: 120, y: 81, width: 112.5, height: 59, color: [1, 0.2, 0, 0.25] }
  const third = { x: 180, y: 120, width: 100, height: 55, color: [0, 1, 0, 0.4] }
  assert.deepEqual(h.changed().items, [{ ...layered, covers: [first, second, third] }])
  for (const node of [h.canvas, blue, red, green]) {
    node.rect.top -= 40
    node.rect.bottom -= 40
  }
  h.child.hit = h.canvas
  h.child.dispatchEvent(new Event('scroll'))
  assert.deepEqual(h.flush().items, [{ ...layered, y: 35, covers: [
    { ...first, y: 81, height: 35 }, { ...second, height: 39 }, { ...third, y: 100, height: 75 },
  ] }])
  h.frame.rect.left -= 8
  h.frame.rect.right -= 8
  h.document.dispatchEvent(new Event('scroll'))
  assert.deepEqual(h.flush().items[0].covers, [
    { ...first, x: 142, y: 81, height: 35 }, { ...second, x: 112, height: 39 },
    { ...third, x: 172, y: 100, width: 108, height: 75 },
  ])
  // One more point enters the rounded corner of the outer scrollport.
  h.frame.rect.left--
  h.frame.rect.right--
  h.document.dispatchEvent(new Event('scroll'))
  assert.equal(h.flush().items[0].layered, undefined)
})

test('keeps intersecting WebGL slots in DOM paint order and composites only the fills above each', () => {
  const h = preview()
  const between = fill(h)
  const above = webgl(h, 'upper')
  h.child.hit = above
  const [back, front] = h.flush().items
  const blue = { x: 150, y: 100, width: 45, height: 36, color: [0, 0, 1, 1] }
  assert.equal(back.occurrence, 'occurrence-1')
  assert.equal(back.eligible, false)
  assert.equal(back.layered, true)
  assert.deepEqual(back.covers, [blue])
  assert.deepEqual(front, { occurrence: 'upper', x: 160, y: 90, width: 80, height: 70,
    clipX: 160, clipY: 90, clipWidth: 80, clipHeight: 70, radius: 0, eligible: false, layered: true, covers: [] })
  const red = fill(h, 'rgba(255, 0, 0, 0.75)', 100, 40, 140, 120)
  h.child.hit = red
  const color = [1, 0, 0, 0.75]
  assert.deepEqual(h.changed().items, [
    { ...back, covers: [blue, { x: 150, y: 81, width: 70, height: 59, color }] },
    { ...front, covers: [{ x: 160, y: 90, width: 60, height: 50, color }] },
  ])
  between.hidden = red.hidden = true
  h.child.hit = above
  assert.deepEqual(h.changed().items, [{ ...back, covers: [] }, front])
  above.style.objectFit = 'contain'
  for (const item of h.changed().items) {
    assert.equal(item.eligible, false)
    assert.equal(item.layered, undefined)
    assert.equal(item.covers, undefined)
  }
})

test('does not promote a nonparticipant, excess slot or unsupported canvas paint order', () => {
  for (const setup of [
    node => node.setAttribute('data-wc-id', ''),
    node => node.setAttribute('data-wc-canvas-type', '2d'),
    node => { node.style.backgroundColor = 'rgb(255, 255, 255)' },
    node => { node.style.zIndex = '-1' },
    node => { node.style.transform = 'matrix(1, 0, 0, 1, 10, 0)' },
    (node, h) => { node.style.position = 'static'; h.canvas.style.position = 'absolute' },
  ]) {
    const h = preview(), node = webgl(h, 'other')
    setup(node, h)
    h.child.hit = node
    for (const item of h.flush().items) {
      assert.equal(item.eligible, false)
      assert.equal(item.layered, undefined)
    }
  }
  const h = preview()
  let top
  for (let i = 2; i <= 4; i++) top = webgl(h, String(i))
  h.child.hit = top
  const slots = h.flush().items
  assert.deepEqual(slots.map(item => item.occurrence), ['occurrence-1', '2', '3', '4'])
  for (const item of slots) assert.deepEqual(item.covers, [])
  webgl(h, '4', 130, 70, 2, 2)
  h.child.notify([{ type: 'childList' }])
  assert.deepEqual(h.flush().items.map(item => [item.eligible, item.layered]), Array(4).fill([false, undefined]))
})

test('propagates a bitmap foreground through overlapping slots without disabling an independent slot', () => {
  const h = preview()
  Object.assign(h.canvas.rect, { left: 40, right: 130 })
  const middle = webgl(h, 'middle', 110, 55, 95, 150)
  const front = webgl(h, 'front', 185, 55, 100, 150)
  const separate = webgl(h, 'separate', 310, 55, 30, 150)
  h.child.hit = x => x < 110 ? h.canvas : x < 185 ? middle : x < 310 ? front : separate
  const [backSlot, middleSlot, frontSlot, separateSlot] = h.flush().items
  for (const slot of [backSlot, middleSlot, frontSlot]) assert.deepEqual(slot.covers, [])
  assert.equal(separateSlot.eligible, true)
  const gradient = fill(h, 'rgb(0, 0, 0)', 250, 110, 12, 9)
  gradient.style.backgroundImage = 'linear-gradient(red, blue)'
  const items = h.changed().items
  assert.deepEqual(items[3], separateSlot)
  for (const slot of items.slice(0, 3)) {
    assert.equal(slot.eligible, false)
    assert.equal(slot.layered, undefined)
  }
})

test('bounds foreground complexity, counting only covers that cross the visible clip', () => {
  const h = preview(), [bare] = h.flush().items
  for (let i = 0; i < 8; i++) fill(h, 'rgb(1, 2, 3)', 50 + i, 60, 0.25, 1).style.pointerEvents = 'none'
  const ninth = fill(h, 'rgb(1, 2, 3)', 10, 20, 2, 2)
  assert.equal(h.changed().items[0].covers.length, 8)
  Object.assign(ninth.rect, { left: 100, right: 102, top: 50, bottom: 60 })
  assert.deepEqual(h.changed().items, [{ ...bare, eligible: false }])
})

test('keeps zero-ink hit targets native and refreshes active fills on a stationary press', () => {
  const h = preview(), [bare] = h.flush().items
  const node = fill(h, 'rgba(0, 0, 255, 0)', 100, 50, 180, 150)
  h.child.hit = node
  assert.deepEqual(h.changed().items, [bare])
  node.style.backgroundColor = 'rgba(255, 0, 0, 0.5)'
  h.child.dispatchEvent(new Event('pointerdown'))
  assert.deepEqual(h.flush().items[0].covers[0].color, [1, 0, 0, 0.5])
  node.style.opacity = '0'
  h.child.dispatchEvent(new Event('pointerup'))
  assert.deepEqual(h.flush().items, [bare])
  node.style.opacity = '1'
  h.child.dispatchEvent(new Event('pointercancel'))
  assert.equal(h.flush().items[0].layered, true)
})

test('an escaped canvas falls back with complete geometry without retiring unrelated layers', () => {
  for (const position of ['absolute', 'fixed']) {
    const h = preview()
    h.scroller.style.position = 'static'
    h.canvas.style.position = position
    Object.assign(h.canvas.rect, { left: 40, top: 48, right: 140, bottom: 200 })
    const peer = webgl(h, 'peer', 220, 48, 100, 152)
    peer.style.position = 'static'
    h.child.hit = peer
    const [item, independent] = h.flush().items
    assert.equal(item.eligible, false)
    assert.equal(item.layered, undefined)
    assert.equal(item.occurrence, 'occurrence-1')
    assert.equal(item.radius, 0)
    assert.equal(independent.eligible, true)
  }
})

test('rejects complex paint, unbounded ink, generated content, animation and uncertain ordering', () => {
  const h = preview(), [bare] = h.flush().items
  const fallback = [{ ...bare, eligible: false }]
  const node = fill(h)
  for (const [style, field, value] of [
    [node.style, 'backgroundImage', 'linear-gradient(red, blue)'], [node.style, 'backgroundColor', 'color(display-p3 0 0 1)'],
    [node.style, 'backgroundClip', 'text'],
    [node.style, 'borderTopLeftRadius', '6px'], [node.style, 'borderRightWidth', '1px'], [node.style, 'filter', 'blur(1px)'],
    [node.style, 'maskImage', 'url(shape.png)'], [node.style, 'backdropFilter', 'blur(5px)'],
    [node.style, 'clipPath', 'inset(1px)'], [node.style, 'mixBlendMode', 'screen'], [node.style, 'outlineStyle', 'solid'],
    [node.style, 'position', 'fixed'], [node.style, 'order', '1'], [node.style, 'zIndex', '-1'],
    [node.style, 'contain', 'paint'], [node.style, 'webkitBoxReflect', 'below 1px'],
    [node, 'tagName', 'IMG'], [node, '::before', '""'], [node, 'getAnimations', () => [{ playState: 'running' }]],
    [h.scroller, '::after', '"badge"'], [h.scroller.style, 'display', 'flex'], [h.scroller.style, 'opacity', '0.8'],
    [h.scroller.style, 'filter', 'blur(2px)'], [h.scroller.style, 'transformStyle', 'preserve-3d'],
    [h.canvas.style, 'zIndex', '2'], [h.canvas.style, 'willChange', 'transform'],
  ]) {
    const old = style[field]
    style[field] = value
    assert.deepEqual(h.changed().items, fallback, field)
    style[field] = old
  }
  node.childNodes.push({ nodeType: 3, data: 'text', rect: node.rect })
  assert.deepEqual(h.changed().items, fallback)
  node.childNodes.pop()
  element(h.child, node, 70, 45, 1, 1)
  assert.deepEqual(h.changed().items, fallback)
  node.children.length = 0
  Object.assign(node.rect, { left: 0, right: 5 })
  node.style.boxShadow = '80px 0 10px black'
  assert.deepEqual(h.changed().items, fallback)
  node.style.boxShadow = 'none'
  assert.deepEqual(h.changed().items, [bare])
  node.childNodes.push({ nodeType: 3, data: 'overflow text', rect: { left: 0, right: 95, top: 80, bottom: 95 } })
  assert.deepEqual(h.changed().items, fallback)
  node.childNodes.pop()
  const wrapper = element(h.child, h.scroller, 0, 0, 10, 10)
  const escaped = element(h.child, wrapper, 70, 60, 10, 10)
  Object.assign(escaped.style, { position: 'absolute', backgroundColor: 'rgb(255, 255, 255)' })
  assert.deepEqual(h.changed().items, fallback)
})

test('cannot promote a matching shell fill, unknown center hit, or inaccessible child document', () => {
  const h = preview(), [bare] = h.flush().items
  const fallback = [{ ...bare, eligible: false }]
  fill(h)
  const shell = element(h.document, h.host, 130, 85, 3, 4)
  Object.assign(shell.style, { position: 'absolute', backgroundColor: 'rgb(255, 0, 0)', pointerEvents: 'none' })
  assert.deepEqual(h.changed().items, fallback)
  shell.hidden = true
  h.child.hit = h.scroller
  assert.deepEqual(h.changed().items, fallback)
  h.frame.contentDocument = null
  assert.deepEqual(h.changed(), { key: null, items: [] })
})

test('rejects mirrors, stale keys, inactive frames and offline clients, and retires empty or removed surfaces', () => {
  const h = preview(), clear = { key: null, items: [] }
  const active = h.flush()
  for (const [owner, field, inactive] of [[h.surface, 'isOwner', false], [h.surface.client, 'online', false],
    [h.surface.client.accepted, 'inputEnabled', false], [h.entry, 'state', 'committed'], [h.frame, 'inert', true],
    [h.entry.key, 'presentationRevision', '9007199254740992'], [h.state, 'currentPageId', '456']]) {
    const previous = owner[field]
    owner[field] = inactive
    assert.deepEqual(h.changed(), clear)
    owner[field] = previous
    assert.deepEqual(h.changed(), active)
  }
  h.entry.key.presentationRevision = h.surface.client.accepted.key.presentationRevision = '9007199254740994'
  const next = h.changed()
  assert.equal(next.key.presentationRevision, '9007199254740994')
  h.scroller.children.length = 0
  h.child.notify([{ type: 'childList' }])
  assert.deepEqual(h.flush(), { key: next.key, items: [] })
  h.child.dispatchEvent(new Event('scroll'))
  assert.equal(h.queue.size, 0)
  h.frame.isConnected = false
  assert.deepEqual(h.changed(), clear)
  assert.equal(h.child.notify, undefined)
})

test('embedded late binding follows shell coverage and drops old geometry observers on detach', () => {
  const h = preview(true)
  const initial = h.flush()
  let covered = true
  h.document.documentElement = { hasAttribute: name => name === 'data-wc-metal-obscured' && covered }
  assert.equal(h.changed().items[0].eligible, false)
  covered = false
  assert.deepEqual(h.changed(), initial)
  h.child.dispatchEvent(new Event('scroll'))
  h.context.__weappMetalDetach()
  h.document.dispatchEvent(new Event('weapp-native-surface'))
  assert.equal(h.queue.size, 0)
  assert.equal(h.child.notify, undefined)
  assert.equal(h.document.notify, undefined)
  vm.runInContext(source, h.context)
  assert.deepEqual(h.flush(), initial)
  assert.equal(h.messages.length, 4)
})

test('window occlusion freezes the last drawable, but navigation retires it even while hidden', () => {
  const h = preview()
  const accepted = h.flush()
  h.document.hidden = true
  h.document.dispatchEvent(new Event('visibilitychange'))
  assert.deepEqual(h.messages.at(-1), { key: null, items: [], paused: true })
  assert.equal(h.queue.size, 0)
  h.document.hidden = false
  h.document.dispatchEvent(new Event('visibilitychange'))
  assert.deepEqual(h.flush(), accepted)
  h.document.hidden = true
  h.document.dispatchEvent(new Event('visibilitychange'))
  h.window.dispatchEvent(new Event('pagehide'))
  assert.deepEqual(h.messages.at(-1), { key: null, items: [] })
})

test('only active games can publish the raster screen; pagehide cancels outstanding geometry immediately', () => {
  const h = preview()
  h.context.__weappDomSurface = null
  h.host.hidden = true
  h.screen.hidden = false
  h.state.webRenderer = 'software'
  h.document.hit = h.screen
  assert.deepEqual(h.flush(), { key: null, items: [] })
  h.state.gameSurface = true
  assert.deepEqual(h.changed(), { key: null, items: [{ occurrence: 'game', x: 120, y: 100, width: 100, height: 80,
    clipX: 120, clipY: 100, clipWidth: 100, clipHeight: 80, radius: 0, eligible: true }] })
  h.window.dispatchEvent(new Event('resize'))
  h.window.dispatchEvent(new Event('pagehide'))
  assert.equal(h.queue.size, 0)
  assert.deepEqual(h.messages.at(-1), { key: null, items: [] })
})
