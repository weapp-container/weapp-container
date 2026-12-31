// Decode the bitmap formats a canvas sprite needs before drawImage. PNG is the
// format Cocos and WeChat texture loaders actually ship. RGBA8 is the same
// pixels without compression, used when a caller already decoded them. BMP is
// uncompressed 24/32-bit BI_RGB. Failures return null so Image.onerror can
// fire; this file does not touch the host error queue.
// Bitmap IDs are local to an AppService; page replay additionally scopes them
// by CanvasOwnerKey. Replacing src must not change earlier drawImage commands.
function __container_new_image(schedule, usable) {
  let source = "", revision = 0;
  const value = { width: 0, height: 0, complete: false, onload: null, onerror: null };
  // Game images enqueue each completion's listener. Page images belong to a
  // live node and only notify for its current src. Never retain old pixels.
  function notify(generation, event) {
    if (!usable) {
      const callback = value[event];
      if (typeof callback === "function") schedule(function() { callback.call(value); }, 0);
      return;
    }
    schedule(function() {
      if (generation !== revision || !usable()) return;
      const callback = value[event];
      if (typeof callback === "function") callback.call(value);
    }, 0);
  }
  __container_canvas_intrinsics.define(value, "src", {
    __proto__: null, enumerable: true,
    get: function() { return source; },
    set: function(next) {
      if (usable && !usable()) return;
      source = String(next == null ? "" : next);
      const generation = ++revision;
      value.width = value.height = 0;
      value.complete = false;
      delete value.__containerBitmap;
      const decoded = __container_load_image_source(source);
      if (generation !== revision) return;
      if (decoded) {
        value.width = decoded.width;
        value.height = decoded.height;
        value.__containerBitmap = __container_sprite_bitmap(++__container_next_bitmap, decoded);
      }
      value.complete = true;
      notify(generation, decoded ? "onload" : "onerror");
    }
  });
  return value;
}
const __sprite_encoded_limit = 8 * 1024 * 1024;
function __container_decode_image_bytes(bytes) {
  if (!bytes || !Number.isSafeInteger(bytes.length) || bytes.length < 8) return null;
  if (bytes[0] === 0x89 && bytes[1] === 0x50 && bytes[2] === 0x4e && bytes[3] === 0x47) return decodePng(bytes);
  if (bytes[0] === 0x42 && bytes[1] === 0x4d) return decodeBmp(bytes);
  return null;
}
// The host sees no paths or URLs. Only bytes already read by the sandbox
// or the base64 body of a data URI cross this private bootstrap boundary.
const __container_decode_sprite = globalThis.__container_host_decode_sprite;
delete globalThis.__container_host_decode_sprite;
const __container_encode_sprite = globalThis.__container_host_encode_sprite;
delete globalThis.__container_host_encode_sprite;

// Keep native pixels private to this realm. A WebGL upload owns its snapshot:
// sub-image writes must not mutate another texture or the source sprite.
const __sprite_pixels = __container_decode_sprite && new WeakMap();
const __sprite_bytes = Uint8Array;
function __container_sprite_bitmap(id, decoded) {
  const { width, height } = decoded;
  const pixels = __sprite_pixels && __receiver_value(decoded, "pixels");
  if (!pixels) return { id, width, height, rgba: decoded.rgba };
  const bitmap = { id, width, height };
  let encoded;
  const get = () => encoded ??= __container_encode_sprite(pixels);
  __host_define(bitmap, "rgba", {
    __proto__: null, enumerable: true, configurable: true, get,
    set(value) {
      __host_define(bitmap, "rgba", { __proto__: null, value, writable: true, enumerable: true, configurable: true });
    }
  });
  __receiver_set(__sprite_pixels, bitmap, { id, width, height, pixels, get });
  return bitmap;
}
function __container_sprite_snapshot(bitmap, previous, copyBytes) {
  const record = __sprite_pixels && __receiver_get(__sprite_pixels, bitmap);
  if (record && bitmap.width === record.width && bitmap.height === record.height &&
      __receiver_value(__host_get_own(bitmap, "rgba"), "get") === record.get) {
    // Only the private identity assigned on successful src replacement is
    // stable. A public bitmap.id, URL or mutable BufferSource is not a key.
    if (previous && previous.sprite === record.id) return record;
    return { width: record.width, height: record.height, bytes: new __sprite_bytes(record.pixels), id: record.id };
  }
  const width = bitmap.width, height = bitmap.height, encoded = bitmap.rgba;
  if (!Number.isInteger(width) || !Number.isInteger(height) || width < 1 || width > 2048 || height < 1 || height > 2048 ||
      typeof encoded !== "string" || encoded.length > Math.ceil(width * height * 4 / 3) * 4) return null;
  const bytes = copyBytes(decodeBase64(encoded));
  if (!bytes || bytes.length !== width * height * 4) return null;
  return { width, height, bytes, id: 0 };
}
function __container_load_image_source(source) {
  const text = String(source || "");
  const marker = ";base64,";
  const split = text.indexOf(marker);
  if (text.indexOf("data:") === 0 && split > 0) {
    const header = text.slice(5, split).toLowerCase();
    const payload = text.slice(split + marker.length).replace(/\s+/g, "");
    if (header.startsWith("image/rgba8")) {
      const width = headerNumber(header, "width");
      const height = headerNumber(header, "height");
      if (!width || !height || payload.length > Math.ceil(width * height * 4 / 3) * 4) return null;
      const raw = decodeBase64(payload);
      if (!raw || raw.length !== width * height * 4) return null;
      return { width, height, rgba: encodeBase64(raw) };
    }
    // Bound the encoded input before either the host string copy or portable decoding.
    if (payload.length > Math.ceil(__sprite_encoded_limit / 3) * 4) return null;
    if (__container_decode_sprite) {
      const image = __container_decode_sprite(payload);
      if (image !== undefined) return image;
    }
    const decoded = __container_decode_image_bytes(decodeBase64(payload));
    if (!decoded) return null;
    return { width: decoded.width, height: decoded.height, rgba: encodeBase64(decoded.rgba) };
  }
  if (typeof wx !== "undefined" && wx.getFileSystemManager) {
    try {
      const file = wx.getFileSystemManager().readFileSync(text);
      const bytes = file instanceof ArrayBuffer ? new Uint8Array(file) : new Uint8Array(file || []);
      if (__container_decode_sprite) {
        const image = __container_decode_sprite(bytes);
        if (image !== undefined) return image;
      }
      const decoded = __container_decode_image_bytes(bytes);
      if (!decoded) return null;
      return { width: decoded.width, height: decoded.height, rgba: encodeBase64(decoded.rgba) };
    } catch (_) {
      return null;
    }
  }
  return null;
}
function headerNumber(header, name) {
  const match = new RegExp("(?:^|[;,])" + name + "=(\\d+)").exec(header);
  if (!match) return 0;
  const value = Number(match[1]);
  return value > 0 && value <= 2048 ? value : 0;
}
function decodeBase64(text) {
  if (!text || text.length % 4 === 1) return null;
  const table = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
  const padded = text + "===".slice((text.length + 3) % 4);
  const bytes = [];
  for (let index = 0; index < padded.length; index += 4) {
    const a = table.indexOf(padded[index]);
    const b = table.indexOf(padded[index + 1]);
    const c = padded[index + 2] === "=" ? 0 : table.indexOf(padded[index + 2]);
    const d = padded[index + 3] === "=" ? 0 : table.indexOf(padded[index + 3]);
    if (a < 0 || b < 0 || c < 0 || d < 0) return null;
    const value = (a << 18) | (b << 12) | (c << 6) | d;
    bytes.push((value >> 16) & 255);
    if (padded[index + 2] !== "=") bytes.push((value >> 8) & 255);
    if (padded[index + 3] !== "=") bytes.push(value & 255);
  }
  return bytes;
}
function encodeBase64(bytes) {
  const table = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
  let result = "";
  for (let index = 0; index < bytes.length; index += 3) {
    const a = bytes[index];
    const b = index + 1 < bytes.length ? bytes[index + 1] : 0;
    const c = index + 2 < bytes.length ? bytes[index + 2] : 0;
    const value = (a << 16) | (b << 8) | c;
    result += table[(value >> 18) & 63] + table[(value >> 12) & 63];
    result += index + 1 < bytes.length ? table[(value >> 6) & 63] : "=";
    result += index + 2 < bytes.length ? table[value & 63] : "=";
  }
  return result;
}
function decodeBmp(bytes) {
  if (bytes.length < 54) return null;
  const dataOffset = le32(bytes, 10);
  const dib = le32(bytes, 14);
  if (dib < 40) return null;
  const width = leI32(bytes, 18);
  const heightSigned = leI32(bytes, 22);
  const planes = le16(bytes, 26);
  const bitCount = le16(bytes, 28);
  const compression = le32(bytes, 30);
  if (width <= 0 || width > 2048 || planes !== 1 || compression !== 0) return null;
  if (bitCount !== 24 && bitCount !== 32) return null;
  const topDown = heightSigned < 0;
  const height = topDown ? -heightSigned : heightSigned;
  if (height <= 0 || height > 2048) return null;
  const stride = Math.floor((bitCount * width + 31) / 32) * 4;
  if (dataOffset < 14 + dib || dataOffset + stride * height > bytes.length) return null;
  const rgba = new Uint8Array(width * height * 4);
  for (let y = 0; y < height; y += 1) {
    const srcY = topDown ? y : height - 1 - y;
    const row = dataOffset + srcY * stride;
    for (let x = 0; x < width; x += 1) {
      const src = row + x * (bitCount / 8);
      const dest = (y * width + x) * 4;
      rgba[dest] = bytes[src + 2];
      rgba[dest + 1] = bytes[src + 1];
      rgba[dest + 2] = bytes[src];
      rgba[dest + 3] = bitCount === 32 ? bytes[src + 3] : 255;
    }
  }
  return { width: width, height: height, rgba: rgba };
}
function decodePng(bytes) {
  if (bytes.length > __sprite_encoded_limit || bytes.length < 33 || u32(bytes, 4) !== 0x0d0a1a0a ||
      u32(bytes, 8) !== 13 || u32(bytes, 12) !== 0x49484452) return null;
  let width = 0;
  let height = 0;
  let bitDepth = 0;
  let colorType = 0;
  let palette = null;
  let transparency = null;
  const idat = [];
  let offset = 8;
  let sawEnd = false;
  while (offset + 12 <= bytes.length) {
    const length = u32(bytes, offset);
    const type = String.fromCharCode(bytes[offset + 4], bytes[offset + 5], bytes[offset + 6], bytes[offset + 7]);
    if (offset + 12 + length > bytes.length) return null;
    const data = bytes.subarray ? bytes.subarray(offset + 8, offset + 8 + length) : bytes.slice(offset + 8, offset + 8 + length);
    if (type === "IHDR") {
      if (offset !== 8) return null;
      width = u32(data, 0);
      height = u32(data, 4);
      bitDepth = data[8];
      colorType = data[9];
      if (data[10] !== 0 || data[11] !== 0 || data[12] !== 0) return null;
      if (width < 1 || height < 1 || width > 2048 || height > 2048) return null;
      if (bitDepth !== 8 && !((colorType === 0 || colorType === 3)
          && (bitDepth === 1 || bitDepth === 2 || bitDepth === 4))) return null;
      if (colorType !== 0 && colorType !== 2 && colorType !== 3 && colorType !== 4 && colorType !== 6) return null;
    } else if (type === "acTL") {
      return null;
    } else if (type === "PLTE") {
      palette = data;
    } else if (type === "tRNS") {
      transparency = data;
    } else if (type === "IDAT") {
      for (let index = 0; index < data.length; index += 1) idat.push(data[index]);
    } else if (type === "IEND") {
      sawEnd = length === 0 && offset + 12 === bytes.length;
      break;
    }
    offset += 12 + length;
  }
  if (!sawEnd || !idat.length) return null;
  const channels = colorType === 0 ? 1 : colorType === 2 ? 3 : colorType === 3 ? 1 : colorType === 4 ? 2 : 4;
  const rowSamples = Math.ceil(width * bitDepth / 8);
  const inflated = inflateZlib(idat, height * (1 + rowSamples * channels));
  if (!inflated) return null;
  // PNG filters are byte based, even for sub-byte palette and grayscale rows.
  const samples = unfilter(inflated, rowSamples, height, channels);
  const mask = (1 << bitDepth) - 1;
  function sample(index) {
    if (bitDepth === 8) return samples[index];
    const bit = index % width * bitDepth;
    const byte = samples[Math.floor(index / width) * rowSamples + (bit >> 3)];
    return (byte >> (8 - bitDepth - (bit & 7))) & mask;
  }
  if (!samples) return null;
  const rgba = new Uint8Array(width * height * 4);
  for (let index = 0; index < width * height; index += 1) {
    const dest = index * 4;
    if (colorType === 6) {
      const src = index * 4;
      rgba[dest] = samples[src];
      rgba[dest + 1] = samples[src + 1];
      rgba[dest + 2] = samples[src + 2];
      rgba[dest + 3] = samples[src + 3];
    } else if (colorType === 2) {
      const src = index * 3;
      rgba[dest] = samples[src];
      rgba[dest + 1] = samples[src + 1];
      rgba[dest + 2] = samples[src + 2];
      rgba[dest + 3] = 255;
      if (transparency && transparency.length >= 6
          && samples[src] === u16(transparency, 0) && samples[src + 1] === u16(transparency, 2)
          && samples[src + 2] === u16(transparency, 4)) rgba[dest + 3] = 0;
    } else if (colorType === 0) {
      const value = sample(index);
      rgba[dest] = rgba[dest + 1] = rgba[dest + 2] = value * 255 / mask;
      rgba[dest + 3] = transparency && transparency.length >= 2 && value === u16(transparency, 0) ? 0 : 255;
    } else if (colorType === 4) {
      const src = index * 2;
      rgba[dest] = rgba[dest + 1] = rgba[dest + 2] = samples[src];
      rgba[dest + 3] = samples[src + 1];
    } else {
      if (!palette) return null;
      const color = sample(index);
      const entry = color * 3;
      if (entry + 2 >= palette.length) return null;
      rgba[dest] = palette[entry];
      rgba[dest + 1] = palette[entry + 1];
      rgba[dest + 2] = palette[entry + 2];
      rgba[dest + 3] = transparency && color < transparency.length ? transparency[color] : 255;
    }
  }
  return { width: width, height: height, rgba: rgba };
}
function unfilter(data, width, height, channels) {
  const stride = width * channels;
  if (data.length < height * (stride + 1)) return null;
  const out = new Uint8Array(height * stride);
  let input = 0;
  for (let y = 0; y < height; y += 1) {
    const filter = data[input++];
    const row = y * stride;
    const prev = y === 0 ? -1 : row - stride;
    if (filter > 4) return null;
    for (let x = 0; x < stride; x += 1) {
      const raw = data[input++];
      const left = x >= channels ? out[row + x - channels] : 0;
      const up = prev < 0 ? 0 : out[prev + x];
      const upLeft = prev < 0 || x < channels ? 0 : out[prev + x - channels];
      let value = raw;
      if (filter === 1) value += left;
      else if (filter === 2) value += up;
      else if (filter === 3) value += (left + up) >> 1;
      else if (filter === 4) value += paeth(left, up, upLeft);
      out[row + x] = value & 255;
    }
  }
  return out;
}
function paeth(left, up, upLeft) {
  const estimate = left + up - upLeft;
  const leftDistance = Math.abs(estimate - left);
  const upDistance = Math.abs(estimate - up);
  const diagonal = Math.abs(estimate - upLeft);
  if (leftDistance <= upDistance && leftDistance <= diagonal) return left;
  if (upDistance <= diagonal) return up;
  return upLeft;
}
function inflateZlib(bytes, expectedLength) {
  if (bytes.length < 6) return null;
  const cmf = bytes[0];
  const flg = bytes[1];
  if ((cmf & 15) !== 8 || (cmf >> 4) > 7) return null;
  if (((cmf * 256 + flg) % 31) !== 0 || (flg & 32) !== 0) return null;
  try {
    const output = inflateBlocks(bytes, 2, expectedLength);
    if (!output) return null;
    if (output.next + 4 > bytes.length) return null;
    let s1 = 1;
    let s2 = 0;
    for (let index = 0; index < output.bytes.length; index += 1) {
      s1 = (s1 + output.bytes[index]) % 65521;
      s2 = (s2 + s1) % 65521;
    }
    const adler = ((s2 << 16) | s1) >>> 0;
    const expected = u32(bytes, output.next);
    if (adler !== expected) return null;
    return output.bytes;
  } catch (_) {
    return null;
  }
}
function inflateBlocks(bytes, start, expectedLength) {
  const out = new Uint8Array(expectedLength);
  let written = 0;
  let bit = start * 8;
  function take(count) {
    let value = 0;
    for (let index = 0; index < count; index += 1) {
      const byteIndex = bit >> 3;
      if (byteIndex >= bytes.length) throw new Error("truncated");
      value |= ((bytes[byteIndex] >> (bit & 7)) & 1) << index;
      bit += 1;
    }
    return value;
  }
  const lengthBase = [3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131, 163, 195, 227, 258];
  const lengthExtra = [0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0];
  const distBase = [1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537, 2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577];
  const distExtra = [0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13, 13];
  let final = 0;
  while (!final) {
    final = take(1);
    const type = take(2);
    if (type === 0) {
      bit = (bit + 7) & ~7;
      const byteIndex = bit >> 3;
      if (byteIndex + 4 > bytes.length) return null;
      const length = bytes[byteIndex] | (bytes[byteIndex + 1] << 8);
      const complement = bytes[byteIndex + 2] | (bytes[byteIndex + 3] << 8);
      if ((length ^ 0xffff) !== complement) return null;
      const dataStart = byteIndex + 4;
      if (dataStart + length > bytes.length || written + length > expectedLength) return null;
      for (let index = 0; index < length; index += 1) out[written++] = bytes[dataStart + index];
      bit = (dataStart + length) * 8;
      continue;
    }
    if (type === 3) return null;
    let literal;
    let distance;
    if (type === 1) {
      const lengths = [];
      for (let index = 0; index <= 143; index += 1) lengths.push(8);
      for (let index = 144; index <= 255; index += 1) lengths.push(9);
      for (let index = 256; index <= 279; index += 1) lengths.push(7);
      for (let index = 280; index <= 287; index += 1) lengths.push(8);
      literal = huffman(lengths);
      const distances = [];
      for (let index = 0; index < 32; index += 1) distances.push(5);
      distance = huffman(distances);
    } else {
      const literalCount = take(5) + 257;
      const distanceCount = take(5) + 1;
      const codeCount = take(4) + 4;
      const order = [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15];
      const codeLengths = [];
      for (let index = 0; index < 19; index += 1) codeLengths.push(0);
      for (let index = 0; index < codeCount; index += 1) codeLengths[order[index]] = take(3);
      const codeTree = huffman(codeLengths);
      const combined = [];
      while (combined.length < literalCount + distanceCount) {
        const symbol = decodeSymbol(codeTree);
        if (symbol < 16) combined.push(symbol);
        else if (symbol === 16) {
          const repeat = take(2) + 3;
          const previous = combined[combined.length - 1];
          for (let index = 0; index < repeat; index += 1) combined.push(previous);
        } else if (symbol === 17) {
          const repeat = take(3) + 3;
          for (let index = 0; index < repeat; index += 1) combined.push(0);
        } else {
          const repeat = take(7) + 11;
          for (let index = 0; index < repeat; index += 1) combined.push(0);
        }
      }
      if (combined.length !== literalCount + distanceCount) return null;
      literal = huffman(combined.slice(0, literalCount));
      distance = huffman(combined.slice(literalCount));
    }
    for (;;) {
      const symbol = decodeSymbol(literal);
      if (symbol < 256) {
        if (written >= expectedLength) return null;
        out[written++] = symbol;
      }
      else if (symbol === 256) break;
      else {
        const lengthIndex = symbol - 257;
        if (lengthIndex < 0 || lengthIndex >= lengthBase.length) return null;
        const length = lengthBase[lengthIndex] + take(lengthExtra[lengthIndex]);
        const distIndex = decodeSymbol(distance);
        if (distIndex >= distBase.length) return null;
        const offset = distBase[distIndex] + take(distExtra[distIndex]);
        if (offset > written || written + length > expectedLength) return null;
        for (let index = 0; index < length; index += 1, written += 1) out[written] = out[written - offset];
      }
    }
  }
  return written === expectedLength ? { bytes: out, next: (bit + 7) >> 3 } : null;
  function decodeSymbol(tree) {
    let code = 0;
    let first = 0;
    let index = 0;
    for (let length = 1; length <= 15; length += 1) {
      code = (code << 1) | take(1);
      const count = tree.count[length];
      if (code - first < count) return tree.symbol[index + (code - first)];
      index += count;
      first = (first + count) << 1;
    }
    throw new Error("bad huffman");
  }
}
function huffman(lengths) {
  const count = [];
  for (let index = 0; index <= 15; index += 1) count.push(0);
  for (let index = 0; index < lengths.length; index += 1) count[lengths[index]] += 1;
  count[0] = 0;
  const symbol = [];
  const offsets = [];
  let sum = 0;
  for (let length = 1; length <= 15; length += 1) {
    offsets[length] = sum;
    sum += count[length];
  }
  for (let index = 0; index < lengths.length; index += 1) {
    const length = lengths[index];
    if (length !== 0) symbol[offsets[length]++] = index;
  }
  return { count: count, symbol: symbol };
}
function le16(bytes, offset) {
  return bytes[offset] | (bytes[offset + 1] << 8);
}
function le32(bytes, offset) {
  return (bytes[offset] | (bytes[offset + 1] << 8) | (bytes[offset + 2] << 16) | (bytes[offset + 3] * 16777216)) >>> 0;
}
function leI32(bytes, offset) {
  return (bytes[offset] | (bytes[offset + 1] << 8) | (bytes[offset + 2] << 16) | (bytes[offset + 3] << 24)) | 0;
}
function u16(bytes, offset) {
  return (bytes[offset] << 8) | bytes[offset + 1];
}
function u32(bytes, offset) {
  return ((bytes[offset] * 16777216) + ((bytes[offset + 1] << 16) | (bytes[offset + 2] << 8) | bytes[offset + 3])) >>> 0;
}
function i32(bytes, offset) {
  const value = bytes[offset] | (bytes[offset + 1] << 8) | (bytes[offset + 2] << 16) | (bytes[offset + 3] << 24);
  return value | 0;
}
