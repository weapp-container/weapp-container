  export async function loadWorkerSession(context, entry) {
    const options = entry.message.payload
    context.check(context.record(options), 'ERR_INVALID_REQUEST', 'load payload must be an object')
    context.check((options.engine ?? 'quickjs') === 'quickjs', 'ERR_ENGINE', 'the Worker requires the real bounded QuickJS provider')
    const requestedRendererPolicy = context.parseRendererPolicy(options.rendererPolicy)
    const requestedExternalPresentation = context.parseExternalPresentationRequest(options.externalPresentation)
    const requestedObservation = context.parseObservationRequest(options.observation)
    const requestedRendererTransitions = context.parseRendererTransitions(options.rendererTransitions)
    const requestedSurfaceRecovery = context.surfaceRecoveryRequest(options.surfaceRecovery)
    const requestedBrowserQueries = context.browserQueriesRequest(options.browserQueries)
    const requestedStoragePersistence = context.parseStoragePersistence(options.storagePersistence)
    context.check(!requestedRendererTransitions || requestedRendererPolicy?.mode === 'manifest'
      && requestedObservation && requestedExternalPresentation && options.inputTiming === undefined,
    'ERR_PROTOCOL_VERSION', 'rendererTransitions requires manifest policy, observation and externalPresentation; causal input timing is not negotiated for mixed owners')
    context.check(options.inputTiming === undefined || context.inputTimingRequestValid(options.inputTiming), 'ERR_PROTOCOL_VERSION', 'unsupported input timing contract')
    context.check(options.inputTiming === undefined || requestedExternalPresentation && requestedObservation,
      'ERR_PROTOCOL_VERSION', 'input timing requires ordered external presentation')
    const scaleContract = options.renderScaleContract
    context.check(scaleContract === undefined || context.record(scaleContract) && Object.keys(scaleContract).length === 1 && scaleContract.version === '1.0',
      'ERR_PROTOCOL_VERSION', 'unsupported render scale contract')
    context.check(options.renderScale === undefined || scaleContract?.version === '1.0', 'ERR_PROTOCOL_VERSION',
      'initial density requires render scale contract 1.0')
    context.check(!scaleContract || requestedExternalPresentation, 'ERR_PROTOCOL_VERSION',
      'initial physical render scale requires the exact external presentation target contract')
    context.check(!requestedSurfaceRecovery || (requestedExternalPresentation && requestedObservation),
      'ERR_PROTOCOL_VERSION', 'surfaceRecovery requires externalPresentation and ordered observation negotiation')
    let selected = requestedRendererPolicy ? null : options.renderer ?? 'browser-view'
    if (requestedRendererPolicy) {
      context.check(options.renderer === undefined || options.renderer === 'auto', 'ERR_INVALID_REQUEST', 'explicit rendererPolicy selects its transport; renderer may only be auto')
    } else context.check(['browser-view', 'external-frame'].includes(selected), 'ERR_RENDER', 'Worker renderer must be browser-view or external-frame')
    const size = context.logicalViewport(options.viewport)
    // A complete observation belongs to this new native owner before any guest
    // module executes. Never turn the layout-only viewport/default density into
    // a display snapshot. Rust validates the retained typed display fields.
    let initialDisplayMetrics
    if (options.metrics !== undefined) {
      context.check(context.record(options.metrics) && options.metrics.windowWidth === size.width
        && options.metrics.windowHeight === size.height, 'ERR_RENDER',
      'initial window metrics and logical viewport disagree')
      const { windowWidth: _width, windowHeight: _height, ...display } = options.metrics
      initialDisplayMetrics = display
    }
    const initialRenderScale = options.renderScale === undefined ? null : context.validateRenderScale(size, options.renderScale)
    const policy = options.engineExecution ?? {}
    context.check(context.record(policy), 'ERR_INVALID_REQUEST', 'engineExecution must be an object')
    const bootstrap = context.finiteMilliseconds(policy.bootstrapTimeoutMs, 5000, 60000, 'bootstrap timeout')
    const turn = context.finiteMilliseconds(policy.turnTimeoutMs, 250, 5000, 'turn timeout')
    const viewPolicy = options.viewExecution === undefined ? {} : options.viewExecution
    context.check(context.record(viewPolicy) && Object.keys(viewPolicy).every(key => key === 'batchTimeoutMs'),
      'ERR_INVALID_REQUEST', 'viewExecution must be an object containing only batchTimeoutMs')
    const viewBatch = viewPolicy.batchTimeoutMs === undefined ? 50 : viewPolicy.batchTimeoutMs
    context.check(Number.isSafeInteger(viewBatch) && viewBatch > 0 && viewBatch <= 5000,
      'ERR_INVALID_REQUEST', 'View batch timeout must be a finite positive integer <= 5000')
    const loadTimeout = context.finiteMilliseconds(options.loadTimeoutMs, 30000, 120000, 'load timeout')
    if (options.indexSize !== undefined) context.check(Number.isSafeInteger(options.indexSize) && options.indexSize >= 0 && options.indexSize <= context.INDEX_LIMIT,
      'ERR_INVALID_MANIFEST', 'invalid pinned pack index size')
    const absoluteDeadline = context.monotonicNow() + loadTimeout
    const expired = () => context.fail('ERR_TIMEOUT', 'Worker pack initialization exceeded its absolute monotonic deadline')
    function remainingMilliseconds() {
      context.checkCancelled(entry)
      context.check(!context.closeRequested, 'ERR_CANCELLED', 'Worker closed during initialization')
      const remaining = absoluteDeadline - context.monotonicNow()
      if (remaining <= 0) { const error = expired(); entry.controller.abort(error); throw error }
      return remaining
    }
    function startupStage(operation) {
      remainingMilliseconds()
      const result = operation()
      remainingMilliseconds()
      return result
    }
    function startupDispatch(op, payload) {
      return startupStage(() => {
        const remainingNs = BigInt(Math.floor(remainingMilliseconds() * 1_000_000))
        context.check(remainingNs > 0n, 'ERR_TIMEOUT', 'Worker startup has no execution budget remaining')
        // Convert only the remaining monotonic allowance to an absolute Unix
        // deadline for this Rust turn. Every later phase recomputes a shorter
        // allowance; post-checks still catch wall-clock changes and JS work.
        return context.requireSuccess(context.dispatch(op, payload, context.workerUnixNanos(context.clock()) + remainingNs), op)
      })
    }
    const timeout = context.timer.setTimeout(() => entry.controller.abort(expired()), loadTimeout)
    context.phase = 'loading'
    try {
      const pack = await context.verifiedPack(options, context.dependencies, entry.controller.signal)
      context.storagePackSha256 = requestedStoragePersistence ? pack.provenance.indexSha256 : null
      remainingMilliseconds()
      await context.abortable(context.initializeWasm(), entry.controller.signal)
      remainingMilliseconds()
      const route = pack.manifest.routes.find(item => item.path === options.route) || (!options.route && pack.manifest.routes[0])
      context.check(route && typeof route.path === 'string', 'ERR_INVALID_MANIFEST', 'requested route is absent from the verified manifest')
      if (requestedRendererPolicy) {
        const declared = context.declaredProfileForRoute(pack.manifest, route.path)
        selected = context.transportForProfile(requestedRendererPolicy.mode === 'force' ? requestedRendererPolicy.profile : declared)
      }
      context.check(!requestedExternalPresentation || selected === 'external-frame' || requestedRendererTransitions, 'ERR_UNSUPPORTED_CAPABILITY', 'externalPresentation requires the external-frame transport')
      context.check(!requestedBrowserQueries || selected === 'browser-view' || requestedRendererTransitions, 'ERR_UNSUPPORTED_CAPABILITY', 'browserQueries requires the browser-view transport')
      context.check(options.renderScale === undefined || selected === 'external-frame', 'ERR_UNSUPPORTED_CAPABILITY',
        'physical render scale applies only to external-frame; DOM uses browser density')
      context.manifest = pack.manifest; context.renderer = selected; context.rendererPolicy = requestedRendererPolicy; context.viewport = size
      startupStage(() => { context.host = context.createHost() })
      context.check(context.host && typeof context.host.runtime_state_json === 'function', 'ERR_ENGINE', 'bounded Worker host contract is unavailable')
      let textFont = null
      if (options.textFont !== undefined) {
        const descriptor = options.textFont
        context.check(context.record(descriptor) && Object.keys(descriptor).length === 5 && descriptor.version === '1.0'
          && descriptor.profile === 'sfnt-unhinted-v1' && context.digestString(descriptor.sha256)
          && Number.isSafeInteger(descriptor.size) && descriptor.size > 0 && descriptor.size <= context.TEXT_FONT_LIMIT,
        'ERR_PROTOCOL_VERSION', 'bounded pinned textFont 1.0 is required')
        context.check(typeof context.host.configure_text_font === 'function', 'ERR_PROTOCOL_VERSION', 'runtime does not implement verified text font ingress')
        const base = new URL(context.baseUrl), url = context.staticUrl(descriptor.url, base, base.origin)
        const bytes = await context.readBounded(context.fetchResource, url, { signal: entry.controller.signal, limit: context.TEXT_FONT_LIMIT, expected: descriptor.size, budget: { bytes: 0 }, cacheable: true,
          verifyCachedBytes: async value => context.check(await context.abortable(context.sha256(value), entry.controller.signal) === descriptor.sha256, 'ERR_INVALID_MANIFEST', 'text font SHA-256 differs from renderer pin') })
        context.check(await context.abortable(context.sha256(bytes), entry.controller.signal) === descriptor.sha256, 'ERR_INVALID_MANIFEST', 'text font SHA-256 differs from renderer pin')
        textFont = startupStage(() => JSON.parse(context.host.configure_text_font(bytes, descriptor.sha256)))
        context.check(context.record(textFont) && Object.keys(textFont).length === 3 && textFont.sha256 === descriptor.sha256 && textFont.face_index === 0 && textFont.profile === descriptor.profile,
          'ERR_PROTOCOL_VERSION', 'native text font identity differs from the accepted renderer face')
      }
      if (requestedRendererTransitions) startupStage(() => {
        context.check(['renderer_transition_contract_json', 'enable_renderer_transitions_json', 'renderer_transition_state_json',
          'transition_renderer_json', 'retire_page_presenter'].every(name => typeof context.host[name] === 'function'),
        'ERR_PROTOCOL_VERSION', 'host is missing explicit renderer transition exports')
        const offered = JSON.parse(context.host.renderer_transition_contract_json())
        context.check(context.record(offered) && Object.keys(offered).length === Object.keys(context.HOST_RENDERER_TRANSITION_CONTRACT).length
          && Object.keys(context.HOST_RENDERER_TRANSITION_CONTRACT).every(key => offered[key] === context.HOST_RENDERER_TRANSITION_CONTRACT[key]),
        'ERR_PROTOCOL_VERSION', 'host did not offer renderer transition version 1.0 before app.init')
      })
      if (options.renderScale !== undefined) startupStage(() => {
        context.check(typeof context.host.set_render_scale === 'function', 'ERR_PROTOCOL_VERSION', 'host is missing retained physical render scale')
        context.pendingRenderScale = initialRenderScale
        context.managedRenderScale = initialRenderScale
      })
      if (requestedExternalPresentation) startupStage(() => {
        context.check(['external_presentation_contract_json', 'last_frame_input_json', 'render_target_json', 'acknowledge_presentation_outcome_json'].every(name => typeof context.host[name] === 'function'),
          'ERR_PROTOCOL_VERSION', 'host is missing the explicit external presentation contract')
        // This export is pure and callable before load/app.init. No probing
        // application JS or fallback to legacy ACK may establish negotiation.
        context.externalPresentation = context.externalContract(JSON.parse(context.host.external_presentation_contract_json()))
      })
      if (requestedObservation) startupStage(() => {
        context.check(['observation_contract_json', 'observation_state_json'].every(name => typeof context.host[name] === 'function'),
          'ERR_PROTOCOL_VERSION', 'host is missing the explicit ordered observation contract')
        context.hostObservationContract(JSON.parse(context.host.observation_contract_json()))
        context.observationContract = requestedRendererTransitions ? context.RENDERER_OBSERVATION_CONTRACT : requestedObservation
        context.observationOwner = Object.freeze({ ...context.identity, packSha256: pack.provenance.indexSha256,
          ...(requestedRendererTransitions ? {} : { transportBackend: selected }) })
      })
      if (requestedSurfaceRecovery) startupStage(() => {
        context.check(['surface_recovery_contract_json', 'recover_external_frame_json'].every(name => typeof context.host[name] === 'function'),
          'ERR_PROTOCOL_VERSION', 'host is missing the explicit retained surface recovery contract')
        context.surfaceRecovery = context.surfaceRecoveryContract(JSON.parse(context.host.surface_recovery_contract_json()))
      })
      startupStage(() => {
        const remaining = Math.floor(remainingMilliseconds())
        context.check(remaining >= 1, 'ERR_TIMEOUT', 'Worker startup has less than one millisecond remaining')
        if (options.developmentSandbox === true) {
          context.check(options.hostServices === undefined && typeof context.host.enable_development_sandbox === 'function',
            'ERR_PROTOCOL_VERSION', 'development sandbox must be explicit and cannot coexist with production host services')
          context.host.enable_development_sandbox()
        } else context.check(options.developmentSandbox === undefined || options.developmentSandbox === false,
          'ERR_INVALID_REQUEST', 'developmentSandbox must be a boolean')
        context.host.load_manifest_json_with_config(pack.manifestText, JSON.stringify({
          session_id: context.identity.sessionId, engine: 'quickjs', require_integrity: true, renderer_mode: selected,
          ...(context.rendererPolicy ? { renderer_policy: context.rendererPolicy } : {}),
          engine_execution: { bootstrap_timeout_ms: Math.min(bootstrap, remaining), turn_timeout_ms: Math.min(turn, remaining) },
          // This is a trusted host allowance, still shortened by the active
          // AppService turn and request deadlines inside the native runtime.
          view_execution: { batch_timeout_ms: viewBatch },
          host: { kind: 'web', windowWidth: size.width, windowHeight: size.height,
            ...(initialDisplayMetrics === undefined ? {} : { displayMetrics: initialDisplayMetrics }) },
        }))
      })
      if (requestedStoragePersistence) startupStage(() => {
        context.check(typeof context.host.storage_snapshot_json === 'function' && typeof context.host.restore_storage_snapshot_json === 'function',
          'ERR_PROTOCOL_VERSION', 'Worker host is missing storage snapshot persistence exports')
        if (requestedStoragePersistence.snapshot !== undefined) {
          context.host.restore_storage_snapshot_json(JSON.stringify(requestedStoragePersistence.snapshot))
          context.lastStorageSnapshot = JSON.stringify(requestedStoragePersistence.snapshot)
        }
      })
      if (options.hostServices !== undefined) startupStage(() => {
        context.check(context.record(options.hostServices) && context.record(options.hostServices.application)
          && options.hostServices.application.packRoot === pack.provenance.integrityRoot,
        'ERR_INVALID_MANIFEST', 'host services must bind the accepted installation pack')
        context.check(['host_services_protocol_json','configure_host_services_json','take_host_requests_json',
          'complete_host_api_call_json','dispatch_host_api_event_json','revoke_host_services_json']
          .every(name => typeof context.host[name] === 'function'), 'ERR_PROTOCOL_VERSION', 'host does not implement native services 1.0')
        context.nativeServices = JSON.parse(context.host.host_services_protocol_json())
        context.check(context.nativeServices.version === '1.0' && context.nativeServices.trustedContext === true && context.nativeServices.ownerThreadCompletion === true,
          'ERR_PROTOCOL_VERSION', 'unsupported native host services protocol')
        context.nativeServices = { ...context.nativeServices, binaryTransfer: '1.0' }
        if (options.hostServices.apis?.some(name => ['component:camera','component:video'].includes(name))) {
          context.check(context.nativeServices.componentFrames === '1.0' && ['host_component_snapshots_json','submit_host_component_frame','host_component_resource'].every(name => typeof context.host[name] === 'function'),
            'ERR_PROTOCOL_VERSION', 'camera/video need the bounded native frame contract 1.0')
        }
        context.host.configure_host_services_json(JSON.stringify(options.hostServices))
      })
      const capabilities = startupStage(() => JSON.parse(context.host.capabilities_json()))
      if (requestedRendererTransitions) startupStage(() => {
        const enabled = JSON.parse(context.host.enable_renderer_transitions_json(JSON.stringify({ version: '1.0' })))
        context.check(enabled?.version === '1.0' && enabled.state?.sessionId === context.identity.sessionId
          && enabled.state.transportBackend === selected && context.decimal(enabled.inputLifetimeRevision),
        'ERR_PROTOCOL_VERSION', 'host did not enable renderer transitions on the original created session')
        context.presenterBinding = context.copyWorkerPresenterBinding(enabled.presenterBinding, context.identity.sessionId)
        context.check(context.presenterBinding.generation === '1' && context.presenterBinding.transportBackend === selected,
          'ERR_PROTOCOL_VERSION', 'new renderer binding must begin at generation 1 for the selected transport')
        context.rendererTransitions = requestedRendererTransitions
      })
      context.check(capabilities.quickjs === true, 'ERR_ENGINE', 'Worker host has no real QuickJS provider')
      // Reject an old/forced host before executing any application code.
      if (context.rendererPolicy) startupStage(() => context.runtimeState())
      if (requestedObservation) startupStage(() => {
        // Pure validation before any application JS. Do not mint sequence or
        // generation for Created/partially initialized startup state.
        const native = JSON.parse(context.host.observation_state_json())
        context.check(native?.version === '1.0' && context.decimal(native.inputLifetimeRevision),
          'ERR_PROTOCOL_VERSION', 'host cannot supply a healthy input-lifetime token before app.init')
        context.runtimeState(native.state)
      })
      if (requestedBrowserQueries) {
        const enabled = startupDispatch('view.query.enable', { version: '1.0', scope: 'session' })
        context.check(enabled.response.version === '1.0' && enabled.response.scope === 'session'
          && enabled.response.enabled === true && enabled.response.key === null,
        'ERR_PROTOCOL_VERSION', 'native host did not enable the session browser query contract')
        context.browserQueries = requestedBrowserQueries
        startupStage(() => context.startupBatch(enabled.batch))
      }
      const init = startupDispatch('app.init', { modules: pack.modules, blobs: pack.blobs, launchOptions: options.launchOptions ?? {} })
      startupStage(() => context.startupBatch(init.batch))
      context.check(init.response.engineProviderAvailable === true, 'ERR_ENGINE', 'app.init did not execute in a real engine provider')
      const launch = startupDispatch('app.lifecycle', { event: 'launch', options: options.launchOptions ?? {} })
      context.launched = true; startupStage(() => context.startupBatch(launch.batch))
      const page = startupDispatch('page.push', { path: route.path, data: options.data ?? {}, query: options.query ?? {} })
      startupStage(() => context.startupBatch(page.batch))
      startupStage(context.publishStorageSnapshot)
      const state = startupStage(() => context.runtimeState())
      context.check(!context.runtimeFault && !context.workerFault, 'ERR_ENGINE', 'Worker failed during startup')
      if (context.rendererRestart) throw context.rendererRestartError()
      const result = { state, capabilities, manifest: context.manifest, renderer: context.renderer, viewport: context.viewport, pack: pack.provenance,
        ...(textFont ? { textFont } : {}),
        ...(context.nativeServices ? { hostServices: context.nativeServices } : {}),
        transportBackend: context.renderer, declaredProfile: state.declaredRendererProfile,
        effectiveProfile: state.rendererProfile, rendererPolicy: context.rendererPolicy, ...(context.externalPresentation ? { externalPresentation: context.externalPresentation } : {}),
        ...(context.surfaceRecovery ? { surfaceRecovery: context.surfaceRecovery } : {}), ...(context.browserQueries ? { browserQueries: context.browserQueries } : {}),
        ...(context.rendererTransitions ? { rendererTransitions: context.rendererTransitions, runtimeOwner: context.observationOwner, presenterBinding: context.presenterBinding } : {}),
        ...(scaleContract ? { renderScaleContract: context.WORKER_RENDER_SCALE_CONTRACT } : {}) }
      if (options.inputTiming !== undefined) {
        context.inputTrace = new context.AppliedInputTrace({ sessionId: context.identity.sessionId, clock: context.monotonicClock })
        result.inputTiming = context.INPUT_TIMING_CONTRACT
      }
      if (requestedObservation) startupStage(() => {
        result.observationContract = context.observationContract
        result.observation = context.captureObservation({ initial: true, emit: false })
      })
      // The final RPC response must fit before this host becomes runnable.
      // Otherwise finish() could reject a large valid manifest while leaving
      // the session ready and its business timers running after failed load.
      // startupStage also checks the total deadline after bounded traversal.
      startupStage(() => context.measureWorkerPayload({ status: 'ok', result }, { maxBytes: context.MESSAGE_LIMIT }))
      context.phase = 'ready'
      context.observationLive = !!requestedObservation
      return result
    } catch (error) {
      // Initial capture is tentative until the entire load response validates.
      // A rejected startup publishes no generation and never arms ordinary work.
      if (requestedObservation) {
        context.observationLive = false; context.latestObservation = null; context.observationSequence = '0'; context.surfaceGeneration = '0'
        context.observationSignature = null; context.hardSignature = null
      }
      if (context.host) { try { context.runtimeState() } catch { /* Construction may have failed before installing a session. */ } }
      if (!context.runtimeFault && !context.workerFault && !context.rendererRestart) { const diagnostics = []; context.disposeHost(diagnostics); context.phase = 'failed'; if (diagnostics.length) context.event('diagnostic', { diagnostics }) }
      throw error
    } finally { context.timer.clearTimeout(timeout) }
  }
