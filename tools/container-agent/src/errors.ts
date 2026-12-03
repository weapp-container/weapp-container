// @ts-nocheck
export class AgentError extends Error {
  constructor(code, message, options = {}) {
    super(message, options)
    this.name = 'AgentError'
    this.code = code
    if (options.status) this.status = options.status
  }
}
