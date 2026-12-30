import { copyAnimationRequest, copyAnimationStyles, computedAnimationBaseline, stageAnimationStyles, sameAnimationKey } from './dom-animation-sample.mjs'
import { DomViewError, fail, unsupported, cancelled, record, nonempty, integer, decimal, freeze, textControls, supportedEvents, touchEvents, buttonInteractions, buttonOnPath, maxEventBatch, attr, truth, scalar, clone, exact, validateDomViewDocument, validateDomPresentationKey, prepareDomDocument, warnUnsupportedCss, sameKey, geometryNodes, legacyGeometry, validateDomInputFacts, planDomEvent, declaresCheckboxToggle, DomPointerContacts, candidateReleaseContract, inputGuardContract, releaseOwners, cleanupMessage, cleanupFailure, ownDrain, asyncResourceDrain, disposeOwned, acquisition, settleEntry, releaseDeadline, boundedRelease, aborted } from './dom-presenter-support.mjs'
import { createBrowserCandidate } from './dom-browser-candidate.mjs'

export class DomViewPresenter {
  constructor(container, { resolveResource, onEventBatch, onGeometry, onError, timeoutMs = 5000 } = {}) {
    if (!container?.ownerDocument || typeof container.append !== 'function') fail('DOM presenter needs an owned container element');
    if (!Number.isFinite(timeoutMs) || timeoutMs <= 0 || timeoutMs > 60000) fail('invalid presentation deadline');
    this.container = container; this.resolveResource = resolveResource; this.onEventBatch = onEventBatch; this.onGeometry = onGeometry; this.onError = onError;
    this.samples = new WeakMap(); this.sample = null;
    this.timeoutMs = timeoutMs; this.current = null; this.currentEntry = null; this.pending = null; this.transaction = null;
    this.serial = 0; this.epoch = 0n; this.disposed = false; this.handles = new WeakMap(); this.eventQueue = []; this.flushQueued = false; this.errors = [];
    releaseOwners.set(this, { handles: new WeakMap(), entries: new Set(), failures: [], shutdown: null });
  }
  report(error) {
    this.errors.push(error.toJSON?.() ?? { code: 'ERR_RENDER', message: String(error) });
    try { this.onError?.(error); } catch (callbackError) { this.errors.push({ code: 'ERR_RENDER', message: `diagnostic callback failed: ${callbackError}` }); }
  }
  nextEpoch() { if (this.epoch >= 18446744073709551615n) fail('geometry epoch exhausted'); return String(++this.epoch); }
  connected(entry) { return entry.candidate?.isConnected?.() !== false; }
  available(entry) { return !this.disposed && !entry.controller.signal.aborted && (entry.state === 'confirmed' || entry.serial === this.serial) && entry.isCurrent() && this.connected(entry); }
  inputAllowed(entry) {
    if (!entry?.inputGuard) return true;
    try {
      const allowed = entry.inputGuard();
      if (typeof allowed !== 'boolean') throw new DomViewError('ERR_PROTOCOL_VERSION', 'DOM input guard must return a synchronous boolean');
      return allowed;
    } catch (failure) { this.report(failure); return false; }
  }
  interactive(entry) { return entry && entry.inputEnabled && this.inputAllowed(entry) && entry === this.currentEntry && entry.state === 'confirmed' && !this.pending && !this.transaction && !this.sample && this.available(entry); }
  controlDone(entry) { clearTimeout(entry.timeout); entry.signal?.removeEventListener('abort', entry.externalAbort); }
  cleanup(entry) {
    if (entry.populating && !entry.populationSettled) {
      // Stop the owned browser continuation, including its RAF handle. Unknown
      // candidates that ignore cancellation keep the real drain pending; their
      // resources cannot be revoked while populate still has last use.
      try { entry.candidate?.cancel?.(); this.surface(entry, false, false); }
      catch (failure) { cleanupFailure(entry, failure); }
      if (!entry.populationCleanup) entry.populationCleanup = ownDrain(entry,
        entry.populating.then(() => this.cleanup(entry), () => this.cleanup(entry)));
      this.watchCleanup(entry); return [];
    }
    const errors = [...disposeOwned(entry, entry.candidate ?? entry.plan)];
    const candidateDisposal = entry.candidate && entry.disposedResources.get(entry.candidate);
    const releasePlan = () => {
      entry.releaseLeases();
      // The plan's synchronous delegate may previously have been fenced. Its
      // actual once-only release begins only after all candidate last use ends.
      return entry.plan && entry.candidate ? disposeOwned(entry, entry.plan) : [];
    };
    if (candidateDisposal?.asynchronous) {
      if (!entry.planCleanup) entry.planCleanup = ownDrain(entry, candidateDisposal.done.then(releasePlan));
    } else errors.push(...releasePlan());
    this.watchCleanup(entry); return errors;
  }
  watchCleanup(entry) {
    if (entry.cleanupWatch) return entry.cleanupWatch;
    const owner = releaseOwners.get(this);
    entry.cleanupWatch = settleEntry(entry).then(() => { owner.entries.delete(entry); }, failure => {
      owner.entries.delete(entry); owner.failures.push(failure); throw failure;
    });
    entry.cleanupWatch.catch(() => {}); return entry.cleanupWatch;
  }
  candidateReleaseContract() { return candidateReleaseContract; }
  inputGuardContract() { return inputGuardContract; }
  exactReleaseEntry(handle) {
    const entry = releaseOwners.get(this)?.handles.get(handle);
    if (!entry || entry.handle !== handle) throw new DomViewError('ERR_PROTOCOL_VERSION', 'DOM release requires the exact owned candidate handle');
    return entry;
  }
  // This is the actual unbounded operation/resource drain, even after a bounded
  // release times out. A timeout can never be upgraded to cleanup success.
  drainCandidate(handle) {
    let entry; try { entry = this.exactReleaseEntry(handle); } catch (failure) { return Promise.reject(failure); }
    return settleEntry(entry);
  }
  releaseCandidate(handle, { resumePrevious = false, timeoutMs = this.timeoutMs } = {}) {
    if (this.samples.has(handle)) return this.releaseSample(handle);
    let entry; try {
      entry = this.exactReleaseEntry(handle); releaseDeadline(timeoutMs);
      if (typeof resumePrevious !== 'boolean') throw new DomViewError('ERR_PROTOCOL_VERSION', 'resumePrevious must be boolean');
    } catch (failure) { return Promise.reject(failure); }
    if (entry.releasePromise) return entry.releasePromise;
    let resolve, reject;
    entry.releasePromise = new Promise((yes, no) => { resolve = yes; reject = no; });
    entry.releasePromise.catch(() => {});
    const retained = entry.state === 'confirmed';
    if (!retained) try { this.abort(handle, { resumePrevious }); } catch (failure) { cleanupFailure(entry, failure); }
    boundedRelease(settleEntry(entry), timeoutMs, { handle, key: entry.key }).then(() =>
      Object.freeze({ version: '1.0', handle, key: entry.key, status: retained ? 'retained' : 'released', cleanupPending: false })).then(resolve, reject);
    return entry.releasePromise;
  }
  surface(entry, visible, interactive = false) { if (entry) { entry.inputEnabled = interactive; entry.candidate?.setInteractive?.(interactive); entry.candidate?.setVisible?.(visible); } }
  prepare(document, options) {
    return this.#prepare(document, options, false);
  }
  async #prepare(document, { viewport, presentationKey, signal, isCurrent = () => true, resumePreviousOnAbort = true, releaseMode = 'legacy', animation, bindAnimation } = {}, localConfig) {
    if (this.disposed) throw cancelled();
    if (this.sample) throw cancelled();
    animation = copyAnimationRequest(animation);
    if (animation && typeof bindAnimation !== 'function') fail('animation baseline binding is required');
    if (typeof resumePreviousOnAbort !== 'boolean') fail('resumePreviousOnAbort must be boolean');
    if (!['legacy', 'strict'].includes(releaseMode)) throw new DomViewError('ERR_PROTOCOL_VERSION', 'invalid DOM candidate release mode');
    validateDomViewDocument(document);
    document = clone(document);
    const key = freeze(clone(validateDomPresentationKey(presentationKey, document)));
    const acceptedEntry = this.transaction ? (this.transaction.previousRetired ? null : this.transaction.previous) : this.currentEntry;
    const accepted = acceptedEntry?.key;
    if (accepted?.sessionId === key.sessionId && (BigInt(key.surfaceGeneration) < BigInt(accepted.surfaceGeneration)
      || BigInt(key.presentationRevision) < BigInt(accepted.presentationRevision)
      || (accepted.pageId === key.pageId && BigInt(key.documentRevision) < BigInt(accepted.documentRevision)))) throw cancelled();
    if (this.pending) this.abort(this.pending.handle);
    if (this.transaction) this.abort(this.transaction.handle);
    const controller = new AbortController();
    let releaseLeases;
    const releaseAfter = { ready: false, promise: new Promise(resolve => { releaseLeases = resolve; }) };
    const entry = { releaseAfter, releaseLeases: () => { if (!releaseAfter.ready) { releaseAfter.ready = true; releaseLeases(); } }, key, controller, serial: ++this.serial, state: 'preparing', isCurrent, signal, resumePreviousOnAbort, candidate: null, plan: null, geometryQueued: false, geometryForce: false, geometryInFlight: null, geometryPending: null, geometryBarrier: Promise.resolve(), drains: [], cleanupErrors: [], disposedResources: new WeakMap(), asyncResources: new WeakMap(), releaseMode, reportCleanup: failure => this.report(failure) };
    const handle = { get preparation() { return entry.preparation; }, get state() { return entry.state; }, abort: options => this.abort(handle, options) };
    entry.handle = Object.freeze(handle); this.handles.set(handle, entry); this.pending = entry;
    releaseOwners.get(this).handles.set(handle, entry); releaseOwners.get(this).entries.add(entry);
    try {
      this.eventQueue.length = 0;
      entry.externalAbort = () => { try { this.abort(handle); } catch (failure) { cleanupFailure(entry, failure); } }; signal?.addEventListener('abort', entry.externalAbort, { once: true });
      entry.timeout = setTimeout(entry.externalAbort, this.timeoutMs);
      if (signal?.aborted) { this.abort(handle); throw cancelled(); }
      let previousState;
      if (accepted?.sessionId === key.sessionId && accepted.pageId === key.pageId) {
        if (accepted.surfaceGeneration === key.surfaceGeneration) previousState = acceptedEntry.candidate.snapshot();
        else if (localConfig && acceptedEntry.inputEnabled && acceptedEntry.releaseMode === 'legacy'
            && acceptedEntry.plan.document.routePath === document.routePath) {
          // Standalone submit uses configGeneration for resize correlation.
          // An explicit runtime surface key still denotes a new owner.
          const old = acceptedEntry.preparation.viewport;
          if (old.width !== viewport?.width || old.height !== viewport?.height) {
            previousState = acceptedEntry.candidate.snapshot({ editorsOnly: true });
          }
        }
      }
      this.surface(this.currentEntry, true, false);
      const creating = acquisition(entry, this.createCandidate(viewport, controller.signal), candidate => {
        if (entry.candidate !== candidate) disposeOwned(entry, candidate);
      });
      entry.candidate = await aborted(creating, controller.signal);
      if (!this.available(entry)) throw cancelled();
      const preparing = acquisition(entry, prepareDomDocument(document, viewport, { resolveResource: this.resolveResource, supports: entry.candidate.supports, validateSelector: entry.candidate.validateSelector, onUnsupportedCss: warnUnsupportedCss, signal: controller.signal, presentationKey: key, releaseAfter, animation }), plan => {
        if (entry.plan !== plan) disposeOwned(entry, plan);
      });
      entry.plan = await aborted(preparing, controller.signal);
      entry.candidate.plan = entry.plan;
      entry.populationSettled = false;
      entry.populating = acquisition(entry, entry.candidate.populate(entry.plan));
      entry.populating.then(() => { entry.populationSettled = true; }, () => { entry.populationSettled = true; });
      await aborted(entry.populating, controller.signal);
      if (!this.available(entry)) throw cancelled();
      entry.candidate.restore(previousState);
      if (animation) {
        if (typeof entry.candidate.animationBaselines !== 'function' || typeof entry.candidate.stageAnimation !== 'function') fail('DOM candidate does not support typed animation samples');
        // Previous sampled properties establish the actual hidden inheritance
        // context before any newly discovered property is observed.
        const provisional = entry.candidate.stageAnimation(animation.styles, () => this.available(entry));
        provisional.apply(); provisional.acknowledge();
        const baseline = freeze({ version: '1.0', requestId: animation.requestId, key, epoch: this.nextEpoch(),
          values: entry.candidate.animationBaselines(animation.baselines) });
        const bound = await aborted(Promise.resolve(bindAnimation(baseline)), controller.signal);
        if (!this.available(entry)) throw cancelled();
        exact(bound, ['version', 'requestId', 'key', 'styles'], 'animation baseline response');
        validateDomPresentationKey(bound.key);
        if (bound.version !== '1.0' || bound.requestId !== animation.requestId || !sameKey(bound.key, key)) fail('animation baseline response identifies another candidate');
        const styles = copyAnimationStyles(bound.styles, animation.baselines.map(item => item.occurrenceId));
        const journal = entry.candidate.stageAnimation(styles, () => this.available(entry));
        journal.apply(); journal.acknowledge();
      }
      entry.preparation = freeze({ version: '1.0', key, epoch: this.nextEpoch(), viewport: { ...viewport }, nodes: geometryNodes(entry.candidate.measure()) });
      if (!this.available(entry)) throw cancelled();
      entry.geometry = entry.preparation; entry.state = 'prepared';
      return handle;
    } catch (error) {
      try { this.abort(handle); } catch (cleanup) { cleanupFailure(entry, cleanup); }
      const failure = error instanceof DomViewError ? error : new DomViewError('ERR_RENDER', error?.message ?? String(error));
      if (releaseMode === 'strict') try { await this.releaseCandidate(handle); }
      catch (cleanup) { failure.cleanupErrors = [...(failure.cleanupErrors ?? []), cleanup]; failure.cleanupDrain = this.drainCandidate(handle); }
      throw failure;
    }
  }
  /** Samples retain the accepted topology, iframe and all resource leases. */
  prepareSample(submission, permit, { isCurrent = () => true } = {}) {
    const base = this.currentEntry;
    if (this.disposed || this.sample || this.pending || this.transaction || base?.state !== 'confirmed'
      || !sameAnimationKey(base.key, submission.baseKey) || !this.available(base)
      || typeof base.candidate.stageAnimation !== 'function') throw cancelled();
    const sample = { key: submission.key, submission, permit, base, isCurrent, state: 'prepared' };
    const handle = Object.freeze({ get preparation() { return sample.geometry; }, get state() { return sample.state; } });
    sample.handle = handle;
    sample.journal = base.candidate.stageAnimation(submission.styles, () => this.sample === sample && this.currentEntry === base
      && base.state === 'confirmed' && this.available(base) && isCurrent());
    this.samples.set(handle, sample); this.sample = sample; this.suspendInput();
    return handle;
  }
  commitSample(handle) {
    const sample = this.samples.get(handle), base = sample?.base;
    if (!sample || this.sample !== sample || sample.state !== 'prepared' || this.currentEntry !== base || !sample.isCurrent()) throw cancelled();
    try {
      sample.journal.apply();
      sample.geometry = freeze({ version: '1.0', key: sample.key, epoch: this.nextEpoch(), viewport: { ...sample.submission.viewport },
        nodes: geometryNodes(base.candidate.measure()) });
      if (!sample.isCurrent() || this.currentEntry !== base || !this.available(base)) throw cancelled();
      sample.state = 'committed'; return sample.geometry;
    } catch (failure) {
      try { sample.journal.rollback(); } catch (cleanup) { failure.cleanupErrors = [...(failure.cleanupErrors ?? []), cleanup]; }
      sample.state = 'aborted'; this.sample = null; throw failure;
    }
  }
  acknowledgeSample(handle) {
    const sample = this.samples.get(handle), base = sample?.base;
    if (!sample || sample.state !== 'confirmed' && (this.sample !== sample || sample.state !== 'committed')) fail('sample acknowledgement requires the exact committed sample');
    if (sample.state === 'confirmed') return;
    // No input guard, DOM activation or user callback may precede this claim.
    // It remains irreversible even when local activation subsequently fails.
    sample.journal.acknowledge(); sample.state = 'confirmed'; this.sample = null;
    base.key = sample.key; base.preparation = sample.geometry; base.geometry = sample.geometry; base.geometryAdmitted = sample.geometry;
    base.receipt = freeze({ ...sample.geometry, phase: 'committed', permitId: sample.permit.permitId, commitId: `dom-sample-${sample.key.presentationRevision}` });
  }
  confirmSample(handle, { inputEnabled = false, inputGuard = () => true } = {}) {
    if (typeof inputEnabled !== 'boolean' || typeof inputGuard !== 'function') fail('sample confirmation requires a boolean input outcome and guard');
    this.acknowledgeSample(handle);
    const sample = this.samples.get(handle), base = sample.base;
    base.inputGuard = inputGuard;
    const enabled = inputEnabled && this.currentEntry === base && this.available(base) && this.inputAllowed(base);
    try { this.surface(base, true, enabled); }
    catch (failure) { this.suspendInput(); throw failure; }
    return Object.freeze({ version: '1.0', handle, key: sample.key, inputEnabled: enabled, cleanupPending: false });
  }
  releaseSample(handle) {
    const sample = this.samples.get(handle);
    if (!sample) return Promise.reject(new DomViewError('ERR_PROTOCOL_VERSION', 'sample release requires its exact handle'));
    if (sample.releasePromise) return sample.releasePromise;
    sample.releasePromise = Promise.resolve().then(() => {
      if (sample.state !== 'confirmed') {
        sample.journal.rollback(); sample.state = 'aborted';
        if (this.sample === sample) this.sample = null;
      }
      return Object.freeze({ version: '1.0', handle, key: sample.key, status: sample.state === 'confirmed' ? 'retained' : 'released', cleanupPending: false });
    });
    return sample.releasePromise;
  }
  commit(handle, permit) {
    const entry = this.handles.get(handle);
    if (!entry || entry !== this.pending || entry.state !== 'prepared' || !this.available(entry)) throw cancelled();
    exact(permit, ['version', 'key', 'epoch', 'permitId'], 'presentation permit');
    validateDomPresentationKey(permit.key);
    if (permit.version !== '1.0' || !nonempty(permit.permitId) || !sameKey(permit.key, entry.key) || permit.epoch !== entry.preparation.epoch) fail('presentation permit does not identify prepared geometry');
    // A permit authorizes only this geometry/key. Handler names remain
    // untrusted ViewDocument data and never become capabilities here.
    if (JSON.stringify(geometryNodes(entry.candidate.measure())) !== JSON.stringify(entry.preparation.nodes)) throw new DomViewError('ERR_CANCELLED', 'prepared geometry changed before commit');
    const previous = this.currentEntry;
    try {
      entry.candidate.activate((id, type, detail, native, facts) => this.queueEvent(entry, id, type, detail, native, facts), () => this.queueGeometry(entry));
      this.surface(entry, true, false); this.surface(previous, false, false);
      if (!this.available(entry)) throw cancelled();
      entry.previous = previous; entry.state = 'committed'; this.pending = null; this.transaction = entry;
      this.currentEntry = entry; this.current = entry.candidate;
      entry.receipt = freeze({ ...entry.preparation, phase: 'committed', permitId: permit.permitId, commitId: `dom-commit-${entry.serial}` });
      return entry.receipt;
    } catch (error) { this.surface(previous, true, false); this.abort(handle); throw error; }
  }
  matchingReceipt(entry, receipt) {
    return receipt?.version === '1.0' && receipt.phase === 'committed' && sameKey(receipt.key, entry.key)
      && receipt.epoch === entry.receipt?.epoch && receipt.permitId === entry.receipt?.permitId && receipt.commitId === entry.receipt?.commitId;
  }
  holdAcknowledgement(receipt) {
    const entry = this.transaction;
    if (!entry || entry.state !== 'committed' || !this.matchingReceipt(entry, receipt)) fail('pending acknowledgement requires the exact committed receipt');
    // Once the native final is in flight, ordinary timeout/signal controls
    // cannot decide whether this committed DOM may be rolled back.
    this.controlDone(entry);
  }
  acknowledge(receipt) {
    const entry = this.transaction ?? this.currentEntry;
    if (!entry || !this.matchingReceipt(entry, receipt)
      || entry.state !== 'confirmed' && (entry !== this.transaction || entry.state !== 'committed')) fail('acknowledgement does not identify committed presentation');
    if (entry.state === 'confirmed') return entry.receipt;
    // A genuine runtime final is claimed before input/user hooks or resource
    // disposal. The old owner may have retired while the ACK was in flight.
    this.controlDone(entry); entry.acknowledged = true; entry.state = 'confirmed'; this.transaction = null;
    return entry.receipt;
  }
  confirm(receipt, { inputEnabled = true } = {}) {
    if (typeof inputEnabled !== 'boolean') fail('inputEnabled must be boolean');
    const entry = this.transaction ?? this.currentEntry;
    if (!entry || !this.matchingReceipt(entry, receipt)) fail('confirmation does not identify committed presentation');
    if (entry.confirmFailure) throw entry.confirmFailure;
    if (entry.confirmationComplete) return entry.receipt;
    if (!entry.acknowledged && (entry !== this.transaction || entry.state !== 'committed' || !this.available(entry))) throw cancelled();
    // A runtime ACK is irreversible. Retire cancellation controls and settle
    // before touching predecessor leases: their release cannot roll it back.
    this.acknowledge(receipt); entry.confirmationComplete = true;
    const previous = entry.previous;
    entry.previous = null;
    const errors = previous ? this.cleanup(previous) : [];
    entry.previousRetired = Boolean(previous);
    if (errors.length) {
      entry.confirmFailure = new DomViewError('ERR_RENDER', `previous surface cleanup failed: ${errors.join('; ')}`);
      this.report(entry.confirmFailure); throw entry.confirmFailure;
    }
    try {
      entry.candidate.startTransitions?.();
      this.surface(entry, true, inputEnabled);
    }
    catch (error) { this.surface(entry, true, false); entry.confirmFailure = new DomViewError('ERR_RENDER', `surface activation failed: ${error}`); throw entry.confirmFailure; }
    this.notifyGeometry(entry, entry.geometry);
    // Restored focus can affect :focus styles and geometry synchronously.
    this.queueGeometry(entry);
    return entry.receipt;
  }
  confirmAsync(receipt, { inputEnabled = true, timeoutMs = this.timeoutMs, inputGuard = () => true } = {}) {
    let entry;
    try {
      if (typeof inputEnabled !== 'boolean' || typeof inputGuard !== 'function') fail('strict input policy must be a boolean and synchronous guard');
      releaseDeadline(timeoutMs);
      entry = this.transaction ?? this.currentEntry;
      if (!entry || receipt !== entry.receipt || !this.matchingReceipt(entry, receipt)) fail('strict confirmation requires the exact committed receipt');
      this.exactReleaseEntry(entry.handle);
    } catch (failure) { return Promise.reject(failure); }
    if (entry.confirmPromise) return entry.confirmPromise;
    if (entry.confirmationComplete) return Promise.reject(new DomViewError('ERR_PROTOCOL_VERSION', 'strict confirmation must perform the initial confirmation'));
    const previous = entry.previous;
    let resolve, reject;
    entry.confirmPromise = new Promise((yes, no) => { resolve = yes; reject = no; });
    entry.confirmPromise.catch(() => {});
    entry.inputGuard = inputGuard;
    // Claim the actual ACK synchronously, with input disabled, before an owner
    // fence can cancel controls. The Promise is already published for hooks.
    let confirmationFailure;
    try { this.confirm(receipt, { inputEnabled: false }); } catch (failure) { confirmationFailure = failure; }
    Promise.resolve().then(async () => {
      if (previous) try { await boundedRelease(settleEntry(previous), timeoutMs, { handle: previous.handle, key: previous.key }); }
      catch (failure) { confirmationFailure ??= failure; }
      if (confirmationFailure) {
        entry.confirmFailure ??= confirmationFailure;
        this.suspendInput(); throw confirmationFailure;
      }
      // A retired confirmed ACK remains retained. It is a genuine disabled
      // outcome, not a failed release. Only the latest guard can enable input.
      let enabled = inputEnabled && entry === this.currentEntry && entry.state === 'confirmed' && this.available(entry) && this.inputAllowed(entry);
      if (entry === this.currentEntry) this.surface(entry, true, enabled);
      enabled = enabled && entry === this.currentEntry && this.available(entry) && this.inputAllowed(entry);
      if (!enabled) this.suspendInput();
      this.notifyGeometry(entry, entry.geometry); this.queueGeometry(entry);
      return Object.freeze({ version: '1.0', handle: entry.handle, key: entry.key, receipt: entry.receipt, inputEnabled: enabled, cleanupPending: false });
    }).then(resolve, reject);
    return entry.confirmPromise;
  }
  /** Connection loss and ambiguous ACKs revoke native interaction immediately.
   * Only a subsequent authoritative transaction can enable it again. */
  suspendInput() {
    this.eventQueue.length = 0;
    const entries = new Set([this.currentEntry, this.pending, this.transaction?.previous]);
    for (const entry of entries) if (entry) {
      entry.inputEnabled = false;
      entry.candidate?.setInteractive?.(false);
    }
  }
  /** The session owner calls this only after an exact native abort proves the
   * retained presentation still owns its input lifetime. Local rollback alone
   * cannot refresh an obsolete host-authority closure. */
  restoreConfirmed(key, { isCurrent, inputGuard } = {}) {
    const entry = this.currentEntry;
    if (typeof isCurrent !== 'function' || typeof inputGuard !== 'function'
      || this.disposed || this.pending || this.transaction || this.sample || !entry
      || !sameKey(entry.key, key) || entry.state !== 'confirmed' || !entry.acknowledged
      || !entry.confirmationComplete || entry.confirmFailure || entry.controller.signal.aborted
      || !this.connected(entry)) return false;
    entry.isCurrent = isCurrent; entry.inputGuard = inputGuard;
    try {
      if (!this.available(entry) || !this.inputAllowed(entry)) return false;
      this.surface(entry, true, true);
      if (!this.interactive(entry)) { this.suspendInput(); return false; }
      return true;
    } catch (failure) { this.suspendInput(); throw failure; }
  }
  abort(target, { resumePrevious } = {}) {
    const entry = this.handles.get(target) ?? (this.transaction && this.matchingReceipt(this.transaction, target) ? this.transaction : null);
    if (!entry || ['confirmed', 'aborted'].includes(entry.state)) return false;
    resumePrevious ??= entry.resumePreviousOnAbort;
    if (typeof resumePrevious !== 'boolean') fail('resumePrevious must be boolean');
    entry.state = 'aborted'; entry.controller.abort(); this.controlDone(entry); this.eventQueue.length = 0;
    if (this.pending === entry) this.pending = null;
    if (this.transaction === entry) {
      this.transaction = null; this.currentEntry = entry.previousRetired ? null : entry.previous; this.current = this.currentEntry?.candidate ?? null;
    }
    const errors = this.cleanup(entry);
    this.surface(this.currentEntry, true, resumePrevious && !this.pending && !this.transaction && !this.disposed && Boolean(this.currentEntry && this.available(this.currentEntry)));
    if (errors.length) this.report(new DomViewError('ERR_RENDER', `candidate cleanup failed: ${errors.join('; ')}`));
    return true;
  }
  /** Standalone compatibility only: this local permit/confirm wrapper is not
   * the runtime's two-phase geometry admission and presentation ACK. */
  async submit(document, { viewport, frameId = document?.revision, configGeneration = 0, presentationKey, ...options } = {}) {
    if (!integer(frameId) || !integer(configGeneration)) fail('invalid presentation correlation');
    const key = presentationKey ?? { sessionId: document?.sessionId, pageId: String(document?.pageId), documentRevision: String(document?.revision), presentationRevision: String(frameId), surfaceGeneration: String(configGeneration), profile: document?.profile };
    const candidate = await this.#prepare(document, { ...options, viewport, presentationKey: key }, presentationKey == null);
    try {
      const receipt = this.commit(candidate, { version: '1.0', key, epoch: candidate.preparation.epoch, permitId: `standalone-${this.serial}` });
      this.confirm(receipt);
      return { ...receipt, acknowledgement: 'standalone-compatibility', backend: 'browser-dom', profile: 'webview', layoutAuthority: 'browser', sessionId: document.sessionId,
        pageId: document.pageId, revision: document.revision, frameId, configGeneration, geometry: legacyGeometry(receipt.nodes), nodeCount: this.current.plan.tables.nodes.size, cleanupErrors: [] };
    } catch (error) { this.abort(candidate); throw error; }
  }
  blockEntry(entry) {
    entry.inputEnabled = false;
    this.eventQueue = this.eventQueue.filter(item => item.entry !== entry);
    if (entry.geometryInFlight) entry.geometryInFlight.events.length = 0;
    if (entry.geometryPending) entry.geometryPending.events.length = 0;
    try { entry.candidate?.setInteractive?.(false); } catch (error) { this.report(error); }
  }
  geometryJob(entry, batch, needsGeometry = true) {
    let resolve;
    const job = { batch, needsGeometry, events: [], acceptingEvents: true, done: new Promise(yes => { resolve = yes; }), resolve };
    // Store the resolver after constructing the promise, whose executor runs
    // synchronously. Only two jobs retain full geometry: in flight and latest.
    job.resolve = resolve;
    return job;
  }
  startGeometry(entry, job) {
    entry.geometryInFlight = job;
    Promise.resolve().then(async () => {
      if (!this.interactive(entry)) return;
      const result = job.needsGeometry ? await this.onGeometry?.(job.batch) : undefined;
      job.acceptingEvents = false;
      if (result?.discarded === true) { this.blockEntry(entry); return; }
      if (!this.interactive(entry)) return;
      entry.geometryAdmitted = job.batch;
      const events = job.events.splice(0);
      if (events.length) {
        const applied = await this.onEventBatch?.({ version: '1.0', key: entry.key, epoch: job.batch.epoch, events });
        if (applied?.discarded === true) this.blockEntry(entry);
      }
    }).catch(error => { this.blockEntry(entry); this.report(error); }).finally(() => {
      job.acceptingEvents = false; job.events.length = 0; job.resolve();
      if (entry.geometryInFlight === job) entry.geometryInFlight = null;
      const pending = entry.geometryPending; entry.geometryPending = null;
      if (pending) {
        if (this.interactive(entry)) this.startGeometry(entry, pending);
        else { pending.events.length = 0; pending.resolve(); }
      }
    });
  }
  notifyGeometry(entry, batch) {
    if (!this.interactive(entry)) return;
    let job;
    if (entry.geometryInFlight) {
      job = entry.geometryPending ??= this.geometryJob(entry, batch);
      job.batch = batch; job.needsGeometry = true;
    } else { job = this.geometryJob(entry, batch); this.startGeometry(entry, job); }
    entry.geometryBarrier = job.done;
  }
  attachEvents(entry, events) {
    if (!this.interactive(entry)) return;
    let job = entry.geometryPending ?? entry.geometryInFlight;
    if (!job || !job.acceptingEvents) {
      job = this.geometryJob(entry, entry.geometry, entry.geometryAdmitted?.epoch !== entry.geometry.epoch);
      if (entry.geometryInFlight) entry.geometryPending = job;
      else this.startGeometry(entry, job);
      entry.geometryBarrier = job.done;
    }
    if (job.events.length + events.length > maxEventBatch) {
      this.blockEntry(entry); this.report(new DomViewError('ERR_RENDER', 'browser event batch budget exceeded; input suspended'));
      return;
    }
    job.events.push(...events);
  }
  queueGeometry(entry, force = false) {
    if (!this.interactive(entry)) return;
    entry.geometryForce ||= force;
    if (entry.geometryQueued) return;
    entry.geometryQueued = true;
    queueMicrotask(() => {
      entry.geometryQueued = false;
      if (!this.interactive(entry)) { entry.geometryForce = false; return; }
      try {
        const nodes = geometryNodes(entry.candidate.measure()), changed = JSON.stringify(nodes) !== JSON.stringify(entry.geometry.nodes);
        if (!changed && !entry.geometryForce) return;
        entry.geometryForce = false;
        entry.geometry = freeze({ version: '1.0', key: entry.key, epoch: this.nextEpoch(), viewport: entry.preparation.viewport, nodes });
        this.notifyGeometry(entry, entry.geometry);
      } catch (error) { this.surface(entry, true, false); this.report(error); }
    });
  }
  queueEvent(entry, id, type, detail, native = {}, facts = { timeStamp: native.timeStamp ?? 0 }) {
    if (!this.interactive(entry)) return;
    facts = validateDomInputFacts(facts);
    if (['scroll', 'input', 'focus', 'blur'].includes(type)) this.queueGeometry(entry, true);
    const event = planDomEvent(entry.plan.document, id, type, detail, entry.plan.tables);
    if (event.disabled) { native.stopImmediatePropagation?.(); if (native.cancelable) native.preventDefault?.(); return; }
    if (event.caught) { native.stopPropagation?.(); if (type === 'touchmove' && native.cancelable) native.preventDefault?.(); }
    // Down and terminal touch facts establish and retire runtime gesture
    // ownership even if this target only binds a later touch lifecycle event.
    if (!event.listeners.length && !touchEvents.has(type)) {
      if (type !== 'tap') return;
      const button = buttonOnPath(entry.plan.tables, id);
      const openType = button && attr(button, 'open-type');
      if (openType !== 'share' && openType !== 'getPhoneNumber' && !declaresCheckboxToggle(entry.plan.tables, id)) return;
    }
    // The browser's handler/path/ownership plan is useful only for immediate
    // native catch policy. The runtime derives dispatch authority independently.
    if (this.eventQueue.length >= maxEventBatch) {
      this.blockEntry(entry); this.report(new DomViewError('ERR_RENDER', 'browser event batch budget exceeded; input suspended'));
      return;
    }
    this.eventQueue.push({ entry, event: { type, targetOccurrenceId: id, detail: event.detail, ...facts } });
    if (this.flushQueued) return;
    this.flushQueued = true;
    queueMicrotask(() => {
      this.flushQueued = false;
      const accepted = this.currentEntry;
      const events = this.eventQueue.splice(0).filter(item => item.entry === accepted).map(item => item.event);
      if (!this.interactive(accepted)) return;
      if (!events.length) return;
      this.attachEvents(accepted, events);
    });
  }
  drawCanvas(payload) {
    const entry = this.currentEntry;
    if (!record(payload) || payload.version !== '1.0' || !record(payload.key) || !sameKey(entry?.key, payload.key)
      || !nonempty(payload.occurrenceId) || !nonempty(payload.frameId) || payload.frameId.length > 20 || !decimal(payload.frameId)
      || !this.interactive(entry) || typeof entry.candidate.drawCanvas !== 'function') return false;
    validateDomPresentationKey(payload.key);
    const node = entry.plan.allElements.get(payload.occurrenceId);
    if (node?.tag !== 'canvas' || !node.domAttributes['data-wc-canvas-type']) return false;
    const frameId = BigInt(payload.frameId);
    if (frameId <= (entry.canvasFrames?.get(payload.occurrenceId) ?? 0n)) return false;
    if (!entry.candidate.drawCanvas(payload)) return false;
    (entry.canvasFrames ??= new Map()).set(payload.occurrenceId, frameId);
    return true;
  }
  /** Selector queries are actual browser samples, independent of the geometry
   * admitted for event dispatch. Never answer from preparation/scroll caches. */
  sampleQueryGeometry(key, afterEpoch, occurrenceIds = [], includeViewportExtent = false) {
    validateDomPresentationKey(key);
    if (typeof afterEpoch !== 'string' || afterEpoch.length > 20 || !decimal(afterEpoch) || !Array.isArray(occurrenceIds) || occurrenceIds.length > 100000
      || occurrenceIds.some(id => !nonempty(id)) || new Set(occurrenceIds).size !== occurrenceIds.length) fail('invalid query geometry request');
    const entry = this.currentEntry;
    const current = () => this.interactive(entry) && sameKey(entry.key, key)
      && this.container.ownerDocument.hidden !== true;
    if (!current()) throw new DomViewError('ERR_CANCELLED', 'query has no current visible confirmed DOM presentation');
    if (occurrenceIds.some(id => !entry.plan.tables.nodes.has(id))) throw new DomViewError('ERR_CANCELLED', 'query target is outside the confirmed occurrence graph');
    const baseline = BigInt(afterEpoch);
    if (baseline === 18446744073709551615n) fail('query geometry epoch exhausted');
    if (typeof entry.candidate.measureViewportScroll !== 'function') unsupported('browser viewport scroll sampling');
    const nodes = geometryNodes(entry.candidate.measure()), viewportScroll = entry.candidate.measureViewportScroll();
    // Older recipients can still answer bounding queries. Viewport scroll
    // queries require this independent content sample at native admission.
    if (includeViewportExtent && typeof entry.candidate.measureViewportExtent !== 'function') unsupported('browser viewport content extent sampling');
    const viewportExtent = includeViewportExtent ? entry.candidate.measureViewportExtent() : undefined;
    if (!record(viewportScroll) || Object.keys(viewportScroll).length !== 2 || !['x', 'y'].every(field => Number.isFinite(viewportScroll[field]))) fail('invalid browser viewport scroll sample');
    if (includeViewportExtent && (!record(viewportExtent) || Object.keys(viewportExtent).length !== 2
      || !['width', 'height'].every(field => Number.isFinite(viewportExtent[field]) && viewportExtent[field] >= 0))) fail('invalid browser viewport content extent');
    if (!current()) throw new DomViewError('ERR_CANCELLED', 'DOM query presentation retired during browser measurement');
    const measured = new Set(nodes.map(node => node.occurrenceId));
    if (measured.size !== entry.plan.tables.nodes.size || [...entry.plan.tables.nodes.keys()].some(id => !measured.has(id))) fail('browser query did not measure the complete occurrence graph');
    if (this.epoch < baseline) this.epoch = baseline;
    return freeze({ geometry: { version: '1.0', key: entry.key, epoch: this.nextEpoch(), viewport: entry.preparation.viewport, nodes }, viewportScroll: { ...viewportScroll },
      ...(viewportExtent === undefined ? {} : { viewportExtent: { ...viewportExtent } }) });
  }
  measure() { if (!this.currentEntry) fail('no accepted DOM document'); const entry = this.currentEntry; return { ...entry.receipt, revision: entry.plan.document.revision, geometry: legacyGeometry(geometryNodes(this.current.measure())) }; }
  async createCandidate(viewport, signal) { return createBrowserCandidate(this.container, viewport, signal); }
  drainDisposal() {
    const actual = releaseOwners.get(this).actualShutdown;
    return actual ?? Promise.reject(new DomViewError('ERR_PROTOCOL_VERSION', 'DOM presenter shutdown has not started'));
  }
  disposeAsync({ timeoutMs = this.timeoutMs } = {}) {
    try { releaseDeadline(timeoutMs); } catch (failure) { return Promise.reject(failure); }
    const owner = releaseOwners.get(this);
    if (owner.shutdown) return owner.shutdown;
    // Claim the barrier before dispose can invoke user-controlled resource code.
    let resolve, reject;
    owner.shutdown = new Promise((yes, no) => { resolve = yes; reject = no; });
    const immediateFailures = [];
    try { this.dispose(); } catch (failure) { immediateFailures.push(failure); }
    // A legacy synchronous callback can throw before dispose reaches another
    // owned entry. Strict shutdown still retires every registered resource.
    for (const entry of [...owner.entries]) {
      try { this.controlDone(entry); entry.controller.abort(); } catch (failure) { immediateFailures.push(failure); }
      try { this.cleanup(entry); } catch (failure) { immediateFailures.push(failure); }
    }
    const actual = Promise.resolve().then(async () => {
      const settled = await Promise.allSettled([...owner.entries].map(entry => settleEntry(entry)));
      const failures = [...new Set([...immediateFailures, ...owner.failures,
        ...settled.filter(value => value.status === 'rejected').map(value => value.reason)].filter(Boolean))];
      if (failures.length) {
        const failure = new DomViewError('ERR_RENDER', 'DOM presenter shutdown cleanup failed');
        failure.cleanupErrors = failures; throw failure;
      }
      return Object.freeze({ version: '1.0', presenter: this, status: 'disposed', cleanupPending: false });
    });
    actual.catch(() => {}); owner.actualShutdown = actual;
    boundedRelease(actual, timeoutMs, { presenter: this }).then(resolve, reject);
    return owner.shutdown;
  }
  dispose() {
    let sampleFailure;
    if (this.sample) {
      const sample = this.sample;
      try { sample.journal.rollback(); } catch (failure) { sampleFailure = failure; }
      sample.state = 'aborted'; this.sample = null;
    }
    if (this.disposed) { if (sampleFailure) throw sampleFailure; return; } this.disposed = true;
    if (this.pending) this.abort(this.pending.handle);
    if (this.transaction) this.abort(this.transaction.handle);
    this.serial++; this.eventQueue.length = 0;
    const current = this.currentEntry; this.current = null; this.currentEntry = null;
    const errors = current ? this.cleanup(current) : [];
    if (sampleFailure) { if (errors.length) sampleFailure.cleanupErrors = [...(sampleFailure.cleanupErrors ?? []), ...errors]; throw sampleFailure; }
    if (errors.length) fail(`DOM cleanup failed: ${errors.join('; ')}`);
  }
}
