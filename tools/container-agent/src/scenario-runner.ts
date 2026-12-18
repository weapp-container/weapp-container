// @ts-nocheck
import { randomUUID } from 'node:crypto'
import { access, mkdir } from 'node:fs/promises'
import { dirname, join, resolve, sep, relative, isAbsolute } from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'
import { AgentError } from './errors.ts'
import { prepareChromium } from './browser-install.ts'

const PACKAGE_ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..')
const REPOSITORY_ROOT = resolve(PACKAGE_ROOT, '../..')
function now() { return new Date().toISOString() }
function exists(path) { return access(path).then(() => true).catch(() => false) }
function inside(root, target) {
  const suffix = relative(resolve(root), resolve(target))
  return suffix === '' || (suffix !== '..' && !suffix.startsWith(`..${sep}`) && !isAbsolute(suffix))
}
function sleep(ms, signal) {
  if (!signal) return new Promise(resolvePromise => setTimeout(resolvePromise, ms))
  if (signal.aborted) return Promise.reject(signal.reason ?? new AgentError('ERR_CANCELLED', 'Operation cancelled'))
  return new Promise((resolvePromise, rejectPromise) => {
    const finish = callback => value => { clearTimeout(timer); signal.removeEventListener('abort', abort); callback(value) }
    const resolveTimer = finish(resolvePromise), rejectTimer = finish(rejectPromise)
    const abort = () => rejectTimer(signal.reason ?? new AgentError('ERR_CANCELLED', 'Operation cancelled'))
    const timer = setTimeout(resolveTimer, ms); signal.addEventListener('abort', abort, { once: true })
  })
}

async function loadPlaywright(root) {
  const candidates = [
    process.env.WEAPP_CONTAINER_PLAYWRIGHT_MODULE,
    join(PACKAGE_ROOT, 'node_modules/playwright/index.mjs'),
    join(REPOSITORY_ROOT, 'vendor/weapp-vite/node_modules/playwright/index.mjs'),
    join(root, 'node_modules/playwright/index.mjs'),
  ].filter(Boolean)
  for (const candidate of candidates) {
    if (await exists(candidate)) return { playwright: await import(pathToFileURL(candidate).href), cli: join(dirname(candidate), 'cli.js') }
  }
  throw new AgentError('ERR_BROWSER_UNAVAILABLE', 'Playwright is unavailable. Set WEAPP_CONTAINER_PLAYWRIGHT_MODULE or install playwright in the project.', { status: 'blocked' })
}

async function browserLaunch(root, browserOptions = {}) {
  const { playwright, cli } = await loadPlaywright(root)
  if (browserOptions.headless !== undefined && typeof browserOptions.headless !== 'boolean') {
    throw new AgentError('ERR_SCENARIO_INVALID', 'browser.headless must be a boolean')
  }
  const launchOptions = { headless: browserOptions.headless ?? true, handleSIGINT: false, handleSIGTERM: false }
  const executablePath = browserOptions.executablePath ?? process.env.WEAPP_CONTAINER_BROWSER_EXECUTABLE_PATH
  if (executablePath) launchOptions.executablePath = executablePath
  else {
    const systemChrome = process.platform === 'darwin'
      ? '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome'
      : process.platform === 'win32'
        ? 'C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe'
        : '/usr/bin/google-chrome'
    if (await exists(systemChrome)) launchOptions.channel = 'chrome'
  }
  if (!launchOptions.executablePath && !launchOptions.channel && typeof playwright.chromium.executablePath === 'function') {
    await prepareChromium(playwright.chromium.executablePath(), cli)
  }
  try {
    return await playwright.chromium.launch(launchOptions)
  } catch (error) {
    throw new AgentError('ERR_BROWSER_UNAVAILABLE', `Could not launch Chromium: ${error.message}. Install a browser with npx playwright install chromium or set WEAPP_CONTAINER_BROWSER_EXECUTABLE_PATH.`, { cause: error, status: 'blocked' })
  }
}

async function browserProperty(locator, property, attributeName) {
  if (property === 'text' || property === 'textContent') return locator.textContent()
  if (property === 'value') return locator.inputValue()
  if (property === 'count') return locator.count()
  if (property === 'visible') return locator.isVisible()
  if (property === 'enabled') return locator.isEnabled()
  if (property === 'attribute') {
    if (typeof attributeName !== 'string' || !attributeName) throw new AgentError('ERR_SCENARIO_INVALID', 'Browser attribute property requires an attribute name')
    return locator.getAttribute(attributeName)
  }
  throw new AgentError('ERR_SCENARIO_INVALID', `Unsupported browser locator property: ${property}`)
}

function scenarioArtifactPath(root, artifactRoot, value) {
  const target = resolve(artifactRoot, value ?? 'screenshot.png')
  if (!inside(root, target) || !inside(artifactRoot, target)) throw new AgentError('ERR_PATH_OUTSIDE_PROJECT', `Browser artifact path is outside the artifact directory: ${value ?? 'screenshot.png'}`)
  return target
}

async function runBrowserStep(browserState, step, root, artifactRoot, timeoutMs) {
  const page = browserState.page
  page.setDefaultTimeout(timeoutMs)
  const selector = step.selector
  if (step.frame !== undefined && (typeof step.frame !== 'string' || !step.frame.trim())) {
    throw new AgentError('ERR_SCENARIO_INVALID', 'Browser frame requires a non-empty selector')
  }
  const scope = step.frame ? page.frameLocator(step.frame) : page
  const locator = selector ? scope.locator(selector) : null
  if (step.action === 'goto') {
    const targetUrl = new URL(step.url ?? '/', browserState.baseUrl)
    if (targetUrl.origin !== new URL(browserState.baseUrl).origin) throw new AgentError('ERR_SCENARIO_URL', 'Browser navigation must stay on the local preview origin')
    const target = targetUrl.toString()
    await page.goto(target, { waitUntil: step.waitUntil ?? 'domcontentloaded' })
    return { action: step.action, url: page.url() }
  }
  if (step.action === 'click') {
    if (!locator) throw new AgentError('ERR_SCENARIO_INVALID', 'Browser click requires selector')
    await locator.click()
    return { action: step.action, selector }
  }
  if (step.action === 'fill') {
    if (!locator) throw new AgentError('ERR_SCENARIO_INVALID', 'Browser fill requires selector')
    await locator.fill(String(step.value ?? ''))
    return { action: step.action, selector, value: String(step.value ?? '') }
  }
  if (step.action === 'press') {
    if (!locator || typeof step.key !== 'string') throw new AgentError('ERR_SCENARIO_INVALID', 'Browser press requires selector and key')
    await locator.press(step.key)
    return { action: step.action, selector, key: step.key }
  }
  if (step.action === 'wait') {
    if (locator) await locator.waitFor({ state: step.state ?? 'visible' })
    else await page.waitForTimeout(Number(step.ms ?? 100))
    return { action: step.action, selector: selector ?? null }
  }
  if (step.action === 'locator') {
    if (!locator) throw new AgentError('ERR_SCENARIO_INVALID', 'Browser locator requires selector')
    const property = step.property ?? 'text'
    return { action: step.action, selector, property, value: await browserProperty(locator, property, step.name) }
  }
  if (step.action === 'screenshot') {
    const path = scenarioArtifactPath(root, artifactRoot, step.path)
    await mkdir(dirname(path), { recursive: true })
    await page.screenshot({ path, fullPage: step.fullPage ?? true })
    return { action: step.action, path, url: page.url() }
  }
  throw new AgentError('ERR_SCENARIO_UNSUPPORTED', `Unsupported browser action: ${step.action}`)
}

export async function runScenario(preview, scenario = {}, options = {}) {
  const steps = Array.isArray(scenario.steps) ? scenario.steps : []
  const results = []
  const scenarioLeases = new Set()
  const root = resolve(options.projectRoot ?? process.cwd())
  const artifactRoot = resolve(options.artifactRoot ?? join(root, '.weapp-container', 'agent', 'artifacts', options.jobId ?? randomUUID()))
  let browserState
  const assertExpected = (value, expected, index) => {
    if (expected === undefined) return
    const matches = (actual, wanted) => {
      if (wanted && typeof wanted === 'object') {
        if (!actual || typeof actual !== 'object') return false
        return Object.entries(wanted).every(([key, expectedValue]) => matches(actual[key], expectedValue))
      }
      return Object.is(actual, wanted)
    }
    if (!matches(value, expected)) throw new AgentError('ERR_SCENARIO_ASSERTION', `Scenario step ${index} assertion failed`, { cause: { actual: value, expected } })
  }
  try {
  for (const [index, step] of steps.entries()) {
    if (!step || typeof step.op !== 'string') throw new AgentError('ERR_SCENARIO_INVALID', `Scenario step ${index} requires an op`)
    if (step.op === 'state') {
      const value = await preview.request('/api/state'); assertExpected(value, step.expect, index); results.push({ index, op: step.op, value })
    } else if (step.op === 'snapshot') {
      const value = await preview.request('/api/snapshot'); assertExpected(value, step.expect, index); results.push({ index, op: step.op, value })
    } else if (step.op === 'bridge') {
      const state = await preview.request('/api/state')
      if (state.status !== 'ready' || typeof state.sessionId !== 'string') throw new AgentError('ERR_SCENARIO_RUNTIME_NOT_READY', 'Simulator runtime is not ready for bridge requests')
      const input = step.request ?? {}
      const messages = (Array.isArray(input.messages) ? input.messages : [input]).map(message => structuredClone(message))
      const requestIds = messages.map(message => {
        if (!message || typeof message.op !== 'string') throw new AgentError('ERR_SCENARIO_INVALID', `Scenario step ${index} bridge request requires an op`)
        if (message.sessionId && message.sessionId !== state.sessionId) throw new AgentError('ERR_SCENARIO_SESSION', 'Bridge request belongs to a different simulator session')
        message.protocolVersion ??= '1.0'
        message.sessionId = state.sessionId
        message.requestId ??= randomUUID()
        message.kind ??= 'request'
        message.payload ??= {}
        return message.requestId
      })
      const requiresPreviewFence = messages.some(message => message.op.startsWith('view.'))
      const scenarioClientId = step.clientId ?? scenario.clientId ?? `container-agent-${randomUUID().slice(0, 12)}`
      const lease = requiresPreviewFence
        ? await ensureScenarioLease(preview, state, scenarioClientId, step.timeoutMs ?? 10_000, options.signal)
        : { state, fence: null, created: false }
      if (lease.created) scenarioLeases.add(scenarioClientId)
      if (requiresPreviewFence) {
        for (const message of messages) {
          if (message.preview && JSON.stringify(message.preview) !== JSON.stringify(lease.fence)) {
            throw new AgentError('ERR_SCENARIO_PREVIEW_FENCE', `Scenario step ${index} contains a preview fence that does not match the current lease`)
          }
          delete message.preview
        }
      }
      const request = Array.isArray(input.messages)
        ? { ...input, messages, ...(lease.fence ? { preview: lease.fence } : {}) }
        : { ...messages[0], ...(lease.fence ? { preview: lease.fence } : {}) }
      let queued
      const trigger = () => preview.request('/api/bridge', { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(request) }).then(value => { queued = value; return value })
      const value = await waitForBridgeEvent(preview, messages, state.sessionId, step.timeoutMs ?? 10_000, trigger, options.signal)
      if (!queued?.queued && !queued?.messages) throw new AgentError('ERR_SCENARIO_BRIDGE', 'Bridge request did not produce a simulator receipt', { cause: queued })
      if (!step.expect && value?.messages && value.messages.some(message => message.kind === 'response' && (message.payload?.ok === false || message.payload?.error?.code))) {
        throw new AgentError('ERR_SCENARIO_BRIDGE_REJECTED', 'Simulator rejected the bridge request', { cause: value })
      }
      assertExpected(value, step.expect, index); results.push({ index, op: step.op, requestIds, value })
    } else if (step.op === 'wait') {
      const waitedMs = Number(step.ms ?? 100)
      await sleep(waitedMs, options.signal)
      results.push({ index, op: step.op, waitedMs })
    } else if (step.op === 'browser') {
      if (!browserState) {
        const status = await preview.status()
        if (!status.url) throw new AgentError('ERR_PREVIEW_UNAVAILABLE', 'Preview is not running')
        browserState = { browser: await browserLaunch(root, scenario.browser), context: null, page: null, baseUrl: status.url }
        const viewport = scenario.browser?.viewport
        if (viewport && (!Number.isInteger(viewport.width) || !Number.isInteger(viewport.height) || viewport.width < 1 || viewport.height < 1)) {
          throw new AgentError('ERR_SCENARIO_INVALID', 'browser.viewport requires positive integer width and height')
        }
        browserState.context = await browserState.browser.newContext({ viewport: viewport ?? { width: 1280, height: 720 } })
        browserState.page = await browserState.context.newPage()
        await browserState.page.goto(status.url, { waitUntil: 'domcontentloaded' })
      }
      const value = await runBrowserStep(browserState, step, root, artifactRoot, step.timeoutMs ?? scenario.timeoutMs ?? 10_000)
      assertExpected(value, step.expect, index)
      results.push({ index, op: step.op, value })
    }
    else throw new AgentError('ERR_SCENARIO_UNSUPPORTED', `Unsupported scenario operation: ${step.op}`)
  }
  return { schemaVersion: 1, name: scenario.name ?? 'unnamed', status: 'passed', steps: results, finishedAt: now() }
  } finally {
    if (browserState) await browserState.browser.close().catch(() => {})
    for (const clientId of scenarioLeases) {
      const state = await preview.request('/api/state').catch(() => null)
      if (state?.preview?.ownerClientId !== clientId) continue
      await preview.request('/api/preview', {
        method: 'POST',
        headers: { 'content-type': 'application/json' },
        body: JSON.stringify({ version: '1.0', requestId: `agent-release-${randomUUID()}`, clientId, op: 'release', epoch: state.preview.epoch }),
      }).catch(() => {})
    }
  }
}

async function ensureScenarioLease(preview, state, clientId, timeoutMs, signal) {
  if (!/^[A-Za-z0-9._:-]{1,128}$/.test(clientId)) throw new AgentError('ERR_SCENARIO_PREVIEW_CLIENT', `Invalid scenario preview client id: ${clientId}`)
  const currentOwner = state.preview?.ownerClientId
  if (currentOwner && currentOwner !== clientId) throw new AgentError('ERR_SCENARIO_PREVIEW_BUSY', `Preview is owned by ${currentOwner}`)
  if (currentOwner !== clientId) {
    await preview.request('/api/preview', {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ version: '1.0', requestId: `agent-connect-${randomUUID()}`, clientId, op: 'connect' }),
      signal,
    })
  }
  const ready = await waitForState(preview, value => value.status === 'ready' && value.preview?.ownerClientId === clientId, timeoutMs, signal, 'ERR_SCENARIO_PREVIEW_TIMEOUT')
  const authority = ready.viewAuthority ?? {}
  const epoch = ready.preview?.epoch
  if (typeof epoch !== 'string') throw new AgentError('ERR_SCENARIO_PREVIEW_FENCE', 'Simulator did not expose a preview epoch')
  return {
    state: ready,
    created: currentOwner !== clientId,
    fence: {
      clientId,
      epoch,
      ...(typeof authority.revision === 'string' ? { requestRevision: authority.revision } : {}),
    },
  }
}

async function waitForState(preview, predicate, timeoutMs, signal, timeoutCode) {
  const deadline = Date.now() + timeoutMs
  while (Date.now() < deadline) {
    if (signal?.aborted) throw signal.reason ?? new AgentError('ERR_CANCELLED', 'Scenario cancelled')
    const state = await preview.request('/api/state', { signal })
    if (predicate(state)) return state
    await sleep(100, signal)
  }
  throw new AgentError(timeoutCode, `Simulator did not reach the expected state within ${timeoutMs}ms`)
}

async function waitForBridgeEvent(preview, requests, sessionId, timeoutMs, trigger, externalSignal) {
  const status = await preview.status()
  if (!status.url) throw new AgentError('ERR_PREVIEW_UNAVAILABLE', 'Preview is not running')
  const timeoutController = new AbortController()
  const signal = externalSignal ? AbortSignal.any([externalSignal, timeoutController.signal]) : timeoutController.signal
  const timer = setTimeout(() => timeoutController.abort(), timeoutMs)
  try {
    const response = await fetch(new URL('/api/events', status.url), { signal })
    if (!response.ok || !response.body) throw new AgentError('ERR_SCENARIO_EVENTS', `Event stream HTTP ${response.status}`)
    await trigger()
    const reader = response.body.getReader()
    const decoder = new TextDecoder()
    let buffer = ''
    while (true) {
      const { value, done } = await reader.read()
      if (done) break
      buffer += decoder.decode(value, { stream: true })
      const events = buffer.split('\n\n'); buffer = events.pop() ?? ''
      for (const event of events) {
        const type = event.match(/^event:[ \t]*(\S[^\r\n]*)$/m)?.[1]
        const data = event.match(/^data:[ \t]*(\S[^\r\n]*)$/m)?.[1]
        if (type !== 'bridge' || !data) continue
        let payload; try { payload = JSON.parse(data) } catch { continue }
        const messages = Array.isArray(payload?.messages) ? payload.messages : [payload]
        const responses = requests.every(request => messages.some(message =>
          message?.kind === 'response' && message?.requestId === request.requestId
          && message?.sessionId === sessionId && message?.op === request.op,
        ))
        if (responses) return payload
      }
    }
    throw new AgentError('ERR_SCENARIO_EVENTS', `Bridge response event not observed for requests ${requests.map(request => request.requestId).join(', ')}`)
  } catch (error) {
    if (externalSignal?.aborted) throw externalSignal.reason ?? new AgentError('ERR_CANCELLED', 'Scenario cancelled')
    if (timeoutController.signal.aborted) throw new AgentError('ERR_SCENARIO_TIMEOUT', `Timed out waiting for bridge requests ${requests.map(request => request.requestId).join(', ')}`)
    throw error
  } finally { clearTimeout(timer); timeoutController.abort() }
}
