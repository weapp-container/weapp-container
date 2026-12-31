// Shared PACK state for native and software RGBA8 reads. The host bridge
// returns packed rows; JS owns the destination layout, including subviews.
function __container_webgl_pack(gl, version2, fail) {
  let alignment = 4, length = 0, skipRows = 0, skipPixels = 0;
  function get(name) {
    if (name === gl.PACK_ALIGNMENT) return alignment;
    if (version2) {
      if (name === gl.PACK_ROW_LENGTH) return length;
      if (name === gl.PACK_SKIP_ROWS) return skipRows;
      if (name === gl.PACK_SKIP_PIXELS) return skipPixels;
    }
    return null;
  }
  function set(name, param) {
    if (name === gl.PACK_ALIGNMENT) {
      if (param !== 1 && param !== 2 && param !== 4 && param !== 8) return fail(gl.INVALID_VALUE);
      alignment = param;
    } else if (version2 && (name === gl.PACK_ROW_LENGTH || name === gl.PACK_SKIP_ROWS || name === gl.PACK_SKIP_PIXELS)) {
      param |= 0;
      if (param < 0) return fail(gl.INVALID_VALUE);
      if (name === gl.PACK_ROW_LENGTH) length = param;
      else if (name === gl.PACK_SKIP_ROWS) skipRows = param;
      else skipPixels = param;
    } else fail(gl.INVALID_ENUM);
  }
  function read(native, target, extent, buffer, x, y, width, height, format, type, pixels, offset) {
    if (format !== gl.RGBA || type !== gl.UNSIGNED_BYTE) return fail(gl.INVALID_ENUM);
    if (!(pixels instanceof Uint8Array || pixels instanceof Uint8ClampedArray)) return fail(gl.INVALID_OPERATION);
    x |= 0; y |= 0; width |= 0; height |= 0;
    if (width < 0 || height < 0) return fail(gl.INVALID_VALUE);
    if (!width || !height) return;
    const row = width * 4;
    const rowLength = length || width;
    if (!version2 || offset === undefined) offset = 0;
    if (!Number.isSafeInteger(offset) || offset < 0 || skipPixels + width > rowLength) return fail(gl.INVALID_OPERATION);
    const stride = Math.ceil(rowLength * 4 / alignment) * alignment;
    const start = offset + skipRows * stride + skipPixels * 4;
    const end = start + (height - 1) * stride + row;
    if (!Number.isSafeInteger(end) || end > pixels.length) return fail(gl.INVALID_OPERATION);
    const left = Math.max(x, 0), bottom = Math.max(y, 0);
    const w = Math.min(x + width, extent.width) - left;
    const h = Math.min(y + height, extent.height) - bottom;
    const clipped = w !== width || h !== height;
    const copy = w > 0 && h > 0;
    if (native && copy) {
      buffer = native.read(target, [left, bottom, w, h]);
      if (!buffer || buffer.length !== w * h * 4) return fail(gl.INVALID_OPERATION);
      if (!clipped && stride === row) {
        pixels.set(buffer, start);
        return;
      }
    }
    // Only actual pixels are zeroed, not skipped cells or padding bytes.
    const srcStride = (native ? w : extent.width) * 4;
    let src = native ? 0 : bottom * srcStride + left * 4;
    const first = bottom - y;
    const prefix = (left - x) * 4;
    for (let i = 0, dst = start; i < height; i++, dst += stride) {
      if (!copy || i < first || i >= first + h) {
        pixels.fill(0, dst, dst + row);
        continue;
      }
      if (prefix) pixels.fill(0, dst, dst + prefix);
      pixels.set(buffer.subarray(src, src + w * 4), dst + prefix);
      if (prefix + w * 4 < row) pixels.fill(0, dst + prefix + w * 4, dst + row);
      src += srcStride;
    }
  }
  return {get, set, read};
}

function __webgl_image_bytes(source, copyBytes, previous = null) {
  if (!source) return null;
  if (typeof __container_offscreen_image_bytes === "function") {
    const image = __container_offscreen_image_bytes(source);
    if (image !== undefined) return image;
  }
  if (source.data && source.width > 0 && source.height > 0) {
    const bytes = copyBytes(source.data);
    if (!bytes) return null;
    return { width: source.width | 0, height: source.height | 0, bytes, id: 0 };
  }
  const bitmap = source.__containerBitmap;
  return bitmap && typeof __container_sprite_snapshot === 'function'
    ? __container_sprite_snapshot(bitmap, previous, copyBytes) : null;
}

// The WebGL 1 caller passes only private snapshots, never borrowed views.
function __webgl_upload_texture(gl, fail, format, width, height, bytes, alignment, flipY, premultiply) {
  const channels = format === gl.RGBA ? 4 : format === gl.RGB ? 3 : format === gl.LUMINANCE_ALPHA ? 2
    : format === gl.ALPHA || format === gl.LUMINANCE ? 1 : 0;
  if (!channels) return fail(gl.INVALID_ENUM);
  const row = width * channels;
  const stride = Math.ceil(row / alignment) * alignment;
  const needed = stride * (height - 1) + row;
  if (bytes && bytes.length < needed) return fail(gl.INVALID_OPERATION);
  if (channels === 4 && !flipY && !premultiply && stride === row && bytes?.length === needed) return bytes;
  const rgba = new Uint8Array(width * height * 4);
  if (!bytes) {
    if (format === gl.RGB || format === gl.LUMINANCE) {
      for (let i = 3; i < rgba.length; i += 4) rgba[i] = 255;
    }
    return rgba;
  }
  for (let y = 0; y < height; y++) {
    const input = (flipY ? height - 1 - y : y) * stride;
    for (let x = 0; x < width; x++) {
      const src = input + x * channels;
      const dst = (y * width + x) * 4;
      const alpha = channels === 4 ? bytes[src + 3] : channels === 2 ? bytes[src + 1] : format === gl.ALPHA ? bytes[src] : 255;
      const scale = premultiply ? alpha / 255 : 1;
      const red = format === gl.ALPHA ? 0 : bytes[src];
      rgba[dst] = Math.round(red * scale);
      rgba[dst + 1] = Math.round((channels >= 3 ? bytes[src + 1] : red) * scale);
      rgba[dst + 2] = Math.round((channels >= 3 ? bytes[src + 2] : red) * scale);
      rgba[dst + 3] = alpha;
    }
  }
  return rgba;
}

// Only the base image is mutable. Sub-image writes must leave previously
// generated levels intact until the next explicit generateMipmap call.
function __webgl_build_levels(texture) {
  const levels = texture.mipmap || [null];
  let level = 1;
  let source = texture;
  while (source.width > 1 || source.height > 1) {
    const width = Math.max(1, source.width >> 1);
    const height = Math.max(1, source.height >> 1);
    const image = levels[level] || (levels[level] = { width, height, data: new Uint8Array(width * height * 4) });
    const data = image.data;
    const bytes = source.data;
    // Linear downsampling at destination texel centres. Also handles 1xN and
    // the odd dimensions accepted by WebGL 2 without reading past a row.
    for (let y = 0; y < height; y++) {
      const v = (y + 0.5) * source.height / height - 0.5;
      const top = Math.floor(v), fy = v - top;
      const dy = source.height > 1 ? source.width * 4 : 0;
      for (let x = 0; x < width; x++) {
        const u = (x + 0.5) * source.width / width - 0.5;
        const left = Math.floor(u), fx = u - left;
        const dx = source.width > 1 ? 4 : 0;
        const src = 4 * (top * source.width + left);
        const dst = 4 * (y * width + x);
        for (let c = 0; c < 4; c++) {
          const i = src + c;
          const a = bytes[i] * (1 - fx) + bytes[i + dx] * fx;
          const b = bytes[i + dy] * (1 - fx) + bytes[i + dy + dx] * fx;
          data[dst + c] = Math.round(a * (1 - fy) + b * fy);
        }
      }
    }
    source = image;
    level++;
  }
  return levels;
}
function __webgl_filter_level(texture, level, uv, linear, out) {
  const image = level === 0 ? texture : texture.mipmap[level];
  if (linear) return __webgl_sample_linear(image, uv[0], uv[1], texture, out);
  return __webgl_texel(image, __webgl_nearest(uv[0], image.width, texture.wrapS), __webgl_nearest(uv[1], image.height, texture.wrapT), out);
}
function __webgl_footprint(texture, a, b) {
  const x = (b[0] - a[0]) * texture.width, y = (b[1] - a[1]) * texture.height;
  return x * x + y * y;
}
function __webgl_sample(texture, expr, env) {
  if (!__webgl_texture_complete(texture)) return [0, 0, 0, 1];
  const min = texture.minFilter, mag = texture.magFilter;
  if (min === mag || !env.quad) return __webgl_filter_level(texture, 0, __webgl_eval(expr, env).d, mag === 9729);
  // Evaluate the actual UV expression in neighbouring lanes, before wrap or
  // clamp. Local variables and dependent reads can change the footprint.
  const quad = env.quad;
  let entry = quad.coords.get(expr);
  if (!entry) {
    entry = { step: -1, values: [] };
    quad.coords.set(expr, entry);
  }
  const coords = entry.values;
  if (entry.step !== quad.step) {
    for (let i = 0; i < 4; i++) coords[i] = __webgl_eval(expr, quad.lanes[i]).d;
    entry.step = quad.step;
  }
  const lane = env.lane, uv = coords[lane];
  const radius2 = Math.max(__webgl_footprint(texture, uv, coords[lane ^ 1]), __webgl_footprint(texture, uv, coords[lane ^ 2]));
  const crossover = mag === 9729 && (min === 9984 || min === 9986) ? 2 : 1;
  if (!(radius2 > crossover)) return __webgl_filter_level(texture, 0, uv, mag === 9729);
  if (min < 9984) return __webgl_filter_level(texture, 0, uv, min === 9729);
  const level = Math.min(texture.mipmap.length - 1, Math.log2(radius2) * 0.5);
  const linear = min === 9985 || min === 9987;
  if (min < 9986) return __webgl_filter_level(texture, Math.round(level), uv, linear);
  const lower = Math.floor(level), weight = level - lower;
  const a = __webgl_filter_level(texture, lower, uv, linear);
  if (weight) {
    const b = __webgl_filter_level(texture, lower + 1, uv, linear);
    for (let i = 0; i < 4; i++) a[i] += weight * (b[i] - a[i]);
  }
  return a;
}
function __webgl_sample_linear(texture, u, v, sampler, data = [0, 0, 0, 0]) {
  const x = u * texture.width - 0.5;
  const y = v * texture.height - 0.5;
  const x0 = Math.floor(x);
  const y0 = Math.floor(y);
  const fx = x - x0;
  const fy = y - y0;
  // Work in texel space before wrapping. Exactly aligned taps need one or
  // two texels, not four. Do not round near-centre taps onto the fast path.
  const width = texture.width, height = texture.height;
  const pixels = texture.data;
  const col = x0 >= 0 && x0 < width ? x0 : __webgl_wrap_index(x0, width, sampler.wrapS);
  const row = y0 >= 0 && y0 < height ? y0 : __webgl_wrap_index(y0, height, sampler.wrapT);
  if (fx === 0 && fy === 0) return __webgl_texel(texture, col, row, data);
  const left = col * 4, bottom = row * width * 4;
  const right = x0 >= 0 && x0 + 1 < width ? left + 4 : __webgl_wrap_index(x0 + 1, width, sampler.wrapS) * 4;
  const top = y0 >= 0 && y0 + 1 < height ? bottom + width * 4 : __webgl_wrap_index(y0 + 1, height, sampler.wrapT) * width * 4;
  if (fx === 0 || fy === 0) {
    const origin = bottom + left;
    const next = fx === 0 ? top + left : bottom + right;
    const t = fx === 0 ? fy : fx;
    for (let i = 0; i < 4; i++) data[i] = (pixels[origin + i] * (1 - t) + pixels[next + i] * t) / 255;
    return data;
  }
  for (let i = 0; i < 4; i += 1) {
    const a = pixels[bottom + left + i] * (1 - fx) + pixels[bottom + right + i] * fx;
    const b = pixels[top + left + i] * (1 - fx) + pixels[top + right + i] * fx;
    data[i] = (a * (1 - fy) + b * fy) / 255;
  }
  return data;
}
function __webgl_nearest(norm, size, mode) {
  if (mode === 33071) {
    if (!(norm > 0)) return 0;
    if (norm >= 1) return size - 1;
    const index = Math.floor(norm * size);
    return index >= size ? size - 1 : index;
  }
  if (mode === 33648) {
    let w = norm % 2;
    if (w < 0) w += 2;
    if (w > 1) w = 2 - w;
    if (w >= 1) return size - 1;
    if (!(w > 0)) return 0;
    const index = Math.floor(w * size);
    return index >= size ? size - 1 : index;
  }
  let w = norm % 1;
  if (w < 0) w += 1;
  const index = Math.floor(w * size);
  return index >= size || index < 0 ? 0 : index;
}
function __webgl_wrap_index(index, size, mode) {
  if (mode === 33071) {
    if (index < 0) return 0;
    if (index >= size) return size - 1;
    return index;
  }
  if (mode === 33648) {
    const period = size * 2;
    let i = index % period;
    if (i < 0) i += period;
    if (i >= size) i = period - 1 - i;
    return i;
  }
  let i = index % size;
  if (i < 0) i += size;
  return i;
}
function __webgl_texel(texture, x, y, out = [0, 0, 0, 0]) {
  const offset = (y * texture.width + x) * 4;
  for (let i = 0; i < 4; i++) out[i] = texture.data[offset + i] / 255;
  return out;
}
