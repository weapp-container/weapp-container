export function boundedTimerFault(message, budgetError, { measureWorkerPayload, diagnostic, limits }) {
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
  try { return { message: reduced, bytes: measureWorkerPayload(reduced, { maxBytes: limits.criticalBytes }) } }
  catch (observationError) {
    // Keep the real committed result when the optional observation exhausts the fault payload budget.
    const { observation, ...withoutObservation } = payload
    const omission = { observation: 'omitted', observationOmissionCode: diagnostic(observationError).code,
      ...(observation ? { lastObservationSequence: observation.sequence } : {}) }
    const resultOnly = { ...message, payload: { ...withoutObservation, timerTurn: { ...payload.timerTurn, ...omission } } }
    try { return { message: resultOnly, bytes: measureWorkerPayload(resultOnly, { maxBytes: limits.criticalBytes }) } }
    catch {
      const bounded = { ...message, payload: { ...minimal, timerTurn: { ...timerTurn, ...omission } } }
      return { message: bounded, bytes: measureWorkerPayload(bounded, { maxBytes: limits.criticalBytes }) }
    }
  }
}
