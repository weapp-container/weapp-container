export async function drainWorkerTurn(context) {
    if (context.running || context.phase === 'closed') return
    let entry
    if (context.closeEntry) {
      entry = context.closeEntry; context.closeEntry = null
      for (const queued of [...context.controls.splice(0), ...context.ordinary.splice(0)]) context.finish(queued, null, context.fail('ERR_CANCELLED', 'Worker is closing'))
      context.timerPending = false
    } else if (context.controls.length) entry = context.controls.shift()
    else if (context.timerPending && (context.preferTimer || context.ordinary.length === 0)) {
      context.running = { timer: true }; context.timerPending = false; context.preferTimer = false
      let batch, originalError, observationRefreshError, timerFailed = false, batchDelivered = false
      try {
        context.ensureHealthy()
        batch = context.parseBatch(context.host.poll_timers(context.workerUnixNanos(context.clock())))
        context.publishStorageSnapshot()
        if (context.observationLive) {
          let observation
          try { observation = context.captureObservation() }
          catch (refreshError) { observationRefreshError = refreshError; throw refreshError }
          // Consumers must receive the actual same-turn owner/page/lifetime
          // before any of this timer's effects, including ready/data batches.
          if (batch.messages.length) { context.liveBatch(batch, observation); batchDelivered = true }
        } else {
          // Preserve the non-opt-in event payload and legacy dirty ordering.
          if (batch.messages.length) context.event('batch', batch)
          context.observeState()
        }
      } catch (error) {
        originalError = error; timerFailed = true
        try { if (context.host) context.runtimeState() } catch { /* The original error remains the diagnostic. */ }
        // A failed scheduler cannot silently continue polling. In particular,
        // an exhausted normal event ledger must use only the reserved fault
        // slot, never recursively try to send another normal error event.
        if (!context.runtimeFault && !context.workerFault) context.markFault(error, 'owner')
      } finally {
        if (context.observationLive && context.host) {
          try { context.captureObservation() }
          catch (refreshError) {
            observationRefreshError ??= refreshError
            try { if (!context.workerFault) context.markFault(refreshError, 'owner') } catch { /* Channel cleanup owns disposal. */ }
          }
          if (timerFailed || observationRefreshError !== undefined) {
            context.preserveTimerFailure(batch, originalError, observationRefreshError, timerFailed, batchDelivered)
          }
        }
        try { context.flushObservationFault() } catch { /* post() owns exact channel cleanup. */ }
        context.running = null; context.scheduleTimers(); context.scheduleDrain()
      }
      return
    } else entry = context.ordinary.shift()
    if (!entry) { context.scheduleDrain(); return }
    context.running = entry; context.preferTimer = true
    if (context.observationContract || (entry.message.op === 'load' && entry.message.payload.observation !== undefined)) {
      let result, originalError
      try { result = await context.execute(entry) }
      catch (error) { originalError = error }
      finally {
        if (context.observationLive && context.host && context.phase !== 'closed') {
          try { context.captureObservation() }
          catch (refreshError) {
            try { if (!context.workerFault) context.markFault(refreshError, 'owner') } catch { /* Preserve the original result/error. */ }
            // A dirty notification may exhaust event credit after committing a
            // healthy snapshot. Observe the now-faulted owner without emitting
            // again; a genuinely unreadable native state keeps the last real
            // snapshot, never a fabricated replacement or renewed sequence.
            try { context.captureObservation({ emit: false }) }
            catch { /* Keep the genuine snapshot and original refresh failure. */ }
            originalError = context.fail(originalError?.code || refreshError.code || 'ERR_ENGINE',
              originalError?.message || refreshError.message || String(refreshError), {
                ...(originalError?.details === undefined ? {} : { originalDetails: originalError.details }),
                ...(result === undefined ? {} : { committedResult: result }), observationRefreshError: context.diagnostic(refreshError),
              })
          }
        }
        try { context.flushObservationFault() } catch { /* post() owns exact channel cleanup. */ }
        try { context.finish(entry, result, originalError) }
        finally { context.running = null; context.scheduleTimers(); context.scheduleDrain() }
      }
      return
    }
    try {
      const result = await context.execute(entry)
      // An already-entered Rust/JS call (including an entire bridge batch) is
      // indivisible here. Inspect its real final route before exposing a final
      // receipt, and freeze every subsequent ordinary/timer turn on mismatch.
      if (context.rendererPolicy && context.host && context.phase !== 'closed') {
        try { context.observeState() }
        catch (error) { context.markFault(error, 'owner') }
      }
      // Runtime effects already happened. Cancellation received after a sync
      // call cannot roll them back or turn a completed batch into fake failure.
      context.finish(entry, result)
      if (!context.rendererPolicy && context.host && context.phase !== 'closed') {
        try { context.observeState() }
        catch (error) { context.markFault(error, 'owner') }
      }
    } catch (error) {
      if (context.host) { try { context.runtimeState() } catch { /* Preserve the operation's actual failure. */ } }
      context.finish(entry, null, error)
    } finally { context.running = null; context.scheduleTimers(); context.scheduleDrain() }
  }
