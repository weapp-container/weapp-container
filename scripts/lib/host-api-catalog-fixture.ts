import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const { apis } = JSON.parse(readFileSync(new URL('../../crates/container-runtime/src/host-api-catalog.json', import.meta.url), 'utf8'))

export function catalogApi(name: string) {
  const api = apis.find(entry => entry.name === name)
  assert.ok(api, `Missing host API catalog entry: ${name}`)
  return api
}

export function assertRuntimeSubscription(event: string) {
  const on = catalogApi(`wx.on${event}`)
  const off = catalogApi(`wx.off${event}`)
  for (const api of [on, off]) {
    assert.equal(api.owner, 'runtime', api.name)
    assert.equal(api.kind, 'subscription', api.name)
    assert.equal(api.event, event, api.name)
    assert.equal(api.counterpart, api === on ? off.name : on.name, api.name)
  }
  return { on, off }
}
