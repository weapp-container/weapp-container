import assert from 'node:assert/strict'
import { readFile } from 'node:fs/promises'
import path from 'node:path'
import { deflateSync } from 'node:zlib'
import test from 'node:test'
import { fileURLToPath } from 'node:url'

const source = await readFile(
  path.join(path.dirname(fileURLToPath(import.meta.url)), '../crates/container-core/src/image-decode.ts'),
  'utf8',
)
const decode = new Function(`${source}; return __container_decode_image_bytes;`)()

function crc(bytes) {
  let value = -1
  for (const byte of bytes) {
    value ^= byte
    for (let bit = 0; bit < 8; bit += 1) value = (value >>> 1) ^ (value & 1 ? 0xedb88320 : 0)
  }
  return (value ^ -1) >>> 0
}

function chunk(type, data) {
  const body = Buffer.concat([Buffer.from(type), data])
  const length = Buffer.alloc(4)
  length.writeUInt32BE(data.length)
  const checksum = Buffer.alloc(4)
  checksum.writeUInt32BE(crc(body))
  return Buffer.concat([length, body, checksum])
}

function png(width, height, rgba) {
  const stride = width * 4
  const raw = Buffer.alloc(height * (stride + 1))
  for (let y = 0; y < height; y += 1) {
    raw[y * (stride + 1)] = 0
    rgba.copy(raw, y * (stride + 1) + 1, y * stride, y * stride + stride)
  }
  const header = Buffer.alloc(13)
  header.writeUInt32BE(width, 0)
  header.writeUInt32BE(height, 4)
  header[8] = 8
  header[9] = 6
  return Buffer.concat([
    Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]),
    chunk('IHDR', header),
    chunk('IDAT', deflateSync(raw)),
    chunk('IEND', Buffer.alloc(0)),
  ])
}

test('packed PNG rows restart after padding and keep palette alpha', () => {
  const header = Buffer.alloc(13)
  header.writeUInt32BE(3, 0)
  header.writeUInt32BE(2, 4)
  header[9] = 3
  const palette = Buffer.from([21, 87, 123, 34, 45, 89])
  for (const bits of [1, 2, 4]) {
    header[8] = bits
    const odd = 1 << (8 - bits)
    const even = 1 << (8 - 2 * bits)
    const bytes = bits === 4 ? [0, odd, odd, 0, even, 0] : [0, odd | (1 << (8 - 3 * bits)), 0, even]
    const make = rows => Buffer.concat([
      Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]), chunk('IHDR', header), chunk('PLTE', palette),
      chunk('tRNS', Buffer.from([0, 241])), chunk('IDAT', deflateSync(Buffer.from(rows))), chunk('IEND', Buffer.alloc(0)),
    ])
    const decoded = decode(make(bytes))
    assert.deepEqual([...decoded.rgba], [1, 0, 1, 0, 1, 0].flatMap(i => i ? [34, 45, 89, 241] : [21, 87, 123, 0]))
    assert.equal(decode(make([...bytes, 0])), null)
  }
})

function bmp(width, height, rgba) {
  const stride = Math.ceil((width * 3) / 4) * 4
  const pixels = Buffer.alloc(stride * height)
  for (let y = 0; y < height; y += 1) {
    for (let x = 0; x < width; x += 1) {
      const src = ((height - 1 - y) * width + x) * 4
      const dest = y * stride + x * 3
      pixels[dest] = rgba[src + 2]
      pixels[dest + 1] = rgba[src + 1]
      pixels[dest + 2] = rgba[src]
    }
  }
  const header = Buffer.alloc(54)
  header.write('BM')
  header.writeUInt32LE(54 + pixels.length, 2)
  header.writeUInt32LE(54, 10)
  header.writeUInt32LE(40, 14)
  header.writeInt32LE(width, 18)
  header.writeInt32LE(height, 22)
  header.writeUInt16LE(1, 26)
  header.writeUInt16LE(24, 28)
  return Buffer.concat([header, pixels])
}

test('png and bmp decoders return straight rgba pixels', () => {
  const rgba = Buffer.from([
    255, 0, 180, 255, 0, 0, 0, 0,
    10, 20, 30, 255, 255, 255, 255, 128,
  ])
  const pngPixels = decode(png(2, 2, rgba))
  assert.equal(pngPixels.width, 2)
  assert.equal(pngPixels.height, 2)
  assert.deepEqual([...pngPixels.rgba], [...rgba])
  const bmpPixels = decode(bmp(2, 2, rgba))
  assert.deepEqual([...bmpPixels.rgba], [
    255, 0, 180, 255, 0, 0, 0, 255,
    10, 20, 30, 255, 255, 255, 255, 255,
  ])
})

test('a PNG with a high-bit Adler-32 loads, but a changed checksum does not', () => {
  const rgba = Buffer.alloc(16, 255)
  const bytes = png(4, 1, rgba)
  const end = bytes.indexOf('IDAT') + 4 + bytes.readUInt32BE(bytes.indexOf('IDAT') - 4)
  assert.ok(bytes.readUInt32BE(end - 4) >= 0x80000000)
  assert.deepEqual(Buffer.from(decode(bytes).rgba), rgba)
  bytes[end - 1] ^= 1
  assert.equal(decode(bytes), null)
})

function paeth(left, up, upLeft) {
  const estimate = left + up - upLeft
  const leftDistance = Math.abs(estimate - left)
  const upDistance = Math.abs(estimate - up)
  const diagonal = Math.abs(estimate - upLeft)
  if (leftDistance <= upDistance && leftDistance <= diagonal) return left
  if (upDistance <= diagonal) return up
  return upLeft
}

function pngFiltered(width, height, rgba) {
  const stride = width * 4
  const raw = Buffer.alloc(height * (stride + 1))
  const filters = [1, 2, 3, 4]
  for (let y = 0; y < height; y += 1) {
    const filter = filters[y % filters.length]
    raw[y * (stride + 1)] = filter
    for (let x = 0; x < stride; x += 1) {
      const value = rgba[y * stride + x]
      const left = x >= 4 ? rgba[y * stride + x - 4] : 0
      const up = y > 0 ? rgba[(y - 1) * stride + x] : 0
      const upLeft = y > 0 && x >= 4 ? rgba[(y - 1) * stride + x - 4] : 0
      const predictor = filter === 1 ? left : filter === 2 ? up : filter === 3 ? (left + up) >> 1 : paeth(left, up, upLeft)
      raw[y * (stride + 1) + 1 + x] = (value - predictor) & 255
    }
  }
  const header = Buffer.alloc(13)
  header.writeUInt32BE(width, 0)
  header.writeUInt32BE(height, 4)
  header[8] = 8
  header[9] = 6
  return Buffer.concat([
    Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]),
    chunk('IHDR', header),
    chunk('IDAT', deflateSync(raw)),
    chunk('IEND', Buffer.alloc(0)),
  ])
}

test('filtered png scanlines round-trip', () => {
  const width = 8
  const height = 4
  const rgba = Buffer.alloc(width * height * 4)
  for (let index = 0; index < rgba.length; index += 4) {
    rgba[index] = index & 255
    rgba[index + 1] = 255 - (index & 255)
    rgba[index + 2] = 180
    rgba[index + 3] = index % 8 === 0 ? 0 : 255
  }
  const decoded = decode(pngFiltered(width, height, rgba))
  assert.deepEqual(Buffer.from(decoded.rgba), rgba)
})
