export async function initializeWorkerSession(context, options) {
    context.current()
    context.check(context.record(options) && (options.engine ?? 'quickjs') === 'quickjs', 'ERR_ENGINE', 'the Worker product currently requires real bounded QuickJS; V8 is unavailable')
    context.check((options.renderer ?? 'auto') === 'auto', 'ERR_UNSUPPORTED_CAPABILITY', 'select rendererPolicy; no software/main-thread/HTTP fallback is admitted')
    context.check(context.sha(options.indexSha256), 'ERR_INVALID_MANIFEST', 'a pinned pack-index SHA-256 is required')
    if (options.rendererTransitions !== undefined) {
      context.check(context.record(options.rendererTransitions) && Object.keys(options.rendererTransitions).length === 1
        && options.rendererTransitions.version === '1.0', 'ERR_PROTOCOL_VERSION', 'rendererTransitions requires explicit version 1.0')
      context.check(!context.inputTimingOptions, 'ERR_UNSUPPORTED_CAPABILITY', 'mixed presenter input timing is not negotiated')
      context.rendererTransitions = context.WORKER_RENDERER_TRANSITION_CONTRACT
    }
    if (options.storagePersistence !== undefined) {
      const persistence = context.copy(options.storagePersistence)
      context.check(context.record(persistence) && (Object.keys(persistence).length === 1 || Object.keys(persistence).length === 2)
        && persistence.version === '1.0' && (Object.keys(persistence).length === 1 || Object.hasOwn(persistence, 'snapshot')),
      'ERR_PROTOCOL_VERSION', 'storagePersistence requires version 1.0 and an optional snapshot')
      if (persistence.snapshot !== undefined) {
        context.check(context.record(persistence.snapshot) && Object.keys(persistence.snapshot).length === 2
          && context.record(persistence.snapshot.values) && Array.isArray(persistence.snapshot.undefinedKeys)
          && persistence.snapshot.undefinedKeys.length <= 16384
          && persistence.snapshot.undefinedKeys.every(key => typeof key === 'string' && key.length > 0 && key.length <= 1024),
        'ERR_STORAGE', 'invalid initial storage snapshot')
        context.check(context.measureWorkerPayload(persistence.snapshot, { maxBytes: 4 * 1024 * 1024 }) <= 4 * 1024 * 1024,
          'ERR_STORAGE', 'initial storage snapshot exceeds the browser persistence budget')
      }
      context.storagePersistence = persistence
    }
    context.presenterOptions = { timeoutMs: options.timeoutMs ?? 5000, rendererAssets: options.rendererAssets }
    const viewport = context.logicalViewport(options.viewport ?? { width: 375, height: 667 })
    const requestedScale = options.renderScale === undefined ? undefined : context.copy(options.renderScale)
    context.check(requestedScale === undefined || requestedScale === 'auto' || context.capturedAutoDensity(requestedScale)
      || [1, 1.5, 2, 3, 4].includes(requestedScale), 'ERR_RENDER', 'initial renderScale requires auto, a fixed preset or captured-auto profile 1.0')
    const policy = context.copy(options.rendererPolicy ?? { mode: 'manifest' })
    context.check(context.record(policy) && (policy.mode === 'manifest' && Object.keys(policy).length === 1
      || policy.mode === 'force' && Object.keys(policy).length === 2 && ['webview', 'skia', 'skyline-compat'].includes(policy.profile)),
    'ERR_PROTOCOL_VERSION', 'an explicit manifest or force renderer policy is required')
    context.check(!context.rendererTransitions || policy.mode === 'manifest', 'ERR_PROTOCOL_VERSION', 'renderer transitions require manifest renderer policy')
    context.metrics = options.metrics === undefined ? context.initialMetrics(viewport) : context.windowMetrics(options.metrics)
    context.check(context.metrics.windowWidth === viewport.width && context.metrics.windowHeight === viewport.height, 'ERR_RENDER', 'initial metrics and logical viewport disagree')
    context.mount = context.document.createElement('div'); context.mount.setAttribute('data-worker-web-session', '')
    context.root.append(context.mount)
    context.rpc = context.factories.rpc({ ...(options.rpcOptions ?? {}),
      workerUrl: options.workerUrl ?? new URL('./runtime-worker.mjs', import.meta.url), workerFactory: options.workerFactory,
      onEvent: message => context.receiveEvent(message), onFailure: error => context.fault(error) })
    context.check(context.rpc && typeof context.rpc.requestHost === 'function' && typeof context.rpc.close === 'function'
      && typeof context.rpc.workerEpoch === 'string' && typeof context.rpc.sessionId === 'string',
    'ERR_PROTOCOL_VERSION', 'RPC factory must transfer exactly one owned Worker client')
    context.observedRpc = Object.freeze({ workerEpoch: context.rpc.workerEpoch, sessionId: context.rpc.sessionId, actualFinalContract: context.rpc.actualFinalContract,
      requestHost: (op, payload, requestOptions) => context.requestHost(op, payload, requestOptions) })
    context.bridge = context.factories.bridge({ rpc: context.observedRpc, timeoutMs: options.timeoutMs ?? 5000,
      onDiagnostic: error => context.record(error) })
    context.check(context.bridge?.rpc === context.observedRpc && typeof context.bridge.receiveBatch === 'function'
      && typeof context.bridge.request === 'function' && typeof context.bridge.dispose === 'function',
    'ERR_PROTOCOL_VERSION', 'one bridge borrowing this exact observed RPC is required')
    context.current()
    const signal = context.loadAbort.signal
    context.admission = await context.admit({ indexUrl: options.indexUrl ?? './pack-index.json', indexSha256: options.indexSha256,
      ...(options.indexSize === undefined ? {} : { indexSize: options.indexSize }), route: options.route, rendererPolicy: policy, signal })
    context.current()
    const admission = context.copy(context.admission)
    context.check(admission.version === '1.0' && admission.provenance?.indexSha256 === options.indexSha256
      && context.sha(admission.provenance.manifestSha256) && context.sha(admission.provenance.integrityRoot)
      && typeof admission.route === 'string' && admission.route.length > 0 && context.samePolicy(admission.rendererPolicy, policy)
      && ['browser-view', 'external-frame'].includes(admission.transportBackend),
    'ERR_INVALID_MANIFEST', 'pure admission did not return verified route/policy/provenance')
    context.admission = admission
    context.check(options.renderScale === undefined || admission.transportBackend === 'external-frame',
      'ERR_UNSUPPORTED_CAPABILITY', 'physical render scale applies only to external-frame; DOM uses browser density')
    context.check(!context.inputTimingOptions || admission.transportBackend === 'external-frame',
      'ERR_UNSUPPORTED_CAPABILITY', 'causal input timing 1.0 supports Worker Skia only')
    // Display density is separate from simulated device metrics. Resolve auto
    // once for this preview; neither logical viewport nor pixelRatio changes.
    const density = requestedScale === 'auto' ? context.document.defaultView?.devicePixelRatio ?? 1 : requestedScale
    if (requestedScale === 'auto') context.check(Number.isFinite(density) && density > 0, 'ERR_RENDER', 'auto renderScale requires a positive display density')
    const renderScale = requestedScale === 'auto' ? density
      : context.capturedAutoDensity(requestedScale) ? requestedScale.effectiveScale : density
    context.owner = Object.freeze({ workerEpoch: context.rpc.workerEpoch, sessionId: context.rpc.sessionId,
      packSha256: options.indexSha256, transportBackend: admission.transportBackend })
    if (context.rendererTransitions) context.check(context.rpc.actualFinalContract === '1.0', 'ERR_PROTOCOL_VERSION', 'presenter transitions require genuine actual-final ownership')
    if (context.rendererTransitions) context.runtimeOwner = Object.freeze({ workerEpoch: context.rpc.workerEpoch, sessionId: context.rpc.sessionId, packSha256: options.indexSha256 })
    if (context.inputTimingOptions) context.inputLedger = new context.InputCausalLedger({ owner: context.owner, clock: context.inputTimingClock })
    // Factories must advertise sampling before native app.init, while the real
    // adapter is created only after verified load. Unmarked injected fakes keep
    // the older unsupported gate; merely accepting an option cannot opt in.
    if (admission.transportBackend === 'browser-view' || context.rendererTransitions) {
      const offered = context.factories.domAdapter.browserQueries
      if (offered !== undefined) {
        context.check(context.browserQueriesContract(offered), 'ERR_PROTOCOL_VERSION', 'DOM adapter factory advertises an unsupported browser query contract')
        context.browserQueries = context.BROWSER_QUERIES_CONTRACT
      }
    }
    if (context.rendererTransitions) context.check(context.browserQueries !== null, 'ERR_PROTOCOL_VERSION', 'mixed presenter owner requires explicit DOM query support before app.init')
    const load = { indexUrl: options.indexUrl ?? './pack-index.json', indexSha256: options.indexSha256,
      ...(options.indexSize === undefined ? {} : { indexSize: options.indexSize }), engine: 'quickjs', renderer: 'auto',
      rendererPolicy: policy, observation: { version: '1.0' }, viewport, route: admission.route,
      ...(renderScale === undefined ? {} : { renderScale, renderScaleContract: { version: '1.0' } }),
      ...(context.inputTimingOptions ? { inputTiming: context.inputTimingOptions } : {}),
      ...(context.browserQueries ? { browserQueries: context.browserQueries } : {}),
      ...(context.rendererTransitions ? { rendererTransitions: { version: '1.0' } } : {}),
      ...(context.storagePersistence ? { storagePersistence: context.storagePersistence } : {}),
      // Only an explicit host observation may seed native synchronous APIs.
      // initialMetrics() is a layout fallback and must stay local to this owner.
      ...(options.metrics === undefined ? {} : { metrics: context.metrics }),
      ...(admission.transportBackend === 'external-frame' || context.rendererTransitions ? { externalPresentation: { version: '1.0' }, surfaceRecovery: { version: '1.0' } } : {}) }
    let textFont = null
    if (admission.transportBackend === 'external-frame' || context.rendererTransitions) {
      const font = options.rendererAssets?.font?.binary
      if (font || context.assetsLoader === context.loadPinnedCanvasKit) {
        context.check(font && context.sha(font.sha256) && Number.isSafeInteger(font.size) && font.size > 0 && font.size <= 32 * 1024 * 1024,
          'ERR_RENDER', 'external text layout requires the exact bounded renderer font pin')
        const url = new URL(font.url, context.document.baseURI ?? globalThis.location.href)
        textFont = { version: '1.0', profile: 'sfnt-unhinted-v1', url: url.href, sha256: font.sha256, size: font.size }
        load.textFont = textFont
      }
    }
    for (const key of ['data', 'query', 'launchOptions', 'engineExecution', 'viewExecution', 'loadTimeoutMs', 'hostServices', 'developmentSandbox']) if (options[key] !== undefined) load[key] = options[key]
    const result = await context.observedRpc.requestHost('load', context.copy(load), { signal, timeoutMs: options.loadTimeoutMs ?? 30000 })
    context.current()
    if (textFont) context.check(context.record(result.textFont) && Object.keys(result.textFont).length === 3 && result.textFont.sha256 === textFont.sha256 && result.textFont.face_index === 0 && result.textFont.profile === textFont.profile,
      'ERR_PROTOCOL_VERSION', 'Worker did not bind layout to the admitted renderer font')
    if (renderScale !== undefined) context.check(context.same(result.renderScaleContract, context.WORKER_RENDER_SCALE_CONTRACT),
      'ERR_PROTOCOL_VERSION', 'Worker did not negotiate the exact render scale contract')
    if (context.inputTimingOptions) context.check(context.same(result.inputTiming, context.INPUT_TIMING_CONTRACT),
      'ERR_PROTOCOL_VERSION', 'Worker did not negotiate causal input timing 1.0')
    if (options.hostServices !== undefined) context.check(result.hostServices?.version === '1.0'
      && result.hostServices.trustedContext === true && result.hostServices.ownerThreadCompletion === true,
    'ERR_PROTOCOL_VERSION', 'Worker did not negotiate host native services 1.0')
    context.validateLoad(result)
    context.loadResult = context.copy(result)
    if (context.rendererTransitions) {
      const attached = context.copyWorkerPresenterAttachment(context.attachment(), context.loadResult)
      context.owner = attached.owner
    }
    await context.createPresenter(signal)
    context.phase = 'ready'
    if (context.latest) {
      if (context.rendererTransitions && context.latest.state.transitionRequired) {
        // AppService timers already run while renderer assets are admitted.
        // Their real navigation demand belongs to the same Worker; never feed
        // a pending family into the initially admitted fixed presenter.
        void context.queueRendererTransition().catch(() => {})
      } else {
        context.adapter.receiveObservation?.(context.latest)
        if (context.live()) context.scheduler.observe(context.latest)
      }
    }
    context.current()
    context.installListeners()
    if (options.metrics !== undefined) await context.setWindowMetrics(context.metrics)
    if (context.document.hidden) await this.setVisible(false)
    context.current(); context.emit()
    return Object.freeze({ owner: context.owner, loadResult: context.loadResult, runtimeReady: true,
      presentation: context.scheduler.status })
  }

export async function performRendererTransition(context, transition) {
    context.ready()
    const slot = transition.old
    context.beginPresenterRetirement(transition)
    if (!transition.nativeFinal) {
      await context.drainPresenterActual(slot)
      context.ready()
      const state = context.latest.state
      if (!state.transitionRequired) {
        throw context.stopped('the route returned to its old family during drain; native presenter retirement is still required')
      } else {
        transition.phase = 'native'; context.emit()
        const expected = context.copy({ sessionId: context.runtimeOwner.sessionId, pageId: state.currentPage.pageId,
          routePath: state.currentPage.path, rendererProfile: state.rendererProfile,
          inputLifetimeRevision: state.inputLifetimeRevision, presenterGeneration: slot.binding.generation,
          transportBackend: slot.binding.transportBackend, surfaceGeneration: state.surfaceGeneration })
        const result = await context.actualTransition({ version: '1.0', expected })
        context.check(result?.version === '1.0' && result.ok === true && result.inputEnabled === false
          && context.same(result.previousPresenterBinding, slot.binding) && context.same(result.runtimeOwner, context.runtimeOwner)
          && context.same(result.presenterBinding, result.observation?.state.presenterBinding) && result.observation?.state.transitionRequired === false,
        'ERR_CANCELLED', 'native presenter transition did not commit the captured route/binding')
        transition.nativeFinal = context.copy(result)
        transition.resolveRetirement(context.copy({ version: '1.0', retired: true, previousPresenterBinding: result.previousPresenterBinding,
          presenterBinding: result.presenterBinding, source: 'native-renderer-transition-final' }))
      }
    }
    transition.phase = 'releasing'; context.emit()
    if (!slot.drained) {
      await slot.scheduler.close()
      await slot.adapter.finalizeRemoteWork?.()
      await context.input?.dispose(); context.input = null
      await slot.assetLease?.dispose?.()
      slot.drained = true
    }
    context.ready()
    context.adapter = null; context.scheduler = null; context.assetLease = null
    context.surfaceRecovery = null; context.inputAuthority = null; context.inputProof = null
    for (let races = 0; context.latest.state.transitionRequired; races++) {
      if (races >= 3) throw context.stopped('navigation changed family during three native transitions; retry explicitly')
      const state = context.latest.state, binding = state.presenterBinding
      transition.phase = 'native'; context.emit()
      const result = await context.actualTransition({ version: '1.0', expected: context.copy({ sessionId: context.runtimeOwner.sessionId,
        pageId: state.currentPage.pageId, routePath: state.currentPage.path, rendererProfile: state.rendererProfile,
        inputLifetimeRevision: state.inputLifetimeRevision, presenterGeneration: binding.generation,
        transportBackend: binding.transportBackend, surfaceGeneration: state.surfaceGeneration }) })
      context.check(result?.ok === true && context.same(result.previousPresenterBinding, binding)
        && context.same(result.runtimeOwner, context.runtimeOwner) && context.same(result.presenterBinding, result.observation?.state.presenterBinding),
      'ERR_CANCELLED', 'navigation changed during the serial native transition')
      transition.nativeFinal = context.copy(result)
    }
    const attached = context.copyWorkerPresenterAttachment(context.attachment(), context.loadResult)
    context.owner = attached.owner
    transition.phase = 'attaching' ; context.emit()
    try {
      await context.createPresenter(context.loadAbort.signal)
      context.ready()
      if (context.latest.state.transitionRequired) {
        // Navigation during asset admission is a new native demand, never a
        // reason to replay startup or present the wrong family. Drain this
        // newly attached generation through the next real transaction.
        context.transition = null
        void context.queueRendererTransition().catch(error => context.record(error))
        return Object.freeze({ version: '1.0', transitioned: false, pending: true })
      }
      transition.phase = 'awaiting-presentation'
      if (context.metricsFence?.phase === 'pending' || context.visibilityPending || !context.visible) context.scheduler.suspend('owner-control-pending')
      context.adapter.receiveObservation?.(context.latest)
      context.scheduler.observe(context.latest)
      context.emit()
      return Object.freeze({ version: '1.0', transitioned: true, runtimeOwner: context.runtimeOwner,
        presenterBinding: context.latest.state.presenterBinding, inputEnabled: false })
    } catch (error) {
      // The original Worker and its timers remain alive. A partial local
      // allocation belongs to this transaction and must drain before retry.
      const partial = context.presenter
      if (partial && partial !== slot) {
        const cleanupFailures = []
        try { await partial.scheduler?.close() } catch (cleanup) { cleanupFailures.push(cleanup) }
        if (!partial.scheduler) {
          try { await partial.adapter?.cancelOwnedWork?.('attachment-failed') } catch (cleanup) { cleanupFailures.push(cleanup) }
          try { await partial.adapter?.dispose?.() } catch (cleanup) { cleanupFailures.push(cleanup) }
        }
        try { await context.drainPresenterActual(partial) } catch (cleanup) { cleanupFailures.push(cleanup) }
        try { await partial.adapter?.finalizeRemoteWork?.() } catch (cleanup) { cleanupFailures.push(cleanup) }
        partial.active = false
        try { context.disposeUntransferredCanvas(partial) } catch (cleanup) { cleanupFailures.push(cleanup) }
        // A transferred adapter may retain CanvasKit/fontData in its factory
        // closure even after a failing destructor. Do not return that byte
        // budget or permit replacement allocations until last use is proven.
        if (!cleanupFailures.length) {
          try { await partial.assetLease?.dispose?.() } catch (cleanup) { cleanupFailures.push(cleanup) }
        }
        if (cleanupFailures.length) {
          transition.cleanupUncertain = true
          partial.cleanupFailure = context.combined(cleanupFailures, 'partial presenter last use is uncertain; renderer lease remains charged')
          context.cleanupErrors.push(partial.cleanupFailure)
          context.retiredPresenters.push(partial)
          error = context.combined([error, partial.cleanupFailure], 'presenter attachment failed and owned cleanup is uncertain')
        } else {
          // Clean failures can retry without retaining disposed adapters or
          // their closed-over font buffers in an ever-growing history list.
          partial.drained = true; partial.adapter = null; partial.scheduler = null; partial.assetLease = null; partial.canvas = null
        }
      }
      context.adapter = null; context.scheduler = null; context.assetLease = null
      throw error
    }
  }

export function closeWorkerSession(context) {
    if (context.closePromise) return context.closePromise
    let resolve, reject
    context.closePromise = new Promise((done, failed) => { resolve = done; reject = failed })
    void context.closePromise.catch(() => {})
    context.phase = 'closing'; context.inputAuthority = null; context.visible = false
    context.timing(ledger => ledger?.retire())
    context.startupQueries.length = 0; context.startupQueryCount = 0; context.startupQueryBytes = 0
    const failures = []
    try { context.loadAbort?.abort(context.stopped('Worker owner is closing')) } catch (error) { failures.push(error) }
    try { context.input?.reset() } catch (error) { failures.push(error) }
    try { context.adapter?.freezeInput('owner-closing') } catch (error) { failures.push(error) }
    for (const controller of context.publicWaits) try { controller.abort(context.stopped('Worker owner is closing')) } catch (error) { failures.push(error) }
    for (const remove of context.listeners.splice(0)) try { remove() } catch (error) { failures.push(error) }
    void Promise.resolve().then(async () => {
      // Wait underlying load work/late transferred resources, avoiding the
      // public loadPromise -> close -> loadPromise cleanup deadlock.
      if (context.loadTask) await context.loadTask.catch(() => {})
      // A concurrent identity close must retain the native outcome. Normal
      // retirement adds no failure; a genuinely failed control still does.
      if (context.identityRevocation) try { await context.identityRevocation.promise } catch (error) { failures.push(error) }
      let workerFinal = null, workerClosedEarly = false
      if (context.transition && context.transition.phase !== 'awaiting-presentation') {
        const transition = context.transition
        const closingSlot = context.presenter
        let resolveCurrentRetirement, rejectCurrentRetirement
        if (closingSlot?.active && closingSlot.adapter) {
          const retirement = new Promise((yes, no) => { resolveCurrentRetirement = yes; rejectCurrentRetirement = no })
          void retirement.catch(() => {})
          try {
            const drain = closingSlot.adapter.beginPresenterRetirement(retirement)
            void Promise.resolve(drain).catch(() => {})
            closingSlot.active = false
          } catch (error) { failures.push(error); rejectCurrentRetirement(error) }
        }
        // Transition cleanup may await its native retirement. Closing the sole
        // runtime supplies a broader genuine barrier; do this before waiting
        // local scheduler cleanup, never resolve retirement from cancellation.
        try {
          if (context.rpc !== null) workerFinal = await context.rpc.close()
          workerClosedEarly = true
          if (workerFinal?.closed !== true) throw context.invalid('Worker close omitted its actual shutdown final')
          transition.resolveRetirement?.(context.copy({ version: '1.0', retired: true,
            previousPresenterBinding: transition.old.binding, source: 'native-worker-close-final' }))
          resolveCurrentRetirement?.(context.copy({ version: '1.0', retired: true,
            previousPresenterBinding: closingSlot.binding, source: 'native-worker-close-final' }))
        } catch (error) { failures.push(error); transition.rejectRetirement?.(error); rejectCurrentRetirement?.(error) }
        if (transition.task) await transition.task.catch(() => {})
      }

      if (context.cancelTask) try { await context.cancelTask } catch (error) { failures.push(error) }
      if (context.scheduler) {
        try { await context.scheduler.close() } catch (error) { failures.push(error) }
      } else if (context.adapter) {
        try { await context.adapter.cancelOwnedWork?.('owner-closing') } catch (error) { failures.push(error) }
        try { await context.adapter.dispose?.() } catch (error) { failures.push(error) }
      }
      try { context.disposeUntransferredCanvas(context.presenter) } catch (error) { failures.push(error) }
      // Scheduler close includes exact adapter last-use/remote retire. Release
      // listeners and admitted renderer leases only after that actual barrier.
      try { await context.input?.dispose() } catch (error) { failures.push(error) }
      context.input = null
      try { await context.assetLease?.dispose?.() } catch (error) { failures.push(error) }
      try { await context.bridge?.dispose() } catch (error) { failures.push(error) }
      try { if (!workerClosedEarly && context.rpc !== null) workerFinal = await context.rpc.close() } catch (error) { failures.push(error) }
      // A posted RPC can outlive public cancellation and diagnostic TTL. Only
      // this exact Worker's final/termination barrier ends its pinned lifetime;
      // termination without its genuine final remains a cleanup failure.
      for (const adapter of new Set([context.adapter, ...context.retiredPresenters.map(slot => slot.adapter)])) {
        try { await adapter?.finalizeRemoteWork?.() } catch (error) { failures.push(error) }
      }
      // Queued owner controls cannot start application work after the ready
      // fence. Settle their cancellation/finally paths before final diagnostics.
      await context.controlTail
      try { context.mount?.remove() } catch (error) { failures.push(error) }
      context.phase = 'closed'; context.emit()
      if (context.fatal) failures.unshift(context.fatal)
      failures.push(...context.cleanupErrors)
      if (failures.length) throw context.combined(failures, 'Worker owner and cleanup failed')
      // A constructed wrapper may own an actual RPC before pure admission has
      // established a pack/backend owner tuple. Preserve both facts; owner:null
      // is not evidence that this wrapper/Worker was never constructed.
      const rpcIdentity = context.observedRpc === null ? null : Object.freeze({
        workerEpoch: context.observedRpc.workerEpoch, sessionId: context.observedRpc.sessionId })
      return Object.freeze({ version: '1.0', owner: context.owner, rpcIdentity,
        closed: true, workerClosed: workerFinal?.closed === true || context.rpc === null,
        workerFinal, ownedMountRemoved: context.mount?.isConnected !== true })
    }).then(resolve, reject)
    return context.closePromise
  }


export function retryRendererTransition(context) {
    try {
      context.ready()
      context.check(context.rendererTransitions && context.transition?.phase === 'blocked', 'ERR_INVALID_REQUEST', 'no blocked presenter transition to retry')
      context.check(!context.transition.cleanupUncertain, 'ERR_RENDER', 'presenter cleanup is uncertain; its resources remain charged and retry cannot allocate a successor')
      context.transition.error = null
      return context.queueRendererTransition()
    } catch (error) { return Promise.reject(error) }
  }

export async function createPresenter(context, signal) {
    const attachment = context.attachment()
    const slot = { owner: context.owner, binding: attachment?.presenterBinding ?? null, active: true,
      adapter: null, scheduler: null, assetLease: null, canvas: null, canvasTransferred: false, actual: new Set(), drained: false }
    context.presenter = slot
    const scopedRpc = context.rendererTransitions ? context.presenterRpc(slot) : context.observedRpc
    const scopedBridge = context.rendererTransitions ? context.presenterBridge(slot, scopedRpc) : context.bridge
    if (context.owner.transportBackend === 'browser-view') {
      // Borrow the owner's one correlation table. No adapter onBatch/receiveEvent
      // ingress: this owner processes outer observation, then one genuine batch.
      context.adapter = await context.factories.domAdapter({ rpc: scopedRpc, bridge: scopedBridge,
        loadResult: context.loadResult, ...(attachment ? { attachment } : {}), container: context.mount, timeoutMs: context.presenterOptions.timeoutMs,
        onDiagnostic: error => context.record(error) })
    } else {
      const lease = await context.assetsLoader({ owner: context.owner, loadResult: context.loadResult, ...(attachment ? { attachment } : {}),
        rendererAssets: context.presenterOptions.rendererAssets, signal })
      // Own a late lease before checking retirement. close waits loadTask and
      // disposes it after any adapter's actual final use, including partial init.
      context.assetLease = lease; slot.assetLease = lease
      context.current()
      context.check(lease?.version === '1.0' && context.sameOwner(lease.owner, context.owner) && lease.CanvasKit
        && lease.fontData instanceof ArrayBuffer && typeof lease.dispose === 'function',
        'ERR_RENDER', 'asset admission must transfer a verified CanvasKit/font lease')
      const canvas = context.document.createElement('canvas'); slot.canvas = canvas
      canvas.setAttribute('tabindex', '0'); context.mount.append(canvas)
      context.adapter = await context.factories.canvasAdapter({ owner: context.owner, rpc: scopedRpc, frameResponseOwner: context.rpc,
        externalPresentation: context.loadResult.externalPresentation, canvas, canvasOwned: true, CanvasKit: lease.CanvasKit,
        fontData: lease.fontData, presenterOptions: { ...lease.presenterOptions, ...(context.loadResult.textFont ? { fontIdentity: context.loadResult.textFont } : {}) },
        onBatch: batch => context.deliverBatch(batch), onSurface: value => { if (context.presenter === slot && slot.active) context.installInput(value) },
        onSurfaceLost: value => { if (context.presenter === slot && slot.active) context.lostSurface(value) }, onInput: value => { if (context.presenter === slot && slot.active) context.acceptInput(value) },
        ...(context.inputLedger ? { onTiming: value => context.timing(ledger => ledger.frame(value.stage, value)) } : {}),
        onError: error => { if (context.presenter === slot && slot.active) context.surfaceRecovery ? context.blockSurfaceRecovery(error) : context.rendererTransitions ? context.record(error) : context.fault(error) } })
    }
    slot.adapter = context.adapter
    context.check(context.adapter && ['prepareTemplate', 'preparePaint', 'present', 'release', 'freezeInput', 'cancelOwnedWork', 'dispose']
      .every(name => typeof context.adapter[name] === 'function'), 'ERR_PROTOCOL_VERSION', 'adapter factory must transfer a complete phased adapter')
    if (slot.canvas) slot.canvasTransferred = true
    context.current()
    if (context.rendererTransitions) context.check(typeof context.adapter.beginPresenterRetirement === 'function', 'ERR_PROTOCOL_VERSION', 'mixed presenter adapter must negotiate native-retirement ownership')
    if (context.owner.transportBackend === 'browser-view') context.check(['setOwnerInputFence', 'acceptsOwnerInput']
      .every(name => typeof context.adapter[name] === 'function'), 'ERR_PROTOCOL_VERSION', 'DOM adapter must support the owner revision input fence')
    if (context.owner.transportBackend === 'browser-view' && context.metricsRevision > 0n) context.setDomFence(String(context.metricsRevision), context.metricsFence?.phase === 'pending')
    if (context.browserQueries && context.owner.transportBackend === 'browser-view') {
      context.check(typeof context.adapter.receiveQueryBatch === 'function', 'ERR_PROTOCOL_VERSION', 'negotiated DOM adapter cannot receive browser query batches')
      const retained = context.startupQueries.splice(0)
      context.startupQueryCount = 0; context.startupQueryBytes = 0
      for (const batch of retained) context.queryBatch(batch)
    }
    if (context.owner.transportBackend === 'external-frame') context.check(context.record(context.loadResult.surfaceRecovery) && Object.keys(context.loadResult.surfaceRecovery).length === 2
      && context.loadResult.surfaceRecovery.version === '1.0' && context.loadResult.surfaceRecovery.retainedExternalFrame === '1.0'
      && ['suspendOwnedSurface', 'resumeOwnedSurface']
      .every(name => typeof context.adapter[name] === 'function'), 'ERR_PROTOCOL_VERSION', 'CanvasKit requires the native surface-recovery contract and nonterminal adapter drain')
    context.scheduler = context.factories.scheduler({ owner: context.owner, adapter: context.adapterFacade(slot),
      preparationScheduling: context.owner.transportBackend === 'external-frame' ? 'microtask' : 'frame',
      requestFrame: context.raf, cancelFrame: context.caf, onError: error => {
        if (context.surfaceRecovery && context.fatalSurfaceFailure(error)) context.fault(error)
        else context.record(error)
      },
      onState: status => {
        if (context.presenter !== slot || !slot.active) return
        if (status.phase === 'faulted' && context.surfaceRecovery) context.blockSurfaceRecovery(new context.WorkerWebSessionError('ERR_RENDER', 'local presentation cleanup is uncertain'))
        else if (status.phase === 'blocked' && context.surfaceRecovery?.resumed) context.blockSurfaceRecovery(new context.WorkerWebSessionError('ERR_RENDER', 'local surface presentation failed; retry explicitly'))
        else if (['faulted', 'restart-required'].includes(status.phase)) context.fault(context.invalid(`presentation scheduler is ${status.phase}`))
        // The adapter's native ACK precedes scheduler acceptance. Promote its
        // retained authority only after the scheduler installs that exact proof.
        try { context.syncInput() } catch (error) { context.fault(error) }
        context.emit()
      } })
    slot.scheduler = context.scheduler
    context.current()
    context.check(['suspend', 'resume'].every(name => typeof context.scheduler[name] === 'function'), 'ERR_PROTOCOL_VERSION', 'scheduler must support local presentation suspension')
    if (context.owner.transportBackend === 'external-frame') context.check(['suspendOwnedSurface', 'resumeOwnedSurface']
      .every(name => typeof context.scheduler[name] === 'function'), 'ERR_PROTOCOL_VERSION', 'CanvasKit scheduler must support exact nonterminal recovery tickets')
  }


export function validateWorkerLoad(context, result) {
    const contract = result?.observationContract, admission = context.admission, pack = result?.pack
    context.check(context.record(result) && result.capabilities?.quickjs === true && result.transportBackend === admission.transportBackend
      && result.renderer === admission.transportBackend && context.samePolicy(result.rendererPolicy, admission.rendererPolicy)
      && result.declaredProfile === admission.declaredProfile && result.effectiveProfile === admission.effectiveProfile
      && pack?.indexSha256 === admission.provenance.indexSha256 && pack.manifestSha256 === admission.provenance.manifestSha256
      && pack.integrityRoot === admission.provenance.integrityRoot && result.manifest?.integrity?.root === pack.integrityRoot
      && context.record(contract) && Object.keys(contract).length === (context.rendererTransitions ? 6 : 4)
      && contract.version === (context.rendererTransitions ? '2.0' : '1.0')
      && (!context.rendererTransitions || contract.runtimeOwner === '1.0' && contract.presenterBinding === '1.0')
      && contract.sequence === 'u64' && contract.surfaceGeneration === '1.0' && contract.inputLifetime === '1.0',
    'ERR_PROTOCOL_VERSION', 'actual Worker load disagrees with verified pins, policy, engine or observation negotiation')
    context.check(context.browserQueries ? context.browserQueriesContract(result.browserQueries) : result.browserQueries === undefined,
      'ERR_PROTOCOL_VERSION', 'actual Worker did not honor explicit browser query negotiation')
    if (context.rendererTransitions) context.check(context.same(result.rendererTransitions, context.rendererTransitions)
      && context.same(result.runtimeOwner, context.runtimeOwner), 'ERR_PROTOCOL_VERSION', 'Worker did not honor exact renderer transition negotiation')
    const observed = context.copyObservation(result.observation)
    context.check(observed.state.currentPage?.path === admission.route && observed.state.rendererProfile === admission.effectiveProfile
      && observed.state.declaredRendererProfile === admission.declaredProfile && !observed.state.requiresRestart,
    'ERR_PROTOCOL_VERSION', 'loaded native page/profile does not match pure admission')
    if (admission.transportBackend === 'external-frame' || context.rendererTransitions) {
      context.check(context.record(result.externalPresentation) && Object.keys(result.externalPresentation).length === 4
        && ['version', 'consumedInput', 'ackOutcome', 'physicalTarget'].every(key => result.externalPresentation[key] === '1.0'),
      'ERR_PROTOCOL_VERSION', 'actual Worker did not negotiate external input/ACK/target 1.0')
    } else context.check(result.externalPresentation === undefined, 'ERR_PROTOCOL_VERSION', 'DOM load cannot negotiate an external-frame presenter')
  }

export function observeWorkerState(context, raw) {
    if (!context.owner || context.phase === 'closed') return false
    const next = context.copyObservation(raw)
    if (context.latest && BigInt(next.sequence) <= BigInt(context.latest.sequence)) return false
    if (context.latest && BigInt(next.state.surfaceGeneration) < BigInt(context.latest.state.surfaceGeneration)) throw context.invalid('Worker logical input generation regressed')
    context.latest = next
    if (!context.live()) return true
    if (context.rendererTransitions && (next.state.transitionRequired || context.transition && context.transition.phase !== 'awaiting-presentation')) {
      if (next.state.requiresRestart) context.fault(new context.WorkerWebSessionError('ERR_ENGINE', 'native runtime requires restart', { observation: next }))
      else if (context.phase === 'ready' && (!context.transition || context.transition.phase === 'awaiting-presentation')) {
        context.transition = null
        void context.queueRendererTransition().catch(() => {})
      } else context.freezePresenter('renderer-transition-pending')
      context.emit(); return true
    }
    context.adapter?.receiveObservation?.(next)
    if (context.latest !== next) return true
    if (next.state.requiresRestart) {
      context.fault(new context.WorkerWebSessionError('ERR_UNSUPPORTED_CAPABILITY', 'committed route requires a replacement renderer owner',
        { requiresRestart: true, observation: next }))
    } else if (context.live()) context.scheduler?.observe(next)
    context.emit(); return true
  }
