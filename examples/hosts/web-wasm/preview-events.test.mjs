import assert from 'node:assert/strict'
import test from 'node:test'
import { createAppServiceTestRealm } from '../../../scripts/app-service-test-realm.ts'
import { previewEventFeatures, retirePreviewEvents, updatePreviewEvents } from './preview-events.mjs'

function preview() {
  const media = new Map()
  const navigator = {
    connection: Object.assign(new EventTarget(), { type: 'wifi', effectiveType: '4g' }),
    audioSession: Object.assign(new EventTarget(), { state: 'active' }),
    virtualKeyboard: Object.assign(new EventTarget(), { boundingRect: { height: 0 } }),
  }
  const view = { AbortController, navigator, matchMedia(query) {
    if (!media.has(query)) media.set(query, Object.assign(new EventTarget(), {
      matches: query === '(display-state: normal)' || query === '(prefers-color-scheme: light)',
    }))
    return media.get(query)
  } }
  const document = Object.assign(new EventTarget(), { defaultView: view })
  const frame = {
    ownerDocument: document, isConnected: true, inert: false, style: { visibility: 'visible' },
    getAttribute: key => key === 'data-weapp-native-accepted' ? 'true' : null,
  }
  document.activeElement = frame
  const state = { currentPageId: '11', permissions: { device: true }, device: { batteryLevel: 42, batteryCharging: false } }
  const owner = new AbortController(), sent = []
  function update() {
    updatePreviewEvents({ document, frame, state, signal: owner.signal, pageId: '11', emit: (kind, event) => sent.push([kind, event.api, event.value]) })
  }
  function present(editor = false) {
    const surface = Object.assign(new EventTarget(), { defaultView: { AbortController } })
    const control = {
      ownerDocument: surface, isConnected: true, disabled: false,
      matches: selector => selector.startsWith('[data-wc-id]') || editor,
      closest: selector => selector.startsWith('wx-page') || editor ? control : null,
    }
    surface.activeElement = control
    frame.contentDocument = surface
    update()
    return surface
  }
  return { document, frame, state, owner, sent, media, navigator, update, present }
}

// The adapter receives a focused occurrence from the child document, not the
// simulator's own editor. Actual trusted input is exercised by the browser host.
function key(surface, type, properties = {}) {
  const event = new Event(type)
  Object.defineProperties(event, { target: { value: surface.activeElement }, isTrusted: { value: properties.trusted ?? true } })
  Object.assign(event, { key: 'ArrowUp', code: 'ArrowUp', altKey: false, shiftKey: true, ...properties })
  surface.dispatchEvent(event)
  return event.timeStamp
}

test('optional producer admission requires an observable browser interface', () => {
  const p = preview()
  assert.deepEqual(previewEventFeatures({ navigator: {}, matchMedia: () => new EventTarget() }), [])
  assert.deepEqual(previewEventFeatures(p.document.defaultView).sort(), ['audioSession', 'keyboard', 'networkWeak', 'theme', 'windowState'])
  delete p.navigator.audioSession.state
  delete p.navigator.virtualKeyboard.boundingRect
  delete p.navigator.connection.effectiveType
  assert.deepEqual(previewEventFeatures(p.document.defaultView).sort(), ['theme', 'windowState'])
})

test('keyboard events exclude host edits, text controls, stale frames, composition and synthetic input', () => {
  const p = preview()
  const button = p.present()
  p.update()
  const down = key(button, 'keydown'), up = key(button, 'keyup')
  key(button, 'keydown', { isComposing: true })
  key(button, 'keyup', { trusted: false })
  p.document.activeElement = null
  key(button, 'keydown')
  p.document.activeElement = p.frame
  p.frame.inert = true
  key(button, 'keyup')
  p.frame.inert = false
  const input = p.present(true)
  key(button, 'keydown')
  key(input, 'keydown', { key: 'x' })
  key(input, 'keyup', { key: 'x' })
  const next = p.present()
  p.state.permissions.device = false
  p.update()
  key(next, 'keydown')
  const fields = { key: 'ArrowUp', code: 'ArrowUp', altKey: false, shiftKey: true }
  assert.deepEqual(p.sent, [
    ['events', 'wx.onKeyDown', { ...fields, timeStamp: down }],
    ['events', 'wx.onKeyUp', { ...fields, timeStamp: up }],
  ])
})

test('simulated battery changes require a grant, do not leak missed updates or infer power saving', () => {
  const p = preview()
  p.present()
  p.state.device.batteryLevel = 12
  p.update()
  p.present()
  p.state.permissions.device = false
  p.state.device.batteryCharging = true
  p.update()
  p.state.permissions.device = true
  p.update()
  p.state.device.batteryLevel = 13
  p.update()
  p.state.currentPageId = '12'
  p.state.device.batteryLevel = 20
  p.update()
  assert.deepEqual(p.sent, [
    ['events', 'wx.onBatteryInfoChange', { level: 12, isCharging: false }],
    ['events', 'wx.onBatteryInfoChange', { level: 13, isCharging: true }],
  ])
})

test('only measured keyboard geometry, display, connection and audio transitions cross the owner fence', () => {
  const p = preview(), { connection, virtualKeyboard, audioSession } = p.navigator
  p.present()
  const change = (target, updates, type = 'change') => {
    Object.assign(target, updates)
    target.dispatchEvent(new Event(type))
  }
  const theme = p.media.get('(prefers-color-scheme: dark)')
  const maximized = p.media.get('(display-state: maximized)')
  change(virtualKeyboard, { boundingRect: { height: 96 } }, 'geometrychange')
  p.present(true)
  change(virtualKeyboard, { boundingRect: { height: 184 } }, 'geometrychange')
  change(virtualKeyboard, { boundingRect: { height: 184 } }, 'geometrychange')
  p.document.activeElement = null
  change(virtualKeyboard, { boundingRect: { height: 0 } }, 'geometrychange')
  change(p.document, { hidden: true }, 'visibilitychange')
  change(p.document, { hidden: false }, 'visibilitychange')
  change(theme, { matches: true })
  change(theme, { matches: true })
  change(maximized, { matches: true })
  change(connection, { effectiveType: 'slow-2g' })
  change(connection, { effectiveType: '2g' })
  change(connection, { effectiveType: '4g' })
  for (const state of ['inactive', 'active', 'interrupted', 'interrupted', 'active']) change(audioSession, { state }, 'statechange')
  p.owner.abort()
  change(theme, { matches: false })
  change(connection, { effectiveType: '2g' })
  assert.deepEqual(p.sent, [
    ['events', 'wx.onKeyboardHeightChange', { height: 184 }],
    ['events', 'wx.onKeyboardHeightChange', { height: 0 }],
    ['events', 'wx.onThemeChange', { theme: 'dark' }],
    ['events', 'wx.onWindowStateChange', { state: 'maximize' }],
    ['events', 'wx.onNetworkWeakChange', { networkType: 'wifi', weakNet: true }],
    ['events', 'wx.onNetworkWeakChange', { networkType: 'wifi', weakNet: false }],
    ['events', 'wx.onAudioInterruptionBegin', { errMsg: 'onAudioInterruptionBegin:ok' }],
    ['events', 'wx.onAudioInterruptionEnd', { errMsg: 'onAudioInterruptionEnd:ok' }],
  ])
})

test('retiring one preview detaches its controls without affecting another owner', () => {
  const first = preview(), second = preview()
  const old = first.present(), live = second.present()
  retirePreviewEvents(first.document)
  key(old, 'keydown')
  key(live, 'keydown')
  assert.deepEqual(first.sent, [])
  assert.equal(second.sent[0][1], 'wx.onKeyDown')
})

function guest(engine) {
  const r = createAppServiceTestRealm(engine)
  const events = ['ThemeChange', 'BeforePageLoad', 'AfterPageLoad', 'AppRouteDone']
  const capabilities = Object.fromEntries(events.flatMap(name => [['wx.on' + name, 'partial'], ['wx.off' + name, 'partial']]))
  const { batchCall, installHostEnvironment, dispatchLifecycleNotification } = r.transports
  installHostEnvironment({ version: '1.0', capabilities, domQuery: false, storage: null, files: null,
    syncApiValues: { __previewWx: { commands: [], fixtures: {}, browser: true, apiCategory: 'default' } }, syncApiErrors: {} })
  dispatchLifecycleNotification('session', {})
  r.run('globalThis.trace = []')
  return {
    ...r,
    emit(api, value) { batchCall(null, '__container_preview_events_event', [{ api, value }]) },
    policy(overrides = {}) { installHostEnvironment({ kind: 'capabilities', capabilities: { ...capabilities, ...overrides } }) },
    navigation(phase, entry) { installHostEnvironment({ kind: 'performance-navigation-' + phase, entry }) },
    page(name) { return batchCall(null, '__container_invoke_page_instance', [11, 0, name, []]) },
  }
}

for (const engine of ['quickjs', 'v8']) {
  test(`${engine}: optional grants activate dormant pairs and retirement invalidates live callbacks`, () => {
    const r = guest(engine)
    assert.throws(() => r.run('wx.onNetworkWeakChange(() => {})'), error => error.code === 'ERR_UNSUPPORTED_CAPABILITY')
    const granted = { 'wx.onNetworkWeakChange': 'partial', 'wx.offNetworkWeakChange': 'partial' }
    r.policy(granted)
    r.run('wx.onNetworkWeakChange(e => trace.push(e.weakNet))')
    r.emit('wx.onNetworkWeakChange', { networkType: 'wifi', weakNet: true })
    r.policy()
    r.policy(granted)
    r.emit('wx.onNetworkWeakChange', { networkType: 'wifi', weakNet: false })
    r.run('wx.onNetworkWeakChange(e => trace.push(e.networkType))')
    r.transports.dispatchLifecycleNotification('retire', {})
    r.emit('wx.onNetworkWeakChange', { networkType: 'wifi', weakNet: false })
    assert.deepEqual(r.json('trace'), [true])
  })

  test(`${engine}: route completion follows the real after-route notification and is consumed once`, () => {
    const r = guest(engine)
    r.policy({ 'wx.onAppRoute': 'partial', 'wx.offAppRoute': 'partial' })
    r.run(`wx.onAppRoute(e => trace.push('route:' + e.path)); wx.onAppRouteDone(e => trace.push('done:' + e.path))`)
    const entry = { routeEventId: 'route-tx:1', path: 'home', query: {}, openType: 'appLaunch', timeStamp: 3, pageId: 11, webviewId: 11 }
    r.navigation('begin', entry)
    r.navigation('finish', entry)
    assert.deepEqual(r.json('trace'), [])
    r.transports.dispatchRouteNotification('after', JSON.stringify(entry))
    r.transports.dispatchRouteNotification('after', JSON.stringify(entry))
    assert.deepEqual(r.json('trace'), ['route:home', 'done:home', 'route:home'])
  })

  test(`${engine}: listener snapshots isolate values, report errors, reject revoked admissions and skip re-added callbacks`, () => {
    const r = guest(engine)
    assert.equal(r.run('typeof __container_preview_events_event'), 'undefined')
    r.run(`function stale() { trace.push('stale') }
      function first(event) {
        trace.push(event.theme); event.theme='mutated'; wx.offThemeChange(stale); wx.onThemeChange(stale);
        throw Error('theme handler');
      }
      wx.onThemeChange(first); wx.onThemeChange(first); wx.onThemeChange(stale);
      wx.onThemeChange(event => trace.push(event.theme))`)
    r.emit('wx.onThemeChange', { theme: 'dark' })
    assert.deepEqual(r.json('trace'), ['dark', 'dark'])
    assert.equal(r.run('__container_errors.some(error => error.message === "theme handler")'), true)
    r.run('wx.offThemeChange(first)')
    r.emit('wx.onThemeChange', { theme: 'light' })
    r.policy({ 'wx.onThemeChange': 'unsupported' })
    r.run(`__container_capabilities['wx.onThemeChange']='full'`)
    assert.throws(() => r.run('wx.onThemeChange(stale)'), error => error.code === 'ERR_UNSUPPORTED_CAPABILITY')
    r.policy()
    r.emit('wx.onThemeChange', { theme: 'dark' })
    r.run('wx.onThemeChange(stale); wx.offThemeChange()')
    r.emit('wx.onThemeChange', { theme: 'dark' })
    assert.deepEqual(r.json('trace'), ['dark', 'dark', 'light', 'stale'])
    assert.throws(() => r.run('wx.offThemeChange(null)'), /listener must be a function/)
  })

  test(`${engine}: only retained load hooks and committed navigation produce correlated route events`, () => {
    const r = guest(engine)
    r.run(`Page({ onLoad() {
      trace.push('page'); wx.onThemeChange(() => trace.push(__container_capture_api_owner() === this));
    }});
    wx.onBeforePageLoad(e => { trace.push(['before', e.path, e.routeEventId]); e.query.id = 'tampered' });
    wx.onAfterPageLoad(e => trace.push(['after', e.query.id, e.page === __container_page_instances['11']]));
    wx.onAppRouteDone(e => trace.push(['done', e.routeEventId, e.webviewId, e.openType]));
    __container_set_current_pages([0],[{index:0, instanceId:11, route:'home'}]);`)
    const entry = { routeEventId: 'route-tx:1', path: 'home', query: { id: '7' }, openType: 'appLaunch', timeStamp: 3 }
    r.emit('wx.onAppRouteDone', { ...entry, webviewId: 100 })
    r.navigation('begin', entry)
    r.page('onLoad')
    r.navigation('finish', { ...entry, pageId: 11, webviewId: 11 })
    r.emit('wx.onThemeChange', { theme: 'dark' })
    const back = { ...entry, routeEventId: 'route-tx:2', openType: 'navigateBack' }
    r.navigation('begin', back)
    r.navigation('finish', { ...back, pageId: 11, webviewId: 11 })
    r.page('onUnload')
    r.emit('wx.onThemeChange', { theme: 'light' })
    const cancelled = { ...entry, routeEventId: 'route-tx:3' }
    r.navigation('begin', cancelled)
    r.navigation('cancel', cancelled)
    r.navigation('finish', { ...cancelled, pageId: 11, webviewId: 11 })
    assert.deepEqual(r.json('trace'), [
      ['before', 'home', entry.routeEventId], 'page', ['after', '7', true],
      ['done', entry.routeEventId, 11, 'appLaunch'], true, ['done', back.routeEventId, 11, 'navigateBack'],
    ])
  })
}
