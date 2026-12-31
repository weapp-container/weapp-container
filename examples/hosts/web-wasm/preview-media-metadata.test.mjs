import assert from 'node:assert/strict'
import test from 'node:test'
import { imageMetadata, videoFormat, videoMetadata } from './preview-media-metadata.mjs'

const hex = text => Buffer.from(text.replace(/\s/g, ''), 'hex')
const view = bytes => new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength)

test('JPEG EXIF rotation preserves unrotated encoded dimensions and respects APP1 boundaries', async () => {
  const header = hex(`ffd8 ffe1 0022 457869660000 4949 2a00 08000000
    0100 1201 0300 01000000 06000000 00000000
    ffc0 0011 08 0320 04b0 03 011100 021101 031101 ffda 000c`)
  assert.deepEqual(await imageMetadata(globalThis, new Blob([header]), true), {
    width: 1200, height: 800, orientation: 'right', format: 'jpeg',
  })
  header.writeUInt32LE(0xfffffff0, 16) // IFD offset beyond the EXIF segment.
  assert.equal((await imageMetadata(globalThis, new Blob([header]), true)).orientation, 'up')
})

test('oversized raster headers are rejected before the browser allocates pixels', async () => {
  const header = hex('89504e470d0a1a0a 0000000d 49484452 00002000 00002000')
  await assert.rejects(imageMetadata(globalThis, new Blob([header]), true), /oversized/)
})

test('open-ended WebM with no default duration uses video block timing, not audio timestamps', () => {
  const bytes = view(hex(`1a45dfa3 80 18538067 ff 1549a966 80
    1654ae6b 8a ae 88 d7 81 01 83 81 01 e0 80
    1f43b675 ff e7 81 00
    a3 85 81 0000 80 00 a3 85 81 0028 80 00 a3 85 81 0050 80 00 a3 85 82 00a0 80 00`))
  const result = videoMetadata(globalThis, bytes, videoFormat(bytes), Infinity)
  assert.equal(result.fps, 25)
  assert.equal(result.duration, 0.12)
  assert.equal(result.orientation, 'up')
})

function box(type, ...contents) {
  const bytes = Buffer.concat([Buffer.alloc(4), Buffer.from(type), ...contents])
  bytes.writeUInt32BE(bytes.byteLength)
  return bytes
}

test('rotated MP4 derives average fps from all time-to-sample runs and rejects truncated tables', () => {
  const header = box('tkhd', Buffer.alloc(40), hex('00000000 00010000 00000000 ffff0000 00000000'), Buffer.alloc(24))
  const rates = hex('00000000 00000002 00000002 00000028 00000002 0000003c')
  const clip = () => view(Buffer.concat([
    box('ftyp', Buffer.from('isom')),
    box('moov', box('trak', header, box('mdia', box('hdlr', Buffer.alloc(8), Buffer.from('vide')),
      box('mdhd', Buffer.alloc(12), hex('000003e8')), box('minf', box('stbl', box('stts', rates))))))
  ]))
  const bytes = clip()
  const result = videoMetadata(globalThis, bytes, videoFormat(bytes), 0.2)
  assert.equal(result.fps, 20)
  assert.equal(result.orientation, 'right')
  rates.writeUInt32BE(3, 4)
  assert.throws(() => videoMetadata(globalThis, clip(), 'mp4', 0.2), /invalid/)
})

test('fragmented MP4 combines explicit run times with inherited track times', () => {
  const header = box('tkhd', Buffer.alloc(12), hex('00000001'), Buffer.alloc(24),
    hex('00010000 00000000 00000000 00000000 00010000'), Buffer.alloc(24))
  const movie = box('moov',
    box('trak', header, box('mdia', box('hdlr', Buffer.alloc(8), Buffer.from('vide')),
      box('mdhd', Buffer.alloc(12), hex('000003e8')), box('minf', box('stbl', box('stts', Buffer.alloc(8)))))),
    box('mvex', box('trex', hex('00000000 00000001 00000001 00000028'))))
  const fragment = box('moof', box('traf', box('tfhd', hex('00000000 00000001')),
    box('trun', hex('00000000 00000002')), box('trun', hex('00000100 00000002 0000003c 0000003c'))))
  const bytes = view(Buffer.concat([box('ftyp', Buffer.from('isom')), movie, fragment]))
  const result = videoMetadata(globalThis, bytes, videoFormat(bytes), Infinity)
  assert.equal(result.fps, 20)
  assert.equal(result.duration, 0.2)
})
