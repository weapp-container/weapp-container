import assert from 'node:assert/strict'
import { readFile } from 'node:fs/promises'
import path from 'node:path'
import test from 'node:test'
import { fileURLToPath } from 'node:url'
import { readCoreBootstrap } from './lib/core-bootstrap-source.ts'

// The software interpreter is the same source the QuickJS bootstrap includes.
// These cases run it under Node and compare it with Node's own WebAssembly.
const root = path.join(path.dirname(fileURLToPath(import.meta.url)), '../crates/container-core/src')
const source = readCoreBootstrap('webassembly')
const install = new Function(`${source.replace(/\n__container_install_webassembly\(\);\s*$/, '\n')}\nreturn __container_install_webassembly;`)()
const realm = {}
install(realm, { force: true })
const WA = realm.WebAssembly
const I32 = 0x7f
const I64 = 0x7e
const F32 = 0x7d
const F64 = 0x7c
const clang = await readFile(path.join(path.dirname(fileURLToPath(import.meta.url)), '../fixtures/linux-headless-e2e/clang-add.wasm'))

function uleb(value) {
  const out = []
  let n = value >>> 0
  do {
    let byte = n & 0x7f
    n >>>= 7
    if (n) byte |= 0x80
    out.push(byte)
  } while (n)
  return out
}
function sleb(value) {
  let n = value | 0
  const out = []
  while (true) {
    let byte = n & 0x7f
    n >>= 7
    const done = (n === 0 && (byte & 0x40) === 0) || (n === -1 && (byte & 0x40) !== 0)
    if (!done) byte |= 0x80
    out.push(byte & 0xff)
    if (done) break
  }
  return out
}
function sleb64(value) {
  let n = BigInt.asIntN(64, typeof value === 'bigint' ? value : BigInt(value))
  const out = []
  for (let i = 0; i < 10; i++) {
    let byte = Number(n & 0x7fn)
    n >>= 7n
    const done = (n === 0n && (byte & 0x40) === 0) || (n === -1n && (byte & 0x40) !== 0)
    if (!done) byte |= 0x80
    out.push(byte)
    if (done) break
  }
  return out
}
function flat(parts) { return parts.flat() }
function vec(items) { return [...uleb(items.length), ...flat(items)] }
function section(id, bytes) { return [id, ...uleb(bytes.length), ...bytes] }
function wasm(sections) {
  return Uint8Array.from([0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00, ...flat(sections)])
}
function functype(params, results) {
  return [0x60, ...uleb(params.length), ...params, ...uleb(results.length), ...results]
}
function nameBytes(text) { return [...uleb(text.length), ...[...text].map(char => char.charCodeAt(0))] }
function funcBody(body, locals = []) {
  const localBytes = locals.length ? [1, ...uleb(locals.length), locals[0]] : [0]
  const expr = [...body, 0x0b]
  const payload = [...localBytes, ...expr]
  return [...uleb(payload.length), ...payload]
}
function f64bytes(value) {
  const view = new DataView(new ArrayBuffer(8))
  view.setFloat64(0, value, true)
  return [...new Uint8Array(view.buffer)]
}
function types(list) { return section(1, vec(list)) }
function funcs(indices) { return section(3, vec(indices.map(index => uleb(index)))) }
function exported(name, kind, index) { return section(7, vec([[...nameBytes(name), kind, ...uleb(index)]])) }
function multiExport(items) {
  return section(7, vec(items.map(([name, kind, index]) => [...nameBytes(name), kind, ...uleb(index)])))
}
function codes(bodies) { return section(10, vec(bodies)) }
function i32const(value) { return [0x41, ...sleb(value)] }
function i64const(value) { return [0x42, ...sleb64(value)] }

function same(left, right) {
  if (typeof left === 'bigint' || typeof right === 'bigint') return left === right
  if (typeof left === 'number' && typeof right === 'number') return Object.is(left, right)
  if (Array.isArray(left) && Array.isArray(right)) return left.length === right.length && left.every((item, index) => same(item, right[index]))
  return left === right
}
function instantiate(api, bytes, imports) {
  return new api.Instance(new api.Module(bytes), imports)
}
function compare(bytes, makeImports, run) {
  assert.equal(WA.validate(bytes), WebAssembly.validate(bytes))
  const nativeImports = makeImports ? makeImports(WebAssembly) : undefined
  const ourImports = makeImports ? makeImports(WA) : undefined
  let nativeError = null
  let ourError = null
  let nativeInst
  let ourInst
  try { nativeInst = instantiate(WebAssembly, bytes, nativeImports) } catch (error) { nativeError = error }
  try { ourInst = instantiate(WA, bytes, ourImports) } catch (error) { ourError = error }
  if (nativeError || ourError) {
    assert.ok(nativeError && ourError, `native=${nativeError && nativeError.name} ours=${ourError && ourError.name}: ${ourError && ourError.message}`)
    assert.equal(ourError.name, nativeError.name)
    return { nativeError, ourError }
  }
  return run(nativeInst, ourInst, nativeImports, ourImports)
}
function callEqual(bytes, name, args, makeImports) {
  compare(bytes, makeImports, (nativeInst, ourInst) => {
    const left = nativeInst.exports[name](...args)
    const right = ourInst.exports[name](...args)
    assert.ok(same(left, right), `${name}(${args}) native=${left} software=${right}`)
  })
}

test('clang wasm object adds, stores, and loads through an imported memory', async () => {
  const game = await readFile(path.join(path.dirname(fileURLToPath(import.meta.url)), '../examples/apps/community/cocos2d-html5-lanterns/game.js'), 'utf8')
  const encoded = game.match(/var WASM_B64 = '([^']+)'/)
  assert.ok(encoded, 'game.js is missing the clang wasm object')
  assert.deepEqual(Buffer.from(encoded[1], 'base64'), Buffer.from(clang))
  assert.equal(WebAssembly.validate(clang), true)
  assert.equal(WA.validate(clang), true)
  const module = new WA.Module(clang)
  assert.deepEqual(WA.Module.imports(module).map(item => item.name), ['__linear_memory', '__indirect_function_table'])
  assert.deepEqual(WA.Module.exports(module).map(item => item.name), ['add', 'store', 'load'])
  assert.ok(WA.Module.customSections(module, 'producers').length === 1)
  compare(clang, api => ({
    env: {
      __linear_memory: new api.Memory({ initial: 1 }),
      __indirect_function_table: new api.Table({ initial: 0, element: 'anyfunc' }),
    },
  }), (nativeInst, ourInst, nativeImports, ourImports) => {
    assert.equal(ourInst.exports.add(20, 22), 42)
    assert.equal(nativeInst.exports.add(20, 22), 42)
    ourInst.exports.store(4, 0x01020304)
    nativeInst.exports.store(4, 0x01020304)
    assert.equal(ourInst.exports.load(4), nativeInst.exports.load(4))
    assert.equal(new DataView(ourImports.env.__linear_memory.buffer).getInt32(4, true), 0x01020304)
    new Uint8Array(ourImports.env.__linear_memory.buffer)[8] = 9
    assert.equal(ourInst.exports.load(8), 9)
  })
})

test('i32 arithmetic, div traps, and sign extension match the native engine', () => {
  const arith = wasm([
    types([functype([I32, I32], [I32])]),
    funcs([0]),
    exported('f', 0, 0),
    codes([funcBody([0x20, 0, 0x20, 1, 0x6a])]),
  ])
  callEqual(arith, 'f', [20, 22])
  callEqual(arith, 'f', [-2, 5])
  const div = wasm([
    types([functype([I32, I32], [I32])]),
    funcs([0]),
    exported('f', 0, 0),
    codes([funcBody([0x20, 0, 0x20, 1, 0x6d])]),
  ])
  callEqual(div, 'f', [20, 3])
  callEqual(div, 'f', [-20, 3])
  compare(div, null, (nativeInst, ourInst) => {
    assert.throws(() => nativeInst.exports.f(1, 0), WebAssembly.RuntimeError)
    assert.throws(() => ourInst.exports.f(1, 0), WA.RuntimeError)
    assert.throws(() => ourInst.exports.f(-2147483648, -1), WA.RuntimeError)
  })
  const extend = wasm([
    types([functype([I32], [I32])]),
    funcs([0]),
    exported('f', 0, 0),
    codes([funcBody([0x20, 0, 0xc0])]),
  ])
  callEqual(extend, 'f', [0xff])
  callEqual(extend, 'f', [0x7f])
})

test('i64 and f32 exports round-trip', () => {
  const add64 = wasm([
    types([functype([I64, I64], [I64])]),
    funcs([0]),
    exported('f', 0, 0),
    codes([funcBody([0x20, 0, 0x20, 1, 0x7c])]),
  ])
  callEqual(add64, 'f', [20n, 22n])
  callEqual(add64, 'f', [-1n, 1n])
  const add32 = wasm([
    types([functype([F32, F32], [F32])]),
    funcs([0]),
    exported('f', 0, 0),
    codes([funcBody([0x20, 0, 0x20, 1, 0x92])]),
  ])
  callEqual(add32, 'f', [Math.fround(1.5), Math.fround(2.25)])
  const consts = wasm([
    types([functype([], [F64])]),
    funcs([0]),
    exported('f', 0, 0),
    codes([funcBody([0x44, ...f64bytes(1.5), 0x44, ...f64bytes(2.5), 0xa0])]),
  ])
  callEqual(consts, 'f', [])
  const reinterpret = wasm([
    types([functype([I32], [F32])]),
    funcs([0]),
    exported('f', 0, 0),
    codes([funcBody([0x20, 0, 0xbe])]),
  ])
  callEqual(reinterpret, 'f', [0x3f800000])
})

test('control flow, locals, and an imported function', () => {
  const choice = wasm([
    types([functype([I32], [I32])]),
    funcs([0]),
    exported('f', 0, 0),
    codes([funcBody([0x20, 0, 0x04, I32, ...i32const(10), 0x05, ...i32const(20), 0x0b])]),
  ])
  callEqual(choice, 'f', [1])
  callEqual(choice, 'f', [0])
  const sum = wasm([
    types([functype([I32], [I32])]),
    funcs([0]),
    exported('f', 0, 0),
    codes([funcBody([
      0x20, 0, 0x21, 1,
      0x03, 0x40,
      0x20, 1, 0x45, 0x0d, 1,
      0x20, 2, 0x20, 1, 0x6a, 0x21, 2,
      0x20, 1, ...i32const(1), 0x6b, 0x21, 1,
      0x0c, 0,
      0x0b,
      0x20, 2,
    ], [I32, I32])]),
  ])
  callEqual(sum, 'f', [10])
  callEqual(sum, 'f', [0])
  const calls = wasm([
    types([functype([I32], [I32])]),
    section(2, vec([[...nameBytes('env'), ...nameBytes('add1'), 0x00, 0]])),
    funcs([0]),
    exported('f', 0, 1),
    codes([funcBody([0x20, 0, 0x10, 0])]),
  ])
  callEqual(calls, 'f', [41], api => ({ env: { add1: value => value + 1 } }))
})

test('memory data, fill, grow, and a mutable global', () => {
  const data = wasm([
    types([functype([], [I32])]),
    funcs([0]),
    section(5, vec([[0x00, 1]])),
    multiExport([['memory', 2, 0], ['load', 0, 0]]),
    codes([funcBody([...i32const(8), 0x28, 2, 0])]),
    section(11, vec([[0x00, ...i32const(8), 0x0b, 4, 0x78, 0x56, 0x34, 0x12]])),
  ])
  compare(data, null, (nativeInst, ourInst) => {
    assert.equal(ourInst.exports.load(), nativeInst.exports.load())
    assert.equal(ourInst.exports.load(), 0x12345678)
  })
  const fill = wasm([
    types([functype([], [])]),
    funcs([0]),
    section(5, vec([[0x00, 1]])),
    multiExport([['memory', 2, 0], ['fill', 0, 0]]),
    codes([funcBody([...i32const(2), ...i32const(0xab), ...i32const(3), 0xfc, 11, 0])]),
  ])
  compare(fill, null, (nativeInst, ourInst) => {
    ourInst.exports.fill()
    nativeInst.exports.fill()
    assert.deepEqual([...new Uint8Array(ourInst.exports.memory.buffer).slice(0, 6)], [...new Uint8Array(nativeInst.exports.memory.buffer).slice(0, 6)])
  })
  const memory = new WA.Memory({ initial: 1, maximum: 4 })
  assert.equal(memory.grow(1), 1)
  assert.equal(memory.buffer.byteLength, 2 * 65536)
  assert.equal(memory.grow(100), -1)
  const global = wasm([
    types([functype([], [I32])]),
    funcs([0]),
    section(6, vec([[I32, 1, ...i32const(1), 0x0b]])),
    exported('f', 0, 0),
    codes([funcBody([0x23, 0, ...i32const(1), 0x6a, 0x24, 0, 0x23, 0])]),
  ])
  compare(global, null, (nativeInst, ourInst) => {
    assert.equal(ourInst.exports.f(), nativeInst.exports.f())
    assert.equal(ourInst.exports.f(), nativeInst.exports.f())
  })
})

test('call_indirect, start, and unreachable', () => {
  const indirect = wasm([
    types([functype([I32], [I32])]),
    funcs([0, 0]),
    section(4, vec([[0x70, 0x00, 1]])),
    multiExport([['go', 0, 1]]),
    section(9, vec([[0x00, ...i32const(0), 0x0b, ...uleb(1), 0]])),
    codes([
      funcBody([0x20, 0, ...i32const(1), 0x6a]),
      funcBody([0x20, 0, ...i32const(0), 0x11, 0, 0]),
    ]),
  ])
  callEqual(indirect, 'go', [41])
  const started = wasm([
    types([functype([], []), functype([], [I32])]),
    funcs([0, 1]),
    section(6, vec([[I32, 1, ...i32const(0), 0x0b]])),
    exported('get', 0, 1),
    section(8, [0]),
    codes([
      funcBody([...i32const(5), 0x24, 0]),
      funcBody([0x23, 0]),
    ]),
  ])
  callEqual(started, 'get', [])
  const dead = wasm([
    types([functype([], [])]),
    funcs([0]),
    exported('f', 0, 0),
    codes([funcBody([0x00])]),
  ])
  compare(dead, null, (nativeInst, ourInst) => {
    assert.throws(() => nativeInst.exports.f(), WebAssembly.RuntimeError)
    assert.throws(() => ourInst.exports.f(), WA.RuntimeError)
  })
})

test('rejects modules outside the subset and accepts an empty module', () => {
  assert.equal(WA.validate(Uint8Array.from([0, 1, 2, 3])), false)
  assert.equal(WebAssembly.validate(Uint8Array.from([0, 1, 2, 3])), false)
  const empty = wasm([])
  assert.equal(WA.validate(empty), true)
  assert.deepEqual(WA.Module.exports(new WA.Module(empty)), [])
  const simd = wasm([
    types([functype([], [])]),
    funcs([0]),
    codes([funcBody([0xfd, 0])]),
  ])
  assert.equal(WebAssembly.validate(simd), false)
  assert.equal(WA.validate(simd), false)
  let message = ''
  try { new WA.Module(simd) } catch (error) { message = error.message }
  assert.match(message, /SIMD/)
  const shared = wasm([section(5, vec([[0x02, 1, 1]]))])
  assert.equal(WA.validate(shared), false)
  const openIf = wasm([
    types([functype([], [I32])]),
    funcs([0]),
    codes([funcBody([0x04, I32, ...i32const(1), 0x0b])]),
  ])
  assert.equal(WebAssembly.validate(openIf), false)
  assert.equal(WA.validate(openIf), false)
  assert.throws(() => new WA.Memory({ initial: 1, shared: true }), TypeError)
  assert.throws(() => new WA.Memory({ initial: 2048 }), RangeError)
})

test('WXWebAssembly instantiate reads a package path and also accepts bytes', async () => {
  const bytes = wasm([
    types([functype([I32, I32], [I32])]),
    funcs([0]),
    exported('add', 0, 0),
    codes([funcBody([0x20, 0, 0x20, 1, 0x6a])]),
  ])
  const direct = await realm.WXWebAssembly.instantiate(bytes)
  assert.equal(direct.instance.exports.add(2, 3), 5)
  const previous = globalThis.wx
  globalThis.wx = {
    getFileSystemManager() {
      return { readFileSync(file) { if (file !== '/wasm/add.wasm') throw new Error('missing'); return bytes } }
    },
  }
  try {
    const loaded = await realm.WXWebAssembly.instantiate('/wasm/add.wasm')
    assert.equal(loaded.instance.exports.add(8, 9), 17)
    await assert.rejects(realm.WXWebAssembly.instantiate('/wasm/add.wasm.br'), error => error instanceof WA.CompileError && /brotli/.test(error.message))
    await assert.rejects(realm.WXWebAssembly.instantiate('https://example.com/a.wasm'), error => error instanceof WA.LinkError)
  } finally {
    if (previous === undefined) delete globalThis.wx
    else globalThis.wx = previous
  }
})

test('instantiate returns a promise and i64 constants survive a memory round trip', async () => {
  const bytes = wasm([
    types([functype([I32], [I64])]),
    funcs([0]),
    section(5, vec([[0x00, 1]])),
    multiExport([['memory', 2, 0], ['load', 0, 0]]),
    codes([funcBody([0x20, 0, 0x29, 3, 0])]),
  ])
  const pending = WA.instantiate(bytes)
  assert.equal(typeof pending.then, 'function')
  const { instance } = await pending
  const native = await WebAssembly.instantiate(bytes)
  const view = new DataView(instance.exports.memory.buffer)
  view.setBigInt64(0, -1n, true)
  new DataView(native.instance.exports.memory.buffer).setBigInt64(0, -1n, true)
  assert.equal(instance.exports.load(0), native.instance.exports.load(0))
})

test('WXWebAssembly instantiate does not retry Instance RangeError from imports getter or start callback', async () => {
  const bytes = wasm([
    types([functype([], [])]),
    section(2, vec([[...nameBytes('env'), ...nameBytes('onStart'), 0x00, 0]])),
    section(8, [0]),
  ])
  const nativeRealm: { WebAssembly: typeof WebAssembly, WXWebAssembly?: any } = { WebAssembly }
  install(nativeRealm)
  const targets = [
    { label: 'software', wxWasm: realm.WXWebAssembly },
    { label: 'native', wxWasm: nativeRealm.WXWebAssembly },
  ]
  for (const { label, wxWasm } of targets) {
    let getterCalls = 0
    const getterErr = new RangeError(`${label}: getter boom`)
    const badImports = {
      get env() {
        getterCalls += 1
        throw getterErr
      },
    }
    await assert.rejects(
      wxWasm.instantiate(bytes, badImports),
      (error: unknown) => error === getterErr,
    )
    assert.equal(getterCalls, 1, `${label}: imports getter must run exactly once`)

    let startCalls = 0
    const startErr = new RangeError(`${label}: start boom`)
    await assert.rejects(
      wxWasm.instantiate(bytes, {
        env: {
          onStart() {
            startCalls += 1
            throw startErr
          },
        },
      }),
      (error: unknown) => error === startErr,
    )
    assert.equal(startCalls, 1, `${label}: start callback must run exactly once`)
  }
})
