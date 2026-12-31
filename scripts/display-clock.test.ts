import assert from 'node:assert/strict'
import test from 'node:test'
import { createAppServiceTestRealm } from './app-service-test-realm.ts'

// Exercise both production guest bootstraps. Only the optional third argument
// represents the owner's observation of a display callback; wall time alone
// must not make a frame eligible while that owner is attached.
function fixture(engine) {
  const epoch = 1_800_000_000_000
  const r = createAppServiceTestRealm(engine, {
    Date: class extends Date { static now() { return epoch } },
  })
  r.run('globalThis.trace = []')
  function poll(ms, tick, budget = 1000) {
    r.run(`__container_timer_begin(${epoch + ms}, ${budget}, ${tick}); while (__container_timer_task()) {}`)
    return r.json('__container_timer_end()')
  }
  return { ...r, poll }
}

for (const engine of ['quickjs', 'v8']) {
  test(`${engine}: display refresh gates RAF only; callbacks can cancel and re-arm`, () => {
    const r = fixture(engine)
    const ids = r.json(`(() => {
      const first = __container_schedule_frame(t => {
        trace.push(t); __container_cancel_frame(cancelled);
        __container_schedule_frame(() => trace.push('next'));
      });
      const cancelled = __container_schedule_frame(() => trace.push('cancelled'));
      const last = __container_schedule_frame(t => trace.push(t));
      const timer = setTimeout(() => trace.push('timer'), 1);
      return {first, last, timer};
    })()`)
    assert.deepEqual(r.poll(500, false), [ids.timer, { framePending: true, frameTasks: 0 }])
    assert.deepEqual(r.json('trace'), ['timer'])
    assert.deepEqual(r.poll(501, true), [ids.first, ids.last, { framePending: true, frameTasks: 2 }])
    const trace = r.json('trace')
    assert.equal(trace.length, 3)
    assert.ok(Number.isFinite(trace[1]))
    assert.equal(trace[1], trace[2])
    assert.deepEqual(r.poll(502, false), [{ framePending: true, frameTasks: 0 }])
    assert.deepEqual(r.poll(503, true).at(-1), { framePending: false, frameTasks: 1 })
    assert.deepEqual(r.json('trace'), [...trace, 'next'])
    assert.deepEqual(r.poll(504, false), [])
  })

  test(`${engine}: fallback and virtual clock retain pending frames and ordinary timer IDs`, () => {
    const r = fixture(engine)
    const id = r.run(`__container_schedule_frame(() => trace.push('fallback'))`)
    assert.deepEqual(r.poll(5), [])
    assert.deepEqual(r.poll(500, false), [{ framePending: true, frameTasks: 0 }])
    assert.deepEqual(r.poll(501), [id])
    assert.deepEqual(r.json('trace'), ['fallback'])
    assert.deepEqual(r.poll(502, true), [])
  })

  test(`${engine}: an owned page Canvas waits for display and retires on unload`, async () => {
    const r = fixture(engine)
    r.transports.installHostEnvironment({ kind: 'capabilities', capabilities: {
      'wx.createCanvasContext': 'full', 'wx.canvas.draw': 'full',
    } })
    r.transports.dispatchLifecycleNotification('session', {})
    r.transports.installHostEnvironment({ kind: 'dom-query', enabled: true })
    r.run(`Page({}); __container_set_current_pages([0], [{index:0, instanceId:11, route:'pages/first'}]);
      const owner = __container_page_instances['11'];
      const request = wx.createSelectorQuery().in(owner).select('#stage').fields({node:true,size:true}).exec()`)
    const { requests: [query] } = JSON.parse(r.transports.captureReceiverIncarnations({
      kind: 'selector-query-requests', after: '0',
    }))
    const node = { type: 'canvas', id: 'stage', canvas2d: { generation: '3', scopeId: null, width: 16, height: 8 } }
    r.transports.dispatchLifecycleNotification('selectorQuery', {
      ticket: query.ticket, result: [{ node, width: 16, height: 8 }],
    })
    const [result] = await r.run('request')
    r.context.stage = result.node
    r.run(`stage.requestAnimationFrame(time => {
      trace.push([Number.isFinite(time), __container_capture_api_owner() === owner]);
      stage.requestAnimationFrame(() => trace.push('retired'));
    })`)
    assert.deepEqual(r.poll(100, false), [{ framePending: true, frameTasks: 0 }])
    assert.deepEqual(r.json('trace'), [])
    assert.deepEqual(r.poll(101, true).at(-1), { framePending: true, frameTasks: 1 })
    r.run(`__container_invoke_page_instance(11, 0, 'onUnload', [])`)
    r.poll(102, true)
    assert.deepEqual(r.json('trace'), [[true, true]])
  })

  test(`${engine}: hidden games release display demand and resume on a new refresh`, () => {
    const r = fixture(engine)
    r.transports.installHostEnvironment({ kind: 'capabilities', capabilities: {
      'wx.createCanvas': 'full', 'wx.canvas.draw': 'full',
      requestAnimationFrame: 'full', cancelAnimationFrame: 'full',
    } })
    r.run(`__container_enable_game_runtime(8, 8);
      __container_dispatch_game_event({type:'show'});
      const id = requestAnimationFrame(() => trace.push('cancelled'));
      cancelAnimationFrame(id);`)
    assert.deepEqual(r.poll(0, false), [])
    r.run(`requestAnimationFrame(t => trace.push(t)); requestAnimationFrame(t => trace.push(t))`)
    assert.deepEqual(r.poll(1, false), [{ framePending: true, frameTasks: 0 }])
    r.run(`__container_dispatch_game_event({type:'hide'})`)
    assert.deepEqual(r.poll(500, true), [])
    r.run(`__container_dispatch_game_event({type:'show'})`)
    assert.deepEqual(r.poll(501, false), [{ framePending: true, frameTasks: 0 }])
    assert.deepEqual(r.json('trace'), [])
    assert.deepEqual(r.poll(502, true).at(-1), { framePending: false, frameTasks: 1 })
    const trace = r.json('trace')
    assert.ok(Number.isFinite(trace[0]))
    assert.deepEqual(trace, [trace[0], trace[0]])
  })
}
