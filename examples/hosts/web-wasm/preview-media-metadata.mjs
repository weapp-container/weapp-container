// The browser decoder is authoritative for validity. These checks bound the
// decode and recover encoded dimensions, EXIF and track data missing from DOM.
const orientations = ['up', 'up-mirrored', 'down', 'down-mirrored', 'left-mirrored', 'right', 'right-mirrored', 'left']
const invalid = () => { throw new Error('invalid or unsupported media metadata') }
const fourCC = (bytes, offset) => String.fromCharCode(bytes.getUint8(offset), bytes.getUint8(offset + 1), bytes.getUint8(offset + 2), bytes.getUint8(offset + 3))

export function checkDimensions(width, height) {
  if (![width, height].every(n => Number.isSafeInteger(n) && n > 0 && n <= 8192) || width * height > 16 * 1024 * 1024) {
    throw new Error('invalid or oversized media dimensions')
  }
}

function exif(bytes, start, end) {
  if (end - start >= 6 && fourCC(bytes, start) === 'Exif' && bytes.getUint16(start + 4) === 0) start += 6
  if (end - start < 8) return 1
  const order = bytes.getUint16(start), little = order === 0x4949
  if ((!little && order !== 0x4d4d) || bytes.getUint16(start + 2, little) !== 42) return 1
  const directory = start + bytes.getUint32(start + 4, little)
  if (directory + 2 > end) return 1
  const count = bytes.getUint16(directory, little)
  for (let i = 0, entry = directory + 2; i < count && entry + 12 <= end; i++, entry += 12) {
    if (bytes.getUint16(entry, little) !== 0x112 || bytes.getUint16(entry + 2, little) !== 3 || bytes.getUint32(entry + 4, little) !== 1) continue
    const orientation = bytes.getUint16(entry + 8, little)
    if (orientation >= 1 && orientation <= 8) return orientation
  }
  return 1
}

function jpeg(bytes) {
  let width, height, orientation = 1
  for (let pos = 2; pos + 4 <= bytes.byteLength;) {
    if (bytes.getUint8(pos++) !== 0xff) invalid()
    while (pos < bytes.byteLength && bytes.getUint8(pos) === 0xff) pos++
    const marker = bytes.getUint8(pos++)
    if (marker === 0xda || marker === 0xd9) break
    const length = bytes.getUint16(pos)
    if (length < 2 || pos + length > bytes.byteLength) invalid()
    if (marker === 0xe1 && length >= 8 && fourCC(bytes, pos + 2) === 'Exif') {
      orientation = exif(bytes, pos + 2, pos + length)
    } else if (marker >= 0xc0 && marker <= 0xcf && marker !== 0xc4 && marker !== 0xc8 && marker !== 0xcc) {
      if (length < 8) invalid()
      height = bytes.getUint16(pos + 3)
      width = bytes.getUint16(pos + 5)
    }
    pos += length
  }
  return { width, height, orientation }
}

function webp(bytes) {
  const chunk = fourCC(bytes, 12)
  if (chunk === 'VP8 ') return { width: bytes.getUint16(26, true) & 0x3fff, height: bytes.getUint16(28, true) & 0x3fff }
  if (chunk === 'VP8L') {
    const size = bytes.getUint32(21, true)
    return { width: (size & 0x3fff) + 1, height: ((size >>> 14) & 0x3fff) + 1 }
  }
  if (chunk !== 'VP8X') invalid()
  const dimension = offset => 1 + bytes.getUint16(offset, true) + bytes.getUint8(offset + 2) * 65536
  return { width: dimension(24), height: dimension(27) }
}

async function chunkOrientation(view, blob, bytes, png) {
  // Skip compressed pixels by chunk length, not by scanning their contents.
  let offset = png ? 8 : 12, base = 0
  for (let i = 0; i < 256 && offset + 8 <= blob.size; i++) {
    if (offset + 8 > base + bytes.byteLength) {
      base = offset
      bytes = new view.DataView(await blob.slice(offset, offset + 4096).arrayBuffer())
    }
    const pos = offset - base
    const type = fourCC(bytes, png ? pos + 4 : pos)
    const length = bytes.getUint32(png ? pos : pos + 4, !png)
    if (type === (png ? 'eXIf' : 'EXIF')) {
      if (length > 65536 || offset + 8 + length > blob.size) invalid()
      if (pos + 8 + length <= bytes.byteLength) return exif(bytes, pos + 8, pos + 8 + length)
      return exif(new view.DataView(await blob.slice(offset + 8, offset + 8 + length).arrayBuffer()), 0, length)
    }
    if (type === 'IEND') break
    offset += length + (png ? 12 : 8 + (length % 2))
  }
  return 1
}

export async function imageMetadata(view, blob, readOrientation) {
  const bytes = new view.DataView(await blob.slice(0, 256 * 1024).arrayBuffer())
  if (bytes.byteLength < 12) invalid()
  let size, format, orientation = 1
  if (bytes.getUint16(0) === 0xffd8) {
    format = 'jpeg'
    size = jpeg(bytes)
    orientation = size.orientation
  } else if (bytes.getUint32(0) === 0x89504e47 && bytes.getUint32(4) === 0x0d0a1a0a && fourCC(bytes, 12) === 'IHDR') {
    format = 'png'
    size = { width: bytes.getUint32(16), height: bytes.getUint32(20) }
    if (readOrientation) orientation = await chunkOrientation(view, blob, bytes, true)
  } else if (fourCC(bytes, 0) === 'GIF8') {
    format = 'gif'
    size = { width: bytes.getUint16(6, true), height: bytes.getUint16(8, true) }
  } else if (fourCC(bytes, 0) === 'RIFF' && fourCC(bytes, 8) === 'WEBP') {
    format = 'webp'
    size = webp(bytes)
    if (readOrientation && fourCC(bytes, 12) === 'VP8X' && (bytes.getUint8(20) & 8)) orientation = await chunkOrientation(view, blob, bytes, false)
  } else invalid()
  checkDimensions(size.width, size.height)
  return { width: size.width, height: size.height, orientation: orientations[orientation - 1], format }
}

export function videoFormat(bytes) {
  if (bytes.byteLength >= 12 && fourCC(bytes, 4) === 'ftyp') return fourCC(bytes, 8) === 'qt  ' ? 'mov' : 'mp4'
  if (bytes.byteLength >= 4 && bytes.getUint32(0) === 0x1a45dfa3) return 'webm'
  invalid()
}

// EBML element sizes and track numbers are variable-length integers. Only an
// element size may use the all-ones marker (an open-ended segment/cluster).
function vint(bytes, pos, id = false) {
  const head = bytes.getUint8(pos), length = Math.clz32(head) - 23
  if (length > (id ? 4 : 8)) invalid()
  const mask = 0xff >>> length
  let value = id ? head : head & mask, open = !id && value === mask
  for (let i = 1; i < length; i++) {
    const byte = bytes.getUint8(pos + i)
    value = value * 256 + byte
    open &&= byte === 255
  }
  if (!open && !Number.isSafeInteger(value)) invalid()
  return { value: open ? Infinity : value, length }
}

// Views are bounded to the selected child; malformed fields cannot consume
// unrelated siblings. The traversal depth is fixed by the metadata queries.
function container(view, webm) {
  let remaining = 65536
  function* children(bytes, name) {
    if (!bytes) invalid()
    for (let pos = 0; pos < bytes.byteLength;) {
      if (--remaining < 0) invalid()
      let type, start, end
      if (webm) {
        const id = vint(bytes, pos, true), size = vint(bytes, pos + id.length)
        start = pos + id.length + size.length
        type = id.value
        end = size.value === Infinity ? bytes.byteLength : start + size.value
      } else {
        const size = bytes.getUint32(pos)
        type = fourCC(bytes, pos + 4)
        start = pos + (size === 1 ? 16 : 8)
        end = size === 0 ? bytes.byteLength : pos + (size === 1 ? Number(bytes.getBigUint64(pos + 8)) : size)
      }
      if (end < start || end > bytes.byteLength) invalid()
      if (name === type) yield new view.DataView(bytes.buffer, bytes.byteOffset + start, end - start)
      pos = end
    }
  }
  const child = (bytes, name) => children(bytes, name).next().value
  return { children, child }
}

// Browser-recorded fragmented MP4s have an empty stts. Each run either lists
// its own sample durations or inherits the fragment/track default.
function fragmentTiming(bytes, movie, trackId, child, children) {
  let defaultTicks = 0, samples = 0, ticks = 0
  for (const entry of children(child(movie, 'mvex'), 'trex')) {
    if (entry.getUint32(4) === trackId) defaultTicks = entry.getUint32(12)
  }
  for (const fragment of children(bytes, 'moof')) {
    for (const track of children(fragment, 'traf')) {
      const header = child(track, 'tfhd')
      if (!header || header.getUint32(4) !== trackId) continue
      const flags = header.getUint32(0)
      const offset = 8 + (flags & 1 ? 8 : 0) + (flags & 2 ? 4 : 0)
      const sampleTicks = flags & 8 ? header.getUint32(offset) : defaultTicks
      for (const run of children(track, 'trun')) {
        const fields = run.getUint32(0), count = run.getUint32(4)
        const start = 8 + (fields & 1 ? 4 : 0) + (fields & 4 ? 4 : 0)
        const stride = 4 * ((fields >> 8 & 1) + (fields >> 9 & 1) + (fields >> 10 & 1) + (fields >> 11 & 1))
        samples += count
        if (samples > 1000000 || start + stride * count > run.byteLength) invalid()
        if (fields & 0x100) {
          for (let i = 0; i < count; i++) ticks += run.getUint32(start + i * stride)
        } else {
          if (count && !sampleTicks) invalid()
          ticks += count * sampleTicks
        }
      }
    }
  }
  return { samples, ticks }
}

function mp4Track(view, bytes) {
  const { children, child } = container(view, false)
  const movie = child(bytes, 'moov')
  if (!movie) invalid()
  for (const track of children(movie, 'trak')) {
    const media = child(track, 'mdia'), handler = child(media, 'hdlr')
    if (!handler || fourCC(handler, 8) !== 'vide') continue
    const header = child(track, 'tkhd'), mediaHeader = child(media, 'mdhd')
    if (!header || !mediaHeader) invalid()
    const matrix = header.getUint8(0) === 1 ? 52 : 40
    const rotation = [0, 4, 12, 16].map(offset => header.getInt32(matrix + offset) / 65536).join(',')
    const index = ['1,0,0,1', '-1,0,0,1', '-1,0,0,-1', '1,0,0,-1', '0,1,1,0', '0,1,-1,0', '0,-1,-1,0', '0,-1,1,0'].indexOf(rotation)
    if (index < 0) invalid()
    const scale = mediaHeader.getUint32(mediaHeader.getUint8(0) === 1 ? 20 : 12)
    const timing = child(child(child(media, 'minf'), 'stbl'), 'stts')
    if (!timing || !scale) invalid()
    const count = timing.getUint32(4)
    if (count > 65536 || count * 8 + 8 > timing.byteLength) invalid()
    let samples = 0, ticks = 0
    for (let i = 0; i < count; i++) {
      const n = timing.getUint32(8 + i * 8)
      samples += n
      ticks += n * timing.getUint32(12 + i * 8)
    }
    if (!count) {
      const trackId = header.getUint32(header.getUint8(0) === 1 ? 20 : 12)
      const timing = fragmentTiming(bytes, movie, trackId, child, children)
      samples = timing.samples
      ticks = timing.ticks
    }
    if (!Number.isSafeInteger(ticks) || ticks <= 0) invalid()
    return { fps: samples * scale / ticks, duration: ticks / scale, orientation: orientations[index] }
  }
  invalid()
}

function uint(bytes) {
  if (!bytes?.byteLength || bytes.byteLength > 8) invalid()
  let value = 0
  for (let i = 0; i < bytes.byteLength; i++) value = value * 256 + bytes.getUint8(i)
  if (!Number.isSafeInteger(value)) invalid()
  return value
}

function webmTrack(view, bytes, duration) {
  const { children, child } = container(view, true)
  const segment = child(bytes, 0x18538067)
  if (!segment) invalid()
  const tracks = child(segment, 0x1654ae6b)
  for (const track of children(tracks, 0xae)) {
    if (uint(child(track, 0x83)) !== 1) continue
    const video = child(track, 0xe0), projection = child(video, 0x7670)
    const roll = projection && child(projection, 0x7675)
    const angle = !roll ? 0 : roll.byteLength === 4 ? roll.getFloat32(0) : roll.getFloat64(0)
    const orientation = ['up', 'left', 'down', 'right'][((angle + 360) % 360) / 90]
    if (!orientation) invalid()
    const frameDuration = child(track, 0x23e383)
    let fps = frameDuration && 1e9 / uint(frameDuration)
    if (fps && Number.isFinite(duration)) return { fps, orientation }

    // MediaRecorder often omits duration and default frame interval. Recover
    // them from video block timestamps, never from a made-up playback rate.
    const number = uint(child(track, 0xd7)), scale = child(child(segment, 0x1549a966), 0x2ad7b1)
    const seconds = (scale ? uint(scale) : 1000000) / 1e9
    let first = Infinity, last = -Infinity, frames = 0
    for (const cluster of children(segment, 0x1f43b675)) {
      const base = uint(child(cluster, 0xe7))
      const visit = block => {
        const id = vint(block, 0)
        if (id.value !== number) return
        if (block.getUint8(id.length + 2) & 6) invalid() // Laced video.
        const time = base + block.getInt16(id.length)
        first = Math.min(first, time)
        last = Math.max(last, time)
        frames++
      }
      for (const block of children(cluster, 0xa3)) visit(block)
      for (const group of children(cluster, 0xa0)) visit(child(group, 0xa1))
    }
    if (!fps) fps = (frames - 1) / ((last - first) * seconds)
    return { fps, orientation, duration: (last - first) * seconds + 1 / fps }
  }
  invalid()
}

export function videoMetadata(view, bytes, type, nativeDuration) {
  const track = type === 'webm' ? webmTrack(view, bytes, nativeDuration) : mp4Track(view, bytes)
  const duration = Number.isFinite(nativeDuration) && nativeDuration > 0 ? nativeDuration : track.duration
  if (!Number.isFinite(track.fps) || track.fps <= 0 || !Number.isFinite(duration) || duration <= 0) invalid()
  return { type, duration, orientation: track.orientation, fps: track.fps, size: bytes.byteLength / 1024, bitrate: bytes.byteLength * 8 / duration / 1000 }
}
