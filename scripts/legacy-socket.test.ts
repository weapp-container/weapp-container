import assert from 'node:assert/strict'
import test from 'node:test'
import { setImmediate } from 'node:timers/promises'
import { createAppServiceTestRealm } from './app-service-test-realm.ts'

function fixture(engine) {
  const realm = createAppServiceTestRealm(engine)
  const resolve = realm.run('__container_resolve_api')
  const deliver = realm.run('__container_deliver_socket_event')
  const capabilities = realm.json('__container_capabilities')
  return {
    ...realm,
    calls: () => realm.json('__container_events.filter(event => event.type === "api.call")'),
    async settle(call, result, error = null) {
      assert.equal(resolve(call.id, result, error), true)
      await setImmediate()
    },
    emit: (socketId, kind, value) => deliver({ socketId, kind, value }),
    policy: overrides => realm.transports.installHostEnvironment({
      kind: 'capabilities', capabilities: { ...capabilities, ...overrides },
    }),
  }
}

for (const engine of ['quickjs', 'v8']) {
  test(`${engine}: legacy and task listeners share one provider connection and binary wire`, async () => {
    const r = fixture(engine)
    r.run(`globalThis.trace = [];
      wx.onSocketOpen(({header}) => {
        trace.push(header.protocol);
        globalThis.sent = wx.sendSocketMessage({data:new Uint8Array([0,128,255]).buffer,
          success:r=>trace.push(r.errMsg),complete:()=>trace.push('sent')});
      });
      globalThis.task = wx.connectSocket({url:'wss://fixture.invalid/ws',protocols:['json']});
      task.onOpen(()=>trace.push('task open')).onClose(e=>trace.push('task '+e.code));
      const message = e => trace.push(typeof e.data === 'string' ? e.data : Array.from(new Uint8Array(e.data)));
      wx.onSocketMessage(message); wx.onSocketMessage(message);
      task.onMessage(message).offMessage(message);
      wx.onSocketClose(e=>trace.push([e.code,e.reason]));`)
    assert.deepEqual(r.calls().map(c => c.name), ['wx.connectSocket'])
    await r.settle(r.calls()[0], { socketId: 's', header: { protocol: 'json' } })
    assert.equal(r.run('sent'), undefined)
    const send = r.calls()[1]
    assert.equal(send.name, 'wx.socketTask.send')
    assert.deepEqual(send.options, { socketId: 's', data: [0, 128, 255] })
    await r.settle(send, { errMsg: 'sendSocketMessage:ok' })
    r.emit('s', 'message', { data: 'text' })
    r.emit('s', 'message', { data: [255, 0] })
    const closing = r.run('wx.closeSocket({code:3001,reason:"done"})')
    assert.equal(r.run('task.readyState'), 2)
    const close = r.calls()[2]
    assert.equal(close.name, 'wx.socketTask.close')
    assert.deepEqual(close.options, { socketId: 's', code: 3001, reason: 'done' })
    await r.settle(close, { errMsg: 'closeSocket:ok', code: 3001, reason: 'done' })
    assert.equal((await closing).errMsg, 'closeSocket:ok')
    assert.equal(r.run('task.readyState'), 3)
    assert.equal(r.emit('s', 'close', { code: 1006 }), false)
    assert.deepEqual(r.json('trace'), ['task open', 'json', 'sendSocketMessage:ok', 'sent', 'text', [255, 0], 'task 3001', [3001, 'done']])
  })

  test(`${engine}: unopened, invalid and failed connections never enqueue sends or closes`, async () => {
    const r = fixture(engine)
    await assert.rejects(r.run('wx.closeSocket()'), e => e.api === 'wx.closeSocket' && e.code === 'ERR_INVALID_REQUEST')
    assert.equal(r.run(`globalThis.trace = [];
      wx.onSocketError(e=>trace.push(e.errMsg));
      globalThis.task = wx.connectSocket({url:'wss://fixture.invalid/ws',fail:e=>trace.push(e.code)});
      task.onError(e=>trace.push('task '+e.code));
      wx.sendSocketMessage({data:'early',fail:e=>{trace.push(e.errMsg);throw Error('listener failed')},complete:()=>trace.push('complete')})`), undefined)
    assert.deepEqual(r.json('trace'), [])
    await assert.rejects(r.run('wx.closeSocket()'), e => e.errMsg === 'closeSocket:fail socket is not open')
    await r.settle(r.calls()[0], null, { errMsg: 'connectSocket:fail refused', code: 'ERR_NETWORK' })
    assert.equal(r.run('task.readyState'), 3)
    assert.deepEqual(r.json('trace'), ['sendSocketMessage:fail socket is not open', 'complete', 'task ERR_NETWORK', 'connectSocket:fail refused', 'ERR_NETWORK'])
    await assert.rejects(r.run('wx.sendSocketMessage({data:"late"})'), e => e.code === 'ERR_INVALID_REQUEST')
    assert.deepEqual(r.calls().map(c => c.name), ['wx.connectSocket'])
  })

  test(`${engine}: latest request owns legacy events independently of concurrent task completion order`, async () => {
    const r = fixture(engine)
    r.run(`globalThis.trace=[];
      wx.onSocketOpen(e=>trace.push('open '+e.header.name));
      const a=wx.connectSocket({url:'wss://fixture.invalid/a'});
      a.onMessage(e=>trace.push('task '+e.data));
      const b=wx.connectSocket({url:'wss://fixture.invalid/b'});
      wx.onSocketMessage(e=>trace.push('global '+e.data));
      wx.onSocketError(e=>trace.push(e.errMsg));`)
    const [a, b] = r.calls()
    await r.settle(b, { socketId: 'b', header: { name: 'b' } })
    await r.settle(a, { socketId: 'a', header: { name: 'a' } })
    r.emit('a', 'message', { data: 'a' })
    r.emit('b', 'message', { data: 'b' })
    const sent = r.run('wx.sendSocketMessage({data:"hello"})')
    assert.deepEqual(r.calls()[2].options, { socketId: 'b', data: 'hello' })
    await r.settle(r.calls()[2], { errMsg: 'sendSocketMessage:ok' })
    await sent
    r.emit('b', 'error', { errMsg: 'connection lost' })
    assert.deepEqual(r.json('[a.readyState,b.readyState]'), [1, 3])
    await assert.rejects(r.run('wx.closeSocket()'), e => e.code === 'ERR_INVALID_REQUEST')
    const taskSend = r.run('a.send({data:"still live"})')
    assert.deepEqual(r.calls()[3].options, { socketId: 'a', data: 'still live' })
    await r.settle(r.calls()[3], { errMsg: 'sendSocketMessage:ok' })
    await taskSend
    assert.deepEqual(r.json('trace'), ['open b', 'task a', 'global b', 'connection lost'])
  })

  test(`${engine}: bad input and close races do not lose or reopen the live task`, async () => {
    const r = fixture(engine)
    r.run(`globalThis.trace=[];globalThis.task=wx.connectSocket({url:'wss://fixture.invalid'});
      wx.onSocketError(e=>trace.push(e.errMsg));wx.onSocketClose(e=>trace.push(e.reason));`)
    await r.settle(r.calls()[0], { socketId: 's' })
    for (const call of ['wx.sendSocketMessage({data:123})', 'wx.closeSocket({code:999})', 'wx.closeSocket({reason:"文".repeat(42)})']) {
      await assert.rejects(r.run(call), e => e.code === 'ERR_INVALID_REQUEST')
    }
    assert.equal(r.run('task.readyState'), 1)
    const denied = assert.rejects(r.run('wx.closeSocket()'), e => e.errMsg === 'close denied')
    await r.settle(r.calls()[1], null, { errMsg: 'close denied' })
    await denied
    assert.equal(r.run('task.readyState'), 1)
    const racing = assert.rejects(r.run(`wx.closeSocket({get reason(){
      globalThis.closing=wx.closeSocket();return 'outer'
    }})`), e => e.errMsg === 'closeSocket:fail socket is not open')
    await racing
    const closed = assert.rejects(r.run('closing'), e => e.errMsg === 'already closed')
    assert.deepEqual(r.calls().map(c => c.name), ['wx.connectSocket', 'wx.socketTask.close', 'wx.socketTask.close'])
    r.emit('s', 'close', { code: 1000, reason: 'peer closed' })
    await r.settle(r.calls()[2], null, { errMsg: 'already closed' })
    await closed
    assert.equal(r.run('task.readyState'), 3)
    assert.deepEqual(r.json('trace'), ['close denied', 'peer closed'])
  })

  test(`${engine}: policy withdrawal and retirement invalidate saved methods and in-flight listener tails`, async () => {
    const r = fixture(engine)
    r.context.revoke = () => r.policy({ 'wx.onSocketMessage': 'unsupported', 'wx.sendSocketMessage': 'unsupported' })
    r.run(`globalThis.trace=[];const task=wx.connectSocket({url:'wss://fixture.invalid'});
      const listen=wx.onSocketMessage, send=wx.sendSocketMessage;
      listen(()=>{trace.push('first');revoke()});listen(()=>trace.push('stale'));`)
    await r.settle(r.calls()[0], { socketId: 's' })
    r.emit('s', 'message', { data: 'revoke' })
    assert.equal(r.run('wx.canIUse("onSocketMessage")'), false)
    r.run(`__container_capabilities['wx.onSocketMessage']='full';__container_capabilities['wx.sendSocketMessage']='full'`)
    assert.throws(() => r.run('listen(()=>{})'), e => e.code === 'ERR_UNSUPPORTED_CAPABILITY')
    await assert.rejects(r.run('send({data:"forged"})'), e => e.code === 'ERR_UNSUPPORTED_CAPABILITY')
    r.policy({ 'wx.socketTask.close': 'unsupported' })
    await assert.rejects(r.run('wx.closeSocket()'), e => e.code === 'ERR_UNSUPPORTED_CAPABILITY')
    r.emit('s', 'message', { data: 'restored' })
    r.context.retire = () => r.transports.dispatchLifecycleNotification('retire', {})
    r.run(`listen(()=>{trace.push('retire');retire()});listen(()=>trace.push('stale'))`)
    r.emit('s', 'message', { data: 'retire' })
    assert.equal(r.emit('s', 'message', { data: 'late' }), false)
    assert.throws(() => r.run('listen(()=>{})'), /retired/)
    await assert.rejects(r.run('send({data:"late"})'), e => e.code === 'ERR_CANCELLED')
    assert.deepEqual(r.json('trace'), ['first', 'retire'])
    assert.deepEqual(r.calls().map(c => c.name), ['wx.connectSocket'])
  })

  test(`${engine}: a full host snapshot cannot be widened through the guest capability projection`, async () => {
    const r = fixture(engine)
    assert.throws(() => r.run('wx.onSocketOpen(null)'), /listener must be a function/)
    const capabilities = r.json('__container_capabilities')
    capabilities['wx.connectSocket'] = 'unsupported'
    capabilities['wx.onSocketOpen'] = 'unsupported'
    assert.equal(r.transports.installHostEnvironment({
      version: '1.0', capabilities, domQuery: false, syncApiValues: {}, syncApiErrors: {}, storage: null, files: null,
    }), true)
    r.run(`__container_capabilities['wx.connectSocket']='full';__container_capabilities['wx.onSocketOpen']='full';
      globalThis.trace=[];globalThis.task=wx.connectSocket({url:'wss://fixture.invalid',
        fail:e=>trace.push(e.code),complete:()=>trace.push('complete')});`)
    assert.equal(r.run('task.readyState'), 3)
    assert.throws(() => r.run('wx.onSocketOpen(()=>{})'), e => e.code === 'ERR_UNSUPPORTED_CAPABILITY')
    await assert.rejects(r.run('wx.sendSocketMessage({data:"denied"})'), e => e.code === 'ERR_UNSUPPORTED_CAPABILITY')
    assert.deepEqual(r.json('trace'), ['ERR_UNSUPPORTED_CAPABILITY', 'complete'])
    assert.deepEqual(r.calls(), [])
  })

  test(`${engine}: explicitly registered native socket commands and notifications take precedence`, async () => {
    const r = fixture(engine)
    r.run(`__container_install_host_services({apis:[
      {name:'wx.sendSocketMessage',owner:'host',kind:'async'},
      {name:'wx.closeSocket',owner:'host',kind:'async'},
      {name:'wx.onSocketMessage',owner:'host',kind:'subscription'}]});
      globalThis.trace=[];wx.onSocketMessage(e=>trace.push(e.data));
      wx.sendSocketMessage({data:'hello'}).then(e=>trace.push(e.errMsg));
      wx.closeSocket().then(e=>trace.push(e.errMsg));`)
    const calls = r.calls()
    assert.deepEqual(calls.map(c => c.name), ['wx.onSocketMessage', 'wx.sendSocketMessage', 'wx.closeSocket'])
    await r.settle(calls[0], {})
    r.run('__container_receive_native_event')({ subscriptionId: calls[0].options.subscriptionId, sequence: '1', value: { data: 'native' } })
    await r.settle(calls[1], { errMsg: 'native send' })
    await r.settle(calls[2], { errMsg: 'native close' })
    assert.deepEqual(r.json('trace'), ['native', 'native send', 'native close'])
  })
}
