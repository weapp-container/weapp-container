import type { ContainerArtifact } from './artifact.ts'
import type { ChildProcessWithoutNullStreams } from 'node:child_process'
import type { ComponentOptions, ContainerOptions, Deferred, DiagnosticEvent, ErrorDetail, FlushResult, HandleIdentity, HostEvent, HostHandler, NodeSnapshot, RuntimeEvent } from './types.ts'
export type { ComponentOptions, ContainerOptions, DiagnosticEvent, FlushResult, HostCallContext, HostHandler, NodeSnapshot } from './types.ts'
import { StringDecoder } from 'node:string_decoder';
import { spawn } from 'node:child_process';
import { existsSync } from 'node:fs';
import { createRequire } from 'node:module';
import { fileURLToPath } from 'node:url';
import { runtimePackageName } from './runtime-package.ts';

const packageRequire = createRequire(import.meta.url);
const MAX_MESSAGE = 8 * 1024 * 1024;
function errorDetail(error: unknown): ErrorDetail {
  const value = error instanceof Error ? error : new Error(String(error));
  return { code: 'code' in value && typeof value.code === 'string' ? value.code : undefined, message: value.message };
}
function dataAtPath(data: unknown, path: string | undefined): unknown {
  if (path === undefined) return data;
  if (typeof path !== 'string') throw new TypeError('data path must be a string');
  return path.replace(/\[(\d+)\]/g, '.$1').split('.').filter(Boolean).reduce<unknown>((value, key) =>
    value !== null && typeof value === 'object' && Object.hasOwn(value, key) ? (value as Record<string, unknown>)[key] : undefined, data);
}

export class ContainerError extends Error {
  code: string;
  constructor(code: string, message: string, options?: ErrorOptions) { super(message, options); this.name = 'ContainerError'; this.code = code; }
}

export function resolveTestBinary(explicit?: string): string {
  const configured = explicit || process.env['WEAPP_CONTAINER_TEST_BINARY'];
  if (configured) return configured;
  const local = fileURLToPath(new URL(`../../../target/debug/weapp-test-host${process.platform === 'win32' ? '.exe' : ''}`, import.meta.url));
  // Source checkouts must exercise the binary built from the same revision.
  // An installed optional runtime package may be older than the workspace
  // protocol and would otherwise mask stale generated artifacts.
  const checkout = existsSync(new URL('../../../Cargo.toml', import.meta.url)) && existsSync(new URL('../../../packages/node/src/index.ts', import.meta.url));
  if (checkout && existsSync(local)) return local;
  const report = process.report?.getReport?.() as { header?: { glibcVersionRuntime?: string } } | undefined;
  const libc = process.platform === 'linux' && report?.header?.glibcVersionRuntime ? 'glibc' : 'musl';
  try { return packageRequire.resolve(runtimePackageName(process.platform, process.arch, libc)); }
  catch (error) {
    if ((error as NodeJS.ErrnoException).code !== 'MODULE_NOT_FOUND') throw error;
    throw new ContainerError('ERR_BINARY_UNAVAILABLE', `No testing binary for ${process.platform}-${process.arch}. Install the matching runtime package or set WEAPP_CONTAINER_TEST_BINARY. Source checkouts: run pnpm testing:build.`);
  }
}

function deferred<T = void>(): Deferred<T> {
  let resolve!: (value: T) => void, reject!: (reason: unknown) => void;
  const promise = new Promise<T>((yes, no) => { resolve = yes; reject = no; });
  return { promise, resolve, reject };
}
function timed<T>(promise: Promise<T>, milliseconds: number, message: string, code = 'ERR_TIMEOUT'): Promise<T> {
  let timer: ReturnType<typeof setTimeout> | undefined;
  return Promise.race([promise, new Promise<never>((_, reject) => { timer = setTimeout(() => reject(new ContainerError(code, message)), milliseconds); })]).finally(() => clearTimeout(timer));
}

export class Container implements AsyncDisposable {
  #child: ChildProcessWithoutNullStreams; #ready = deferred(); #exit = deferred<{ code: number | null; signal: NodeJS.Signals | null }>(); #pending = new Map<number, Deferred<unknown>>(); #sequence = 0;
  #decoder = new StringDecoder('utf8'); #ownedArtifacts = new Set<ContainerArtifact>(); #buffer = ''; #stderr = ''; #queue = Promise.resolve(); #closing: Promise<void> | undefined; #closed = false; #loaded = false;
  #calls = new Map<string, { controller: AbortController; promise: Promise<void>; event: HostEvent; completing: boolean }>(); #handlers: Map<string, HostHandler | Record<string, unknown>>; #diagnostics: DiagnosticEvent[] = []; #checked = 0; #options: ContainerOptions & { timeout: number; processStartupTimeoutMs: number; flushBudget: number }; #abortListener: (() => void) | undefined;
  readonly clock: { advanceBy(ms: number): Promise<void> };
  constructor(options: ContainerOptions = {}) {
    this.#options = { timeout: 10_000, processStartupTimeoutMs: 10_000, flushBudget: 100, ...options };
    for (const name of ['timeout', 'processStartupTimeoutMs', 'flushBudget', 'turnTimeoutMs', 'bootstrapTimeoutMs'] as const) {
      const value = this.#options[name];
      if (value !== undefined && (!Number.isSafeInteger(value) || value < 1)) throw new TypeError(`${name} must be a positive safe integer`);
    }
    if (options.nowMs !== undefined && (!Number.isSafeInteger(options.nowMs) || options.nowMs < 0)) throw new TypeError('nowMs must be a nonnegative safe integer');
    this.#handlers = new Map(Object.entries(options.host ?? {}));
    const binary = resolveTestBinary(options.binaryPath);
    const launch = process.platform === 'win32' && /\.(?:c?js)$/i.test(binary)
      ? { command: process.execPath, args: [binary] }
      : { command: binary, args: [] };
    this.#child = spawn(launch.command, launch.args, { stdio: ['pipe', 'pipe', 'pipe'], windowsHide: true });
    // Every rejection is also consumed by startup, RPC callers or dispose.
    this.#ready.promise.catch(() => {});
    this.#child.stdout.on('data', chunk => this.#receive(chunk));
    this.#child.stderr.on('data', chunk => { this.#stderr = (this.#stderr + chunk).slice(-65536); });
    this.#child.on('error', error => this.#fail(error));
    this.#child.stdin.on('error', error => this.#fail(error));
    this.#child.on('close', (code, signal) => {
      this.#closed = true;
      const error = new ContainerError('ERR_PROCESS_EXIT', `Test host exited (${code ?? signal}). ${this.#stderr}`);
      this.#fail(error);
      this.#exit.resolve({ code, signal });
    });
    if (options.signal) {
      this.#abortListener = () => { this.dispose().catch(() => {}); };
      options.signal.addEventListener('abort', this.#abortListener, { once: true });
    }
    this.clock = Object.freeze({ advanceBy: ms => this.#operation(async () => {
      if (!Number.isSafeInteger(ms) || ms < 0) throw new TypeError('clock advance must be a nonnegative safe integer');
      await this.#rpc('advance', { ms });
      this.#options.nowMs = (this.#options.nowMs ?? 1_700_000_000_000) + ms;
      await this.#flush();
    }) });
  }

  #handshaken = false; #startupTermination = false;

  async ready() {
    await timed(this.#ready.promise, this.#options.processStartupTimeoutMs, 'Test host startup timed out', 'ERR_STARTUP_TIMEOUT');
    if (this.#options.signal?.aborted) throw this.#options.signal.reason;
    return this;
  }

  #fail(error: unknown) {
    this.#ready.reject(error);
    for (const request of this.#pending.values()) request.reject(error);
    this.#pending.clear();
  }

  #receive(chunk: Buffer) {
    this.#buffer += this.#decoder.write(chunk);
    let newline;
    while ((newline = this.#buffer.indexOf('\n')) >= 0) {
      const line = this.#buffer.slice(0, newline);
      this.#buffer = this.#buffer.slice(newline + 1);
      try {
        if (Buffer.byteLength(line) > MAX_MESSAGE) throw new Error('RPC response exceeds 8 MiB');
        const message = JSON.parse(line) as { protocolVersion?: number; engine?: string; testing?: boolean; id: number; events?: RuntimeEvent[]; error?: {code: string; message: string}; result: unknown };
        if (message.protocolVersion) {
          if (message.protocolVersion !== 1 || message.engine !== 'quickjs' || message.testing !== true) throw new Error('Incompatible test host; real QuickJS is required');
          this.#handshaken = true;
          this.#ready.resolve();
          continue;
        }
        const pending = this.#pending.get(message.id);
        if (!pending) throw new Error('Unexpected RPC response identity');
        this.#pending.delete(message.id);
        for (const event of message.events ?? []) this.#event(event);
        if (message.error) {
          let error: unknown = new ContainerError(message.error.code, message.error.message);
          try { this.#assertDiagnostics(); } catch (diagnostic) { error = diagnostic; }
          pending.reject(error);
        }
        else pending.resolve(message.result);
      } catch (error) { this.#fail(error); this.#child.kill(); }
    }
    if (Buffer.byteLength(this.#buffer) > MAX_MESSAGE) { this.#fail(new Error('RPC response exceeds 8 MiB')); this.#child.kill(); }
  }

  #event(event: RuntimeEvent) {
    if (event.type === 'hostCall') {
      const controller = new AbortController();
      const record = { controller, promise: Promise.resolve(), event, completing: false };
      this.#calls.set(event.callId, record);
      if (this.#closing) controller.abort(new ContainerError('ERR_CLOSED', 'Container disposed'));
      record.promise = this.#handleCall(event, controller.signal).finally(() => {
        if (this.#calls.get(event.callId) === record) this.#calls.delete(event.callId);
      });
      record.promise.catch(() => {});
    } else if (event.type === 'hostCallCancelled') {
      this.#calls.get(event.callId)?.controller.abort(new ContainerError('ERR_CANCELLED', 'Guest cancelled host call'));
    } else if (event.type === 'error') {
      const errors = event.error?.errors ?? [event.error?.error ?? event.error ?? {}];
      for (const error of errors) this.#diagnostics.push({ ...event, error });
    } else if (event.type === 'console') this.#diagnostics.push(event);
  }

  async #handleCall(event: HostEvent, signal: AbortSignal) {
    let result: unknown, failure: ErrorDetail | undefined;
    try {
      const handler = this.#handlers.get(event.method);
      if (!handler) throw new ContainerError('ERR_UNMATCHED_MOCK', `No host mock matched ${event.method}: ${JSON.stringify(event.payload)}`);
      result = typeof handler === 'function' ? await handler(event.payload, { signal, callId: event.callId, api: event.method }) : handler;
    } catch (error) {
      if (signal.aborted || this.#closing) return;
      failure = errorDetail(error);
      this.#diagnostics.push({ type: 'error', error: { code: failure.code ?? 'ERR_HOST_MOCK', message: failure.message ?? String(error) } });
    }
    if (signal.aborted || this.#closing || this.#closed) return;
    const record = this.#calls.get(event.callId);
    if (record) record.completing = true;
    try {
      await this.#rpc('complete', { callId: event.callId, hostApi: event.context != null,
        ...(failure ? { error: { code: 'unsupported', message: failure.message ?? String(failure), retryable: false } } : { result: result ?? null }) });
    } catch (error) {
      if (!signal.aborted && !this.#closing) this.#diagnostics.push({ type: 'error', error: errorDetail(error) });
    }
  }

  async #rpc<T = unknown>(method: string, params: Record<string, unknown> = {}): Promise<T> {
    if (this.#closed) throw new ContainerError('ERR_CLOSED', 'Container was disposed');
    const id = ++this.#sequence;
    const request = deferred<unknown>();
    const encoded = JSON.stringify({ id, method, params }) + '\n';
    if (Buffer.byteLength(encoded) > MAX_MESSAGE) throw new RangeError('RPC request exceeds 8 MiB');
    this.#pending.set(id, request);
    this.#child.stdin.write(encoded);
    try { return await timed(request.promise, this.#options.timeout, `${method} timed out`, 'ERR_RPC_TIMEOUT') as T; }
    catch (error) {
      if (error instanceof ContainerError && error.code === 'ERR_RPC_TIMEOUT') { this.#child.kill('SIGKILL'); this.#fail(error); }
      throw error;
    } finally { this.#pending.delete(id); }
  }

  #operation<T>(operation: () => T | Promise<T>): Promise<T> {
    const pending = this.#queue.then(async () => {
      if (this.#closing || this.#closed) throw new ContainerError('ERR_CLOSED', 'Container was disposed');
      return operation();
    });
    this.#queue = pending.then(() => {}, () => {});
    return pending;
  }

  #assertDiagnostics() {
    const errors = this.#diagnostics.slice(this.#checked).filter(event => event.type === 'error' || (event.level === 'error' && this.#options.failOnConsoleError !== false));
    this.#checked = this.#diagnostics.length;
    if (errors.length) throw new ContainerError('ERR_GUEST', errors.map(event => event.error?.message ?? event.message).join('\n'));
  }

  async #flush(): Promise<FlushResult> {
    for (let turn = 0; turn < this.#options.flushBudget; turn++) {
      // Let completed host promises enqueue their RPCs. Unresolved host work
      // belongs to the caller; it must not prevent navigation or cancellation.
      await new Promise(resolve => setImmediate(resolve));
      const result = await this.#rpc<{ timersReady: boolean }>('tick');
      this.#assertDiagnostics();
      if (!result.timersReady && ![...this.#calls.values()].some(record => record.completing)) {
        return { pendingHostCalls: [...this.#calls.values()].filter(record => !record.controller.signal.aborted).map(record => ({ callId: record.event.callId, api: record.event.method })) };
      }
    }
    throw new ContainerError('ERR_NOT_QUIESCENT', `Runtime did not settle after ${this.#options.flushBudget} turns (${this.#calls.size} host calls, ready timers may remain)`);
  }

  flush() { return this.#operation(() => this.#flush()); }
  diagnostics() { return structuredClone(this.#diagnostics); }
  mock(api: string, handler: HostHandler | Record<string, unknown>) {
    if (this.#loaded && api !== 'wx.request' && !this.#handlers.has(api)) throw new Error('Declare mock APIs before renderPage');
    this.#handlers.set(api, handler);
    return this;
  }
  renderPage(route: string, options: Record<string, unknown> = {}) {
    return this.#operation(async () => {
      if (!this.#options.pack) throw new TypeError('A portable pack is required; use packArtifact or the Vitest artifact plugin');
      const handle = await this.#rpc<HandleIdentity>('load', { packPath: this.#options.pack, route, options,
        testing: { nowMs: this.#options.nowMs ?? 1_700_000_000_000, apis: [...this.#handlers.keys()], syncValues: this.#options.syncValues ?? {},
          ...(this.#options.compatibilityVersion === undefined ? {} : { compatibilityVersion: this.#options.compatibilityVersion }),
          turnTimeoutMs: this.#options.turnTimeoutMs ?? 1000, bootstrapTimeoutMs: this.#options.bootstrapTimeoutMs ?? 5000 } });
      this.#loaded = true;
      await this.#flush();
      return new PageHandle(this, handle);
    });
  }
  async renderComponent(path: string, options: ComponentOptions = {}) {
    return this.#operation(async () => {
      const { componentArtifact } = await import('./artifact.ts');
      if (!this.#options.artifact) throw new TypeError('renderComponent requires the compiled artifact descriptor');
      const artifact = await componentArtifact(this.#options.artifact, path, options);
      this.#ownedArtifacts.add(artifact);
      const handle = await this.#rpc<HandleIdentity>('load', { packPath: artifact.packPath, route: '__container_test__/index',
        testing: { nowMs: this.#options.nowMs ?? 1_700_000_000_000, apis: [...this.#handlers.keys()], syncValues: this.#options.syncValues ?? {},
          ...(this.#options.compatibilityVersion === undefined ? {} : { compatibilityVersion: this.#options.compatibilityVersion }),
          turnTimeoutMs: this.#options.turnTimeoutMs ?? 1000, bootstrapTimeoutMs: this.#options.bootstrapTimeoutMs ?? 5000 } });
      this.#loaded = true;
      await this.#flush();
      const receiver = await this.#rpc<string>('component', { ...handle });
      return new ComponentHandle(this, { ...handle, receiver }, Object.keys(options.properties ?? {}));
    });
  }
  #navigate(method: string, params: Record<string, unknown>) { return this.#operation(async () => {
    const handle = await this.#rpc<HandleIdentity>(method, params);
    await this.#flush();
    return new PageHandle(this, handle);
  }); }
  navigateTo(route: string, query: Record<string, unknown> = {}) { return this.#navigate('navigateTo', { route, query }); }
  redirectTo(route: string, query: Record<string, unknown> = {}) { return this.#navigate('redirectTo', { route, query }); }
  navigateBack() { return this.#navigate('navigateBack', {}); }
  currentPage() { return this.#operation(async () => new PageHandle(this, await this.#rpc<HandleIdentity>('currentPage'))); }
  lifecycle(visible: boolean) { return this.#operation(async () => { await this.#rpc('lifecycle', { visible }); await this.#flush(); }); }
  /** @internal Handles always send their original session/page identity. */
  _handle<T = unknown>(method: string, identity: HandleIdentity, params: Record<string, unknown> = {}, flush = false): Promise<T> { return this.#operation(async () => {
    const result = await this.#rpc<T>(method, { ...params, ...identity });
    if (flush) await this.#flush();
    return result;
  }); }
  dispose() {
    return this.#closing ??= this.#dispose();
  }
  async #dispose() {
    const errors = [];
    if (this.#abortListener) this.#options.signal?.removeEventListener('abort', this.#abortListener);
    for (const record of this.#calls.values()) record.controller.abort(new ContainerError('ERR_CLOSED', 'Container disposed'));
    try { await timed(this.#queue, this.#options.timeout, 'Pending operation did not stop'); } catch (error) { errors.push(error); }
    if (!this.#closed && this.#handshaken) {
      try { await this.#rpc('close'); } catch (error) { errors.push(error); }
    } else if (!this.#closed) {
      this.#startupTermination = true;
      this.#child.kill('SIGKILL');
    }
    this.#child.stdin.end();
    try {
      const result = await timed(this.#exit.promise, this.#options.timeout, 'Test host failed to exit');
      if (result.code !== 0 && !(this.#startupTermination && result.signal === 'SIGKILL')) errors.push(new ContainerError('ERR_CLEANUP', `Test host exited with ${result.code ?? result.signal}: ${this.#stderr}`));
    } catch (error) {
      errors.push(error);
      this.#child.kill('SIGKILL');
      await this.#exit.promise;
    }
    try { await timed(Promise.allSettled([...this.#calls.values()].map(record => record.promise)), this.#options.timeout, 'Host mock cleanup did not settle'); } catch (error) { errors.push(error); }
    const { disposeArtifact } = await import('./artifact.ts');
    for (const artifact of this.#ownedArtifacts) { try { await disposeArtifact(artifact); } catch (error) { errors.push(error); } }
    this.#ownedArtifacts.clear();
    try { this.#assertDiagnostics(); } catch (error) { errors.push(error); }
    if (errors.length) throw new AggregateError(errors, 'Container cleanup failed');
  }
  async [Symbol.asyncDispose]() { await this.dispose(); }
}

export class PageHandle {
  #container: Container; #identity: HandleIdentity & { identity?: string; revision?: string }; #subject: string | undefined;
  readonly route: string;
  constructor(container: Container, identity: HandleIdentity, subject?: string) { this.#container = container; this.#identity = identity; this.#subject = subject; this.route = identity.route; }
  async data<T = unknown>(path?: string): Promise<T> {
    const data = await this.#container._handle('data', this.#identity);
    return dataAtPath(data, path) as T;
  }
  async callMethod<T = unknown>(method: string, ...args: unknown[]): Promise<T> {
    const result = await this.#container._handle<{ present: boolean; value?: T }>('callMethod', this.#identity, { method, args }, true);
    return (result.present ? result.value : undefined) as T;
  }
  async query(selector: string): Promise<NodeHandle> {
    const nodes = await this.queryAll(selector);
    if (!nodes.length) throw new ContainerError('ERR_NODE_NOT_FOUND', `No node matched ${selector}`);
    return nodes[0]!;
  }
  async queryAll(selector: string): Promise<NodeHandle[]> {
    const nodes = await this.#container._handle<NodeSnapshot[]>('query', this.#identity, { selector: this.#subject && selector === ':subject' ? this.#subject : selector, all: true });
    return nodes.map(node => new NodeHandle(this.#container, this.#identity, node));
  }
}

export class ComponentHandle extends PageHandle {
  #container: Container; #identity: HandleIdentity & { identity?: string; revision?: string }; #host: PageHandle; #properties: Set<string>;
  constructor(container: Container, identity: HandleIdentity, properties: string[]) {
    super(container, identity, '#subject');
    this.#container = container; this.#identity = identity;
    const { receiver, ...page } = identity;
    this.#host = new PageHandle(container, page);
    this.#properties = new Set(properties);
  }
  override async data<T = unknown>(path?: string): Promise<T> {
    const data = await this.#container._handle('componentData', this.#identity);
    return dataAtPath(data, path) as T;
  }
  async setProperties(properties: Record<string, unknown>) {
    for (const name of Object.keys(properties)) if (!this.#properties.has(name)) throw new TypeError(`Declare property ${name} in renderComponent before updating it`);
    await this.#host.callMethod('__setProperties', properties);
  }
  emitted(): Promise<Array<{name: string; detail: unknown}>>;
  emitted<T = unknown>(name: string): Promise<T[]>;
  async emitted(name?: string): Promise<unknown[]> {
    const events = await this.#host.data<Array<{name: string; detail: unknown}>>('__emitted');
    return name === undefined ? events : events.filter(event => event.name === name).map(event => event.detail);
  }
}

export class NodeHandle {
  #container: Container; #identity: HandleIdentity & { identity?: string; revision?: string };
  readonly snapshot: Readonly<NodeSnapshot>;
  constructor(container: Container, page: HandleIdentity, node: NodeSnapshot) { this.#container = container; this.#identity = { ...page, identity: node.identity, revision: node.revision }; this.snapshot = Object.freeze(node); }
  trigger(type: string, detail: unknown = {}) { return this.#container._handle<void>('trigger', this.#identity, { type, detail }, true); }
  tap() { return this.trigger('tap'); }
  input(value: string) { return this.trigger('input', { value }); }
  get text() { return this.snapshot.text; }
}

export async function createContainer(options: ContainerOptions = {}): Promise<Container> {
  const container = new Container(options);
  try { return await container.ready(); }
  catch (error) {
    try { await container.dispose(); } catch (cleanup) { throw new AggregateError([error, cleanup], 'Container startup and cleanup failed'); }
    throw error;
  }
}
