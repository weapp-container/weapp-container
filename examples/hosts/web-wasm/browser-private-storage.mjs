const MAX_BINARY_BYTES = 32 * 1024 * 1024
const encoder = new TextEncoder()
const check = (value, message, code = 'invalid_request') => { if (!value) throw Object.assign(new Error(message), { code }) }
const id = prefix => `${prefix}-${globalThis.crypto.randomUUID()}`

/** Retained native buffers are scoped to this owner. Transfer out invalidates
 * the handle; explicit retain/release is bounded and expires on account change.
 */
export class BrowserBinaryStore {
  #values = new Map(); #bytes = 0; #scope; #closed = false
  constructor(scope, { maxBytes = MAX_BINARY_BYTES } = {}) { this.#scope = scope; this.maxBytes = maxBytes }
  put(value, { ttl = 30_000 } = {}) {
    check(!this.#closed, 'binary owner closed', 'cancelled')
    const bytes = value instanceof Uint8Array ? value.slice() : new Uint8Array(value).slice()
    this.sweep(); check(bytes.byteLength <= this.maxBytes - this.#bytes, 'binary backpressure limit exceeded')
    const handle = id('binary'); this.#values.set(handle, { bytes, refs: 1, expires: Date.now() + ttl }); this.#bytes += bytes.byteLength
    return Object.freeze({ handle, byteLength: bytes.byteLength, scope: this.#scope })
  }
  get(handle) { this.sweep(); const value = this.#values.get(handle); check(value, 'binary handle released or expired', 'cancelled'); return value.bytes.slice() }
  retain(handle) { const value = this.#values.get(handle); check(value && value.expires > Date.now(), 'binary handle expired', 'cancelled'); check(value.refs < 1024, 'binary retain limit exceeded'); value.refs++ }
  release(handle) { const value = this.#values.get(handle); if (!value) return false; if (--value.refs === 0) { this.#values.delete(handle); this.#bytes -= value.bytes.byteLength } return true }
  take(handle) { const value = this.get(handle); const stored = this.#values.get(handle); this.#bytes -= stored.bytes.byteLength; this.#values.delete(handle); return value.buffer }
  sweep() { for (const [handle, value] of this.#values) if (value.expires <= Date.now()) { this.#values.delete(handle); this.#bytes -= value.bytes.byteLength } }
  close() { this.#closed = true; this.#values.clear(); this.#bytes = 0 }
  get size() { return this.#values.size }
}

/** Async OPFS operations are acknowledged only after close/flush. This class
 * intentionally offers no synchronous persistent-file or storage methods.
 */
export class BrowserPrivateFiles {
  #root; #scope; #closed = false; #urls = new Set(); #memory = new Map()
  #pending = new Set(); #aborts = new Set(); #closeResult
  constructor(scope, navigator = globalThis.navigator) { this.#scope = scope; this.navigator = navigator }
  async initialize() {
    if (this.navigator?.storage?.getDirectory) {
      const digest = await crypto.subtle.digest('SHA-256', encoder.encode(this.#scope))
      const folder = [...new Uint8Array(digest)].map(n => n.toString(16).padStart(2, '0')).join('')
      const root = await this.navigator.storage.getDirectory()
      this.#root = await root.getDirectoryHandle(`weapp-${folder}`, { create: true })
    }
    return this
  }
  path(path) {
    check(!this.#closed, 'file owner closed', 'cancelled')
    check(typeof path === 'string' && path.startsWith('wxfile://user/'), 'file path must be a managed wxfile://user/ path')
    const parts = path.slice(14).split('/')
    check(parts.length > 0 && parts.length <= 32 && parts.every(part => part && part !== '.' && part !== '..' && !/[\\\0]/.test(part)), 'invalid virtual file path')
    return parts
  }
  async #parent(path, create = false) {
    const parts = this.path(path); let parent = this.#root
    check(parent, 'persistent files require OPFS', 'unsupported')
    for (const part of parts.slice(0, -1)) parent = await parent.getDirectoryHandle(part, { create })
    return [parent, parts.at(-1)]
  }
  write(path, data, options = {}) { return this.#track(this.#write(path,data,options)) }
  #track(operation) { this.#pending.add(operation); void operation.then(()=>this.#pending.delete(operation),()=>this.#pending.delete(operation)); return operation }
  async #write(path, data, { append = false } = {}) {
    const parts = this.path(path); const bytes = data instanceof Blob ? data : new Blob([data])
    check(bytes.size <= MAX_BINARY_BYTES, 'file exceeds per-write limit')
    if (!this.#root) { this.#memory.set(parts.join('/'), append ? new Blob([this.#memory.get(parts.join('/')) || '', bytes]) : bytes); return }
    const [parent, name] = await this.#parent(path, true); const file = await parent.getFileHandle(name, { create: true })
    const stream = await file.createWritable({ keepExistingData: append })
    const release={abort:()=>stream.abort(),error:null};this.#aborts.add(release)
    try { if (append) await stream.seek((await file.getFile()).size); await stream.write(bytes); await stream.close();this.#aborts.delete(release) }
    catch (error) {
      try{await release.abort();this.#aborts.delete(release)}catch(cleanup){release.error=cleanup;throw new AggregateError([error,cleanup],'managed file write and abort failed')}
      throw error
    }
  }
  async read(path) {
    const parts = this.path(path)
    if (!this.#root) { const file = this.#memory.get(parts.join('/')); check(file, 'managed file does not exist'); return file }
    const [parent, name] = await this.#parent(path); return (await parent.getFileHandle(name)).getFile()
  }
  remove(path) { return this.#track(this.#remove(path)) }
  async #remove(path) { const parts = this.path(path); if (!this.#root) { check(this.#memory.delete(parts.join('/')), 'file does not exist'); return }
    const [parent, name] = await this.#parent(path); await parent.removeEntry(name) }
  async list(path) {
    const parts = this.path(path); let directory = this.#root; check(directory, 'directory listing requires OPFS', 'unsupported')
    for (const part of parts) directory = await directory.getDirectoryHandle(part)
    const files = []; for await (const key of directory.keys()) files.push(key); return files.sort()
  }
  mkdir(path) { return this.#track(this.#mkdir(path)) }
  async #mkdir(path) { const parts = this.path(path); let directory = this.#root; check(directory, 'directories require OPFS', 'unsupported'); for (const part of parts) directory = await directory.getDirectoryHandle(part, { create: true }) }
  async temporary(blob, extension = 'bin') { const path = `wxfile://user/tmp/${id('file')}.${extension}`; await this.write(path, blob); return path }
  async objectUrl(path) { const file=await this.read(path);check(!this.#closed,'file owner closed','cancelled');const url = URL.createObjectURL(file); this.#urls.add(url); return url }
  releaseUrl(url) { if (this.#urls.has(url)) { URL.revokeObjectURL(url);this.#urls.delete(url) } }
  close() {
    if(this.#closeResult)return this.#closeResult
    this.#closed=true
    const retry=[...this.#aborts].filter(release=>release.error)
    const closing=(async()=>{
      for(const release of retry)try{await release.abort();this.#aborts.delete(release)}catch(error){release.error=error}
      // Failed writes already report to their callers. Owner retirement waits
      // their native terminals and fails only if a writable handle is retained.
      while(this.#pending.size)await Promise.allSettled([...this.#pending])
      const errors=[]
      for(const url of this.#urls)try{URL.revokeObjectURL(url);this.#urls.delete(url)}catch(error){errors.push(error)}
      this.#memory.clear()
      errors.push(...[...this.#aborts].map(release=>release.error||new Error('managed writable stream did not close')))
      if(errors.length)throw new AggregateError(errors,'managed file owner drain failed; retry retained handles')
    })()
    this.#closeResult=closing.catch(error=>{this.#closeResult=null;throw error})
    return this.#closeResult
  }
  get persistent() { return Boolean(this.#root) }
}
