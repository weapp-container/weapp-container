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
    ownerDocument: doc, parentElement: parent, nodeType: 1, children, childNodes: children, isConnected: true,
    rect: { left, top, right: left + width, bottom: top + height },
    offsetWidth: width, offsetHeight: height, clientLeft: 0, clientTop: 0, clientWidth: width, clientHeight: height,
    style: { visibility: 'visible', pointerEvents: 'auto', opacity: '1', mixBlendMode: 'normal', transform: 'none', clip: 'auto',
      overflowX: 'visible', overflowY: 'visible', objectFit: 'fill', borderTopLeftRadius: radius, borderTopRightRadius: radius,
      borderBottomLeftRadius: radius, borderBottomRightRadius: radius },
    getBoundingClientRect() { return this.rect },
    contains(other) { return other === this || children.some(child => child.contains(other)) },
    getAttribute(name) { return attributes.get(name) ?? null },
    setAttribute(name, value) { attributes.set(name, value) },
  }
  parent?.children.push(node)
  return node
}

function page() {
  return Object.assign(new EventTarget(), {
    defaultView: { getComputedStyle: (node, pseudo) => pseudo ? { content: 'none' } : node.style },
    elementFromPoint() { return this.hit },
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
  const canvas = element(child, scroller, -20, -10, 420, 320, '12px')
  canvas.setAttribute('data-wc-id', 'occurrence-1')
  canvas.setAttribute('data-wc-canvas-type', 'webgl')
  document.getElementById = id => ({ domScreen: host, screen })[id]
  child.querySelectorAll = selector => {
    assert.equal(selector, 'canvas[data-wc-canvas-type="webgl"]')
    return scroller.children.filter(node => node.getAttribute('data-wc-canvas-type') === 'webgl')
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
