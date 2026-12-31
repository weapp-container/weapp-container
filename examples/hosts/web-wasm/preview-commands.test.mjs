import assert from 'node:assert/strict'
import test from 'node:test'
import { previewCommand, retirePreviewCommands } from './preview-commands.mjs'

// Step the embedding window's animation clock explicitly, including cancellation
// before the next frame. Actual document layout belongs in browser verification.
function preview() {
  const frames = new Map()
  let id = 0
  const document = Object.assign(new EventTarget(), {
    defaultView: {
      performance: { now: () => 0 },
      matchMedia: () => ({ matches: false }),
      requestAnimationFrame(step) { frames.set(++id, step); return id },
      cancelAnimationFrame(handle) { frames.delete(handle) },
    },
  })
  const root = { scrollTop: 0, scrollHeight: 960, clientHeight: 300 }
  const frame = {
    ownerDocument: document, isConnected: true, inert: false, style: { visibility: 'visible' },
    getAttribute: name => name === 'data-weapp-native-accepted' ? 'true' : null,
    contentDocument: { defaultView: {}, scrollingElement: root },
  }
  const controller = new AbortController()
  return {
    document, frame, root, controller,
    scroll(scrollTop, duration) {
      return previewCommand({ name: 'wx.pageScrollTo', options: { scrollTop, duration }, document, frame, signal: controller.signal })
    },
    tick(now) {
      for (const [handle, step] of [...frames]) if (frames.delete(handle)) step(now)
    },
  }
}

const cancelled = { code: 'ERR_CANCELLED' }

test('a new page scroll supersedes animation without the old completion removing its cancellation handle', async () => {
  const p = preview()
  const first = p.scroll(400, 100)
  p.tick(50)
  const halfway = p.root.scrollTop
  assert.ok(halfway > 0 && halfway < 400)
  const second = p.scroll(600, 100)
  await assert.rejects(first, cancelled)
  retirePreviewCommands(p.document)
  p.tick(100)
  await assert.rejects(second, cancelled)
  assert.equal(p.root.scrollTop, halfway)
})

test('revocation between frames stops the old scroll without touching a different preview', async () => {
  const a = preview(), b = preview()
  const revoked = a.scroll(420, 60), live = b.scroll(1200, 60)
  a.frame.inert = true
  a.tick(60)
  b.tick(60)
  await assert.rejects(revoked, cancelled)
  await live
  assert.equal(a.root.scrollTop, 0)
  assert.equal(b.root.scrollTop, 660)
})

test('request abort settles even if the embedding window stops scheduling frames', async () => {
  const p = preview()
  const pending = p.scroll(300, 100)
  p.controller.abort()
  await assert.rejects(pending, cancelled)
  p.tick(100)
  assert.equal(p.root.scrollTop, 0)
})
