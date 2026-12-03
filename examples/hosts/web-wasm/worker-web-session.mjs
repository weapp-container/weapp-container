/** Proposed async Worker owner. No generated application WASM or HTTP host. */
import { WorkerRpcClient, WORKER_RPC_VERSION, measureWorkerPayload } from './worker-session-client.mjs'
import { WorkerBridgeTransport } from './worker-bridge-transport.mjs'
import { copyOrderedObservation, copyRendererTransitionObservation, copyWorkerPresenterAttachment, WORKER_RENDERER_TRANSITION_CONTRACT, WORKER_RENDER_SCALE_CONTRACT } from './worker-runtime.mjs'
import { PresentationScheduler } from './presentation-scheduler.mjs'
import { WorkerDomAdapter } from './worker-dom-adapter.mjs'
import { WorkerCanvasKitAdapter } from './worker-canvaskit-adapter.mjs'
import { attachSurfaceInput } from './surface-input.mjs'
import { admitWorkerPack, loadPinnedCanvasKit } from './worker-admission-loader.mjs'
import { InputCausalLedger, INPUT_TIMING_CONTRACT, inputTimingRequestValid } from './input-causal-ledger.mjs'
import { initializeWorkerSession, performRendererTransition, createPresenter, retryRendererTransition, validateWorkerLoad, observeWorkerState, closeWorkerSession } from './worker-session-lifecycle.mjs'
import { setLogicalViewport, setRenderScale } from './worker-session-display-controls.mjs'

// Both declarations are part of this pinned producer's public ABI. They do
// not claim execution evidence; managers reject older producers before handoff.
export { WORKER_RENDER_SCALE_CONTRACT }
export { INPUT_TIMING_CONTRACT }
export const WORKER_OWNER_RENDER_SCALE_CONTRACT = Object.freeze({ version: '1.0', fixed: 'presets-v1',
  auto: 'captured-preview-v2', worker: 'render-scale-1.0' })

export class WorkerWebSessionError extends Error {
  constructor(code, message, details = {}) {
    super(message); this.name = 'WorkerWebSessionError'; this.code = code; Object.assign(this, details)
  }
}
const record = value => value !== null && typeof value === 'object' && !Array.isArray(value)
const invalid = message => new WorkerWebSessionError('ERR_PROTOCOL_VERSION', message)
const stopped = message => new WorkerWebSessionError('ERR_CANCELLED', message)
const check = (condition, code, message) => { if (!condition) throw new WorkerWebSessionError(code, message) }
const sha = value => typeof value === 'string' && /^[a-f0-9]{64}$/.test(value)
const sameOwner = (a, b) => record(a) && record(b)
  && ['workerEpoch', 'sessionId', 'packSha256', 'transportBackend', 'presenterGeneration'].every(key => a[key] === b[key])
const sameRect = (a, b) => record(a) && record(b) && ['x', 'y', 'width', 'height'].every(key => a[key] === b[key])
const same = (a, b) => a === b || Boolean(a && b && typeof a === 'object' && typeof b === 'object'
  && Array.isArray(a) === Array.isArray(b) && Object.keys(a).length === Object.keys(b).length
  && Object.keys(a).every(key => Object.hasOwn(b, key) && same(a[key], b[key])))
const u64 = value => typeof value === 'string' && /^(?:0|[1-9][0-9]*)$/.test(value)
  && value.length <= 20 && BigInt(value) <= 18446744073709551615n
const samePolicy = (a, b) => record(a) && record(b) && a.mode === b.mode
  && (a.mode === 'manifest' || a.mode === 'force' && a.profile === b.profile)
const freeze = (value, seen = new WeakSet()) => {
  if (record(value) || Array.isArray(value)) {
    if (seen.has(value)) return value
    seen.add(value); for (const child of Object.values(value)) freeze(child, seen); Object.freeze(value)
  }
  return value
}
const copy = value => { measureWorkerPayload(value); return freeze(structuredClone(value)) }
const combined = (errors, message) => {
  errors = [...new Set(errors)]
  return errors.length === 1 ? errors[0] : new AggregateError(errors, message)
}
const fatalSurfaceFailure = (value, seen = new Set()) => {
  if (!value || typeof value !== 'object' || seen.has(value)) return false
  seen.add(value)
  return ['ERR_PROTOCOL_VERSION', 'ERR_ENGINE', 'ERR_INVALID_MANIFEST', 'ERR_UNSUPPORTED_CAPABILITY'].includes(value.code)
    || [...(value.errors ?? []), value.cause].some(error => fatalSurfaceFailure(error, seen))
}
const BROWSER_QUERIES_CONTRACT = Object.freeze({ version: '1.0' })
const browserQueriesContract = value => record(value) && Object.keys(value).length === 1
  && Object.hasOwn(value, 'version') && value.version === '1.0'
const defaultDomAdapter = Object.assign(options => new WorkerDomAdapter(options), { browserQueries: BROWSER_QUERIES_CONTRACT })
const defaultFactories = Object.freeze({
  rpc: options => new WorkerRpcClient(options),
  bridge: options => new WorkerBridgeTransport(options),
  scheduler: options => new PresentationScheduler(options),
  domAdapter: defaultDomAdapter,
  canvasAdapter: options => new WorkerCanvasKitAdapter(options),
  input: attachSurfaceInput,
})
function logicalViewport(value) {
  check(record(value) && ['width', 'height'].every(key => Number.isSafeInteger(value[key]) && value[key] > 0 && value[key] <= 4096),
    'ERR_RENDER', 'logical viewport needs width/height in 1..4096')
  return Object.freeze({ width: value.width, height: value.height })
}
function capturedAutoDensity(value) {
  return record(value) && Object.keys(value).length === 5 && value.version === '1.0'
    && value.mode === 'captured-auto' && value.requested === 'auto' && Number.isFinite(value.displayDensity)
    && value.displayDensity > 0 && Number.isFinite(value.effectiveScale) && value.effectiveScale > 0 && value.effectiveScale <= 4
    && value.effectiveScale === value.displayDensity
}
function windowMetrics(value) {
  const result = copy(value)
  check(record(result) && ['windowWidth', 'windowHeight', 'pixelRatio', 'screenWidth', 'screenHeight', 'statusBarHeight', 'screenTop']
    .every(key => Number.isFinite(result[key])) && result.pixelRatio > 0 && result.screenWidth > 0 && result.screenHeight > 0
    && result.statusBarHeight >= 0 && result.screenTop >= 0 && ['portrait', 'landscape'].includes(result.deviceOrientation),
  'ERR_RENDER', 'metrics requires the complete host metrics shape, including simulated pixelRatio')
  logicalViewport({ width: result.windowWidth, height: result.windowHeight })
  if (result.hostLayout !== undefined) {
    const layout = result.hostLayout, insets = layout?.safeInsets
    const exact = (value, names) => record(value) && Object.keys(value).length === names.length && names.every(name => Object.hasOwn(value, name))
    check(exact(layout, ['version', 'safeInsets', 'verticalBarEdge', 'reservedRegions']) && layout.version === 1
      && exact(insets, ['top', 'right', 'bottom', 'left'])
      && Object.values(insets).every(value => Number.isFinite(value) && value >= 0)
      && insets.left + insets.right < result.windowWidth + .5 && insets.top + insets.bottom < result.windowHeight + .5
      && ['left', 'right', 'none'].includes(layout.verticalBarEdge)
      && Array.isArray(layout.reservedRegions) && layout.reservedRegions.length <= 64,
    'ERR_RENDER', 'invalid surface-local hostLayout')
    const ids = new Set()
    for (const region of layout.reservedRegions) {
      check(exact(region, ['id', 'kind', 'x', 'y', 'width', 'height'])
        && typeof region.id === 'string' && region.id.length > 0 && new TextEncoder().encode(region.id).length <= 256
        && !/[\u0000-\u001f\u007f-\u009f]/u.test(region.id) && !ids.has(region.id)
        && ['occlusion', 'division'].includes(region.kind)
        && ['x', 'y', 'width', 'height'].every(key => Number.isFinite(region[key]))
        && region.x >= 0 && region.y >= 0 && region.width > 0 && region.height > 0
        && region.x + region.width <= result.windowWidth + .5 && region.y + region.height <= result.windowHeight + .5,
      'ERR_RENDER', 'invalid surface-local reserved region')
      ids.add(region.id)
    }
  }
  return result
}
const initialMetrics = viewport => windowMetrics({ windowWidth: viewport.width, windowHeight: viewport.height,
  pixelRatio: 1, screenWidth: viewport.width, screenHeight: viewport.height, statusBarHeight: 0, screenTop: 0,
  deviceOrientation: viewport.width > viewport.height ? 'landscape' : 'portrait' })

/**
 * Own exactly one fresh Worker, one bridge and one phased presenter. An outer
 * application manager must await close before executing a replacement owner.
 * `load` success is runtime readiness, not a presentation/input/GPU receipt.
 * Factories/loaders are explicit test/embedding contracts, never fallbacks.
 */
export class WorkerWebSession {
  #root; #document; #window; #mount = null; #sinks; #factories; #admit; #assetsLoader; #raf; #caf
  #storagePersistence = null
  #phase = 'new'; #owner = null; #admission = null; #loadResult = null; #latest = null; #eventSequence = 0n
  #rpc = null; #observedRpc = null; #bridge = null; #adapter = null; #scheduler = null; #assetLease = null
  #input = null; #inputAuthority = null; #inputProof = null; #reportedInputEnabled = false
  #visible = true; #metrics = null; #metricsPending = 0
  #visibilityRevision = 0n; #visibilityPending = 0
  #metricsRevision = 0n; #metricsFence = null
  #surfaceRecovery = null
  #loadAbort = null; #loadTask = null; #loadPromise = null; #closePromise = null; #cancelTask = null
  #publicWaits = new Set(); #controlTail = Promise.resolve(); #listeners = []; #diagnostics = []; #cleanupErrors = []
  #fatal = null; #emitting = false
  #browserQueries = null; #startupQueries = []; #startupQueryCount = 0; #startupQueryBytes = 0
  #runtimeOwner = null; #rendererTransitions = null; #presenter = null; #transition = null; #presenterOptions = null
  #retiredPresenters = []
  #inputTimingOptions = null; #inputLedger = null; #inputTimingClock; #inputTimingFailures = 0
  #identityRevocation = null

  #sessionContext() {
    const session = this
    return {
      current: (...args) => session.#current(...args),
      ready: (...args) => session.#ready(...args),
      publicWait: (...args) => session.#publicWait(...args),
      get inputTimingOptions() { return session.#inputTimingOptions },
      get rendererTransitions() { return session.#rendererTransitions },
      set rendererTransitions(value) { session.#rendererTransitions = value },
      get storagePersistence() { return session.#storagePersistence },
      set storagePersistence(value) { session.#storagePersistence = value },
      get presenterOptions() { return session.#presenterOptions },
      set presenterOptions(value) { session.#presenterOptions = value },
      get metrics() { return session.#metrics },
      set metrics(value) { session.#metrics = value },
      get mount() { return session.#mount },
      set mount(value) { session.#mount = value },
      get document() { return session.#document },
      get root() { return session.#root },
      get rpc() { return session.#rpc },
      set rpc(value) { session.#rpc = value },
      get factories() { return session.#factories },
      receiveEvent: (...args) => session.#receiveEvent(...args),
      fault: (...args) => session.#fault(...args),
      get observedRpc() { return session.#observedRpc },
      set observedRpc(value) { session.#observedRpc = value },
      requestHost: (...args) => session.#requestHost(...args),
      get bridge() { return session.#bridge },
      set bridge(value) { session.#bridge = value },
      record: (...args) => session.#record(...args),
      get loadAbort() { return session.#loadAbort },
      get admission() { return session.#admission },
      set admission(value) { session.#admission = value },
      admit: (...args) => session.#admit(...args),
      get owner() { return session.#owner },
      set owner(value) { session.#owner = value },
      get runtimeOwner() { return session.#runtimeOwner },
      set runtimeOwner(value) { session.#runtimeOwner = value },
      get inputLedger() { return session.#inputLedger },
      set inputLedger(value) { session.#inputLedger = value },
      get inputTimingClock() { return session.#inputTimingClock },
      get browserQueries() { return session.#browserQueries },
      set browserQueries(value) { session.#browserQueries = value },
      get assetsLoader() { return session.#assetsLoader },
      validateLoad: (...args) => session.#validateLoad(...args),
      get loadResult() { return session.#loadResult },
      set loadResult(value) { session.#loadResult = value },
      attachment: (...args) => session.#attachment(...args),
      createPresenter: (...args) => session.#createPresenter(...args),
      acceptInput: (...args) => session.#acceptInput(...args),
      adapterFacade: (...args) => session.#adapterFacade(...args),
      blockSurfaceRecovery: (...args) => session.#blockSurfaceRecovery(...args),
      copyObservation: (...args) => session.#copyObservation(...args),
      deliverBatch: (...args) => session.#deliverBatch(...args),
      fatalSurfaceFailure,
      freezePresenter: (...args) => session.#freezePresenter(...args),
      installInput: (...args) => session.#installInput(...args),
      lostSurface: (...args) => session.#lostSurface(...args),
      presenterBridge: (...args) => session.#presenterBridge(...args),
      presenterRpc: (...args) => session.#presenterRpc(...args),
      queryBatch: (...args) => session.#queryBatch(...args),
      setDomFence: (...args) => session.#setDomFence(...args),
      setWindowMetrics: (...args) => session.setWindowMetrics(...args),
      syncInput: (...args) => session.#syncInput(...args),
      get phase() { return session.#phase },
      set phase(value) { session.#phase = value },
      get latest() { return session.#latest },
      set latest(value) { session.#latest = value },
      queueRendererTransition: (...args) => session.#queueRendererTransition(...args),
      get adapter() { return session.#adapter },
      set adapter(value) { session.#adapter = value },
      live: (...args) => session.#live(...args),
      get scheduler() { return session.#scheduler },
      set scheduler(value) { session.#scheduler = value },
      installListeners: (...args) => session.#installListeners(...args),
      emit: (...args) => session.#emit(...args),
      ready: (...args) => session.#ready(...args),
      beginPresenterRetirement: (...args) => session.#beginPresenterRetirement(...args),
      drainPresenterActual: (...args) => session.#drainPresenterActual(...args),
      actualTransition: (...args) => session.#actualTransition(...args),
      get input() { return session.#input },
      set input(value) { session.#input = value },
      get assetLease() { return session.#assetLease },
      set assetLease(value) { session.#assetLease = value },
      get surfaceRecovery() { return session.#surfaceRecovery },
      set surfaceRecovery(value) { session.#surfaceRecovery = value },
      get inputAuthority() { return session.#inputAuthority },
      set inputAuthority(value) { session.#inputAuthority = value },
      get inputProof() { return session.#inputProof },
      set inputProof(value) { session.#inputProof = value },
      get transition() { return session.#transition },
      set transition(value) { session.#transition = value },
      get metricsFence() { return session.#metricsFence },
      get metricsRevision() { return session.#metricsRevision },
      get visibilityPending() { return session.#visibilityPending },
      get visible() { return session.#visible },
      set visible(value) { session.#visible = value },
      get presenter() { return session.#presenter },
      set presenter(value) { session.#presenter = value },
      disposeUntransferredCanvas: (...args) => session.#disposeUntransferredCanvas(...args),
      get cleanupErrors() { return session.#cleanupErrors },
      get retiredPresenters() { return session.#retiredPresenters },
      get closePromise() { return session.#closePromise },
      set closePromise(value) { session.#closePromise = value },
      timing: (...args) => session.#timing(...args),
      get startupQueries() { return session.#startupQueries },
      get startupQueryCount() { return session.#startupQueryCount },
      set startupQueryCount(value) { session.#startupQueryCount = value },
      get startupQueryBytes() { return session.#startupQueryBytes },
      set startupQueryBytes(value) { session.#startupQueryBytes = value },
      get publicWaits() { return session.#publicWaits },
      get listeners() { return session.#listeners },
      get loadTask() { return session.#loadTask },
      get raf() { return session.#raf },
      get caf() { return session.#caf },
      get identityRevocation() { return session.#identityRevocation },
      get cancelTask() { return session.#cancelTask },
      get controlTail() { return session.#controlTail },
      get fatal() { return session.#fatal },
      BROWSER_QUERIES_CONTRACT,
      WorkerWebSessionError,
      INPUT_TIMING_CONTRACT,
      InputCausalLedger,
      WORKER_RENDERER_TRANSITION_CONTRACT,
      WORKER_RENDER_SCALE_CONTRACT,
      browserQueriesContract,
      capturedAutoDensity,
      check,
      combined,
      copy,
      copyWorkerPresenterAttachment,
      initialMetrics,
      invalid,
      record,
      loadPinnedCanvasKit,
      logicalViewport,
      measureWorkerPayload,
      same,
      sameOwner,
      samePolicy,
      sha,
      stopped,
      windowMetrics,
    }
  }
  constructor({ surfaceRoot, onBatch, onState, onDiagnostic, onError, onInput, onSurface, onStorageSnapshot,
    admitPack = admitWorkerPack, loadRendererAssets = loadPinnedCanvasKit,
    requestFrame = callback => globalThis.requestAnimationFrame(callback),
    cancelFrame = handle => globalThis.cancelAnimationFrame(handle), factories = {}, inputTiming,
    inputTimingClock = () => globalThis.performance.now() } = {}) {
    check(surfaceRoot && typeof surfaceRoot.append === 'function' && typeof surfaceRoot.ownerDocument?.createElement === 'function',
      'ERR_RENDER', 'a borrowed surfaceRoot with an ownerDocument is required')
    check([onBatch, onState, onDiagnostic, onError, onInput, onSurface, onStorageSnapshot].every(value => value === undefined || typeof value === 'function')
      && [admitPack, loadRendererAssets, requestFrame, cancelFrame].every(value => typeof value === 'function')
      && record(factories) && Object.entries(factories).every(([key, value]) => Object.hasOwn(defaultFactories, key) && typeof value === 'function'),
    'ERR_INVALID_REQUEST', 'owner hooks, admission, assets and factories must be explicit functions')
    this.#root = surfaceRoot; this.#document = surfaceRoot.ownerDocument; this.#window = this.#document.defaultView
    this.#sinks = { onBatch, onState, onDiagnostic, onError, onInput, onSurface, onStorageSnapshot }
    this.#admit = admitPack; this.#assetsLoader = loadRendererAssets; this.#raf = requestFrame; this.#caf = cancelFrame
    this.#factories = Object.freeze({ ...defaultFactories, ...factories })
    check(inputTiming === undefined || inputTimingRequestValid(inputTiming), 'ERR_PROTOCOL_VERSION', 'unsupported input timing request')
    check(typeof inputTimingClock === 'function', 'ERR_INVALID_REQUEST', 'input timing clock must be explicit monotonic milliseconds')
    this.#inputTimingOptions = inputTiming === undefined ? null : copy(inputTiming); this.#inputTimingClock = inputTimingClock
  }
  get owner() { return this.#owner }
  get nativeComponentRoot() { return this.#mount || this.#root }
  get runtimeOwner() { return this.#runtimeOwner }
  get observation() { return this.#latest }
  get inputTiming() {
    try { return this.#inputLedger ? Object.freeze({ ...this.#inputLedger.snapshot(), observerFailures: this.#inputTimingFailures }) : null }
    catch { return Object.freeze({ version: '1.0', gate: Object.freeze({ status: 'blocked', missing: ['input-ledger-failed', 'compositor-presentation-feedback'] }), observerFailures: ++this.#inputTimingFailures }) }
  }
  #timing(action) { try { return action(this.#inputLedger) } catch { this.#inputTimingFailures++; return undefined } }
  get status() {
    return Object.freeze({ phase: this.#phase, owner: this.#owner, observation: this.#latest,
      ...(this.#rendererTransitions ? { runtimeOwner: this.#runtimeOwner, presenterBinding: this.#presenter?.binding ?? this.#latest?.state.presenterBinding,
        presenterTransition: this.#transition ? Object.freeze({ version: '1.0', phase: this.#transition.phase,
          cleanupUncertain: this.#transition.cleanupUncertain === true, error: this.#transition.error ?? null }) : null } : {}),
      runtimeReady: this.#loadResult !== null && this.#phase === 'ready' && this.#identityRevocation === null,
      presentation: this.#scheduler?.status ?? null, visible: this.#visible, metricsPending: this.#metricsPending,
      metricsFence: Object.freeze({ revision: String(this.#metricsRevision), phase: this.#metricsFence?.phase ?? 'open' }),
      windowMetrics: this.#metrics,
      surfaceRecovery: this.#surfaceRecovery ? Object.freeze({ version: '1.0', lossId: this.#surfaceRecovery.lossId,
        phase: this.#surfaceRecovery.phase, surfaceGeneration: this.#surfaceRecovery.generation ?? null }) : null,
      inputEnabled: this.#effectiveInput(), requiresRestart: this.#latest?.state.requiresRestart === true || this.#fatal !== null || this.#identityRevocation !== null,
      hostIdentityRevoked: this.#identityRevocation !== null,
      identityRevocation: this.#identityRevocation ? Object.freeze({ phase: this.#identityRevocation.phase,
        attempts: this.#identityRevocation.attempts, error: this.#identityRevocation.error }) : null,
      fault: this.#fatal, diagnostics: Object.freeze([...this.#diagnostics]) })
  }
  #live() { return ['loading', 'ready'].includes(this.#phase) && !this.#fatal && !this.#identityRevocation && !this.#loadAbort?.signal.aborted }
  #ready() { check(this.#phase === 'ready' && this.#live(), 'ERR_CANCELLED', 'Worker owner is not ready; create a replacement after a fault/close') }
  #current() { if (!this.#live()) throw stopped('Worker owner was retired during initialization') }
  #invoke(name, value) {
    const returned = this.#sinks[name]?.(value)
    if (returned && typeof returned.then === 'function') {
      // Observational callbacks own no surface/Worker lease. Observe an invalid
      // async callback's rejection without holding the Worker event-credit lane.
      void Promise.resolve(returned).catch(error => { this.#retain(error); this.#cleanupErrors.push(error) })
      throw invalid(`${name} must return synchronously`)
    }
  }
  #retain(error) {
    this.#diagnostics.push(error); if (this.#diagnostics.length > 32) this.#diagnostics.shift()
  }
  #record(error) {
    this.#retain(error)
    try { this.#invoke('onDiagnostic', error) } catch (failure) { this.#cleanupErrors.push(failure) }
  }
  #emit() {
    if (this.#emitting) return
    this.#emitting = true
    try { this.#invoke('onState', this.status) } catch (error) { this.#fault(error) }
    finally { this.#emitting = false }
  }
  #fault(error) {
    if (!error || typeof error !== 'object') error = new WorkerWebSessionError('ERR_ENGINE', String(error))
    if (this.#phase === 'closed') { this.#cleanupErrors.push(error); return }
    const first = this.#fatal === null
    this.#fatal ??= error
    if (this.#phase !== 'closing') this.#phase = 'faulted'
    this.#inputAuthority = null
    try { this.#input?.reset() } catch (failure) { this.#cleanupErrors.push(failure) }
    try { this.#adapter?.freezeInput('owner-fault') } catch (failure) { this.#cleanupErrors.push(failure) }
    if (!this.#cancelTask && this.#adapter) {
      // Defer the call after publishing the barrier to tolerate reentrant hooks.
      this.#cancelTask = Promise.resolve().then(() => this.#adapter.cancelOwnedWork('owner-fault'))
      void this.#cancelTask.catch(failure => { this.#cleanupErrors.push(failure) })
    }
    // The first failure owns session state, not all later diagnostics. An
    // original observation can fault first; retain the real event error too.
    // Reentrant handling of the same Error object needs no duplicate notice.
    if (!this.#diagnostics.includes(error)) this.#record(error)
    if (first) {
      try { this.#invoke('onError', error) } catch (failure) { this.#cleanupErrors.push(failure) }
    }
    this.#emit()
  }
  #blockSurfaceRecovery(error) {
    const recovery = this.#surfaceRecovery
    if (!recovery || fatalSurfaceFailure(error)) { this.#fault(error); return }
    recovery.phase = 'blocked'; this.#inputAuthority = null
    // The application realm and timer pump stay alive. A local GPU failure
    // owns no authority to terminate or replace the immutable Worker owner.
    if (!this.#diagnostics.includes(error)) this.#record(error)
    this.#emit()
  }

  load(options = {}) {
    if (this.#loadPromise) return this.#loadPromise
    if (this.#phase !== 'new') return Promise.reject(stopped('this owner cannot load another application'))
    this.#phase = 'loading'; this.#loadAbort = new AbortController()
    // Publish both barriers before any constructor/injected callback executes.
    // close waits loadTask, not loadPromise (which may itself await close).
    this.#loadTask = Promise.resolve().then(() => this.#initialize(options))
    this.#loadPromise = this.#loadTask.catch(async error => {
      if (this.#phase !== 'closing' && this.#phase !== 'closed') this.#fault(error)
      try { await this.close() } catch (cleanup) {
        if (cleanup === error) throw error
        throw combined([error, cleanup], 'Worker load and owned cleanup failed')
      }
      throw error
    })
    void this.#loadPromise.catch(() => {})
    return this.#loadPromise
  }
    async #initialize(options) { return initializeWorkerSession(this.#sessionContext(), options) }
  #presenterContext(slot) {
    const state = this.#latest?.state
    check(slot === this.#presenter && slot?.active && state && !state.transitionRequired && !state.requiresRestart
      && state.lifecycle === 'Active' && state.currentPage && same(slot.binding, state.presenterBinding),
    'ERR_CANCELLED', 'presenter request belongs to a retired binding/page or pending transition')
    return copy({ presenterBinding: slot.binding, pageId: state.currentPage.pageId,
      inputLifetimeRevision: state.inputLifetimeRevision, surfaceGeneration: state.surfaceGeneration })
  }
  #presenterRpc(slot) {
    return Object.freeze({ workerEpoch: slot.owner.workerEpoch, sessionId: slot.owner.sessionId, actualFinalContract: '1.0',
      requestHost: (op, payload, options) => {
        if (op === 'metrics' || op === 'renderer.transition' || op === 'load' || op === 'close') return this.#rejectUnpostedPresenter(invalid('owner controls cannot be issued by a presenter'), options)
        let context
        try { context = this.#presenterContext(slot) } catch (error) { return this.#rejectUnpostedPresenter(Object.assign(error, { localCancellation: true }), options) }
        return this.#requestHost(op, { ...payload, presentationContext: context }, options)
      } })
  }
  #presenterBridge(slot, rpc) {
    const bridge = this.#bridge
    return Object.freeze({ rpc, sessionId: slot.owner.sessionId, workerEpoch: slot.owner.workerEpoch,
      get closed() { return bridge.closed }, get connected() { return bridge.connected },
      setSession: sessionId => bridge.setSession(sessionId), receiveBatch: batch => bridge.receiveBatch(batch), dispose() {},
      request: (op, payload, options = {}) => {
        let context
        try { context = this.#presenterContext(slot) } catch (error) { return Promise.reject(Object.assign(error, { localCancellation: true })) }
        return bridge.request(op, payload, { ...options, hostContext: { ...options.hostContext, presentationContext: context } })
      } })
  }
  #freezePresenter(reason) {
    this.#inputAuthority = null; this.#inputProof = null
    this.#input?.reset()
    if (this.#presenter?.active === false) return
    this.#adapter?.freezeInput(reason); this.#scheduler?.suspend(reason)
  }
  async #drainPresenterActual(slot) {
    // No request can enter this slot after active=false. Snapshot until empty
    // for finals that synchronously enqueue their own exact-generation cleanup.
    while (slot.actual.size) await Promise.all([...slot.actual].map(entry => entry.promise))
  }
  #actualTransition(payload) {
    let resolve, reject
    const final = new Promise((yes, no) => { resolve = yes; reject = no })
    const request = this.#requestHost('renderer.transition', payload, {
      onLateResponse: message => {
        if (message.payload?.status === 'ok') resolve(message.payload.result)
        else if (message.payload?.status === 'error') reject(Object.assign(new WorkerWebSessionError(message.payload.error.code, message.payload.error.message), { details: message.payload.error }))
      },
      onActualFinal: receipt => {
        if (receipt?.version !== '1.0' || !['final', 'not-posted'].includes(receipt.status)) reject(new WorkerWebSessionError('ERR_RPC_CLEANUP', 'renderer transition has no genuine actual final', { receipt }))
        else if (receipt.status === 'not-posted') reject(new WorkerWebSessionError('ERR_CANCELLED', 'renderer transition was not posted; no native final can arrive', { receipt }))
      } })
    void request.then(resolve, error => {
      // A public timeout is not a native transition outcome. Retain the same
      // operation until its genuine late final, or the exact close barrier.
      if (!['ERR_RPC_TIMEOUT', 'ERR_RPC_CANCELLED'].includes(error?.code)) reject(error)
    })
    return final
  }
  #beginPresenterRetirement(transition) {
    if (transition.retirement) return
    const slot = transition.old
    let resolve, reject
    transition.retirement = new Promise((yes, no) => { resolve = yes; reject = no })
    void transition.retirement.catch(() => {})
    transition.resolveRetirement = resolve; transition.rejectRetirement = reject
    transition.phase = 'draining'
    this.#inputAuthority = null; this.#inputProof = null; this.#input?.reset()
    slot.active = false
    check(typeof slot.adapter?.beginPresenterRetirement === 'function', 'ERR_PROTOCOL_VERSION', 'negotiated presenter must own an explicit native retirement barrier')
    // Install the DOM remote-retirement barrier before aborting candidates or
    // suspending the scheduler. A prior owner control may hold controlTail;
    // strict candidate cleanup must already know which actual final to await.
    transition.localCancellation = slot.adapter.beginPresenterRetirement(transition.retirement)
    void Promise.resolve(transition.localCancellation).catch(() => {})
    slot.scheduler.suspend('presenter-generation-retired')
  }
  #queueRendererTransition() {
    if (this.#transition?.task) return this.#transition.task
    const transition = this.#transition ?? { phase: 'draining', task: null, old: this.#presenter, error: null }
    this.#transition = transition
    const task = this.#controlTail.then(() => {
      if (transition.setupFailure) throw transition.setupFailure
      return this.#performRendererTransition(transition)
    })
    transition.task = task
    this.#controlTail = task.catch(() => {})
    try { this.#beginPresenterRetirement(transition) } catch (error) { transition.setupFailure = error }
    void task.catch(error => {
      if (this.#transition !== transition || ['closing', 'closed'].includes(this.#phase)) return
      transition.phase = 'blocked'; transition.error = error
      this.#record(error); this.#emit()
    }).finally(() => { if (transition.task === task) transition.task = null })
    return task
  }
  async #performRendererTransition(transition) { return performRendererTransition(this.#sessionContext(), transition) }
  retryRendererTransition() { return retryRendererTransition(this.#sessionContext()) }
  #disposeUntransferredCanvas(slot) {
    if (!slot?.canvas || slot.canvasTransferred) return
    if (slot.canvasCleanupFailure) throw slot.canvasCleanupFailure
    try { slot.canvas.remove(); slot.canvas = null }
    catch (error) { slot.canvasCleanupFailure = error; throw error }
  }
  #attachment() {
    if (!this.#rendererTransitions) return null
    return copy({ version: '1.0', runtimeOwner: this.#runtimeOwner,
      presenterBinding: this.#latest.state.presenterBinding, observation: this.#latest })
  }
    async #createPresenter(signal) { return createPresenter(this.#sessionContext(), signal) }
    #validateLoad(result) { return validateWorkerLoad(this.#sessionContext(), result) }

  #copyObservation(raw) {
    return this.#rendererTransitions ? copyRendererTransitionObservation(raw, this.#runtimeOwner) : copyOrderedObservation(raw, this.#owner)
  }
    #observe(raw) { return observeWorkerState(this.#sessionContext(), raw) }
  #observeResult(op, result) {
    try {
      if(op!=='native.api-resource') {
        if (!record(result) || result.observation === undefined) throw invalid(`${op} omitted the negotiated original Worker observation`)
        this.#observe(result.observation)
      }
    } catch (error) { this.#fault(error) }
    // Preserve actual successful native effects/finals even when observation
    // processing faults this owner. The adapter's guarded isCurrent prevents ACK
    // metadata or a later continuation from restoring input after that fault.
    if (op === 'renderer.transition' && Array.isArray(result?.batch?.messages)) this.#deliverBatch(result.batch)
    if (['native.complete','native.event','native.phone','native.component'].includes(op) && Array.isArray(result?.batch?.messages)) this.#deliverBatch(result.batch)
    if ((['bridge', 'view.abort', 'view.sample.abort'].includes(op)) && Array.isArray(result?.messages)) this.#batchNotice(result)
    else if (op === 'view.retire' && Array.isArray(result?.messages)) this.#deliverBatch(result)
    return result
  }
  #observeError(op, error) {
    const wire = error?.details
    if (record(wire) && wire.observation !== undefined) {
      try { this.#observe(wire.observation) } catch (failure) { this.#fault(failure) }
    } else if (this.#loadResult && record(wire) && typeof wire.code === 'string') this.#fault(invalid(`${op} error omitted its final ordered observation`))
    // finish() can fail refreshing state after a real bridge turn committed.
    // Frame/ACK batches belong to the CanvasKit consumer (which preserves them
    // independently); only raw bridge/metrics finals are owner ingress here.
    if (!['bridge', 'metrics', 'view.abort', 'view.sample.abort', 'view.retire', 'renderer.transition'].includes(op)) return
    const visited = new Set(), delivered = new Set(), stack = [{ value: wire, depth: 0 }]
    while (stack.length) {
      const { value, depth } = stack.pop()
      if (!record(value) || visited.has(value) || depth > 8) continue
      visited.add(value)
      if (op === 'renderer.transition' && Array.isArray(value.batch?.messages) && !delivered.has(value.batch)) {
        delivered.add(value.batch)
        try { this.#deliverBatch(value.batch) } catch (failure) { this.#fault(failure) }
      }
      if (Array.isArray(value.committedResult?.messages) && !delivered.has(value.committedResult)) {
        delivered.add(value.committedResult)
        try {
          // A retained success is evidence, not a replacement for the failed
          // outer turn. Correlating it here would resolve the still-pending
          // inner request before the original RPC rejection can reject it.
          if (['bridge', 'view.abort', 'view.sample.abort'].includes(op)) this.#batchNotice(value.committedResult)
          else this.#deliverBatch(value.committedResult)
        } catch (failure) { this.#fault(failure) }
      }
      for (const key of ['details', 'originalDetails']) if (record(value[key])) stack.push({ value: value[key], depth: depth + 1 })
    }
  }
  #rejectUnpostedPresenter(error, options = {}) {
    const callbackFailure = (message, cause) => {
      const failure = new WorkerWebSessionError('ERR_RPC_CALLBACK', message, { ...(cause === undefined ? {} : { cause }) })
      this.#cleanupErrors.push(failure); this.#record(failure); return failure
    }
    try {
      const returned = options?.onActualFinal?.(Object.freeze({ version: '1.0', status: 'not-posted', requestId: null }))
      if (returned && typeof returned.then === 'function') {
        void Promise.resolve(returned).catch(cause => { callbackFailure('local actual-final callback rejected', cause) })
        throw callbackFailure('local actual-final lifetime callback must be synchronous')
      }
    } catch (cause) {
      const failure = cause?.code === 'ERR_RPC_CALLBACK' ? cause : callbackFailure('local actual-final lifetime callback failed', cause)
      error = combined([error, failure], 'presenter local admission and actual-final callback failed')
    }
    return Promise.reject(error)
  }
  #requestHost(op, payload, options = {}) {
    // Keep the established fixed-family promise/control path unchanged. Only
    // negotiated mixed presenters need the extra local-admission final scope.
    if (!this.#rendererTransitions) return this.#requestHostEntered(op, payload, options, () => {})
    return this.#requestHostWithAdmissionFinal(op, payload, options)
  }
  async #requestHostWithAdmissionFinal(op, payload, options) {
    let entered = false
    try { return await this.#requestHostEntered(op, payload, options, () => { entered = true }) }
    catch (error) {
      // The scoped RPC advertises actual-final 1.0. Rejecting before the sole
      // raw RPC must settle that ownership too; an entered timeout must not.
      if (!entered) return this.#rejectUnpostedPresenter(error, options)
      throw error
    }
  }
  async #requestHostEntered(op, payload, options, enter) {
    if (op === 'close') throw invalid('only the owning close barrier can close the Worker')
    if (op === 'bridge') {
      const envelope = payload?.envelope
      const blocked = envelope?.op === 'event.batch' && !this.#effectiveInput()
        || ['view.events', 'view.geometry'].includes(envelope?.op) && !this.#domInputGate(envelope.payload?.key)
      if (blocked) throw Object.assign(stopped('input is frozen during owner/visibility/metrics transition'), { localCancellation: true })
    }
    const presenterOperation = this.#rendererTransitions && (['frame', 'frame.current', 'surface.recover', 'ack', 'resource', 'scale', 'retire', 'abort', 'view.retire', 'view.abort', 'view.sample.abort'].includes(op)
      || op === 'bridge' && ['render.commit', 'event.batch', 'view.prepare', 'view.prepare.commit', 'view.presented', 'view.geometry', 'view.events', 'view.query.result', 'view.abort', 'view.animation.baseline', 'view.sample.prepare', 'view.sample.presented', 'view.sample.abort'].includes(payload?.envelope?.op))
    let ownedActual = null, actualOptions = options
    if (presenterOperation) {
      const slot = this.#presenter
      const context = payload?.presentationContext ?? this.#presenterContext(slot)
      check(slot?.active && same(context.presenterBinding, slot.binding), 'ERR_CANCELLED', 'late presenter request cannot adopt a new binding')
      payload = { ...payload, presentationContext: context }
      let resolve, reject
      ownedActual = { promise: new Promise((yes, no) => { resolve = yes; reject = no }) }
      void ownedActual.promise.catch(() => {}); slot.actual.add(ownedActual)
      const priorActual = options.onActualFinal
      actualOptions = { ...options, onActualFinal: receipt => {
        if (slot.actual.delete(ownedActual)) {
          if (receipt?.version === '1.0' && ['final', 'not-posted'].includes(receipt.status)) resolve()
          else { const error = new WorkerWebSessionError('ERR_RPC_CLEANUP', 'presenter request ended without its genuine actual final', { receipt }); this.#cleanupErrors.push(error); reject(error) }
        }
        return priorActual?.(receipt)
      } }
    }

    const late = options.onLateResponse
    const onLateResponse = message => {
      if (!record(message) || message.version !== WORKER_RPC_VERSION || message.kind !== 'response' || message.op !== op
        || message.workerEpoch !== this.#owner?.workerEpoch || message.sessionId !== this.#owner?.sessionId) {
        this.#fault(invalid('late final belongs to another immutable Worker owner/operation')); return
      }
      if (message?.payload?.status === 'ok') {
        if (payload?.inputTiming) this.#timing(ledger => ledger?.applied(message.payload.result?.inputTiming, { late: true }))
        this.#observeResult(op, message.payload.result)
      }
      else if (message?.payload?.status === 'error') this.#observeError(op, { details: message.payload.error })
      // Observation/fault processing occurs BEFORE the consumer sees real ACKs,
      // retained prepares or their late errors. No duplicated response receive.
      return late?.(message)
    }
    let result
    try { enter(); result = await this.#rpc.requestHost(op, payload, { ...actualOptions, onLateResponse }) }
    catch (error) { this.#observeError(op, error); throw error }
    if (payload?.inputTiming) this.#timing(ledger => ledger?.applied(result?.inputTiming, { late: !this.#live() }))
    return this.#observeResult(op, result)
  }
  #receiveEvent(message) {
    try {
      if (!record(message) || message.version !== WORKER_RPC_VERSION || message.kind !== 'event'
        || message.workerEpoch !== this.#rpc?.workerEpoch || message.sessionId !== this.#rpc?.sessionId) throw invalid('Worker event belongs to another owner')
      const match = /^worker-event-([1-9][0-9]*)$/.exec(message.requestId ?? '')
      if (!match || BigInt(match[1]) <= this.#eventSequence) throw invalid('Worker event receipt sequence was duplicated or regressed')
      this.#eventSequence = BigInt(match[1])
      const payload = message.payload
      if (payload?.observation !== undefined) {
        try { this.#observe(payload.observation) } catch (error) { this.#fault(error) }
      }
      if (message.op === 'batch') {
        if (payload?.phase === 'startup') {
          if (this.#latest !== null || this.#loadResult !== null || this.#phase !== 'loading' || payload.observation !== undefined) {
            this.#fault(invalid('startup batch appeared outside the initial load boundary'))
          }
        } else if (payload?.phase !== 'live' || payload?.observation === undefined) {
          this.#fault(invalid('live batch must carry the same-turn original observation before effects'))
        }
        // Always preserve genuine effects after freezing a missing/bad producer
        // contract. Never synthesize an observation or re-enter application JS.
        this.#deliverBatch(payload)
      } else if (message.op === 'dirty') {
        if (payload?.observation === undefined) throw invalid('dirty event omitted original Worker observation')
      } else if (message.op === 'storage.snapshot') {
        check(this.#storagePersistence && record(payload) && Object.keys(payload).length === 3
          && payload.version === '1.0' && payload.packSha256 === this.#owner?.packSha256,
        'ERR_PROTOCOL_VERSION', 'storage snapshot belongs to another product or Worker owner')
        check(record(payload.snapshot) && Object.keys(payload.snapshot).length === 2
          && record(payload.snapshot.values) && Array.isArray(payload.snapshot.undefinedKeys)
          && payload.snapshot.undefinedKeys.length <= 16384
          && payload.snapshot.undefinedKeys.every(key => typeof key === 'string' && key.length > 0 && key.length <= 1024),
        'ERR_STORAGE', 'Worker emitted an invalid storage snapshot')
        check(measureWorkerPayload(payload.snapshot, { maxBytes: 4 * 1024 * 1024 }) <= 4 * 1024 * 1024,
          'ERR_STORAGE', 'Worker storage snapshot exceeds the browser persistence budget')
        const returned = this.#sinks.onStorageSnapshot?.(copy(payload.snapshot))
        if (returned && typeof returned.then === 'function') throw invalid('storage snapshot callback must be synchronous')
      } else if (message.op === 'diagnostic') this.#record(payload)
      else if (message.op === 'fault') this.#fault(new WorkerWebSessionError(payload?.error?.code ?? payload?.code ?? 'ERR_ENGINE',
        payload?.error?.message ?? payload?.message ?? 'Worker fault', { details: payload }))
      else throw invalid('unknown Worker owner event')
    } catch (error) { this.#fault(error) }
    // Deliberately no Promise/RAF/resource await: promptly release event credit.
  }
  #queryBatch(batch) {
    if (!this.#browserQueries) return
    if (this.#transition && this.#transition.phase !== 'awaiting-presentation' || this.#owner?.transportBackend !== 'browser-view') return
    if (this.#adapter) {
      const returned = this.#adapter.receiveQueryBatch(batch)
      if (returned && typeof returned.then === 'function') {
        void Promise.resolve(returned).catch(error => this.#record(error))
        throw invalid('browser query batch ingress must return synchronously')
      }
      return
    }
    if (this.#phase !== 'loading') return
    const messages = Array.isArray(batch?.messages) ? batch.messages.filter(message => message?.op === 'view.query.request') : []
    if (!messages.length) return
    // Startup callbacks normally have no presented lease and emit no request.
    // Retain genuine early requests finitely until adapter construction; never
    // hold Worker event credit, original RPC completion or browser measurement.
    const retained = { messages }, bytes = measureWorkerPayload(retained, { maxBytes: 1024 * 1024 })
    check(messages.length <= 32 - this.#startupQueryCount && bytes <= 1024 * 1024 - this.#startupQueryBytes,
      'ERR_RENDER', 'startup DOM query queue exceeds its count/byte budget')
    this.#startupQueries.push(copy(retained)); this.#startupQueryCount += messages.length; this.#startupQueryBytes += bytes
  }
  #batchNotice(batch) {
    // A genuine late final can still settle an internal cleanup lease. Retired
    // account effects must never reach queries or the host's business sink.
    if (this.#identityRevocation) return
    try { this.#queryBatch(batch) } catch (error) { this.#fault(error) }
    try { this.#invoke('onBatch', batch) } catch (error) { this.#fault(error) }
  }
  #deliverBatch(batch) {
    this.#bridge?.receiveBatch(batch)
    this.#batchNotice(batch)
  }

  #presentationCurrent(revision, slot = this.#presenter) {
    return this.#live() && this.#visible && this.#visibilityPending === 0 && slot === this.#presenter && slot?.active !== false
      && (!this.#transition || this.#transition.phase === 'awaiting-presentation') && revision === String(this.#metricsRevision)
      && this.#metricsFence?.phase !== 'pending'
      && (!this.#surfaceRecovery || this.#surfaceRecovery.phase === 'awaiting-presentation')
  }
  #adapterFacade(slot = this.#presenter) {
    const adapter = this.#adapter, attempts = new Map()
    const guarded = (context, revision) => Object.freeze({ ...context,
      isCurrent: () => this.#presentationCurrent(revision, slot) && context.isCurrent() })
    const prepare = async (kind, demand, accepted, context) => {
      const revision = String(this.#metricsRevision), scoped = guarded(context, revision)
      // The same captured fence belongs to prepare AND present, even if a newer
      // local request arrives before native metrics is posted or observed.
      const candidate = await (kind === 'template' ? adapter.prepareTemplate(demand, scoped)
        : adapter.preparePaint(demand, accepted, scoped))
      attempts.set(candidate, revision)
      return candidate
    }
    return Object.freeze({
      prepareTemplate: (demand, context) => prepare('template', demand, null, context),
      preparePaint: (demand, accepted, context) => prepare('paint', demand, accepted, context),
      present: async (candidate, context) => {
        const revision = attempts.get(candidate)
        if (revision === undefined) throw invalid('presentation has no captured owner fence')
        const scoped = guarded(context, revision)
        const outcome = await adapter.present(candidate, scoped)
        // Preserve every real ACK, including a retired one. Only the newest
        // actual enabled final can finish the matching metrics transaction.
        if (outcome?.acknowledged === true && outcome.inputEnabled === true && scoped.isCurrent()
          && this.#metricsFence?.revision === revision && this.#metricsFence.phase === 'awaiting-presentation') {
          this.#metricsFence = null; this.#emit()
        }
        if (this.#transition?.phase === 'awaiting-presentation' && outcome?.acknowledged === true
          && outcome.inputEnabled === true && scoped.isCurrent() && slot === this.#presenter) {
          this.#transition = null; this.#emit()
        }
        const recovery = this.#surfaceRecovery
        if (recovery?.phase === 'awaiting-presentation' && outcome?.acknowledged === true && outcome.inputEnabled === true
          && scoped.isCurrent() && candidate.proof?.surfaceGeneration === this.#latest?.state.surfaceGeneration
          && BigInt(candidate.proof.surfaceGeneration) >= BigInt(recovery.generation)
          && BigInt(candidate.proof.surfaceGeneration) > BigInt(recovery.source.state.surfaceGeneration)) {
          this.#surfaceRecovery = null; this.#emit()
        }
        return outcome
      },
      release: async (candidate, context) => {
        try { return await adapter.release(candidate, context) } finally { attempts.delete(candidate) }
      },
      freezeInput: reason => adapter.freezeInput(reason),
      cancelOwnedWork: reason => adapter.cancelOwnedWork(reason), dispose: () => adapter.dispose(),
    })
  }
  #baseInputGate() {
    return this.#phase === 'ready' && this.#live() && this.#visible && this.#visibilityPending === 0 && this.#metricsPending === 0
      && (!this.#transition || this.#transition.phase === 'awaiting-presentation') && !this.#latest?.state.transitionRequired
      && this.#surfaceRecovery === null && this.#latest?.state.lifecycle === 'Active' && !this.#latest.state.requiresRestart
  }
  #inputGate() { return this.#baseInputGate() && this.#metricsFence === null }
  #domInputGate(key) {
    // A freshly confirmed DOM may enqueue its initial geometry before the
    // outer scheduler consumes that final. Its exact actual accepted authority
    // is admissible; an old key or mere receipt never is.
    return this.#baseInputGate() && this.#owner?.transportBackend === 'browser-view'
      && this.#metricsFence?.phase !== 'pending'
      && this.#adapter?.acceptsOwnerInput(key, String(this.#metricsRevision)) === true
  }
  #effectiveInput() {
    if (!this.#inputGate()) return false
    if (this.#owner.transportBackend === 'browser-view') return this.#scheduler?.status.accepted?.inputEnabled === true
    const authority = this.#inputAuthority, state = this.#latest.state, input = authority?.consumedInput
    const accepted = this.#scheduler?.status.accepted, proof = this.#inputProof
    return accepted?.inputEnabled === true && proof !== null && same(accepted.proof, proof)
      && authority?.enabled === true && sameOwner(authority.owner, this.#owner) && authority.canvas === this.#adapter?.canvas
      && authority.surfaceGeneration === proof.surfaceGeneration && same(authority.publication, proof.publication)
      && same(input, proof.consumedInput)
      && authority.surfaceGeneration === state.surfaceGeneration && input?.pageId === state.currentPage?.pageId
      && input?.routePath === state.currentPage?.path && sameRect(input?.viewport, state.viewport)
  }
  #publishInput(value) {
    this.#reportedInputEnabled = this.#effectiveInput()
    this.#invoke('onInput', Object.freeze({ ...value, enabled: this.#reportedInputEnabled }))
  }
  #syncInput() {
    if (this.#inputAuthority && this.#effectiveInput() !== this.#reportedInputEnabled) this.#publishInput(this.#inputAuthority)
  }
  #acceptInput(value) {
    this.#inputAuthority = value?.enabled === true ? value : null
    if (!this.#live() || this.#transition && this.#transition.phase !== 'awaiting-presentation' || !this.#visible) this.#inputAuthority = null
    if (value?.enabled === false) this.#input?.reset()
    this.#publishInput(value)
    this.#emit()
  }
  #lostSurface(value) {
    if (!this.#live()) return
    try {
      check(value?.version === '1.0' && sameOwner(value.owner, this.#owner) && u64(value.lossId)
        && this.#owner.transportBackend === 'external-frame', 'ERR_PROTOCOL_VERSION', 'surface loss needs its immutable actual owner')
      const prior = this.#surfaceRecovery
      if (prior && BigInt(value.lossId) <= BigInt(prior.lossId)) return
      // Publish the input fence and serial control slot before invoking any
      // scheduler/adapter hook. Recovery never closes or replaces this Worker.
      const recovery = { lossId: value.lossId, phase: 'draining', source: this.#latest,
        task: null, drain: null, ticket: null, native: null, generation: null, resumed: false }
      this.#surfaceRecovery = recovery; this.#inputAuthority = null
      this.#queueSurfaceRecovery(recovery)
      this.#input?.reset(); this.#emit()
    } catch (error) { this.#fault(error) }
  }
  #resumeRecoveredSurface() {
    const recovery = this.#surfaceRecovery
    if (!recovery || recovery.phase !== 'awaiting-presentation' || recovery.resumed || !this.#live()
      || !this.#visible || this.#visibilityPending || this.#metricsPending || this.#metricsFence?.phase === 'pending') return
    recovery.resumed = true
    this.#scheduler.resumeOwnedSurface(recovery.ticket, recovery.native)
  }
  #resumePresentation() {
    if (!this.#presentationCurrent(String(this.#metricsRevision))) return
    if (this.#surfaceRecovery) this.#resumeRecoveredSurface()
    else this.#scheduler?.resume()
  }
  #replaceSurfaceRecovery({ deferred = false, retry = false } = {}) {
    const previous = this.#surfaceRecovery
    if (!previous) return
    const recovery = { lossId: previous.lossId, phase: deferred ? 'blocked' : 'draining', source: this.#latest,
      task: null, drain: null, ticket: null, native: null, generation: null, resumed: false, retry }
    this.#surfaceRecovery = recovery
    if (!deferred) this.#queueSurfaceRecovery(recovery)
  }
  #queueSurfaceRecovery(recovery) {
    if (recovery.task) return recovery.task
    let setupFailure
    const current = () => this.#live() && this.#surfaceRecovery === recovery
    const task = this.#controlTail.then(async () => {
      if (setupFailure) throw setupFailure
      recovery.failureOrigin = 'drain'
      const [ticket] = await recovery.drain
      if (!current()) throw stopped('surface recovery belongs to a retired owner/loss')
      recovery.ticket = ticket; recovery.phase = 'recovering'; this.#emit()
      for (let attempt = 0; attempt < 3; attempt++) {
        if (!current()) throw stopped('surface recovery was retired')
        const state = this.#latest.state
        if (state.lifecycle !== 'Active') {
          recovery.phase = 'blocked'; this.#emit(); return Object.freeze({ recovered: false, reason: 'background' })
        }
        const expected = copy({ sessionId: this.#owner.sessionId, pageId: state.currentPage?.pageId,
          routePath: state.currentPage?.path, viewport: state.viewport, rendererProfile: state.rendererProfile,
          templateRevision: state.templateRevision, renderRevision: state.renderRevision,
          inputLifetimeRevision: state.inputLifetimeRevision, surfaceGeneration: state.surfaceGeneration })
        let result
        recovery.failureOrigin = 'native'
        try {
          result = await this.#publicWait({}, options => this.#observedRpc.requestHost('surface.recover', { version: '1.0', expected }, options))
        } catch (error) {
          if (error?.code === 'ERR_CANCELLED' && current()) continue
          throw error
        }
        if (!current()) throw stopped('late native recovery cannot resume a retired surface')
        const native = result?.recovery, observed = result?.observation?.state
        check(native?.version === '1.0' && ['retained', 'render-required'].includes(native.kind)
          && native.sessionId === this.#owner.sessionId && native.previousRenderRevision === expected.renderRevision
          && native.previousInputLifetimeRevision === expected.inputLifetimeRevision && u64(native.inputLifetimeRevision)
          && u64(native.renderRevision)
          && BigInt(native.inputLifetimeRevision) === BigInt(expected.inputLifetimeRevision) + 1n
          && native.inputLifetimeRevision === observed?.inputLifetimeRevision && native.renderRevision === observed?.renderRevision
          && u64(observed?.surfaceGeneration) && BigInt(observed.surfaceGeneration) > BigInt(expected.surfaceGeneration)
          && (native.kind === 'retained' ? BigInt(native.renderRevision) > BigInt(expected.renderRevision)
            : native.renderRevision === expected.renderRevision),
        'ERR_PROTOCOL_VERSION', 'surface recovery requires the actual new native lifetime/generation and retained/render-required result')
        recovery.native = copy(native); recovery.generation = observed.surfaceGeneration
        recovery.failureOrigin = 'surface'
        this.#adapter.resumeOwnedSurface()
        recovery.phase = 'awaiting-presentation'
        this.#resumeRecoveredSurface(); this.#emit()
        return Object.freeze({ recovered: true, recovery: recovery.native })
      }
      recovery.phase = 'blocked'
      this.#record(stopped('surface recovery lost three exact observation races; retry explicitly'))
      this.#emit(); return Object.freeze({ recovered: false, reason: 'observation-race' })
    })
    recovery.task = task; this.#controlTail = task.catch(() => {})
    // Each drain owns actual last use, not the public cancellation receipt.
    try {
      recovery.drain ??= Promise.all([this.#scheduler.suspendOwnedSurface('webgl-context-lost'),
        this.#adapter.suspendOwnedSurface('webgl-context-lost', { retry: recovery.retry === true })])
      void recovery.drain.catch(() => {})
    } catch (error) { setupFailure = error }
    void task.catch(error => {
      if (!current()) return
      if (recovery.failureOrigin !== 'native' || ['ERR_CANCELLED', 'ERR_RPC_CANCELLED', 'ERR_RPC_TIMEOUT', 'ERR_TIMEOUT'].includes(error?.code)) this.#blockSurfaceRecovery(error)
      else this.#fault(error)
    }).finally(() => { if (recovery.task === task) recovery.task = null })
    return task
  }
  retrySurfaceRecovery() {
    try {
      this.#ready()
      check(this.#surfaceRecovery !== null, 'ERR_INVALID_REQUEST', 'there is no lost surface to recover')
      if (this.#surfaceRecovery.phase === 'awaiting-presentation') {
        this.#resumeRecoveredSurface()
        this.#scheduler.retry()
        return Promise.resolve(Object.freeze({ recovered: true, recovery: this.#surfaceRecovery.native }))
      }
      if (this.#surfaceRecovery.phase === 'blocked') {
        const recovery = this.#surfaceRecovery
        if (recovery.native && recovery.resumed) {
          // A clean presenter failure retries the existing native fence and
          // exact retained proof. An uncertain release remains rejected by
          // the scheduler and cannot mint another native generation.
          try {
            recovery.phase = 'awaiting-presentation'; this.#scheduler.retry(); this.#emit()
            return Promise.resolve(Object.freeze({ recovered: true, recovery: recovery.native }))
          } catch (error) { recovery.phase = 'blocked'; this.#emit(); throw error }
        }
        this.#scheduler.suspend('surface-retry')
        this.#replaceSurfaceRecovery({ retry: true })
        return this.#surfaceRecovery.task
      }
      return this.#queueSurfaceRecovery(this.#surfaceRecovery)
    } catch (error) { return Promise.reject(error) }
  }
  #installInput(value) {
    // Adapter owns the installed surface through close, including a callback
    // arriving after retirement. Such a callback must not replace a newer
    // helper or escape as fresh presentation evidence.
    if (!this.#live()) return
    const proof = value?.proof, submission = value?.submission, state = this.#latest?.state, consumed = proof?.consumedInput
    check(this.#owner?.transportBackend === 'external-frame' && proof?.version === '1.0'
      && sameOwner(proof.owner, this.#owner) && u64(proof.attemptId) && u64(proof.surfaceGeneration)
      && proof.publication?.kind === 'external-frame' && u64(proof.publication.renderRevision)
      && submission?.version === '1.0' && submission.status === 'submitted' && sameOwner(submission.owner, this.#owner)
      && submission.attemptId === proof.attemptId && submission.surfaceGeneration === proof.surfaceGeneration
      && submission.renderRevision === proof.publication.renderRevision && sameRect(submission.viewport, consumed?.viewport)
      && submission.physicalSize?.width === value.target?.width && submission.physicalSize?.height === value.target?.height,
    'ERR_PROTOCOL_VERSION', 'surface submission must retain its exact original owner and preparation proof')
    if (proof.surfaceGeneration !== state?.surfaceGeneration || consumed?.pageId !== state?.currentPage?.pageId
      || consumed?.routePath !== state?.currentPage?.path || !sameRect(consumed?.viewport, state?.viewport)) return
    check(value.canvas === this.#adapter?.canvas, 'ERR_PROTOCOL_VERSION', 'surface callback does not own the current adapter canvas')
    this.#inputAuthority = null
    this.#inputProof = copy(proof)
    const previous = this.#input; this.#input = null
    previous?.reset(); previous?.dispose()
    this.#current()
    // This canvas belongs to the session. Its backing store is physical; its
    // display box follows the exact frame's logical viewport, independent of
    // render density. Embedders may scale the borrowed outer surface root.
    const viewport = logicalViewport(value.proof?.consumedInput?.viewport)
    value.canvas.style.width = `${viewport.width}px`
    value.canvas.style.height = `${viewport.height}px`
    value.canvas.style.maxWidth = 'none'
    value.canvas.style.maxHeight = 'none'
    const helper = this.#factories.input(value.canvas, { session: () => this.#owner.sessionId,
      active: () => this.#effectiveInput(), epoch: () => this.#latest?.state.surfaceGeneration ?? null,
      logicalSize: () => ({ width: this.#latest.state.viewport.width, height: this.#latest.state.viewport.height }),
      ...(this.#inputLedger ? { inputTiming: {
        capture: value => this.#timing(ledger => ledger.capture({ ...value, state: this.#latest?.state })),
        queued: ids => this.#timing(ledger => ledger.queued(ids)), drop: (ids, reason) => this.#timing(ledger => ledger.drop(ids, reason)),
      } } : {}),
      send: (events, sessionId, generation, inputTiming) => {
        if (sessionId !== this.#owner.sessionId || generation !== this.#latest?.state.surfaceGeneration || !this.#effectiveInput()) {
          return Promise.reject(stopped('queued input belongs to a retired logical surface'))
        }
        return this.request('event.batch', { events }, inputTiming && this.#inputLedger ? { hostContext: { inputTiming } } : {})
      }, onError: error => this.#record(error) })
    // The helper is owned even if an injected callback closed us during attach.
    this.#input = helper
    this.#current(); this.#invoke('onSurface', value)
  }
  #installListeners() {
    const add = (target, name, listener) => {
      if (!target?.addEventListener) return
      target.addEventListener(name, listener); this.#listeners.push(() => target.removeEventListener(name, listener))
    }
    add(this.#document, 'visibilitychange', () => {
      if (this.#phase === 'ready') void this.setVisible(!this.#document.hidden).catch(error => this.#record(error))
    })
    add(this.#window, 'pagehide', () => { void this.close().catch(error => this.#record(error)) })
  }
  #publicWait(options, action) {
    const controller = new AbortController(), parent = options?.signal
    const abort = () => controller.abort(parent?.reason)
    this.#publicWaits.add(controller)
    if (parent) { parent.addEventListener('abort', abort, { once: true }); if (parent.aborted) abort() }
    return Promise.resolve().then(() => { this.#ready(); return action({ ...options, signal: controller.signal }) })
      .finally(() => {
        parent?.removeEventListener('abort', abort); this.#publicWaits.delete(controller)
        if (this.#identityRevocation) throw stopped('old host identity result was revoked')
      })
  }
  request(op, payload, options = {}) {
    if (typeof op !== 'string' || !op || ['app.init', 'app.lifecycle', 'render.commit'].includes(op) || op.startsWith('view.')) {
      return Promise.reject(invalid('startup, lifecycle and presentation operations belong to the owner'))
    }
    return this.#publicWait(options, requestOptions => {
      if (op === 'event.batch' && !this.#effectiveInput()) throw stopped('no accepted current input authority')
      return this.#bridge.request(op, payload, requestOptions)
    })
  }
  /** Host-only capability transport. Guest bridge requests cannot register or
   * mint trusted context. The Worker serializes these on its ordinary owner lane.
   */
  nativeHostServices(op, payload = {}, options = {}) {
    if (!['native.take','native.complete','native.event','native.revoke','native.phone','native.component','native.snapshots','native.components','native.frame','native.media-resource','native.api-resource'].includes(op)) return Promise.reject(invalid('unknown native host services operation'))
    return this.#publicWait(options, requestOptions => this.#observedRpc.requestHost(op, payload, requestOptions))
  }
  revokeHostIdentity() {
    if (!this.#loadResult?.hostServices) return Promise.reject(invalid('native host services were not negotiated'))
    if (this.#identityRevocation && this.#identityRevocation.phase !== 'failed') return this.#identityRevocation.promise
    if (['closing', 'closed'].includes(this.#phase)) return Promise.reject(stopped('identity cleanup belongs to the closing Worker'))
    let resolve, reject
    const promise = new Promise((done, failed) => { resolve = done; reject = failed })
    void promise.catch(() => {})
    // Normal retirement is an irreversible execution fence, not an execution
    // fault. Publish it before callbacks/native posting so reentry shares the
    // same operation and no old input/result can regain authority.
    const retirement = { phase: 'pending', attempts: (this.#identityRevocation?.attempts ?? 0) + 1, error: null, promise }
    this.#identityRevocation = retirement; this.#inputAuthority = null
    for (const action of [() => this.#input?.reset(), () => this.#scheduler?.suspend('host-identity-revoked'),
      ...[...this.#publicWaits].map(controller => () => controller.abort(stopped('host identity revoked')))]) {
      try { action() } catch (error) { this.#fault(error) }
    }
    this.#startupQueries.length = 0; this.#startupQueryCount = 0; this.#startupQueryBytes = 0
    const failed = error => {
      retirement.phase = 'failed'; retirement.error = error
      this.#record(error); this.#emit(); reject(error)
    }
    try {
      Promise.resolve(this.#observedRpc.requestHost('native.revoke', {})).then(result => {
        try {
          check(result?.revoked === true && Array.isArray(result.cancellations), 'ERR_PROTOCOL_VERSION', 'native identity revoke omitted its actual retirement final')
          retirement.phase = 'revoked'; this.#emit(); resolve(result)
        } catch (error) { failed(error) }
      }, failed)
    } catch (error) { failed(error) }
    this.#emit(); return promise
  }
  setRenderScale(scale, options = {}) { return setRenderScale(this.#sessionContext(), scale, options) }
  setLogicalViewport(value, options = {}) { return setLogicalViewport(this.#sessionContext(), value, options) }
  setWindowMetrics(value, options = {}) {
    let metrics
    try {
      this.#ready(); metrics = windowMetrics(value)
      check(this.#metricsRevision < 18446744073709551615n, 'ERR_RENDER', 'owner metrics revision exhausted')
    } catch (error) { return Promise.reject(error) }
    const revision = String(++this.#metricsRevision)
    this.#metricsFence = Object.freeze({ revision, phase: 'pending' })
    this.#metricsPending++
    let setupFailure = null
    // Publish the serial slot before suspension/diagnostic hooks can submit a
    // nested metrics command. Call order and the newest local fence both survive.
    const executing = this.#controlTail.then(() => {
      if (setupFailure) throw setupFailure
      return this.#publicWait(options, async requestOptions => {
        try {
          const result = await this.#observedRpc.requestHost('metrics', metrics, requestOptions)
          this.#deliverBatch(result); this.#metrics = metrics
          return result
        } catch (error) {
          // Cancellation/timeout can occur after native commit. Preserve its
          // original late observation and require replacement; never unfreeze.
          if (!(['closing', 'closed'].includes(this.#phase) && ['ERR_CANCELLED', 'ERR_RPC_CANCELLED'].includes(error?.code))) this.#fault(error)
          throw error
        }
      })
    })
    const task = executing.then(result => {
      this.#metricsPending--
      if (this.#live() && revision === String(this.#metricsRevision) && this.#metricsPending === 0) {
        this.#metricsFence = Object.freeze({ revision, phase: 'awaiting-presentation' })
        if (this.#rendererTransitions && this.#transition && this.#transition.phase !== 'awaiting-presentation') {
          // A queued owner control can finish after the pending observation
          // has synchronously retired its presenter. Persist the new metrics;
          // only the successor may install/release its local input fence.
          this.#emit(); return result
        }
        try {
          if (this.#owner.transportBackend === 'browser-view') this.#setDomFence(revision, false)
          if (this.#live() && revision === String(this.#metricsRevision)) {
            this.#resumePresentation()
          }
        } catch (error) { this.#fault(error); throw error }
      }
      this.#emit(); return result
    }, error => {
      this.#metricsPending--
      // Clearing a queue count grants no permission. The durable fence remains
      // pending/faulted until an explicit replacement or a genuine new final.
      this.#emit(); throw error
    })
    this.#controlTail = task.catch(() => {})
    try {
      if (this.#owner.transportBackend === 'browser-view') this.#setDomFence(revision, true)
      this.#inputAuthority = null; this.#input?.reset()
      if (this.#live() && revision === String(this.#metricsRevision) && this.#presenter?.active !== false) this.#scheduler?.suspend('owner-metrics')
      if (this.#surfaceRecovery) this.#replaceSurfaceRecovery()
    } catch (error) { setupFailure = error; this.#fault(error) }
    this.#emit()
    return task
  }
  #setDomFence(revision, blocked) {
    if (this.#rendererTransitions && this.#transition && (!this.#adapter || this.#presenter?.active === false)) return
    const result = this.#adapter.setOwnerInputFence({ revision, blocked })
    check(record(result) && result.version === '1.0' && result.revision === revision && result.blocked === blocked,
      'ERR_PROTOCOL_VERSION', 'DOM adapter did not synchronously install the exact owner input fence')
  }
  setVisible(visible, options = {}) {
    if (typeof visible !== 'boolean') return Promise.reject(invalid('visible must be a boolean'))
    try {
      this.#ready()
      check(this.#visibilityRevision < 18446744073709551615n, 'ERR_RENDER', 'owner visibility revision exhausted')
    } catch (error) { return Promise.reject(error) }
    const revision = ++this.#visibilityRevision
    this.#visibilityPending++
    let setupFailure = null
    // Publish the serial slot before suspension can reenter through a state
    // callback. Native observations may arrive before the lifecycle final;
    // they remain scheduling inputs while this local visibility fence is held.
    const executing = this.#controlTail.then(() => {
      if (setupFailure) throw setupFailure
      return this.#publicWait(options, requestOptions => this.#bridge.request('app.lifecycle', { event: visible ? 'show' : 'hide' }, requestOptions))
    })
    const failed = error => {
      if (!(['closing', 'closed'].includes(this.#phase) && ['ERR_CANCELLED', 'ERR_RPC_CANCELLED'].includes(error?.code))) this.#fault(error)
      this.#emit(); throw error
    }
    const task = executing.then(result => {
      this.#visibilityPending--
      try {
        if (this.#live() && revision === this.#visibilityRevision) {
          this.#visible = visible
          if (visible && this.#surfaceRecovery?.phase === 'blocked') {
            this.#scheduler.suspend('owner-shown')
            this.#replaceSurfaceRecovery()
          } else if (visible) this.#resumePresentation()
        }
        this.#emit(); return result
      } catch (error) { return failed(error) }
    }, error => {
      this.#visibilityPending--
      return failed(error)
    })
    this.#controlTail = task.catch(() => {})
    if (!visible) this.#visible = false
    this.#inputAuthority = null
    try {
      this.#input?.reset(); this.#adapter?.freezeInput('owner-visibility')
      this.#scheduler?.suspend(visible ? 'owner-show-pending' : 'owner-hidden')
      // Ordinary suspension retires a GPU ticket too. Every visibility
      // control replaces that native-fence transaction; show obtains a fresh
      // ticket only after its genuine lifecycle final, never reuses the old one.
      if (this.#surfaceRecovery) this.#replaceSurfaceRecovery({ deferred: true })
    } catch (error) { setupFailure = error; this.#fault(error) }
    this.#emit()
    return task
  }
  retryPresentation() { this.#ready(); if (this.#transition?.phase === 'blocked') return this.retryRendererTransition(); if (this.#surfaceRecovery) return this.retrySurfaceRecovery(); this.#scheduler.retry(); this.#emit() }

    close() { return closeWorkerSession(this.#sessionContext()) }
}
