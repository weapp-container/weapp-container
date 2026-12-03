import { decodeNativeFrameBinary } from './worker-frame-wire.mjs'
import { routeStyleIds } from './render-inputs.mjs'
import { measureWorkerPayload, WORKER_EVENT_LIMITS, HOST_API_RESOURCE_MAX_BYTES, splitWorkerInputTiming, fitWorkerInputTiming, isWorkerInputTimingRequest } from './worker-session-client.mjs'
import { AppliedInputTrace, INPUT_TIMING_CONTRACT, inputTimingRequestValid } from './input-causal-ledger.mjs'
import { packHostApiWire, unpackHostApiWire } from './host-api-binary-wire.mjs'
import { packWorkerFrameWire, workerFrameResponseLimits } from './worker-frame-wire.mjs'

// This module owns scheduling and verified pack loading. It imports no WASM,
// browser presentation, HTTP runtime transport, DOM, or pixel readback API.
const WORKER_PROTOCOL_VERSION = '1.0'
const WORKER_PACK_BUDGET = 128 * 1024 * 1024
const INDEX_LIMIT = 2 * 1024 * 1024
const MANIFEST_LIMIT = 8 * 1024 * 1024
const RESOURCE_LIMIT = 16 * 1024 * 1024
const TEXT_FONT_LIMIT = 32 * 1024 * 1024
const STORAGE_SNAPSHOT_LIMIT = 4 * 1024 * 1024
const MAX_BLOBS = 16384
const PACK_FETCH_CONCURRENCY = 6
const ORDINARY_LIMIT = 64
const CONTROL_LIMIT = 7 // The eighth reserved slot belongs exclusively to close.
const MESSAGE_LIMIT = 16 * 1024 * 1024
const CONTROL_MESSAGE_LIMIT = 64 * 1024
const IN_FLIGHT_LIMIT = 64 * 1024 * 1024
const CONTROL_RESERVE = 256 * 1024
const U64_MAX = 18446744073709551615n
const CONTROL_OPS = new Set(['retire', 'abort', 'view.retire', 'view.abort', 'view.sample.abort', 'events.ack', 'native.revoke'])
const HOST_OPS = new Set(['load', 'bridge', 'state', 'frame', 'frame.current', 'surface.recover', 'renderer.transition', 'ack', 'resource', 'metrics', 'scale', 'retire', 'abort', 'view.retire', 'view.abort', 'view.sample.abort', 'events.ack', 'close', 'native.take', 'native.complete', 'native.event', 'native.revoke', 'native.phone', 'native.component', 'native.snapshots', 'native.components', 'native.frame', 'native.media-resource', 'native.api-resource'])
const ENVELOPE_KEYS = ['version', 'workerEpoch', 'sessionId', 'requestId', 'kind', 'op', 'payload']
const PURE_BRIDGE_OPS = new Set(['cancel', 'diagnostic', 'error'])
const encoder = new TextEncoder()
const decoder = new TextDecoder('utf-8', { fatal: true })
const record = value => value !== null && typeof value === 'object' && !Array.isArray(value)
const identifier = (value, limit = 128) => typeof value === 'string' && value.length > 0 && value.length <= limit && /^[A-Za-z0-9][A-Za-z0-9._:-]*$/.test(value)
const digestString = value => typeof value === 'string' && /^[0-9a-f]{64}$/.test(value)
const decimal = value => typeof value === 'string' && /^(0|[1-9][0-9]*)$/.test(value) && value.length <= 20 && BigInt(value) <= U64_MAX
const fail = (code, message, details) => Object.assign(new Error(message), { code, ...(details === undefined ? {} : { details }) })
const check = (condition, code, message) => { if (!condition) throw fail(code, message) }
const diagnostic = error => ({ code: error?.code || String(error).match(/ERR_[A-Z_]+/)?.[0] || 'ERR_ENGINE',
  message: error?.message || String(error), ...(error?.details === undefined ? {} : { details: error.details }) })
const rendererProfiles = new Set(['skia', 'skyline-compat', 'webview'])
const WORKER_RENDER_SCALE_CONTRACT = Object.freeze({ version: '1.0', density: 'finite-positive-up-to-4',
  startup: 'before-first-export', target: 'native-exact-revision-v1', update: 'retained-layout', metrics: 'unchanged' })
const transportForProfile = profile => profile === 'webview' ? 'browser-view' : 'external-frame'
const WORKER_RENDERER_TRANSITION_CONTRACT = Object.freeze({ version: '1.0', runtimeOwner: '1.0',
  presenterBinding: '1.0', inputLifetime: '1.0', transitionFinal: '1.0', observation: '2.0' })
const HOST_RENDERER_TRANSITION_CONTRACT = Object.freeze({ version: '1.0', runtimeOwner: '1.0',
  presenterBinding: '1.0', inputLifetime: '1.0', transitionFinal: '1.0' })
const PRESENTER_OPS = new Set(['frame', 'frame.current', 'surface.recover', 'ack', 'resource', 'scale', 'retire', 'abort', 'view.retire', 'view.abort', 'view.sample.abort'])
const PRESENTER_BRIDGE_OPS = new Set(['render.commit', 'event.batch', 'view.prepare', 'view.prepare.commit', 'view.presented', 'view.geometry', 'view.events', 'view.query.result', 'view.abort', 'view.animation.baseline', 'view.sample.prepare', 'view.sample.presented', 'view.sample.abort'])

function parseRendererTransitions(value) {
  if (value === undefined) return null
  check(record(value) && Object.keys(value).length === 1 && value.version === '1.0',
    'ERR_PROTOCOL_VERSION', 'rendererTransitions requires explicit version 1.0')
  return WORKER_RENDERER_TRANSITION_CONTRACT
}

function parseStoragePersistence(value) {
  if (value === undefined) return null
  check(record(value) && (Object.keys(value).length === 1 || Object.keys(value).length === 2)
    && value.version === '1.0' && (Object.keys(value).length === 1 || Object.hasOwn(value, 'snapshot')),
  'ERR_PROTOCOL_VERSION', 'storagePersistence requires version 1.0 and an optional snapshot')
  if (!Object.hasOwn(value, 'snapshot')) return Object.freeze({ version: '1.0' })
  const snapshot = boundedJsonCopy(value.snapshot)
  check(record(snapshot) && Object.keys(snapshot).length === 2 && record(snapshot.values)
    && Array.isArray(snapshot.undefinedKeys) && snapshot.undefinedKeys.length <= 16384
    && snapshot.undefinedKeys.every(key => typeof key === 'string' && key.length > 0 && key.length <= 1024),
  'ERR_STORAGE', 'invalid initial storage snapshot')
  check(encoder.encode(JSON.stringify(snapshot)).length <= STORAGE_SNAPSHOT_LIMIT,
    'ERR_STORAGE', 'initial storage snapshot exceeds the browser persistence budget')
  return Object.freeze({ version: '1.0', snapshot })
}

function copyWorkerPresenterBinding(value, sessionId) {
  value = boundedJsonCopy(value)
  check(record(value) && Object.keys(value).length === 4 && value.version === '1.0'
    && value.sessionId === sessionId && identifier(sessionId) && decimal(value.generation) && value.generation !== '0'
    && ['browser-view', 'external-frame'].includes(value.transportBackend),
  'ERR_PROTOCOL_VERSION', 'invalid exact Worker presenter binding')
  return freezeJson(value)
}

function parseRendererPolicy(value) {
  if (value === undefined) return null // Preserve the existing low-level force contract.
  check(record(value), 'ERR_INVALID_REQUEST', 'rendererPolicy must be an explicit manifest or force policy')
  if (value.mode === 'manifest' && Object.keys(value).length === 1) return { mode: 'manifest' }
  if (value.mode === 'force' && Object.keys(value).length === 2 && rendererProfiles.has(value.profile)) {
    return { mode: 'force', profile: value.profile }
  }
  throw fail('ERR_INVALID_REQUEST', 'rendererPolicy must be {mode:manifest} or {mode:force,profile}')
}

function sameRendererPolicy(a, b) {
  return record(a) && a.mode === b.mode && Object.keys(a).length === (b.mode === 'force' ? 2 : 1)
    && (b.mode !== 'force' || a.profile === b.profile)
}

function declaredProfileForRoute(manifest, path) {
  const rendering = manifest.rendering
  if (rendering == null) return 'skia' // Match Rust's optional legacy declaration.
  check(record(rendering) && rendering.version === '1.0' && record(rendering.pages)
    && rendererProfiles.has(rendering.default), 'ERR_INVALID_MANIFEST', 'unsupported rendering profile declaration')
  const profile = Object.prototype.hasOwnProperty.call(rendering.pages, path) ? rendering.pages[path] : rendering.default
  check(rendererProfiles.has(profile), 'ERR_INVALID_MANIFEST', 'route declares an unsupported renderer profile')
  return profile
}

// Opt-in product scheduling contract. These pure helpers are also available
// to a future page adapter AFTER structured clone, which does not retain freeze.
const EXTERNAL_PRESENTATION_CONTRACT = Object.freeze({ version: '1.0', consumedInput: '1.0', ackOutcome: '1.0', physicalTarget: '1.0' })
const SURFACE_RECOVERY_CONTRACT = Object.freeze({ version: '1.0', retainedExternalFrame: '1.0' })
const finiteRect = value => record(value) && ['x', 'y', 'width', 'height'].every(key => Number.isFinite(value[key]))
  && value.width > 0 && value.height > 0 && value.width <= 4096 && value.height <= 4096
const sameRect = (a, b) => ['x', 'y', 'width', 'height'].every(key => a[key] === b[key])
const batchHasError = batch => batch.messages.some(message => message.op === 'error' || message.payload?.ok === false || message.payload?.requiresRestart === true)
function freezeJson(value, seen = new WeakSet()) {
  if (value && typeof value === 'object' && !seen.has(value)) {
    seen.add(value)
    for (const child of Object.values(value)) freezeJson(child, seen)
    Object.freeze(value)
  }
  return value
}
function boundedJsonCopy(value) {
  measureWorkerPayload(value, { maxBytes: MESSAGE_LIMIT })
  return structuredClone(value)
}
const BROWSER_QUERIES_CONTRACT = Object.freeze({ version: '1.0' })
function browserQueriesRequest(value) {
  if (value === undefined) return null
  check(record(value) && Object.keys(value).length === 1 && Object.hasOwn(value, 'version') && value.version === '1.0',
    'ERR_PROTOCOL_VERSION', 'browserQueries requires the explicit version 1.0 contract')
  return BROWSER_QUERIES_CONTRACT
}
function parseExternalPresentationRequest(value) {
  if (value === undefined) return null
  check(record(value) && Object.keys(value).length === 1 && value.version === '1.0',
    'ERR_PROTOCOL_VERSION', 'externalPresentation requires the explicit version 1.0 contract')
  return EXTERNAL_PRESENTATION_CONTRACT
}
function externalContract(value) {
  check(record(value) && Object.keys(value).length === 4 && Object.keys(EXTERNAL_PRESENTATION_CONTRACT).every(key => value[key] === EXTERNAL_PRESENTATION_CONTRACT[key]),
    'ERR_PROTOCOL_VERSION', 'host does not advertise consumedInput/ackOutcome/physicalTarget 1.0')
  return EXTERNAL_PRESENTATION_CONTRACT
}
function surfaceRecoveryRequest(value) {
  if (value === undefined) return null
  check(record(value) && Object.keys(value).length === 1 && value.version === '1.0',
    'ERR_PROTOCOL_VERSION', 'surfaceRecovery requires the explicit version 1.0 contract')
  return SURFACE_RECOVERY_CONTRACT
}
function surfaceRecoveryContract(value) {
  check(record(value) && Object.keys(value).length === 2
    && Object.keys(SURFACE_RECOVERY_CONTRACT).every(key => value[key] === SURFACE_RECOVERY_CONTRACT[key]),
  'ERR_PROTOCOL_VERSION', 'host does not advertise retained external frame recovery 1.0')
  return SURFACE_RECOVERY_CONTRACT
}

/** Exact accepted physical size, independent of current metrics/device DPR. */
function copyExternalFrameTarget(value, { sessionId, renderRevision } = {}) {
  value = boundedJsonCopy(value)
  check(identifier(sessionId) && decimal(renderRevision) && renderRevision !== '0',
    'ERR_PROTOCOL_VERSION', 'physical target requires an exact session/render token')
  check(record(value) && Object.keys(value).length === 5 && value.version === '1.0',
    'ERR_PROTOCOL_VERSION', 'unsupported physical target contract')
  check(value.sessionId === sessionId && value.renderRevision === renderRevision,
    'ERR_CANCELLED', 'physical target belongs to another session or render revision')
  check(['width', 'height'].every(key => Number.isSafeInteger(value[key]) && value[key] > 0 && value[key] <= 4096)
    && value.width * value.height * 4 <= 16 * 1024 * 1024,
  'ERR_RENDER', 'physical target exceeds the external presentation budget')
  return Object.freeze({ version: '1.0', sessionId, renderRevision, width: value.width, height: value.height })
}

/** Copy only exact-frame prepare metadata, never ACK/current-state inference. */
function copyExternalFrameScheduling(value, { sessionId, renderRevision, frame } = {}) {
  // Reject accessors/non-data before reading externally supplied fields.
  value = boundedJsonCopy(value)
  check(identifier(sessionId) && decimal(renderRevision) && renderRevision !== '0' && record(frame) && finiteRect(frame.viewport),
    'ERR_PROTOCOL_VERSION', 'external scheduling requires an exact frame/session/render token')
  check(record(value) && value.version === '1.0', 'ERR_PROTOCOL_VERSION', 'unsupported external consumed-input version')
  check(value.sessionId === sessionId && value.renderRevision === renderRevision,
    'ERR_CANCELLED', 'consumed-input metadata belongs to another session or render revision')
  let input = null
  if (value.consumedInput !== null) {
    const raw = value.consumedInput
    check(record(raw) && decimal(raw.pageId) && raw.pageId !== '0' && decimal(raw.templateRevision)
      && typeof raw.routePath === 'string' && raw.routePath.length > 0 && raw.routePath.length <= 4096
      && finiteRect(raw.viewport) && sameRect(raw.viewport, frame.viewport),
    'ERR_PROTOCOL_VERSION', 'invalid clone-time consumed input or frame geometry mismatch')
    input = Object.freeze({ pageId: raw.pageId, routePath: raw.routePath, templateRevision: raw.templateRevision,
      viewport: Object.freeze({ x: raw.viewport.x, y: raw.viewport.y, width: raw.viewport.width, height: raw.viewport.height }) })
  }
  return Object.freeze({ version: '1.0', sessionId, renderRevision, consumedInput: input })
}

/** Validate/copy a genuine final. It contains NO consumedInput/scheduling. */
function copyExternalPresentationOutcome(value, { sessionId, renderRevision } = {}) {
  value = boundedJsonCopy(value)
  check(identifier(sessionId) && decimal(renderRevision) && renderRevision !== '0',
    'ERR_PROTOCOL_VERSION', 'external ACK requires an exact session/render token')
  check(record(value) && value.version === '1.0' && value.acknowledged === true
    && typeof value.inputEnabled === 'boolean' && typeof value.requiresRestart === 'boolean',
  'ERR_PROTOCOL_VERSION', 'host returned an invalid structured external ACK')
  check(value.sessionId === sessionId && value.renderRevision === renderRevision,
    'ERR_CANCELLED', 'ACK final belongs to another session or render revision')
  check(!Object.prototype.hasOwnProperty.call(value, 'consumedInput') && !Object.prototype.hasOwnProperty.call(value, 'scheduling'),
    'ERR_PROTOCOL_VERSION', 'ACK final must not relabel consumed template input')
  const batch = value.batch, state = value.observedState
  check(record(batch) && Array.isArray(batch.messages) && batch.messages.every(message => record(message)
    && message.sessionId === sessionId && message.protocolVersion === '1.0'
    && typeof message.requestId === 'string' && ['request', 'response', 'event', 'batch'].includes(message.kind)
    && typeof message.op === 'string' && message.op.length > 0 && Object.prototype.hasOwnProperty.call(message, 'payload')),
  'ERR_PROTOCOL_VERSION', 'structured ACK must preserve a complete session-bound bridge batch')
  check(record(state) && state.schemaVersion === 1 && state.sessionId === sessionId
    && decimal(state.templateRevision) && decimal(state.renderRevision) && decimal(state.viewRevision)
    && (state.sampleDemandRevision === undefined || decimal(state.sampleDemandRevision))
    && rendererProfiles.has(state.rendererProfile) && rendererProfiles.has(state.declaredRendererProfile)
    && ['Created', 'Active', 'Background', 'Destroyed'].includes(state.lifecycle)
    && record(state.viewport) && ['width', 'height'].every(key => Number.isSafeInteger(state.viewport[key]) && state.viewport[key] > 0 && state.viewport[key] <= 4096)
    && typeof state.requiresRestart === 'boolean'
    && (state.currentPage === null || record(state.currentPage) && decimal(state.currentPage.pageId)
      && state.currentPage.pageId !== '0' && typeof state.currentPage.path === 'string' && state.currentPage.path.length > 0 && state.currentPage.path.length <= 4096),
  'ERR_PROTOCOL_VERSION', 'structured ACK is missing its pure observed runtime state')
  check(!value.inputEnabled || (!value.requiresRestart && !state.requiresRestart && !state.executionFault
    && state.lifecycle === 'Active' && state.currentPage !== null && state.renderRevision === renderRevision
    && transportForProfile(state.rendererProfile) === 'external-frame' && !batchHasError(batch)),
  'ERR_PROTOCOL_VERSION', 'structured ACK grants input contrary to its runtime outcome')
  // Preserve all batch diagnostics/effects and all observed state fields. No
  // filtering, fake bridge response ID or replacement with latest template data.
  return freezeJson({ version: '1.0', sessionId, renderRevision, acknowledged: true,
    inputEnabled: value.inputEnabled, requiresRestart: value.requiresRestart, batch, observedState: state })
}

const OBSERVATION_CONTRACT = Object.freeze({ version: '1.0', sequence: 'u64', surfaceGeneration: '1.0', inputLifetime: '1.0' })
const RENDERER_OBSERVATION_CONTRACT = Object.freeze({ version: '2.0', sequence: 'u64', surfaceGeneration: '1.0',
  inputLifetime: '1.0', runtimeOwner: '1.0', presenterBinding: '1.0' })
const HOST_OBSERVATION_CONTRACT = Object.freeze({ version: '1.0', inputLifetime: '1.0' })
function parseObservationRequest(value) {
  if (value === undefined) return null
  check(record(value) && Object.keys(value).length === 1 && value.version === '1.0',
    'ERR_PROTOCOL_VERSION', 'observation requires the explicit version 1.0 contract')
  return OBSERVATION_CONTRACT
}
function hostObservationContract(value) {
  check(record(value) && Object.keys(value).length === 2
    && Object.keys(HOST_OBSERVATION_CONTRACT).every(key => value[key] === HOST_OBSERVATION_CONTRACT[key]),
  'ERR_PROTOCOL_VERSION', 'host is missing the hard input-lifetime observation contract 1.0')
}
/** Checked string counter; neither wrap nor Number/response arrival is ordering. */
function nextObservationU64(value) {
  check(decimal(value) && BigInt(value) < U64_MAX, 'ERR_ENGINE', 'observation counter exhausted; create a new Worker/session')
  return (BigInt(value) + 1n).toString()
}

/** Reserve every monotonic recovery token before an irreversible native call.
 * Current render may stay unchanged for render-required, but the subsequent
 * required template publication must still have an available revision. */
function preflightSurfaceRecoveryRevisions(expected, observationSequence) {
  return Object.freeze({ renderRevision: nextObservationU64(expected.renderRevision),
    inputLifetimeRevision: nextObservationU64(expected.inputLifetimeRevision),
    surfaceGeneration: nextObservationU64(expected.surfaceGeneration),
    observationSequence: nextObservationU64(observationSequence) })
}
/** A receiver preserves the original sequence; it never manufactures a new one. */
function copyOrderedObservation(value, expectedOwner) {
  value = boundedJsonCopy(value)
  const state = value?.state, owner = state?.owner
  check(record(value) && value.version === '1.0' && decimal(value.sequence) && value.sequence !== '0'
    && record(state) && record(owner) && record(expectedOwner)
    && ['workerEpoch', 'sessionId', 'packSha256', 'transportBackend'].every(key => owner[key] === expectedOwner[key])
    && identifier(owner.workerEpoch) && identifier(owner.sessionId) && digestString(owner.packSha256)
    && ['browser-view', 'external-frame'].includes(owner.transportBackend)
    && state.sessionId === owner.sessionId && state.transportBackend === owner.transportBackend
    && decimal(state.surfaceGeneration) && state.surfaceGeneration !== '0'
    && (decimal(state.inputLifetimeRevision) || state.inputLifetimeRevision === null && state.requiresRestart === true)
    && decimal(state.templateRevision) && decimal(state.renderRevision) && decimal(state.viewRevision)
    && (state.sampleDemandRevision === undefined || decimal(state.sampleDemandRevision))
    && finiteRect(state.viewport) && ['Created', 'Active', 'Background', 'Destroyed'].includes(state.lifecycle)
    && rendererProfiles.has(state.rendererProfile) && rendererProfiles.has(state.declaredRendererProfile)
    && typeof state.requiresRestart === 'boolean'
    && (state.currentPage === null || record(state.currentPage) && decimal(state.currentPage.pageId)
      && state.currentPage.pageId !== '0' && typeof state.currentPage.path === 'string' && state.currentPage.path.length > 0 && state.currentPage.path.length <= 4096),
  'ERR_PROTOCOL_VERSION', 'invalid ordered observation identity, sequence or logical lifetime')
  return freezeJson(value)
}

/** Optional v2 observations keep the actual Worker/session/pack owner stable.
 * A presenter binding is not a presented/input proof. Legacy v1 is separate. */
function copyRendererTransitionObservation(value, expectedOwner) {
  value = boundedJsonCopy(value)
  const state = value?.state, owner = state?.owner
  check(record(value) && value.version === '2.0' && decimal(value.sequence) && value.sequence !== '0'
    && record(state) && record(owner) && record(expectedOwner) && Object.keys(owner).length === 3 && Object.keys(expectedOwner).length === 3
    && ['workerEpoch', 'sessionId', 'packSha256'].every(key => owner[key] === expectedOwner[key])
    && identifier(owner.workerEpoch) && identifier(owner.sessionId) && digestString(owner.packSha256)
    && state.sessionId === owner.sessionId && decimal(state.surfaceGeneration) && state.surfaceGeneration !== '0'
    && (decimal(state.inputLifetimeRevision) || state.inputLifetimeRevision === null && state.requiresRestart === true)
    && decimal(state.templateRevision) && decimal(state.renderRevision) && decimal(state.viewRevision)
    && (state.sampleDemandRevision === undefined || decimal(state.sampleDemandRevision))
    && finiteRect(state.viewport) && ['Created', 'Active', 'Background', 'Destroyed'].includes(state.lifecycle)
    && rendererProfiles.has(state.rendererProfile) && rendererProfiles.has(state.declaredRendererProfile)
    && typeof state.requiresRestart === 'boolean' && typeof state.transitionRequired === 'boolean'
    && (state.currentPage === null || record(state.currentPage) && decimal(state.currentPage.pageId)
      && state.currentPage.pageId !== '0' && typeof state.currentPage.path === 'string'
      && state.currentPage.path.length > 0 && state.currentPage.path.length <= 4096),
  'ERR_PROTOCOL_VERSION', 'invalid renderer-transition observation or stable runtime owner')
  const binding = copyWorkerPresenterBinding(state.presenterBinding, owner.sessionId)
  check(state.transportBackend === binding.transportBackend
    && state.transitionRequired === !!(state.currentPage && transportForProfile(state.rendererProfile) !== binding.transportBackend),
  'ERR_PROTOCOL_VERSION', 'renderer binding and required family disagree')
  return freezeJson(value)
}

/** Validate a presenter attachment without rewriting the original load receipt.
 * The runtime owner is stable; the derived owner scopes local GPU/DOM resources
 * to one admitted native presenter generation. This is not a presented proof. */
function copyWorkerPresenterAttachment(value, loadResult, expectedOwner) {
  value = boundedJsonCopy(value)
  const fields = ['version', 'runtimeOwner', 'presenterBinding', 'observation']
  check(record(value) && Object.keys(value).length === fields.length && fields.every(key => Object.hasOwn(value, key))
    && value.version === '1.0' && record(loadResult) && record(loadResult.rendererTransitions)
    && Object.keys(loadResult.rendererTransitions).length === Object.keys(WORKER_RENDERER_TRANSITION_CONTRACT).length
    && Object.keys(WORKER_RENDERER_TRANSITION_CONTRACT).every(key => loadResult.rendererTransitions[key] === WORKER_RENDERER_TRANSITION_CONTRACT[key])
    && record(value.runtimeOwner) && record(loadResult.runtimeOwner)
    && Object.keys(value.runtimeOwner).length === 3 && Object.keys(loadResult.runtimeOwner).length === 3
    && ['workerEpoch', 'sessionId', 'packSha256'].every(key => value.runtimeOwner[key] === loadResult.runtimeOwner[key])
    && value.runtimeOwner.packSha256 === loadResult.pack?.indexSha256,
  'ERR_PROTOCOL_VERSION', 'presenter attachment requires the original negotiated load and stable runtime owner')
  const observation = copyRendererTransitionObservation(value.observation, value.runtimeOwner)
  const binding = copyWorkerPresenterBinding(value.presenterBinding, value.runtimeOwner.sessionId)
  check(Object.keys(binding).every(key => binding[key] === observation.state.presenterBinding[key])
    && !observation.state.transitionRequired && !observation.state.requiresRestart,
  'ERR_PROTOCOL_VERSION', 'presenter attachment must name a committed current native binding')
  const owner = { ...value.runtimeOwner, transportBackend: binding.transportBackend, presenterGeneration: binding.generation }
  if (expectedOwner !== undefined) check(record(expectedOwner) && Object.keys(expectedOwner).length === 5
    && Object.keys(owner).every(key => expectedOwner[key] === owner[key]),
  'ERR_PROTOCOL_VERSION', 'presenter attachment belongs to another resource generation')
  return freezeJson({ ...value, observation, presenterBinding: binding, owner })
}

/** Preserve v2 observations on presenter receivers; never relabel them as v1. */
function copyWorkerPresenterObservation(value, expectedOwner) {
  if (expectedOwner?.presenterGeneration === undefined) return copyOrderedObservation(value, expectedOwner)
  const runtimeOwner = Object.fromEntries(['workerEpoch', 'sessionId', 'packSha256'].map(key => [key, expectedOwner[key]]))
  const next = copyRendererTransitionObservation(value, runtimeOwner), binding = next.state.presenterBinding
  check(binding.generation === expectedOwner.presenterGeneration && binding.transportBackend === expectedOwner.transportBackend,
    'ERR_PROTOCOL_VERSION', 'presenter observation belongs to a retired binding')
  return next
}

function finiteMilliseconds(value, fallback, maximum, label) {
  const result = value ?? fallback
  check(Number.isSafeInteger(result) && result > 0 && result <= maximum, 'ERR_INVALID_REQUEST', `${label} must be a finite positive integer <= ${maximum}`)
  return result
}

function logicalViewport(value = { width: 375, height: 667 }) {
  check(record(value) && ['width', 'height'].every(key => Number.isSafeInteger(value[key]) && value[key] > 0 && value[key] <= 4096),
    'ERR_RENDER', 'logical viewport must contain width/height between 1 and 4096')
  return { x: 0, y: 0, width: value.width, height: value.height }
}

// Preflight only; the native exact-revision target remains the sole authority
// for presenter allocation. Never use this estimate to relabel a frame.
function validateRenderScale(size, scale) {
  check(Number.isFinite(scale) && scale > 0 && scale <= 4, 'ERR_RENDER', 'render scale requires a finite density in 0..4')
  const width = Math.ceil(size.width * scale), height = Math.ceil(size.height * scale)
  check(width <= 4096 && height <= 4096 && width * height * 4 <= 16 * 1024 * 1024,
    'ERR_RENDER', 'physical target exceeds the external presentation budget')
  return scale
}

/** Worker clocks use Unix epoch nanoseconds, never RAF's relative timestamp. */
function workerUnixNanos(nowMilliseconds) {
  check(Number.isSafeInteger(nowMilliseconds) && nowMilliseconds >= 0, 'ERR_ENGINE', 'invalid Unix millisecond clock')
  const value = BigInt(nowMilliseconds) * 1000000n
  check(value <= U64_MAX, 'ERR_ENGINE', 'Unix timer clock exceeds u64 nanoseconds')
  return value
}

function canonicalJson(value, depth = 0) {
  check(depth <= 128, 'ERR_INVALID_MANIFEST', 'manifest nesting exceeds the canonicalization budget')
  if (value === null || ['string', 'boolean', 'number'].includes(typeof value)) return JSON.stringify(value)
  if (Array.isArray(value)) return `[${value.map(item => canonicalJson(item, depth + 1)).join(',')}]`
  check(record(value), 'ERR_INVALID_MANIFEST', 'manifest contains an invalid JSON value')
  // Packer/Rust order UTF-8 bytes; JS's default UTF-16 ordering differs for
  // supplementary characters. Preserve the actual manifest root algorithm.
  const keys = Object.keys(value).map(key => ({ key, bytes: encoder.encode(key) }))
  keys.sort((a, b) => {
    for (let index = 0; index < Math.min(a.bytes.length, b.bytes.length); index++) {
      if (a.bytes[index] !== b.bytes[index]) return a.bytes[index] - b.bytes[index]
    }
    return a.bytes.length - b.bytes.length
  })
  return `{${keys.map(({ key }) => `${JSON.stringify(key)}:${canonicalJson(value[key], depth + 1)}`).join(',')}}`
}

async function defaultSha256(bytes) {
  return Array.from(new Uint8Array(await globalThis.crypto.subtle.digest('SHA-256', bytes)), value => value.toString(16).padStart(2, '0')).join('')
}

function abortable(promise, signal) {
  return new Promise((resolve, reject) => {
    const aborted = () => reject(signal.reason || fail('ERR_CANCELLED', 'Worker operation was cancelled'))
    if (signal.aborted) { aborted(); return }
    signal.addEventListener('abort', aborted, { once: true })
    Promise.resolve(promise).then(resolve, reject).finally(() => signal.removeEventListener('abort', aborted))
  })
}

function staticUrl(input, base, origin) {
  const url = new URL(input, base)
  check(['http:', 'https:'].includes(url.protocol) && url.origin === origin && !url.username && !url.password && !url.hash,
    'ERR_PERMISSION_DENIED', 'Worker pack URLs must be same-origin static HTTP(S) resources')
  let path = url.pathname
  for (let count = 0; count < 3; count++) {
    const decoded = decodeURIComponent(path)
    if (decoded === path) break
    path = decoded
  }
  check(!path.replaceAll('\\', '/').split('/').includes('api'), 'ERR_PERMISSION_DENIED', 'Worker pack loading cannot access a runtime /api endpoint')
  return url
}

const FONT_CACHE_NAME = 'weapp-container-showcase-font-v1'
async function readBounded(fetchResource, url, { signal, limit, expected, budget, onError, cacheable = false, verifyCachedBytes }) {
  if (signal.aborted) throw signal.reason || fail('ERR_CANCELLED', 'Worker pack loading was cancelled')
  // Fetch owns the signal. Await its actual terminal so an aborted pack cannot
  // leave a late response outside the download group's ownership.
  let response, cache, fromNetwork = false
  if (cacheable && globalThis.caches?.open) {
    try { cache = await globalThis.caches.open(FONT_CACHE_NAME); response = await cache.match(url.href) } catch { cache = undefined }
  }
  if (!response) {
    response = await fetchResource(url.href, { signal, redirect: 'error', credentials: 'same-origin', cache: 'default' })
    fromNetwork = true
  }
  const chunks = []
  let length = 0, completed = false, reader = null, reading = null
  try {
    if (signal.aborted) throw signal.reason || fail('ERR_CANCELLED', 'Worker pack loading was cancelled')
    check(response.ok, 'ERR_INVALID_MANIFEST', `pack resource returned HTTP ${response.status}`)
    check(!response.redirected && (!response.url || new URL(response.url).href === url.href), 'ERR_PERMISSION_DENIED', 'pack resource redirected')
    const lengthHeader = response.headers?.get('content-length')
    if (lengthHeader !== null && lengthHeader !== undefined) {
      const length = Number(lengthHeader)
      check(Number.isSafeInteger(length) && length >= 0 && length <= limit, 'ERR_INVALID_MANIFEST', 'pack Content-Length exceeds the resource budget')
    }
    check(typeof response.body?.getReader === 'function', 'ERR_INVALID_MANIFEST', 'pack response requires a bounded readable byte stream')
    reader = response.body.getReader()
    while (true) {
      reading = Promise.resolve(reader.read())
      const result = await abortable(reading, signal)
      reading = null
      if (result.done) { completed = true; break }
      check(result.value instanceof Uint8Array, 'ERR_INVALID_MANIFEST', 'pack stream returned non-byte data')
      length += result.value.byteLength
      budget.bytes += result.value.byteLength
      check(length <= limit && budget.bytes <= WORKER_PACK_BUDGET && (expected === undefined || length <= expected),
        'ERR_INVALID_MANIFEST', 'pack bytes exceed their declared size or the 128 MiB budget')
      chunks.push(result.value)
    }
  } catch (error) {
    onError?.(error)
    throw error
  } finally {
    if (!completed) {
      // Preserve the original failure, but settle both the pending read and
      // underlying cancellation before this owned resource is released.
      await Promise.allSettled([
        Promise.resolve().then(() => reader ? reader.cancel() : response.body?.cancel?.()),
        ...(reading ? [reading] : []),
      ])
    }
    try { reader?.releaseLock() } catch (error) { if (completed) throw error }
  }
  check(expected === undefined || length === expected, 'ERR_INVALID_MANIFEST', 'pack resource differs from its declared size')
  const bytes = new Uint8Array(length)
  let offset = 0
  for (const chunk of chunks) { bytes.set(chunk, offset); offset += chunk.byteLength }
  if (cacheable) {
    try { await verifyCachedBytes(bytes) } catch (error) { await cache?.delete(url.href).catch(() => {}); throw error }
    if (cache && fromNetwork && !signal.aborted) await cache.put(url.href, new Response(bytes, { headers: { 'content-length': String(bytes.length), 'content-type': 'font/ttf' } })).catch(() => {})
  }
  return bytes
}

async function verifiedPack(options, dependencies, signal) {
  const { fetchResource, sha256, baseUrl } = dependencies
  const base = new URL(baseUrl)
  const indexUrl = staticUrl(options.indexUrl ?? './pack-index.json', base, base.origin)
  const budget = { bytes: 0 }
  const indexBytes = await readBounded(fetchResource, indexUrl, { signal, limit: INDEX_LIMIT, expected: options.indexSize, budget })
  const indexSha256 = await abortable(sha256(indexBytes), signal)
  if (options.indexSha256 !== undefined) check(digestString(options.indexSha256) && options.indexSha256 === indexSha256, 'ERR_INVALID_MANIFEST', 'pack index hash differs from the supplied pin')
  const index = JSON.parse(decoder.decode(indexBytes))
  check(record(index) && index.schemaVersion === 1 && typeof index.manifest === 'string' && digestString(index.manifestSha256) && digestString(index.integrityRoot),
    'ERR_INVALID_MANIFEST', 'invalid pack index')
  check(Array.isArray(index.blobs) && index.blobs.length <= MAX_BLOBS, 'ERR_INVALID_MANIFEST', 'pack blob count exceeds its budget')
  const descriptors = new Map()
  let blobBytes = 0
  for (const blob of index.blobs) {
    check(record(blob) && digestString(blob.sha256) && typeof blob.url === 'string' && Number.isSafeInteger(blob.size) && blob.size >= 0,
      'ERR_INVALID_MANIFEST', 'invalid content-addressed blob descriptor')
    check(!descriptors.has(blob.sha256), 'ERR_INVALID_MANIFEST', 'duplicate blob address')
    blobBytes += blob.size
    check(blobBytes <= WORKER_PACK_BUDGET, 'ERR_INVALID_MANIFEST', 'declared pack blobs exceed 128 MiB')
    descriptors.set(blob.sha256, { ...blob, location: staticUrl(blob.url, indexUrl, base.origin) })
  }
  const manifestBytes = await readBounded(fetchResource, staticUrl(index.manifest, indexUrl, base.origin), {
    signal, limit: MANIFEST_LIMIT, expected: index.manifestSize, budget,
  })
  check(await abortable(sha256(manifestBytes), signal) === index.manifestSha256, 'ERR_INVALID_MANIFEST', 'manifest hash differs from pack index')
  const manifestText = decoder.decode(manifestBytes)
  const manifest = JSON.parse(manifestText)
  check(record(manifest?.integrity) && manifest.integrity.algorithm === 'sha256' && manifest.integrity.root === index.integrityRoot,
    'ERR_INVALID_MANIFEST', 'manifest integrity root differs from pack index')
  const unsigned = { ...manifest, integrity: { ...manifest.integrity, root: '' } }
  check(await abortable(sha256(encoder.encode(canonicalJson(unsigned))), signal) === index.integrityRoot,
    'ERR_INVALID_MANIFEST', 'manifest content does not match its integrity root')
  check(Array.isArray(manifest.modules) && Array.isArray(manifest.routes), 'ERR_INVALID_MANIFEST', 'manifest modules/routes are missing')
  let moduleBytes = 0
  for (const module of manifest.modules) {
    check(typeof module.id === 'string' && module.id.length > 0 && module.id.length <= 4096 && digestString(module.sha256) && descriptors.has(module.sha256),
      'ERR_INVALID_MANIFEST', 'module is missing its verified blob')
    moduleBytes += descriptors.get(module.sha256).size
  }
  // The current Rust JSON boundary expands each raw blob to numeric values.
  // Account conservatively for arrays and UTF-16 JSON before allocating them;
  // a 128 MiB download must not silently become gigabytes of transport data.
  check(blobBytes * 17 + moduleBytes * 8 + manifestBytes.byteLength * 2 + INDEX_LIMIT <= WORKER_PACK_BUDGET,
    'ERR_INVALID_MANIFEST', 'pack JSON expansion exceeds the 128 MiB initialization budget')
  const blobs = Object.create(null)
  const downloads = new AbortController(), entries = [...descriptors]
  let next = 0, failure = null
  const stop = error => {
    if (!failure) failure = error || fail('ERR_CANCELLED', 'Worker pack loading was cancelled')
    if (!downloads.signal.aborted) downloads.abort(failure)
  }
  const cancelled = () => stop(signal.reason)
  signal.addEventListener('abort', cancelled, { once: true })
  if (signal.aborted) cancelled()
  try {
    const workers = Array.from({ length: Math.min(PACK_FETCH_CONCURRENCY, entries.length) }, async () => {
      while (!downloads.signal.aborted && next < entries.length) {
        const [sha, blob] = entries[next++]
        try {
          const bytes = await readBounded(fetchResource, blob.location, { signal: downloads.signal, limit: blob.size, expected: blob.size, budget, onError: stop })
          const actual = await sha256(bytes)
          if (downloads.signal.aborted) throw downloads.signal.reason
          check(actual === sha, 'ERR_INVALID_MANIFEST', `blob integrity mismatch: ${sha}`)
          blobs[`sha256:${sha}`] = Array.from(bytes)
        } catch (error) { stop(error) }
      }
    })
    await Promise.allSettled(workers)
    if (failure) throw failure
  } finally {
    signal.removeEventListener('abort', cancelled)
  }
  const modules = manifest.modules.map(module => ({ id: module.id, bytes: blobs[`sha256:${module.sha256}`] }))
  return { manifest, manifestText, blobs, modules, provenance: { indexSha256, manifestSha256: index.manifestSha256,
    integrityRoot: index.integrityRoot, downloadedBytes: budget.bytes } }
}

function bridgeMessages(payload) {
  if (record(payload?.envelope) && payload.batch === undefined) return [payload.envelope]
  if (record(payload?.batch) && Array.isArray(payload.batch.messages) && payload.envelope === undefined) return payload.batch.messages
  throw fail('ERR_INVALID_REQUEST', 'bridge requires exactly one envelope or batch')
}

function pureBridge(payload) {
  try { const messages = bridgeMessages(payload); return messages.length > 0 && messages.every(message => PURE_BRIDGE_OPS.has(message.op)) }
  catch { return false }
}

/** One owner per actual Worker. Dependencies exist for deterministic unit tests;
 * the production entry creates exactly one real WebWasmHost in this Worker.
 * receive() never enters WASM; accepted work runs one task at a time. */

export { WORKER_PROTOCOL_VERSION, WORKER_PACK_BUDGET, INDEX_LIMIT, MANIFEST_LIMIT, RESOURCE_LIMIT, TEXT_FONT_LIMIT, STORAGE_SNAPSHOT_LIMIT, MAX_BLOBS, PACK_FETCH_CONCURRENCY, ORDINARY_LIMIT, CONTROL_LIMIT, MESSAGE_LIMIT, CONTROL_MESSAGE_LIMIT, IN_FLIGHT_LIMIT, CONTROL_RESERVE, U64_MAX, CONTROL_OPS, HOST_OPS, ENVELOPE_KEYS, PURE_BRIDGE_OPS, encoder, decoder, record, identifier, digestString, decimal, fail, check, diagnostic, rendererProfiles, WORKER_RENDER_SCALE_CONTRACT, transportForProfile, WORKER_RENDERER_TRANSITION_CONTRACT, HOST_RENDERER_TRANSITION_CONTRACT, PRESENTER_OPS, PRESENTER_BRIDGE_OPS, parseRendererTransitions, parseStoragePersistence, copyWorkerPresenterBinding, parseRendererPolicy, sameRendererPolicy, declaredProfileForRoute, EXTERNAL_PRESENTATION_CONTRACT, SURFACE_RECOVERY_CONTRACT, finiteRect, sameRect, batchHasError, freezeJson, boundedJsonCopy, BROWSER_QUERIES_CONTRACT, browserQueriesRequest, parseExternalPresentationRequest, externalContract, surfaceRecoveryRequest, surfaceRecoveryContract, copyExternalFrameTarget, copyExternalFrameScheduling, copyExternalPresentationOutcome, OBSERVATION_CONTRACT, RENDERER_OBSERVATION_CONTRACT, HOST_OBSERVATION_CONTRACT, parseObservationRequest, hostObservationContract, nextObservationU64, preflightSurfaceRecoveryRevisions, copyOrderedObservation, copyRendererTransitionObservation, copyWorkerPresenterAttachment, copyWorkerPresenterObservation, finiteMilliseconds, logicalViewport, validateRenderScale, workerUnixNanos, canonicalJson, defaultSha256, abortable, staticUrl, FONT_CACHE_NAME, readBounded, verifiedPack, bridgeMessages, pureBridge }
