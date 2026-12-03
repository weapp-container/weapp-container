export function setRenderScale(context, scale, options) {
  if (!Number.isFinite(scale) || scale <= 0 || scale > 4) {
    return Promise.reject(new context.WorkerWebSessionError('ERR_RENDER', 'render scale needs 0 < scale <= 4'))
  }
  return context.publicWait(options, requestOptions => {
    context.check(context.owner.transportBackend === 'external-frame', 'ERR_UNSUPPORTED_CAPABILITY',
      'physical render scale applies only to external-frame; DOM uses browser density')
    return context.observedRpc.requestHost('scale', { scale }, requestOptions)
  })
}

export function setLogicalViewport(context, value, options) {
  try {
    const size = context.logicalViewport(value)
    context.ready()
    const { hostLayout, ...display } = context.metrics
    return context.setWindowMetrics({ ...display, windowWidth: size.width, windowHeight: size.height,
      ...(context.metrics.windowWidth === size.width && context.metrics.windowHeight === size.height && hostLayout !== undefined ? { hostLayout } : {}),
      deviceOrientation: size.width > size.height ? 'landscape' : 'portrait' }, options)
  } catch (error) { return Promise.reject(error) }
}
