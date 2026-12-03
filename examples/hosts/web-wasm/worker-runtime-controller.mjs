import { decodeNativeFrameBinary } from './worker-frame-wire.mjs'
import { routeStyleIds } from './render-inputs.mjs'
import { measureWorkerPayload, WORKER_EVENT_LIMITS, HOST_API_RESOURCE_MAX_BYTES, splitWorkerInputTiming, fitWorkerInputTiming, isWorkerInputTimingRequest } from './worker-session-client.mjs'
import { AppliedInputTrace, INPUT_TIMING_CONTRACT, inputTimingRequestValid } from './input-causal-ledger.mjs'
import { packHostApiWire, unpackHostApiWire } from './host-api-binary-wire.mjs'
import { packWorkerFrameWire, workerFrameResponseLimits } from './worker-frame-wire.mjs'

// This module owns scheduling and verified pack loading. It imports no WASM,
// browser presentation, HTTP runtime transport, DOM, or pixel readback API.
import * as runtimeContracts from './worker-runtime-contracts.mjs'
import { loadWorkerSession } from './worker-runtime-loader.mjs'
import { drainWorkerTurn } from './worker-runtime-turn.mjs'
const { WORKER_PROTOCOL_VERSION, WORKER_PACK_BUDGET, INDEX_LIMIT, MANIFEST_LIMIT, RESOURCE_LIMIT, TEXT_FONT_LIMIT, STORAGE_SNAPSHOT_LIMIT, MAX_BLOBS, PACK_FETCH_CONCURRENCY, ORDINARY_LIMIT, CONTROL_LIMIT, MESSAGE_LIMIT, CONTROL_MESSAGE_LIMIT, IN_FLIGHT_LIMIT, CONTROL_RESERVE, U64_MAX, CONTROL_OPS, HOST_OPS, ENVELOPE_KEYS, PURE_BRIDGE_OPS, encoder, decoder, record, identifier, digestString, decimal, fail, check, diagnostic, rendererProfiles, WORKER_RENDER_SCALE_CONTRACT, transportForProfile, WORKER_RENDERER_TRANSITION_CONTRACT, HOST_RENDERER_TRANSITION_CONTRACT, PRESENTER_OPS, PRESENTER_BRIDGE_OPS, parseRendererTransitions, parseStoragePersistence, copyWorkerPresenterBinding, parseRendererPolicy, sameRendererPolicy, declaredProfileForRoute, EXTERNAL_PRESENTATION_CONTRACT, SURFACE_RECOVERY_CONTRACT, finiteRect, sameRect, batchHasError, freezeJson, boundedJsonCopy, BROWSER_QUERIES_CONTRACT, browserQueriesRequest, parseExternalPresentationRequest, externalContract, surfaceRecoveryRequest, surfaceRecoveryContract, copyExternalFrameTarget, copyExternalFrameScheduling, copyExternalPresentationOutcome, OBSERVATION_CONTRACT, RENDERER_OBSERVATION_CONTRACT, HOST_OBSERVATION_CONTRACT, parseObservationRequest, hostObservationContract, nextObservationU64, preflightSurfaceRecoveryRevisions, copyOrderedObservation, copyRendererTransitionObservation, copyWorkerPresenterAttachment, copyWorkerPresenterObservation, finiteMilliseconds, logicalViewport, validateRenderScale, workerUnixNanos, canonicalJson, defaultSha256, abortable, staticUrl, FONT_CACHE_NAME, readBounded, verifiedPack, bridgeMessages, pureBridge } = runtimeContracts

export function createWorkerRuntime({ initializeWasm, createHost, send,
  fetch: fetchResource = globalThis.fetch?.bind(globalThis), sha256 = defaultSha256,
  baseUrl = globalThis.location?.href, clock = () => Date.now(),
  monotonicClock = () => globalThis.performance.now(),
  timer = { setTimeout: globalThis.setTimeout.bind(globalThis), clearTimeout: globalThis.clearTimeout.bind(globalThis) },
  timerIntervalMs = 16, postTask = globalThis.scheduler?.postTask?.bind(globalThis.scheduler) } = {}) {
  for (const [name, value] of Object.entries({ initializeWasm, createHost, send, fetchResource, sha256, clock, monotonicClock })) {
    check(typeof value === 'function', 'ERR_ENGINE', `Worker dependency ${name} is unavailable`)
  }
  check(timer && typeof timer.setTimeout === 'function' && typeof timer.clearTimeout === 'function', 'ERR_ENGINE', 'Worker timer dependency is unavailable')
  check(postTask === undefined || typeof postTask === 'function', 'ERR_ENGINE', 'Worker task dependency is unavailable')
  check([8, 16].includes(timerIntervalMs), 'ERR_INVALID_REQUEST', 'Worker timer pump supports an 8 or 16 ms interval')
  const dependencies = { fetchResource, sha256, baseUrl }
  const ordinary = [], controls = [], pending = new Map()
  const outstandingEvents = new Map(), acknowledgedEvents = new Set()
  let identity = null, host = null, manifest = null, viewport = logicalViewport(), renderer = null
  let storagePackSha256 = null, lastStorageSnapshot = null
  let browserQueries = null
  let nativeServices = null, nativeRevoked = false
  let pendingRenderScale = null
  let managedRenderScale = null
  let inputTrace = null, retainedInputTiming = null
  // Business DTOs stay diagnostic-free through native validation. Only finish
  // may attach a bounded optional receipt after validating the business final.
  const resultInputTiming = new WeakMap()
  const withInputTiming = (result, diagnostic) => {
    resultInputTiming.set(result, diagnostic)
    return result
  }
  let rendererPolicy = null, rendererRestart = null, externalPresentation = null, surfaceRecovery = null
  let rendererTransitions = null, presenterBinding = null, presenterFrameExport = null, rendererBindingFault = null
  let observationContract = null, observationLive = false, observationOwner = null, latestObservation = null
  let observationSequence = '0', surfaceGeneration = '0', observationSignature = null, hardSignature = null, pendingObservationFault = null
  let phase = 'new', runtimeFault = null, workerFault = null, running = null, closeEntry = null, closeRequested = false
  let drainHandle = null, timerHandle = null, timerPending = false, preferTimer = false
  let bridgeSequence = 0, eventSequence = 0, frameSequence = 0, lastDirty = null, launched = false
  let inFlightBytes = 0, channelFailed = false
  let normalEventCount = 0, normalEventBytes = 0, criticalEventSent = false, lastMonotonic = null

  const runtimeContext = {
    get AppliedInputTrace() { return AppliedInputTrace },
    get HOST_RENDERER_TRANSITION_CONTRACT() { return HOST_RENDERER_TRANSITION_CONTRACT },
    get INDEX_LIMIT() { return INDEX_LIMIT },
    get INPUT_TIMING_CONTRACT() { return INPUT_TIMING_CONTRACT },
    get MESSAGE_LIMIT() { return MESSAGE_LIMIT },
    get RENDERER_OBSERVATION_CONTRACT() { return RENDERER_OBSERVATION_CONTRACT },
    get TEXT_FONT_LIMIT() { return TEXT_FONT_LIMIT },
    get WORKER_RENDER_SCALE_CONTRACT() { return WORKER_RENDER_SCALE_CONTRACT },
    get abortable() { return abortable },
    get baseUrl() { return baseUrl },
    get browserQueries() { return browserQueries },
    set browserQueries(value) { browserQueries = value },
    get browserQueriesRequest() { return browserQueriesRequest },
    get captureObservation() { return captureObservation },
    get check() { return check },
    get checkCancelled() { return checkCancelled },
    get clock() { return clock },
    get closeEntry() { return closeEntry },
    set closeEntry(value) { closeEntry = value },
    get closeRequested() { return closeRequested },
    get copyWorkerPresenterBinding() { return copyWorkerPresenterBinding },
    get controls() { return controls },
    get ensureHealthy() { return ensureHealthy },
    get createHost() { return createHost },
    get decimal() { return decimal },
    get diagnostic() { return diagnostic },
    get declaredProfileForRoute() { return declaredProfileForRoute },
    get dependencies() { return dependencies },
    get digestString() { return digestString },
    get dispatch() { return dispatch },
    get disposeHost() { return disposeHost },
    get event() { return event },
    get execute() { return execute },
    get externalContract() { return externalContract },
    get externalPresentation() { return externalPresentation },
    set externalPresentation(value) { externalPresentation = value },
    get fail() { return fail },
    get fetchResource() { return fetchResource },
    get finiteMilliseconds() { return finiteMilliseconds },
    get finish() { return finish },
    get flushObservationFault() { return flushObservationFault },
    get hardSignature() { return hardSignature },
    set hardSignature(value) { hardSignature = value },
    get host() { return host },
    set host(value) { host = value },
    get hostObservationContract() { return hostObservationContract },
    get identity() { return identity },
    get initializeWasm() { return initializeWasm },
    get inputTimingRequestValid() { return inputTimingRequestValid },
    get inputTrace() { return inputTrace },
    set inputTrace(value) { inputTrace = value },
    get lastStorageSnapshot() { return lastStorageSnapshot },
    set lastStorageSnapshot(value) { lastStorageSnapshot = value },
    get latestObservation() { return latestObservation },
    set latestObservation(value) { latestObservation = value },
    get launched() { return launched },
    set launched(value) { launched = value },
    get logicalViewport() { return logicalViewport },
    get liveBatch() { return liveBatch },
    get markFault() { return markFault },
    get managedRenderScale() { return managedRenderScale },
    set managedRenderScale(value) { managedRenderScale = value },
    get manifest() { return manifest },
    set manifest(value) { manifest = value },
    get measureWorkerPayload() { return measureWorkerPayload },
    get monotonicClock() { return monotonicClock },
    get monotonicNow() { return monotonicNow },
    get nativeServices() { return nativeServices },
    set nativeServices(value) { nativeServices = value },
    get observationContract() { return observationContract },
    set observationContract(value) { observationContract = value },
    get observationLive() { return observationLive },
    set observationLive(value) { observationLive = value },
    get observationOwner() { return observationOwner },
    set observationOwner(value) { observationOwner = value },
    get observationSequence() { return observationSequence },
    set observationSequence(value) { observationSequence = value },
    get observationSignature() { return observationSignature },
    set observationSignature(value) { observationSignature = value },
    get ordinary() { return ordinary },
    get parseBatch() { return parseBatch },
    get parseExternalPresentationRequest() { return parseExternalPresentationRequest },
    get parseObservationRequest() { return parseObservationRequest },
    get parseRendererPolicy() { return parseRendererPolicy },
    get parseRendererTransitions() { return parseRendererTransitions },
    get parseStoragePersistence() { return parseStoragePersistence },
    get pendingRenderScale() { return pendingRenderScale },
    set pendingRenderScale(value) { pendingRenderScale = value },
    get phase() { return phase },
    set phase(value) { phase = value },
    get presenterBinding() { return presenterBinding },
    set presenterBinding(value) { presenterBinding = value },
    get publishStorageSnapshot() { return publishStorageSnapshot },
    get readBounded() { return readBounded },
    get record() { return record },
    get renderer() { return renderer },
    set renderer(value) { renderer = value },
    get rendererPolicy() { return rendererPolicy },
    set rendererPolicy(value) { rendererPolicy = value },
    get rendererRestart() { return rendererRestart },
    get rendererRestartError() { return rendererRestartError },
    get rendererTransitions() { return rendererTransitions },
    set rendererTransitions(value) { rendererTransitions = value },
    get requireSuccess() { return requireSuccess },
    get runtimeFault() { return runtimeFault },
    get scheduleDrain() { return scheduleDrain },
    get scheduleTimers() { return scheduleTimers },
    get preserveTimerFailure() { return preserveTimerFailure },
    get running() { return running },
    set running(value) { running = value },
    get runtimeState() { return runtimeState },
    get observeState() { return observeState },
    get sha256() { return sha256 },
    get startupBatch() { return startupBatch },
    get staticUrl() { return staticUrl },
    get storagePackSha256() { return storagePackSha256 },
    set storagePackSha256(value) { storagePackSha256 = value },
    get surfaceGeneration() { return surfaceGeneration },
    set surfaceGeneration(value) { surfaceGeneration = value },
    get surfaceRecovery() { return surfaceRecovery },
    set surfaceRecovery(value) { surfaceRecovery = value },
    get surfaceRecoveryContract() { return surfaceRecoveryContract },
    get surfaceRecoveryRequest() { return surfaceRecoveryRequest },
    get timer() { return timer },
    get timerPending() { return timerPending },
    set timerPending(value) { timerPending = value },
    get preferTimer() { return preferTimer },
    set preferTimer(value) { preferTimer = value },
    get transportForProfile() { return transportForProfile },
    get validateRenderScale() { return validateRenderScale },
    get verifiedPack() { return verifiedPack },
    get viewport() { return viewport },
    set viewport(value) { viewport = value },
    get workerFault() { return workerFault },
    get workerUnixNanos() { return workerUnixNanos },
  }
  function monotonicNow() {
    const now = monotonicClock()
    check(Number.isFinite(now) && now >= 0 && (lastMonotonic === null || now >= lastMonotonic),
      'ERR_ENGINE', 'Worker monotonic clock must return finite nondecreasing milliseconds')
    lastMonotonic = now
    return now
  }
  function publishStorageSnapshot() {
    if (!host || typeof host.storage_snapshot_json !== 'function' || !storagePackSha256) return
    try {
      const text = host.storage_snapshot_json()
      check(typeof text === 'string' && encoder.encode(text).length <= STORAGE_SNAPSHOT_LIMIT,
        'ERR_STORAGE', 'Worker storage snapshot exceeds the browser persistence budget')
      if (text === lastStorageSnapshot) return
      const snapshot = JSON.parse(text)
      check(record(snapshot) && Object.keys(snapshot).length === 2 && record(snapshot.values)
        && Array.isArray(snapshot.undefinedKeys), 'ERR_STORAGE', 'Worker returned an invalid storage snapshot')
      lastStorageSnapshot = text
      event('storage.snapshot', { version: '1.0', packSha256: storagePackSha256, snapshot })
    } catch (error) {
      storagePackSha256 = null
      event('diagnostic', { code: diagnostic(error).code, message: 'Browser storage persistence was disabled for this session' })
    }
  }
  function post(message, transfers) {
    if (channelFailed) return
    try { send(message, transfers) }
    catch (error) {
      // No reliable reply remains possible. Still run owned cleanup on the
      // serialized lane, including if the failed post was the close receipt.
      channelFailed = true; closeRequested = true; stopTimers()
      if (!closeEntry) closeEntry = { message: { op: 'close', payload: {} }, controller: new AbortController(), reservedBytes: 0 }
      if (running && !running.timer && running.message.op === 'load') running.controller.abort(error)
      scheduleDrain()
      throw error
    }
  }
  function reply(entry, payload, transfers = []) {
    if (channelFailed) return
    measureWorkerPayload(payload, workerFrameResponseLimits(entry.message.op, payload, { maxBytes: MESSAGE_LIMIT, transfers }))
    post({ version: WORKER_PROTOCOL_VERSION, workerEpoch: entry.message.workerEpoch, sessionId: entry.message.sessionId,
      requestId: entry.message.requestId, kind: 'response', op: entry.message.op, payload }, transfers)
  }
  function eventEnvelope(op, payload) {
    check(eventSequence < Number.MAX_SAFE_INTEGER, 'ERR_ENGINE', 'Worker event sequence exhausted')
    return { version: WORKER_PROTOCOL_VERSION, ...identity, requestId: `worker-event-${++eventSequence}`, kind: 'event', op, payload }
  }
  function sendEvent(message, bytes, critical = false, transfers = []) {
    outstandingEvents.set(message.requestId, { bytes, critical })
    if (!critical) { normalEventCount++; normalEventBytes += bytes }
    try { post(message, transfers) }
    catch (error) {
      outstandingEvents.delete(message.requestId)
      if (!critical) { normalEventCount--; normalEventBytes -= bytes }
      throw error
    }
  }
  function event(op, payload) {
    if (!identity || channelFailed) return
    let bytes = null, message = eventEnvelope(op, payload), wire
    try {
      wire = packHostApiWire(payload)
      message = { ...message, payload: wire.value }
      // Measure the entire envelope, including its exact event ID. A larger
      // bounded measurement budget lets an oversized event report its actual
      // byte cost without ever granting it normal output credit.
      bytes = measureWorkerPayload(message, { maxBytes: 256 * 1024 * 1024 })
      check(bytes <= WORKER_EVENT_LIMITS.bytes && normalEventCount < WORKER_EVENT_LIMITS.count
        && bytes <= WORKER_EVENT_LIMITS.bytes - normalEventBytes,
      'ERR_RPC_BACKPRESSURE', 'Worker event output credit is exhausted')
    } catch (error) {
      // Packing may reject metadata before the larger diagnostic measurement.
      // Preserve the old bounded byte accounting for an oversized JSON event;
      // this never grants credit or posts the rejected original payload.
      if (bytes === null) {
        try { bytes = measureWorkerPayload(message, { maxBytes: 256 * 1024 * 1024 }) } catch { /* Invalid or over-budget graphs have no exact bounded size. */ }
      }
      const failure = fail('ERR_RPC_BACKPRESSURE', 'Worker cannot deliver a runtime event within its bounded output credit',
        { undelivered: { op, bytes }, cause: diagnostic(error).code })
      markFault(failure, 'owner', { undelivered: { op, bytes } })
      throw failure
    }
    sendEvent(message, bytes, false, wire.transfer)
  }
  function startupBatch(batch) {
    // Startup has no admitted public observation yet. Label the exception only
    // on the opt-in wire; never mint or borrow a live sequence for app.init.
    check(!observationLive && running && !running.timer && running.message.op === 'load', 'ERR_ENGINE', 'startup batch escaped load admission')
    event('batch', observationContract ? { ...batch, phase: 'startup' } : batch)
  }
  function liveBatch(batch, observation) {
    check(observationLive && observation === latestObservation, 'ERR_ENGINE', 'live batch needs its actual same-turn observation')
    event('batch', { ...batch, phase: 'live', observation })
  }
  function acknowledgeEvents(payload) {
    const ids = payload.eventIds
    check(Object.keys(payload).length === 1 && Array.isArray(ids) && ids.length >= 1 && ids.length <= WORKER_EVENT_LIMITS.count
      && ids.every(id => identifier(id, 192)) && new Set(ids).size === ids.length,
    'ERR_INVALID_REQUEST', 'events.ack requires 1..64 unique event IDs')
    // Validate the whole batch before releasing any credit. Remember a bounded
    // set of acknowledged IDs for retries; unknown/future IDs never mint credit.
    check(ids.every(id => outstandingEvents.has(id) || acknowledgedEvents.has(id)),
      'ERR_INVALID_REQUEST', 'events.ack contains an unknown or expired event ID')
    for (const id of ids) {
      const entry = outstandingEvents.get(id)
      if (!entry) continue
      outstandingEvents.delete(id)
      if (!entry.critical) { normalEventCount--; normalEventBytes -= entry.bytes }
      acknowledgedEvents.add(id)
      if (acknowledgedEvents.size > 128) acknowledgedEvents.delete(acknowledgedEvents.values().next().value)
    }
    return { acknowledged: ids.slice(), pendingCount: outstandingEvents.size,
      pendingBytes: [...outstandingEvents.values()].reduce((sum, entry) => sum + entry.bytes, 0) }
  }
  function stopTimers() {
    if (timerHandle !== null) timer.clearTimeout(timerHandle)
    timerHandle = null; timerPending = false
  }
  function markFault(error, origin = 'owner', extra = {}) {
    if (origin === 'runtime') runtimeFault ??= diagnostic(error)
    else workerFault ??= diagnostic(error)
    phase = 'faulted'; stopTimers()
    // One separate, small fault slot remains available when normal event
    // credit is saturated. Never recurse through event() or retain an output
    // backlog, and never label an owner transport failure as an engine fault.
    const fault = origin === 'runtime' ? runtimeFault : workerFault
    announceFault({ error: { code: String(fault.code).slice(0, 128),
      message: String(fault.message).slice(0, 4096) }, origin, requiresRestart: true, ...extra })
  }
  function announceFault(payload) {
    // Opt-in host calls finish their pure state refresh on this same lane
    // before the one reserved fault publication; no duplicate fault event.
    if (observationLive) { pendingObservationFault ??= payload; return }
    publishFault(payload)
  }
  function flushObservationFault() {
    if (!pendingObservationFault) return
    const payload = pendingObservationFault
    pendingObservationFault = null
    publishFault({ ...payload, ...(latestObservation ? { observation: latestObservation } : {}) })
  }
  function preserveTimerFailure(batch, originalError, refreshError, failed, publicationCompleted) {
    if (!observationLive || !pendingObservationFault) return
    const fault = pendingObservationFault
    // A timer has no RPC final. Preserve its actual returned batch and original
    // failure here, not as a fake normal batch with an old observation. The
    // reserved publication below explicitly reports any budget-driven omission.
    const details = { ...(record(fault.error?.details) ? fault.error.details : {}),
      ...(!failed ? {} : { timerError: diagnostic(originalError),
        ...(originalError?.details === undefined ? {} : { originalDetails: originalError.details }) }),
      ...(batch === undefined ? {} : { committedResult: batch }),
      ...(refreshError === undefined ? {} : { observationRefreshError: diagnostic(refreshError) }) }
    pendingObservationFault = { ...fault, error: { ...fault.error, details }, timerTurn: {
      version: '1.0', effectDelivery: 'unconfirmed', publicationCompleted, committedResult: batch === undefined ? 'unavailable' : 'retained',
    } }
  }
  function boundedTimerFault(message, budgetError) {
    const payload = message.payload
    const timerTurn = { version: '1.0', effectDelivery: 'unconfirmed', publicationCompleted: payload.timerTurn.publicationCompleted,
      committedResult: payload.timerTurn.committedResult === 'unavailable' ? 'unavailable' : 'omitted',
      errorDetails: 'omitted', omissionCode: diagnostic(budgetError).code }
    const minimal = {
      origin: payload.origin, requiresRestart: true,
      error: { code: String(payload.error?.code ?? 'ERR_ENGINE').slice(0, 128),
        message: String(payload.error?.message ?? 'Worker timer turn failed').slice(0, 4096) },
    }
    const reduced = { ...message, payload: { ...minimal,
      ...(payload.undelivered ? { undelivered: payload.undelivered } : {}),
      ...(payload.observation ? { observation: payload.observation } : {}), timerTurn,
    } }
    try { return { message: reduced, bytes: measureWorkerPayload(reduced, { maxBytes: WORKER_EVENT_LIMITS.criticalBytes }) } }
    catch (observationError) {
      // An unusually large pure state cannot consume the sole freeze slot.
      // First retry the original result/error without that state: a small real
      // committed batch must not be lost just because the observation is large.
      const { observation, ...withoutObservation } = payload
      const omission = { observation: 'omitted', observationOmissionCode: diagnostic(observationError).code,
        ...(observation ? { lastObservationSequence: observation.sequence } : {}) }
      const resultOnly = { ...message, payload: { ...withoutObservation, timerTurn: { ...payload.timerTurn, ...omission } } }
      try { return { message: resultOnly, bytes: measureWorkerPayload(resultOnly, { maxBytes: WORKER_EVENT_LIMITS.criticalBytes }) } }
      catch {
        // Both optional evidence bodies exceed the fixed slot (or cannot be
        // serialized as plain data). Keep only bounded original error identity
        // and explicit evidence/delivery uncertainty; never mint a snapshot.
        const bounded = { ...message, payload: { ...minimal, timerTurn: { ...timerTurn, ...omission } } }
        return { message: bounded, bytes: measureWorkerPayload(bounded, { maxBytes: WORKER_EVENT_LIMITS.criticalBytes }) }
      }
    }
  }
  function publishFault(payload) {
    if (!identity || channelFailed || criticalEventSent) return
    let message = eventEnvelope('fault', payload), bytes
    try { bytes = measureWorkerPayload(message, { maxBytes: WORKER_EVENT_LIMITS.criticalBytes }) }
    catch (budgetError) {
      // Legacy wire semantics remain unchanged. Only an opt-in timer diagnostic
      // may shed its retained result/details, with explicit delivery uncertainty.
      if (!observationLive || payload.timerTurn?.version !== '1.0') throw budgetError
      const bounded = boundedTimerFault(message, budgetError); message = bounded.message; bytes = bounded.bytes
    }
    criticalEventSent = true
    sendEvent(message, bytes, true)
  }
  function rendererRestartError() {
    return fail('ERR_UNSUPPORTED_CAPABILITY', 'active route requires another renderer transport; explicitly restart with a new session', rendererRestart)
  }
  function observeRendererPolicy(state) {
    if (!rendererPolicy) return
    check(state.transportBackend === renderer && sameRendererPolicy(state.rendererPolicy, rendererPolicy),
      'ERR_ENGINE', 'Worker host did not honor the explicit renderer policy/transport contract')
    const path = state.currentPage?.path ?? ''
    if (state.currentPage) check(path.length <= 4096 && manifest.routes.some(route => route.path === path),
      'ERR_ENGINE', 'host active route is absent from the verified manifest')
    const declared = declaredProfileForRoute(manifest, path)
    const effective = rendererPolicy.mode === 'force' ? rendererPolicy.profile : declared
    check(state.declaredRendererProfile === declared && state.rendererProfile === effective,
      'ERR_ENGINE', 'host renderer profiles differ from the explicit policy and verified manifest')
    // Before app.init the default profile can differ from the requested route.
    // Validate the semantic contract then, but defer family admission until a
    // real page is active; the route selection must not be replaced by default.
    if (!state.currentPage) return
    if (runtimeFault || workerFault || rendererRestart || transportForProfile(effective) === renderer || rendererTransitions) return
    rendererRestart = { reason: 'renderer-profile-change', transportBackend: renderer,
      requiredTransportBackend: transportForProfile(effective), declaredProfile: declared, effectiveProfile: effective,
      routePath: path, pageId: state.currentPage.pageId, rendererPolicy }
    phase = 'restart-required'; stopTimers()
    // A policy transition is not an engine interruption or an automatic reload.
    // The same reserved fault slot freezes page consumers even if normal credit
    // is full. Keep the committed page and session available to diagnostics.
    announceFault({ origin: 'policy', error: diagnostic(rendererRestartError()), requiresRestart: true,
      reason: rendererRestart.reason, restartRequired: rendererRestart })
  }
  function nativeRuntimeState(observedState) {
    check(host && typeof host.runtime_state_json === 'function', 'ERR_ENGINE', 'Worker host is missing the read-only runtime_state_json contract')
    const state = observedState ?? JSON.parse(host.runtime_state_json())
    check(state?.schemaVersion === 1 && state.sessionId === identity.sessionId && decimal(state.viewRevision) && decimal(state.renderRevision)
      && decimal(state.templateRevision) && (state.sampleDemandRevision === undefined || decimal(state.sampleDemandRevision)) && ['skia', 'skyline-compat', 'webview'].includes(state.rendererProfile)
      && ['skia', 'skyline-compat', 'webview'].includes(state.declaredRendererProfile)
      && ['Created', 'Active', 'Background', 'Destroyed'].includes(state.lifecycle)
      && record(state.viewport) && ['width', 'height'].every(key => Number.isSafeInteger(state.viewport[key]) && state.viewport[key] > 0 && state.viewport[key] <= 4096)
      && (state.currentPage === null || (record(state.currentPage) && decimal(state.currentPage.pageId) && typeof state.currentPage.path === 'string')),
    'ERR_ENGINE', 'Worker host returned an invalid runtime state')
    return state
  }
  function runtimeState(observedState) {
    const state = nativeRuntimeState(observedState)
    if (rendererBindingFault) {
      // Diagnostic state is intentionally distinct from an admitted v2
      // observation: native commit may have occurred, but no new binding was
      // accepted. Report both facts, without minting input or an observation.
      return { ...state, presenterBindingStatus: 'uncertain', runtimeOwner: observationOwner,
        acceptedPresenterBinding: presenterBinding, nativeObservedState: state,
        bindingFault: rendererBindingFault, workerFault, requiresRestart: true, inputEnabled: false }
    }
    viewport = logicalViewport(state.viewport)
    if (state.requiresRestart || state.executionFault) markFault(state.executionFault || fail('ERR_ENGINE', 'runtime requires a new session'), 'runtime')
    observeRendererPolicy(state)
    return { ...state, transportBackend: renderer, rendererPolicy,
      ...(rendererTransitions ? { presenterBinding,
        transitionRequired: !!(state.currentPage && transportForProfile(state.rendererProfile) !== renderer) } : {}),
      requiresRestart: !!state.requiresRestart || !!runtimeFault || !!workerFault || !!rendererRestart || nativeRevoked,
      ...(nativeRevoked ? { inputEnabled: false, hostIdentityRevoked: true } : {}),
      ...(rendererRestart ? { reason: rendererRestart.reason, restartRequired: rendererRestart } : {}),
      ...(workerFault ? { workerFault } : {}) }
  }
  function captureObservation({ initial = false, emit = true } = {}) {
    if (!observationContract || !host || (!observationLive && !initial)) return null
    // A rejected native final cannot authorize a v2 binding. Keep the last
    // genuine snapshot for receipt ACKs/cleanup; only diagnostic state may
    // expose the uncertain native transport, explicitly without authority.
    if (rendererBindingFault) return latestObservation
    const native = JSON.parse(host.observation_state_json())
    check(record(native) && native.version === '1.0' && (decimal(native.inputLifetimeRevision) || native.inputLifetimeRevision === null),
      'ERR_PROTOCOL_VERSION', 'host returned an invalid input-lifetime observation')
    if (native.inputLifetimeRevision === null && !workerFault) {
      markFault(fail('ERR_ENGINE', 'native input lifetime exhausted; create a new session'), 'owner')
    }
    const state = runtimeState(native.state)
    const logical = logicalViewport(state.viewport)
    const hard = JSON.stringify([state.currentPage?.pageId ?? null, state.currentPage?.path ?? null,
      logical.x, logical.y, logical.width, logical.height, state.lifecycle === 'Active', native.inputLifetimeRevision])
    const signature = JSON.stringify([state, native.inputLifetimeRevision])
    if (signature === observationSignature) return latestObservation
    const generation = hardSignature === hard ? surfaceGeneration : nextObservationU64(surfaceGeneration)
    const sequence = nextObservationU64(observationSequence)
    const copyObservation = rendererTransitions ? copyRendererTransitionObservation : copyOrderedObservation
    const next = copyObservation({ version: rendererTransitions ? '2.0' : '1.0', sequence, state: { ...state,
      owner: observationOwner, surfaceGeneration: generation, inputLifetimeRevision: native.inputLifetimeRevision,
      viewport: logical,
    } }, observationOwner)
    // Commit both checked counters only after the complete snapshot validates.
    observationSequence = sequence; surfaceGeneration = generation
    hardSignature = hard; observationSignature = signature; latestObservation = next
    if (emit && observationLive && !runtimeFault && !workerFault && !rendererRestart) {
      event('dirty', { currentPage: state.currentPage, viewRevision: state.viewRevision,
        templateRevision: state.templateRevision, renderRevision: state.renderRevision,
        viewport: state.viewport, lifecycle: state.lifecycle, rendererProfile: state.rendererProfile,
        declaredRendererProfile: state.declaredRendererProfile, requiresRestart: false, observation: next })
    }
    return next
  }
  function validateSurfaceOperation(operation, payload) {
    if (!observationLive || renderer !== 'browser-view') return
    const keyed = new Set(['view.prepare', 'view.prepare.commit', 'view.presented', 'view.geometry', 'view.events', 'view.query.result', 'view.animation.baseline', 'view.sample.prepare', 'view.sample.presented'])
    if (!keyed.has(operation)) return // Exact abort/retire remains available for cleanup.
    const state = latestObservation?.state
    const key = operation === 'view.sample.prepare' ? payload?.baseKey : operation === 'view.sample.presented' ? payload?.permit?.key : payload?.key
    const generation = operation === 'view.prepare' ? payload?.surfaceGeneration : key?.surfaceGeneration
    check(state && state.lifecycle === 'Active' && state.currentPage !== null
      && decimal(generation) && generation === state.surfaceGeneration,
    'ERR_CANCELLED', 'DOM operation belongs to a retired logical surface generation')
    if (operation !== 'view.prepare') check(key?.sessionId === identity.sessionId
      && key.pageId === state.currentPage.pageId && key.profile === 'webview',
    'ERR_CANCELLED', 'DOM key belongs to another current page/session')
  }
  function requirePresenterContext(context) {
    if (!rendererTransitions) return
    const observed = captureObservation(), state = observed?.state
    check(record(context) && Object.keys(context).length === 4 && record(context.presenterBinding)
      && decimal(context.pageId) && decimal(context.inputLifetimeRevision) && decimal(context.surfaceGeneration),
    'ERR_PROTOCOL_VERSION', 'negotiated presenter operation requires its exact presentationContext')
    const binding = copyWorkerPresenterBinding(context.presenterBinding, identity.sessionId)
    check(state && !state.requiresRestart && !state.transitionRequired && state.lifecycle === 'Active'
      && context.pageId === state.currentPage?.pageId && context.inputLifetimeRevision === state.inputLifetimeRevision
      && context.surfaceGeneration === state.surfaceGeneration && binding.generation === presenterBinding.generation
      && binding.transportBackend === renderer,
    'ERR_CANCELLED', 'presenter operation belongs to an old page, renderer binding or input lifetime')
  }
  function hasCurrentPresenterFrame(renderRevision) {
    if (!rendererTransitions) return true
    const state = latestObservation?.state, exported = presenterFrameExport
    return !!(state && exported && !state.transitionRequired && !state.requiresRestart && state.lifecycle === 'Active'
      && exported.generation === presenterBinding.generation && exported.pageId === state.currentPage?.pageId
      && exported.inputLifetimeRevision === state.inputLifetimeRevision && exported.surfaceGeneration === state.surfaceGeneration
      && (renderRevision === undefined || exported.renderRevision === renderRevision))
  }

  function transitionRenderer(payload) {
    ensureHealthy()
    check(rendererTransitions && observationLive, 'ERR_PROTOCOL_VERSION', 'renderer transitions were not explicitly negotiated')
    check(record(payload) && Object.keys(payload).length === 2 && payload.version === '1.0' && record(payload.expected),
      'ERR_PROTOCOL_VERSION', 'renderer.transition requires version and exact expected input')
    const expected = boundedJsonCopy(payload.expected)
    const keys = ['sessionId', 'pageId', 'routePath', 'rendererProfile', 'inputLifetimeRevision',
      'presenterGeneration', 'transportBackend', 'surfaceGeneration']
    check(Object.keys(expected).length === keys.length && keys.every(key => Object.hasOwn(expected, key))
      && expected.sessionId === identity.sessionId && typeof expected.routePath === 'string'
      && expected.routePath.length > 0 && expected.routePath.length <= 4096
      && ['pageId', 'inputLifetimeRevision', 'presenterGeneration', 'surfaceGeneration'].every(key => decimal(expected[key]))
      && expected.pageId !== '0' && expected.presenterGeneration !== '0' && expected.surfaceGeneration !== '0'
      && rendererProfiles.has(expected.rendererProfile)
      && ['browser-view', 'external-frame'].includes(expected.transportBackend),
    'ERR_PROTOCOL_VERSION', 'renderer transition expected input is malformed')
    const before = captureObservation(), state = before?.state
    check(state && state.lifecycle === 'Active' && !state.requiresRestart && state.transitionRequired
      && state.currentPage?.pageId === expected.pageId && state.currentPage.path === expected.routePath
      && ['rendererProfile', 'inputLifetimeRevision', 'surfaceGeneration'].every(key => state[key] === expected[key])
      && presenterBinding.generation === expected.presenterGeneration && renderer === expected.transportBackend,
    'ERR_CANCELLED', 'renderer transition no longer names the actual pending page and binding')
    // Reserve every counter before irreversible native cancellation hooks.
    const nextGeneration = nextObservationU64(presenterBinding.generation)
    const nextInput = nextObservationU64(expected.inputLifetimeRevision)
    nextObservationU64(observationSequence); nextObservationU64(surfaceGeneration)
    const { surfaceGeneration: _surfaceGeneration, ...nativeExpected } = expected
    // A native throw keeps its original diagnostic. Retirement may already
    // have revoked input; the ordinary finally observation exposes that state.
    // A returned-but-malformed final is different: native commit is uncertain,
    // so fault the owner rather than accepting another presentation operation.
    const text = host.transition_renderer_json(JSON.stringify({ version: '1.0', expected: nativeExpected }))
    const acceptedBinding = presenterBinding, acceptedRenderer = renderer
    let result
    try {
      result = JSON.parse(text)
      check(record(result) && result.version === '1.0' && typeof result.ok === 'boolean'
        && Object.keys(result).length === (result.ok ? 7 : 8)
        && ['previousPresenterBinding', 'presenterBinding', 'inputLifetimeRevision', 'batch', 'observedState'].every(key => Object.hasOwn(result, key))
        && (result.ok || Object.hasOwn(result, 'error')),
        'ERR_PROTOCOL_VERSION', 'host omitted the original renderer transition final')
      const previous = copyWorkerPresenterBinding(result.previousPresenterBinding, identity.sessionId)
      check(['version', 'sessionId', 'generation', 'transportBackend'].every(key => previous[key] === presenterBinding[key])
        && record(result.batch) && Array.isArray(result.batch.messages)
        && result.batch.messages.every(message => record(message) && message.sessionId === identity.sessionId
          && message.protocolVersion === '1.0' && typeof message.requestId === 'string'
          && ['request', 'response', 'event', 'batch'].includes(message.kind)
          && typeof message.op === 'string' && message.op.length > 0 && Object.hasOwn(message, 'payload')),
      'ERR_PROTOCOL_VERSION', 'host omitted the original renderer binding or complete session-bound effects')
      const nextBinding = copyWorkerPresenterBinding(result.presenterBinding, identity.sessionId)
      if (result.ok) {
        check(nextBinding.generation === nextGeneration && nextBinding.transportBackend === transportForProfile(expected.rendererProfile)
          && result.inputLifetimeRevision === nextInput && result.observedState?.sessionId === identity.sessionId
          && result.observedState.transportBackend === nextBinding.transportBackend
          && result.observedState.currentPage?.pageId === expected.pageId && result.observedState.currentPage.path === expected.routePath
          && result.observedState.rendererProfile === expected.rendererProfile && result.observedState.lifecycle === 'Active'
          && result.observedState.requiresRestart === false && !result.observedState.executionFault,
        'ERR_PROTOCOL_VERSION', 'host transition final did not retain the exact page and revoke old input')
        presenterBinding = nextBinding; renderer = nextBinding.transportBackend
        presenterFrameExport = null
        pendingRenderScale = managedRenderScale
      } else check(nextBinding.generation === presenterBinding.generation && nextBinding.transportBackend === renderer
        && result.error?.code === 'ERR_CANCELLED',
      'ERR_PROTOCOL_VERSION', 'a cancelled renderer transition cannot replace the old binding')
      const batch = observeBatch(result.batch, result.observedState)
      const observedState = runtimeState(result.observedState)
      return { ...result, batch, observedState, runtimeOwner: observationOwner, inputEnabled: false }
    } catch (error) {
      // Preserve actual irreversible cancellation effects, including malformed
      // host metadata; never fabricate a successful transition or replay JS.
      const failure = fail(error.code || 'ERR_PROTOCOL_VERSION', error.message || String(error), {
        ...(error.details ?? {}), transitionFinalReceived: true,
        ...(record(result?.batch) && Array.isArray(result.batch.messages) ? { batch: result.batch } : {}),
      })
      // These are the last admitted tokens, not a rollback of native state.
      // Even validation after a proposed binding must preserve them until a
      // complete final has established the new contract.
      presenterBinding = acceptedBinding; renderer = acceptedRenderer; presenterFrameExport = null
      rendererBindingFault = freezeJson({ version: '1.0', status: 'uncertain',
        acceptedPresenterBinding: acceptedBinding, error: diagnostic(failure),
        ...(record(result?.batch) && Array.isArray(result.batch.messages) ? { batch: result.batch } : {}) })
      if (!runtimeFault && !workerFault) markFault(failure, 'owner')
      throw failure
    }
  }

  function observeState() {
    if (observationLive) return captureObservation()?.state ?? null
    if (!host) return null
    const state = runtimeState()
    // This is a state-change notification, not a command to reevaluate View.
    // Activity and paint may change independently from template input. Neither
    // this latest observation nor ACK-time state proves what a frame consumed.
    const signature = JSON.stringify([state.currentPage?.pageId, state.currentPage?.path,
      state.viewRevision, state.templateRevision, state.renderRevision,
      state.viewport.width, state.viewport.height, state.lifecycle,
      state.rendererProfile, state.declaredRendererProfile])
    if (!runtimeFault && !workerFault && !rendererRestart && signature !== lastDirty) {
      lastDirty = signature
      event('dirty', { currentPage: state.currentPage, viewRevision: state.viewRevision,
        templateRevision: state.templateRevision, renderRevision: state.renderRevision,
        viewport: state.viewport, lifecycle: state.lifecycle,
        rendererProfile: state.rendererProfile, declaredRendererProfile: state.declaredRendererProfile,
        requiresRestart: false })
    }
    return state
  }
  function observeBatch(batch, observedState) {
    check(record(batch) && Array.isArray(batch.messages), 'ERR_ENGINE', 'Worker host returned an invalid bridge batch')
    if (batch.messages.some(message => message.payload?.requiresRestart === true)) {
      const state = runtimeState(observedState)
      if (!runtimeFault && !workerFault) markFault(state.executionFault || fail('ERR_ENGINE', 'runtime interruption requires a new session'), 'runtime')
    }
    return batch
  }
  function parseBatch(text) {
    return observeBatch(JSON.parse(text))
  }
  function dispatch(op, payload, deadlineNs) {
    validateSurfaceOperation(op, payload)
    const requestId = `worker-host-${++bridgeSequence}`
    const envelope = { protocolVersion: '1.0', sessionId: identity.sessionId, requestId, kind: 'request', op, payload }
    let json = JSON.stringify(envelope)
    if (deadlineNs !== undefined) {
      check(typeof deadlineNs === 'bigint' && deadlineNs > 0n && deadlineNs <= U64_MAX,
        'ERR_ENGINE', 'Worker startup deadline exceeds canonical u64 nanoseconds')
      // serde expects a JSON u64 number, not a string. Emit only this trusted
      // BigInt decimal token; Number(ns) would lose epoch-nanosecond precision.
      json = `${json.slice(0, -1)},"deadlineNs":${deadlineNs.toString()}}`
    }
    const batch = parseBatch(host.dispatch_json(json))
    const responses = batch.messages.filter(message => message.kind === 'response' && message.sessionId === identity.sessionId && message.requestId === requestId && message.op === op)
    check(responses.length === 1, 'ERR_ENGINE', `uncorrelated Worker ${op} response`)
    return { batch, response: responses[0].payload }
  }
  function requireSuccess(result, context) {
    if (result.response?.ok !== true) throw fail(result.response?.error?.code || 'ERR_ENGINE',
      result.response?.error?.message || `${context} failed`, { batch: result.batch })
    return result
  }
  function ensureHealthy() {
    check(!nativeRevoked, 'ERR_IDENTITY_SWITCHING', 'host identity was revoked; create a fresh owner')
    if (rendererRestart && !runtimeFault && !workerFault) throw rendererRestartError()
    check(host && phase === 'ready' && !closeRequested && !runtimeFault && !workerFault, 'ERR_ENGINE',
      runtimeFault || workerFault ? 'Worker AppService requires a new session' : 'Worker runtime is not ready')
  }
  function checkCancelled(entry) {
    if (entry.controller.signal.aborted) throw entry.controller.signal.reason || fail('ERR_CANCELLED', 'Worker request cancelled')
  }
  function disposeHost(diagnostics) {
    const owned = host
    host = null
    observationLive = false
    if (!owned) return
    try { owned.unload() } catch (error) { diagnostics.push({ phase: 'unload', ...diagnostic(error) }) }
    try { owned.free() } catch (error) { diagnostics.push({ phase: 'free', ...diagnostic(error) }) }
  }

  function currentFrame(batch, { fresh = false } = {}) {
    ensureHealthy()
    check(renderer === 'external-frame', 'ERR_RENDER', 'DOM presentation uses view.prepare and its complete presentation key')
    const observation = rendererTransitions ? captureObservation() : null
    if (rendererTransitions && !fresh) check(hasCurrentPresenterFrame(), 'ERR_CANCELLED',
      'presenter binding has no frame exported from its current input lifetime; render a new frame')
    const exportStarted = monotonicNow()
    const frame = typeof host.render_frame_binary === 'function'
      ? decodeNativeFrameBinary(host.render_frame_binary()) : JSON.parse(host.render_frame_json())
    const renderRevision = host.render_revision().toString()
    const result = { frame, renderRevision, viewRevision: host.view_revision().toString(), ...(batch ? { batch } : {}),
      ...(externalPresentation ? { renderDiagnostics: { version: '1.0', transport: typeof host.render_frame_binary === 'function' ? 'binary-rgba' : 'json-rgba',
        exportMs: monotonicNow() - exportStarted, cpuSnapshot: false } } : {}) }
    if (externalPresentation) {
      const metadata = JSON.parse(host.last_frame_input_json(BigInt(renderRevision)))
      result.scheduling = copyExternalFrameScheduling(metadata, { sessionId: identity.sessionId, renderRevision, frame })
      result.target = copyExternalFrameTarget(JSON.parse(host.render_target_json(BigInt(renderRevision))),
        { sessionId: identity.sessionId, renderRevision })
      if (managedRenderScale !== null) check(result.target.width === Math.ceil(frame.viewport.width * managedRenderScale)
        && result.target.height === Math.ceil(frame.viewport.height * managedRenderScale),
      'ERR_RENDER', 'native frame target did not apply the requested physical render scale')
      if (inputTrace && retainedInputTiming) withInputTiming(result,
        JSON.stringify(retainedInputTiming.consumedInput) === JSON.stringify(result.scheduling.consumedInput)
          ? retainedInputTiming : { version: '1.0', sessionId: identity.sessionId, incomplete: 'retained-consumed-input-mismatch' })
    }
    if (rendererTransitions) {
      const state = observation?.state, consumed = result.scheduling?.consumedInput
      check(state && !state.requiresRestart && !state.transitionRequired && state.lifecycle === 'Active'
        && consumed && consumed.pageId === state.currentPage?.pageId && consumed.routePath === state.currentPage.path
        && sameRect(consumed.viewport, state.viewport),
      'ERR_CANCELLED', 'exported frame does not belong to the current presenter page and logical surface')
      presenterFrameExport = Object.freeze({ generation: presenterBinding.generation, renderRevision,
        pageId: state.currentPage.pageId, inputLifetimeRevision: state.inputLifetimeRevision,
        surfaceGeneration: state.surfaceGeneration })
    }
    return result
  }
  function frame(payload) {
    ensureHealthy()
    check(renderer === 'external-frame', 'ERR_RENDER', 'DOM presentation does not produce a Skia frame')
    const state = runtimeState()
    ensureHealthy()
    const route = manifest.routes.find(item => item.path === state.currentPage?.path)
    check(route, 'ERR_RENDER', 'no active manifest route to render')
    check(frameSequence < Number.MAX_SAFE_INTEGER, 'ERR_RENDER', 'Worker frame sequence exhausted')
    check(payload?.viewport === undefined, 'ERR_RENDER', 'update logical dimensions through metrics before requesting a frame')
    const prepareStarted = monotonicNow()
    const result = requireSuccess(dispatch('render.commit', { frameId: ++frameSequence, templateId: `template:${route.path}.wxml`,
      useSessionResources: true, viewport, styleIds: routeStyleIds(manifest, route) }), 'render.commit')
    if (pendingRenderScale !== null) {
      // The native scale operation needs an accepted layout. Repaint that
      // retained tree before exporting the first frame: no 1x surface is ever
      // published, and no additional JS/WXS/template evaluation is performed.
      host.set_render_scale(pendingRenderScale)
      pendingRenderScale = null
    }
    const prepareMs = monotonicNow() - prepareStarted
    const exported = currentFrame(result.batch, { fresh: true })
    if (exported.renderDiagnostics) exported.renderDiagnostics.prepareMs = prepareMs
    if (inputTrace) {
      // Only original native render may mint input→clone diagnostic evidence.
      // Retained paint/recovery must carry this exact frozen snapshot forward.
      try { retainedInputTiming = inputTrace.clone(exported.scheduling.consumedInput); withInputTiming(exported, retainedInputTiming) }
      catch { withInputTiming(exported, { version: '1.0', sessionId: identity.sessionId, incomplete: 'clone-diagnostic-failed' }) }
    }
    return exported
  }
  function bridge(payload, outerRequestId) {
    check(host, 'ERR_ENGINE', 'Worker runtime has no session')
    const messages = bridgeMessages(payload)
    check(messages.length <= 256, 'ERR_INVALID_REQUEST', 'bridge batch exceeds 256 envelopes')
    for (const message of messages) {
      check(record(message) && message.sessionId === identity.sessionId && message.protocolVersion === '1.0', 'ERR_PROTOCOL_VERSION', 'inner bridge belongs to another session or protocol')
    }
    if (rendererTransitions && messages.some(message => PRESENTER_BRIDGE_OPS.has(message.op))) {
      check(messages.length === 1, 'ERR_INVALID_REQUEST', 'negotiated presenter envelopes require an indivisible single-operation host call')
      requirePresenterContext(payload.presentationContext)
    }
    if (observationLive && renderer === 'browser-view') {
      const keyed = messages.filter(message => ['view.prepare', 'view.prepare.commit', 'view.presented', 'view.geometry', 'view.events', 'view.query.result', 'view.animation.baseline', 'view.sample.prepare', 'view.sample.presented'].includes(message.op))
      // Do not split/replay an indivisible native batch. A mixed batch could
      // hide/show or leave/return before a stale later view key is checked.
      check(keyed.length === 0 || messages.length === 1, 'ERR_INVALID_REQUEST',
        'ordered DOM surface operations require one envelope per atomic host call')
      for (const message of keyed) validateSurfaceOperation(message.op, message.payload)
    }
    if (!pureBridge(payload)) ensureHealthy()
    const requestedTiming = inputTrace && payload.envelope?.op === 'event.batch' && payload.inputTiming?.version === '1.0'
    const traced = requestedTiming && !payload.inputTiming.omitted
    // These read-only diagnostics never call runtimeState(), observe policy,
    // schedule work, swallow a business exception or replace a business final.
    const traceState = () => { try {
      const native = JSON.parse(host.observation_state_json()), state = native.state, logical = logicalViewport(state.viewport)
      const hard = JSON.stringify([state.currentPage?.pageId ?? null, state.currentPage?.path ?? null,
        logical.x, logical.y, logical.width, logical.height, state.lifecycle === 'Active', native.inputLifetimeRevision])
      // Reuse a generation only if this read-only native lifetime has already
      // been observed. A transition stays unknown until the ordinary owner
      // observation path commits it; diagnostics never mint a generation.
      return { ...state, viewport: logical, inputLifetimeRevision: native.inputLifetimeRevision,
        surfaceGeneration: hard === hardSignature ? surfaceGeneration : null }
    } catch { return null } }
    const before = traced ? traceState() : null
    const batch = parseBatch(payload.envelope ? host.dispatch_json(JSON.stringify(payload.envelope)) : host.dispatch_batch_json(JSON.stringify(payload.batch)))
    if (traced) try {
      const final = batch.messages.find(message => message.kind === 'response' && message.requestId === payload.envelope.requestId
        && message.op === 'event.batch' && message.payload?.queued !== true)
      const receipt = inputTrace.applied({ sampleIds: payload.inputTiming.sampleIds, requestId: outerRequestId,
        innerRequestId: payload.envelope.requestId, before, after: traceState(), ok: final?.payload?.ok })
      if (receipt) return withInputTiming(batch, receipt)
      return withInputTiming(batch, { version: '1.0', sessionId: identity.sessionId, incomplete: 'invalid-input-diagnostic' })
    } catch { return withInputTiming(batch, { version: '1.0', sessionId: identity.sessionId, incomplete: 'applied-diagnostic-failed' }) }
    if (requestedTiming) return withInputTiming(batch, { version: '1.0', omitted: 'request-diagnostic-omitted' })
    return batch
  }
  async function shutdown() {
    phase = 'closing'; stopTimers()
    const diagnostics = []
    if (rendererBindingFault) diagnostics.push({ phase: 'renderer-binding', ...rendererBindingFault })
    if (host) {
      if (!runtimeFault && !workerFault && !rendererRestart && !nativeRevoked) {
        try { const batch = parseBatch(rendererTransitions ? host.retire_page_presenter('worker-closed') : host.retire_browser_preview('worker-closed')); if (batch.messages.length) diagnostics.push({ phase: 'retire', batch }) }
        catch (error) { diagnostics.push({ phase: 'retire', ...diagnostic(error) }) }
      }
      try {
        const state = runtimeState()
        if (launched && !runtimeFault && !workerFault && !rendererRestart && !nativeRevoked && state.lifecycle !== 'Destroyed') {
          const result = dispatch('app.lifecycle', { event: 'unload' })
          if (result.batch.messages.length) diagnostics.push({ phase: 'lifecycle', batch: result.batch })
        }
      } catch (error) { diagnostics.push({ phase: 'lifecycle', ...diagnostic(error) }) }
      try { publishStorageSnapshot() }
      catch (error) { diagnostics.push({ phase: 'storage', ...diagnostic(error) }) }
      if (observationLive) {
        try { captureObservation({ emit: false }) }
        catch (error) { diagnostics.push({ phase: 'observation', ...diagnostic(error) }) }
      }
      disposeHost(diagnostics)
    }
    manifest = null; phase = 'closed'
    outstandingEvents.clear(); acknowledgedEvents.clear()
    normalEventCount = 0; normalEventBytes = 0
    return { closed: true, diagnostics }
  }
  async function execute(entry) {
    const { op } = entry.message
    let payload = entry.message.payload
    if (op !== 'close') checkCancelled(entry)
    if (rendererTransitions && PRESENTER_OPS.has(op)) {
      requirePresenterContext(payload.presentationContext)
      const { presentationContext: _presentationContext, ...business } = payload
      payload = business
    }
    if (rendererRestart && !['state', 'events.ack', 'close'].includes(op) && !(op === 'bridge' && pureBridge(payload))) {
      throw rendererRestartError()
    }
    switch (op) {
      case 'load': return loadWorkerSession(runtimeContext, entry)
      case 'events.ack': return acknowledgeEvents(payload)
      case 'bridge': return bridge(payload, entry.message.requestId)
      case 'state': return runtimeState()
      case 'native.take': {
        ensureHealthy(); check(nativeServices, 'ERR_PROTOCOL_VERSION', 'native services were not negotiated')
        return { requests: JSON.parse(host.take_host_requests_json()) }
      }
      case 'native.complete': {
        ensureHealthy(); check(nativeServices && typeof payload.callId === 'string' && record(payload.completion),
          'ERR_INVALID_REQUEST', 'native completion requires a callId and result/error record')
        return { batch: observeBatch(parseBatch(host.complete_host_api_call_json(payload.callId, JSON.stringify(unpackHostApiWire(payload.completion))))) }
      }
      case 'native.event': {
        ensureHealthy(); check(nativeServices && record(payload.event) && payload.event.sessionId === identity.sessionId,
          'ERR_CANCELLED', 'native event belongs to a different execution owner')
        return { batch: observeBatch(parseBatch(host.dispatch_host_api_event_json(JSON.stringify(unpackHostApiWire(payload.event))))) }
      }
      case 'native.phone': {
        ensureHealthy(); check(nativeServices && typeof payload.nodeId === 'string' && typeof host.authorize_phone_button_json === 'function',
          'ERR_PROTOCOL_VERSION', 'phone authorization needs a current accepted button and supporting runtime')
        return { batch: observeBatch(parseBatch(host.authorize_phone_button_json(payload.nodeId))) }
      }
      case 'native.component': {
        ensureHealthy(); check(nativeServices && record(payload.event) && payload.event.sessionId === identity.sessionId
          && typeof host.dispatch_host_component_event_json === 'function', 'ERR_PROTOCOL_VERSION', 'native component events require the current supporting owner')
        return { batch: observeBatch(parseBatch(host.dispatch_host_component_event_json(JSON.stringify(unpackHostApiWire(payload.event))))) }
      }
      case 'native.snapshots': {
        ensureHealthy(); check(nativeServices && record(payload.values) && typeof host.update_host_service_snapshots_json === 'function',
          'ERR_PROTOCOL_VERSION', 'runtime does not implement trusted synchronous snapshot updates')
        host.update_host_service_snapshots_json(JSON.stringify(unpackHostApiWire(payload.values))); return { updated:true }
      }
      case 'native.components': {
        ensureHealthy(); check(nativeServices?.componentFrames === '1.0' && typeof host.host_component_snapshots_json === 'function',
          'ERR_PROTOCOL_VERSION', 'runtime does not implement accepted media geometry')
        return { components: JSON.parse(host.host_component_snapshots_json()) }
      }
      case 'native.media-resource': {
        ensureHealthy(); check(nativeServices?.componentFrames === '1.0' && record(payload.target)
          && payload.target.sessionId === identity.sessionId && typeof host.host_component_resource === 'function',
          'ERR_PROTOCOL_VERSION', 'native media resources require the accepted component owner')
        const bytes = host.host_component_resource(JSON.stringify(payload.target))
        if (bytes == null) return { pending:true }
        check(bytes instanceof Uint8Array && bytes.byteLength <= RESOURCE_LIMIT, 'ERR_ENGINE', 'native media exceeds transfer limit')
        return { bytes:bytes.slice().buffer }
      }
      case 'native.api-resource': {
        ensureHealthy(); check(nativeServices?.packagedApiResources === '1.0' && record(payload.context)
          && payload.context.sessionId === identity.sessionId && typeof host.host_api_resource === 'function',
          'ERR_PROTOCOL_VERSION', 'packaged API resources require a supporting current call owner')
        const bytes = host.host_api_resource(JSON.stringify(payload.context))
        check(bytes instanceof Uint8Array && bytes.byteLength <= HOST_API_RESOURCE_MAX_BYTES, 'ERR_ENGINE', 'API resource exceeds transfer limit')
        return { bytes:bytes.slice().buffer }
      }
      case 'native.frame': {
        ensureHealthy(); check(nativeServices?.componentFrames === '1.0' && record(payload.metadata)
          && payload.metadata.sessionId === identity.sessionId && payload.pixels instanceof Uint8Array
          && payload.pixels.byteLength <= 1024 * 1024 && typeof host.submit_host_component_frame === 'function',
          'ERR_PROTOCOL_VERSION', 'native RGBA frames require the current supporting owner and bounded bytes')
        return { accepted: host.submit_host_component_frame(JSON.stringify(payload.metadata), payload.pixels) }
      }
      case 'native.revoke': {
        check(nativeServices && host, 'ERR_PROTOCOL_VERSION', 'native services were not negotiated')
        nativeRevoked = true; stopTimers(); timerPending = false
        return { revoked: true, cancellations: JSON.parse(host.revoke_host_services_json()) }
      }
      case 'renderer.transition': return transitionRenderer(payload)
      case 'frame': return frame(payload)
      case 'frame.current': return currentFrame()
      case 'surface.recover': {
        ensureHealthy()
        check(surfaceRecovery && externalPresentation && observationContract && renderer === 'external-frame',
          'ERR_PROTOCOL_VERSION', 'surface recovery was not explicitly negotiated')
        check(record(payload) && Object.keys(payload).length === 2 && payload.version === '1.0',
          'ERR_PROTOCOL_VERSION', 'surface recovery needs version 1.0 and exact expected input')
        const expected = boundedJsonCopy(payload.expected)
        const keys = ['sessionId', 'pageId', 'routePath', 'viewport', 'rendererProfile', 'templateRevision',
          'renderRevision', 'inputLifetimeRevision', 'surfaceGeneration']
        check(record(expected) && Object.keys(expected).length === keys.length && keys.every(key => Object.hasOwn(expected, key))
          && identifier(expected.sessionId) && typeof expected.routePath === 'string' && expected.routePath.length <= 4096
          && ['pageId', 'templateRevision', 'renderRevision', 'inputLifetimeRevision', 'surfaceGeneration'].every(key => decimal(expected[key]))
          && expected.pageId !== '0' && expected.surfaceGeneration !== '0'
          && ['skia', 'skyline-compat'].includes(expected.rendererProfile) && finiteRect(expected.viewport)
          && Object.keys(expected.viewport).length === 4,
        'ERR_PROTOCOL_VERSION', 'surface recovery expected input is malformed')
        const observed = captureObservation(), state = observed?.state
        check(state && state.lifecycle === 'Active' && !state.requiresRestart
          && expected.sessionId === identity.sessionId && expected.pageId === state.currentPage?.pageId
          && expected.routePath === state.currentPage.path && sameRect(expected.viewport, state.viewport)
          && ['rendererProfile', 'templateRevision', 'renderRevision', 'inputLifetimeRevision', 'surfaceGeneration']
            .every(key => expected[key] === state[key]),
        'ERR_CANCELLED', 'surface recovery expected input belongs to a retired native surface')
        check(hasCurrentPresenterFrame(expected.renderRevision), 'ERR_CANCELLED',
          'surface recovery requires an actual exported frame from this presenter binding')
        const nextRevisions = preflightSurfaceRecoveryRevisions(expected, observationSequence)
        const { surfaceGeneration: _generation, ...nativeExpected } = expected
        const recovery = JSON.parse(host.recover_external_frame_json(JSON.stringify(nativeExpected)))
        check(record(recovery) && Object.keys(recovery).length === 7 && recovery.version === '1.0'
          && ['retained', 'render-required'].includes(recovery.kind)
          && recovery.sessionId === identity.sessionId && recovery.previousRenderRevision === expected.renderRevision
          && recovery.previousInputLifetimeRevision === expected.inputLifetimeRevision
          && recovery.renderRevision === (recovery.kind === 'retained' ? nextRevisions.renderRevision : expected.renderRevision)
          && recovery.inputLifetimeRevision === nextRevisions.inputLifetimeRevision,
        'ERR_PROTOCOL_VERSION', 'host did not mint exact monotonic surface recovery revisions')
        const result = recovery.kind === 'retained' ? currentFrame(undefined, { fresh: true }) : null
        const consumed = result?.scheduling?.consumedInput
        check(!result || (consumed && consumed.pageId === expected.pageId && consumed.routePath === expected.routePath
          && consumed.templateRevision === expected.templateRevision && sameRect(consumed.viewport, expected.viewport)
          && sameRect(result.frame.viewport, expected.viewport)),
        'ERR_PROTOCOL_VERSION', 'retained recovery does not carry the exact consumed native input')
        const next = captureObservation()
        check((!result || result.renderRevision === recovery.renderRevision) && next?.state.renderRevision === recovery.renderRevision
          && next.state.inputLifetimeRevision === recovery.inputLifetimeRevision
          && next.state.surfaceGeneration === nextRevisions.surfaceGeneration && next.sequence === nextRevisions.observationSequence
          && next.state.currentPage?.pageId === expected.pageId && next.state.currentPage.path === expected.routePath
          && next.state.lifecycle === 'Active' && !next.state.requiresRestart && next.state.rendererProfile === expected.rendererProfile
          && next.state.templateRevision === expected.templateRevision && sameRect(next.state.viewport, expected.viewport),
        'ERR_PROTOCOL_VERSION', 'recovered frame and genuine observation do not identify the same new surface')
        const recovered = { ...(result ?? {}), recovery: freezeJson(recovery) }
        return result && resultInputTiming.has(result) ? withInputTiming(recovered, resultInputTiming.get(result)) : recovered
      }
      case 'ack': {
        ensureHealthy()
        if (renderer === 'browser-view') return dispatch('view.presented', payload.permit).batch
        check(decimal(payload.renderRevision) && payload.renderRevision !== '0', 'ERR_RENDER', 'ack requires a canonical render revision')
        check(hasCurrentPresenterFrame(payload.renderRevision), 'ERR_CANCELLED',
          'external ACK does not name an exported frame from this presenter binding and input lifetime')
        if (!externalPresentation) return parseBatch(host.acknowledge_presentation(BigInt(payload.renderRevision)))
        const raw = JSON.parse(host.acknowledge_presentation_outcome_json(BigInt(payload.renderRevision)))
        let final
        try {
          final = copyExternalPresentationOutcome(raw, { sessionId: identity.sessionId, renderRevision: payload.renderRevision })
          const batch = observeBatch(final.batch, final.observedState)
          const state = runtimeState(final.observedState)
          // The native runtime alone can prove true. Worker policy/transport
          // faults may only suppress it; templateRevision is never a gate.
          return copyExternalPresentationOutcome({ ...final, batch, observedState: state,
            inputEnabled: final.inputEnabled && !state.requiresRestart,
            requiresRestart: final.requiresRestart || state.requiresRestart,
          }, { sessionId: identity.sessionId, renderRevision: payload.renderRevision })
        } catch (error) {
          // Publication/effects may already be irreversible. Preserve the real
          // batch in failure diagnostics; do not fabricate rollback/consumed.
          throw fail(error.code || 'ERR_PROTOCOL_VERSION', error.message || String(error), {
            ...(error.details ?? {}), acknowledged: raw?.acknowledged === true,
            renderRevision: payload.renderRevision, ...(record(raw?.batch) && Array.isArray(raw.batch.messages) ? { batch: raw.batch } : {}),
            ...(record(raw?.observedState) ? { observedState: raw.observedState } : {}),
          })
        }
      }
      case 'resource': {
        ensureHealthy()
        check(renderer === 'browser-view' && record(payload.key) && digestString(payload.sha256), 'ERR_RENDER', 'resource requires the complete DOM presentation key and SHA-256')
        const dynamic = typeof payload.path === 'string' && /^__container_buffer_urls\/[0-9a-f]{48}$/.test(payload.path)
        check(payload.path === undefined || dynamic, 'ERR_RENDER', 'resource path must identify an exact BufferURL lease')
        check(!dynamic || typeof host.browser_view_resource_at_path === 'function', 'ERR_UNSUPPORTED_CAPABILITY', 'runtime does not implement BufferURL resource leases')
        const bytes = dynamic ? host.browser_view_resource_at_path(JSON.stringify(payload.key), payload.sha256, payload.path)
          : host.browser_view_resource(JSON.stringify(payload.key), payload.sha256)
        check(bytes instanceof Uint8Array && bytes.byteLength <= RESOURCE_LIMIT, 'ERR_ENGINE', 'host resource exceeds the 16 MiB transfer budget')
        // Copy before transfer: never detach a wasm-bindgen view or WASM heap.
        return { key: payload.key, sha256: payload.sha256, ...(dynamic ? { path: payload.path } : {}), bytes: bytes.slice().buffer }
      }
      case 'metrics': {
        ensureHealthy()
        logicalViewport({ width: payload.windowWidth, height: payload.windowHeight })
        const batch = parseBatch(host.notify_window_metrics_json(JSON.stringify(payload)))
        runtimeState()
        return batch
      }
      case 'scale': {
        ensureHealthy()
        check(renderer === 'external-frame', 'ERR_RENDER', 'scale requires an external frame')
        validateRenderScale(runtimeState().viewport, payload.scale)
        // A scale request can precede the scheduler's first accepted layout.
        // In that case only the latest validated density is applied at export.
        if (BigInt(host.render_revision()) === 0n || !hasCurrentPresenterFrame()) pendingRenderScale = payload.scale
        else {
          host.set_render_scale(payload.scale)
          pendingRenderScale = null
        }
        managedRenderScale = payload.scale
        return { scale: payload.scale, state: runtimeState() }
      }
      case 'view.retire':
      case 'retire': {
        check(host, 'ERR_ENGINE', 'Worker runtime has no session')
        check(!workerFault, 'ERR_ENGINE', 'Worker owner is faulted; create a new session')
        const reason = typeof payload.reason === 'string' ? payload.reason : 'worker-preview-retired'
        return parseBatch(rendererTransitions ? host.retire_page_presenter(reason) : host.retire_browser_preview(reason))
      }
      case 'view.sample.abort': {
        check(host, 'ERR_ENGINE', 'Worker runtime has no session')
        check(!workerFault, 'ERR_ENGINE', 'Worker owner is faulted; create a new session')
        return dispatch('view.sample.abort', payload).batch
      }
      case 'view.abort':
      case 'abort': {
        check(host, 'ERR_ENGINE', 'Worker runtime has no session')
        check(!workerFault, 'ERR_ENGINE', 'Worker owner is faulted; create a new session')
        return dispatch('view.abort', payload.key).batch
      }
      case 'close': return shutdown()
      default: throw fail('ERR_INVALID_REQUEST', `unknown Worker operation: ${op}`)
    }
  }
  function finish(entry, result, error) {
    if (pending.get(entry.message.requestId) !== entry) return
    if (['bridge', 'native.complete', 'native.event', 'native.phone', 'native.component'].includes(entry.message.op)) {
      publishStorageSnapshot()
    }
    // Reuse the already minted Worker observation, including for an older
    // response/late cleanup. Response arrival never creates a sequence.
    const observation = observationContract ? latestObservation : null
    const timing = !error && record(result) ? resultInputTiming.get(result) : undefined
    // API resource reads do not enter guest JS or advance state. An optional
    // observation can fill the general message budget itself; it cannot share
    // the new resource protocol's fixed 64 KiB envelope reservation.
    if (observation && !error && record(result) && entry.message.op !== 'native.api-resource') result = { ...result, observation }
    let payload = error ? { status: 'error', error: { ...diagnostic(error), ...(observation ? { observation } : {}) } } : { status: 'ok', result }
    let transfers = result?.bytes instanceof ArrayBuffer && !error ? [result.bytes] : []
    try {
      const frameWire = packWorkerFrameWire(entry.message.op, payload)
      const limits = workerFrameResponseLimits(entry.message.op, frameWire.value, { maxBytes: MESSAGE_LIMIT })
      const wire = packHostApiWire(frameWire.value, limits)
      payload = wire.value
      transfers.push(...frameWire.transfer, ...wire.transfer)
      // Optional tracing must never replace a completed native business final
      // with a wire-budget error, including node/depth and marker boundaries.
      if (timing !== undefined) payload = fitWorkerInputTiming(payload, timing,
        { response: true, ...limits, transfers }).payload
      else measureWorkerPayload(payload, { ...limits, transfers })
    }
    catch (budgetError) {
      // Binary packing is an implementation detail of the existing bounded
      // RPC channel; callers retain its established payload-limit contract.
      if (budgetError?.code === 'ERR_HOST_API_BINARY_WIRE_LIMIT') budgetError = fail('ERR_RPC_PAYLOAD_TOO_LARGE', budgetError.message)
      // Encoding cannot erase the genuine final observation already minted
      // for this operation. Owners must see the payload failure, not infer a
      // protocol fault from a missing final ordered observation.
      payload = { status: 'error', error: { ...diagnostic(budgetError), ...(observation ? { observation } : {}) } }; transfers = []
    }
    pending.delete(entry.message.requestId)
    inFlightBytes -= entry.reservedBytes
    entry.reservedBytes = 0
    reply(entry, payload, transfers)
  }
  function scheduleTimers() {
    if (phase !== 'ready' || runtimeFault || workerFault || nativeRevoked || closeRequested || timerHandle !== null || timerPending) return
    timerHandle = timer.setTimeout(() => { timerHandle = null; timerPending = true; scheduleDrain() }, timerIntervalMs)
  }
  function scheduleDrain() {
    if (running || drainHandle !== null || phase === 'closed') return
    if (!closeEntry && !ordinary.length && !controls.length && !timerPending) { scheduleTimers(); return }
    const token = {}; drainHandle = token
    const run = () => {
      if (drainHandle !== token) return
      drainHandle = null
      void drainWorkerTurn(runtimeContext).catch(error => {
        // postMessage can fail even while sending the reserved fault event or
        // cancelling the close queue before drainOne enters its entry try.
        // post() has already queued exact-owner shutdown in that case. Observe
        // this detached task's rejection and keep that cleanup lane running.
        try { if (!channelFailed && !runtimeFault && !workerFault) markFault(error, 'owner') }
        catch { /* A failed fault notification has the same channel cleanup. */ }
        if (observationLive && host) { try { captureObservation({ emit: false }) } catch { /* Keep the last genuine sequence on exhaustion. */ } }
        try { flushObservationFault() } catch { /* post() owns exact channel cleanup. */ }
        scheduleDrain()
      })
    }
    // A nested setTimeout(0) is clamped by browsers, adding an artificial delay
    // to every event/frame/ACK hop. postTask keeps a real task boundary and the
    // same ordered queues without that timer floor. Unsupported/rejected task
    // submission retains the existing finite timer fallback, exactly once.
    const fallback = () => { if (drainHandle === token) timer.setTimeout(run, 0) }
    if (postTask) {
      try { void Promise.resolve(postTask(run, { priority: 'user-visible' })).catch(fallback) }
      catch { fallback() }
    } else fallback()
  }

  function receive(message) {
    let entry
    try {
      check(record(message) && Object.keys(message).length === ENVELOPE_KEYS.length
        && ENVELOPE_KEYS.every(key => Object.prototype.hasOwnProperty.call(message, key))
        && message.version === WORKER_PROTOCOL_VERSION && identifier(message.workerEpoch) && identifier(message.sessionId)
        && identifier(message.requestId, 192) && identifier(message.op), 'ERR_PROTOCOL_VERSION', 'invalid Worker envelope')
      if (identity) check(message.workerEpoch === identity.workerEpoch && message.sessionId === identity.sessionId, 'ERR_CANCELLED', 'Worker epoch or session is stale')
      if (message.kind === 'cancel') {
        check(record(message.payload) && ['timeout', 'aborted'].includes(message.payload.reason), 'ERR_INVALID_REQUEST', 'invalid cancellation reason')
        const target = pending.get(message.requestId)
        if (target && target.message.op === message.op && message.op !== 'close') {
          target.controller.abort(fail('ERR_CANCELLED', `Worker request cancelled: ${message.payload?.reason ?? 'aborted'}`))
          // Client timeouts release the sender's reservation. Release this
          // independent owner reservation only after queued work is removed;
          // an active asynchronous load retains its bytes until abort settles.
          if (target !== running) {
            const queue = target.control ? controls : ordinary
            const index = queue.indexOf(target)
            if (index !== -1) queue.splice(index, 1)
            finish(target, null, target.controller.signal.reason)
          }
        }
        return true
      }
      check(message.kind === 'request' && HOST_OPS.has(message.op) && record(message.payload), 'ERR_INVALID_REQUEST', 'invalid Worker request operation or payload')
      const control = message.op === 'close' || CONTROL_OPS.has(message.op)
        || (message.op === 'state' && (rendererPolicy !== null || observationContract !== null)) || (message.op === 'bridge' && pureBridge(message.payload))
      const limits = { maxBytes: control ? CONTROL_MESSAGE_LIMIT : MESSAGE_LIMIT }
      let reservedBytes
      if (inputTrace && isWorkerInputTimingRequest(message.op, message.payload)) {
        const sideband = splitWorkerInputTiming(message.payload)
        if (sideband.present) {
          const fitted = fitWorkerInputTiming(sideband.base, sideband.diagnostic, limits)
          message = { ...message, payload: fitted.payload }; reservedBytes = fitted.baseBytes
        }
      }
      reservedBytes ??= measureWorkerPayload(message.payload, limits)
      const byteLimit = message.op === 'close' ? IN_FLIGHT_LIMIT : control ? IN_FLIGHT_LIMIT - CONTROL_MESSAGE_LIMIT : IN_FLIGHT_LIMIT - CONTROL_RESERVE
      check(reservedBytes <= byteLimit - inFlightBytes, 'ERR_RPC_QUEUE_FULL', 'Worker in-flight byte budget is full')
      entry = { message, controller: new AbortController(), reservedBytes, control }
      check(!pending.has(message.requestId), 'ERR_INVALID_REQUEST', 'duplicate pending Worker request id')
      check(phase !== 'closed' && !closeRequested, 'ERR_CANCELLED', 'Worker is closing or closed')
      if (!identity) {
        check(message.op === 'load' || message.op === 'close', 'ERR_INVALID_REQUEST', 'Worker first request must load a verified pack')
        identity = { workerEpoch: message.workerEpoch, sessionId: message.sessionId }
      } else check(message.op !== 'load', 'ERR_INVALID_REQUEST', 'create a new Worker for every loaded session')
      if (message.op === 'close') {
        closeRequested = true; stopTimers(); closeEntry = entry
        if (running && !running.timer && running.message.op === 'load') running.controller.abort(fail('ERR_CANCELLED', 'Worker closed while loading'))
      } else {
        const count = [...pending.values()].filter(item => item.control === control && item.message.op !== 'close').length
        check(count < (control ? CONTROL_LIMIT : ORDINARY_LIMIT), 'ERR_INVALID_REQUEST', 'Worker request queue is full')
        ;(control ? controls : ordinary).push(entry)
      }
      pending.set(message.requestId, entry)
      inFlightBytes += reservedBytes
      reply(entry, { status: 'queued' })
      scheduleDrain()
      return true
    } catch (error) {
      if (entry && pending.get(entry.message.requestId) === entry) {
        pending.delete(entry.message.requestId)
        inFlightBytes -= entry.reservedBytes
        entry.reservedBytes = 0
        const queue = entry.control ? controls : ordinary
        const index = queue.indexOf(entry)
        if (index !== -1) queue.splice(index, 1)
        if (closeEntry === entry && !channelFailed) closeEntry = null
        entry.controller.abort(error)
      }
      if (message?.kind !== 'cancel' && identifier(message?.requestId, 192) && identifier(message?.sessionId) && identifier(message?.workerEpoch) && identifier(message?.op)) {
        try { reply(entry ?? { message }, { status: 'error', error: { ...diagnostic(error), ...(observationContract && latestObservation ? { observation: latestObservation } : {}) } }) }
        catch { /* A broken postMessage channel cannot accept a second error. */ }
      }
      return false
    }
  }
  return Object.freeze({ receive })
}
