import { copyAnimationRequest, copyAnimationStyles, computedAnimationBaseline, stageAnimationStyles, sameAnimationKey } from './dom-animation-sample.mjs'
/** Evaluated ViewDocument -> isolated browser layout. No Rust rectangles,
 * template evaluation, raw HTML, application scripts or implicit resource URLs.
 * This is a deliberately bounded DOM profile, not a claim of WeChat parity.
 */
export class DomViewError extends Error {
  constructor(code, message, occurrenceId = null) {
    super(`${code}: ${message}`); this.name = 'DomViewError'; this.code = code; this.occurrenceId = occurrenceId;
  }
  toJSON() { return { code: this.code, message: this.message, occurrenceId: this.occurrenceId }; }
}
const fail = message => { throw new DomViewError('ERR_RENDER', message); };
const unsupported = message => { throw new DomViewError('ERR_UNSUPPORTED_CAPABILITY', message); };
const cancelled = () => new DomViewError('ERR_CANCELLED', 'DOM candidate superseded or disposed');
const record = value => value !== null && typeof value === 'object' && !Array.isArray(value);
const nonempty = value => typeof value === 'string' && value.length > 0;
const integer = value => Number.isSafeInteger(value) && value >= 0;
const decimal = value => typeof value === 'string' && /^(?:0|[1-9][0-9]*)$/.test(value) && BigInt(value) <= 18446744073709551615n;
const freeze = value => { if (value && typeof value === 'object') { for (const child of Object.values(value)) freeze(child); Object.freeze(value); } return value; };
const canonical = value => nonempty(value) && !/[\\#?:\x00-\x1f\x7f-\x9f]/.test(value)
  && value.split('/').every(part => part && part !== '.' && part !== '..');
const textControls = new Set(['input', 'textarea']);
const builtins = new Set(['view', 'text', 'image', 'scroll-view', 'input', 'textarea', 'button', 'camera', 'video', 'checkbox', 'checkbox-group', 'label', 'icon', 'canvas']);
const domTag = tag => tag === 'image' ? 'img' : ['input', 'textarea', 'button', 'canvas'].includes(tag) ? tag : builtins.has(tag) || tag === 'page' ? `wx-${tag}` : 'wx-component';
const supportedEvents = new Set(['tap', 'touchstart', 'touchmove', 'touchend', 'touchcancel', 'scroll', 'input', 'change', 'focus', 'blur', 'confirm', 'getphonenumber', 'initdone', 'error', 'stop', 'scancode', 'play', 'pause', 'ended', 'timeupdate', 'fullscreenchange', 'waiting', 'loadedmetadata', 'progress']);
const touchEvents = new Set(['touchstart', 'touchmove', 'touchend', 'touchcancel']);
const buttonInteractions = new Set(['tap', ...touchEvents, 'confirm']);
const buttonEvents = new Set(['tap', ...touchEvents, 'focus', 'blur', 'getphonenumber']);
const maxEventBatch = 256;
const editAttributes = ['value', 'placeholder', 'disabled', 'maxlength', 'focus', 'cursor', 'selection-start', 'selection-end'];
// ViewDocument already contains the selected branches and expanded repeats.
// These exact WXML controls remain source metadata, never browser attributes.
const evaluatedStructuralAttributes = new Set(['wx:if', 'wx:elif', 'wx:else', 'wx:for', 'wx:for-item', 'wx:for-index', 'wx:key']);
const nativeAttributes = new Map([['text', ['selectable']], ['image', ['mode']], ['scroll-view', ['scroll-x', 'scroll-y']], ['input', ['value', 'placeholder', 'disabled', 'maxlength']], ['textarea', ['value', 'placeholder', 'disabled', 'maxlength']], ['button', ['size', 'plain', 'loading']]]);
const tagAttributes = new Map([['text', ['selectable']], ['image', ['src', 'mode', 'alt']], ['scroll-view', ['scroll-x', 'scroll-y', 'scroll-top', 'scroll-left']], ['input', [...editAttributes, 'type', 'password']], ['textarea', editAttributes], ['button', ['type', 'size', 'plain', 'disabled', 'loading']]]);
const hoverAttributes = ['hover-class', 'hover-start-time', 'hover-stay-time', 'hover-stop-propagation'];
tagAttributes.set('view', hoverAttributes);
tagAttributes.get('scroll-view').push('enable-flex');
tagAttributes.get('button').push('open-type', 'phone-number-no-quota-toast', 'lang', ...hoverAttributes);
tagAttributes.set('checkbox', ['value', 'disabled', 'checked', 'color']);
tagAttributes.set('checkbox-group', []);
tagAttributes.set('label', ['for']);
tagAttributes.set('icon', ['type', 'size', 'color']);
tagAttributes.set('canvas', ['canvas-id', 'type', 'width', 'height', 'disable-scroll']);
tagAttributes.set('camera', ['mode','device-position','flash','frame-size','resolution']);
tagAttributes.set('video', ['src','duration','controls','danmu-list','danmu-btn','enable-danmu','autoplay','loop','muted','initial-time','direction','show-progress','show-fullscreen-btn','show-play-btn','show-center-play-btn','enable-progress-gesture','object-fit','poster','show-mute-btn','title','play-btn-position','enable-play-gesture','enable-auto-rotation','vslide-gesture','vslide-gesture-in-fullscreen','show-screen-lock-button','picture-in-picture-mode','enable-background-playback']);
const imageMimes = new Set(['image/png', 'image/jpeg', 'image/webp', 'image/gif']);
const mediaMimes = new Set(['video/mp4','video/webm','video/ogg','audio/mpeg','audio/mp4','audio/aac','audio/wav','audio/webm','audio/ogg']);
const own = (value, key) => Object.hasOwn(value, key);
const attr = (node, name) => own(node.typedAttrs ?? {}, name) ? node.typedAttrs[name] : node.attrs?.[name];
const truth = value => value !== undefined && value !== null && value !== false && value !== 0 && value !== 'false';
const scalar = (value, name) => value == null ? '' : ['string', 'number', 'boolean'].includes(typeof value)
  ? String(value) : fail(`${name} must be a scalar attribute`);
const cssQuote = value => `"${String(value).replace(/\\/g, '\\\\').replace(/"/g, '\\"').replace(/\n/g, '\\a ')}"`;
const clone = value => {
  try { return value === undefined ? null : JSON.parse(JSON.stringify(value)); }
  catch { fail('ordinary JSON data is required at the DOM boundary'); }
};

function exact(value, allowed, name) {
  if (!record(value) || Object.keys(value).some(key => !allowed.includes(key))) fail(`invalid ${name} fields`);
}
// Preflight before acquiring a candidate or leases. Only preparation needs
// the browser attributes and the identity used to retain an accepted bitmap.
function validateCanvasDeclaration(node, attributes) {
  const type = scalar(attr(node, 'type'), 'type'), id = scalar(attr(node, 'canvas-id'), 'canvas-id');
  if (type && type !== '2d' && type !== 'webgl') unsupported(`canvas type ${type}`);
  if (id.length > 256) fail('invalid canvas-id');
  const disableScroll = attr(node, 'disable-scroll');
  scalar(disableScroll, 'canvas disable-scroll');
  for (const name of ['width', 'height']) {
    const value = attr(node, name);
    if (value == null) continue;
    if (!/^\d+$/.test(scalar(value, name)) || Number(value) < 1 || Number(value) > 4096) fail(`invalid canvas ${name}`);
    if (attributes) attributes[name] = String(Number(value));
  }
  if (!attributes) return;
  const owner = node.ownership;
  if (id) attributes['canvas-id'] = id;
  if (type) attributes['data-wc-canvas-type'] = type;
  if (owner.eventOwner != null) attributes['data-wc-canvas-scope'] = owner.eventOwner;
  if (truth(disableScroll)) attributes['data-wc-disable-scroll'] = '';
  return JSON.stringify([id, type, node.key ?? null, owner.documentId, owner.eventOwner ?? null, owner.componentScope ?? null, owner.slotOwner ?? null,
    ...(type ? [scalar(attr(node, 'id'), 'id'), attributes.width ?? '300', attributes.height ?? '150'] : [])]);
}

// Legacy preview and node frames share the same bounded drawing primitives.
// Image sources are authorized separately by each transport.
const checkCanvas = (condition, message) => { if (!condition) throw new Error(message) };
export function canvasDimensions(width, height) {
  checkCanvas(Number.isSafeInteger(width) && width > 0 && width <= 4096 && Number.isSafeInteger(height) && height > 0 && height <= 4096
    && width * height <= 4194304, 'invalid or oversized canvas dimensions')
}

const canvasPaths = new Map([
  ['save', 0], ['restore', 0], ['beginPath', 0], ['closePath', 0], ['stroke', 0], ['fill', 0], ['clip', 0],
  ['moveTo', 2], ['lineTo', 2], ['quadraticCurveTo', 4], ['bezierCurveTo', 6], ['arcTo', 5],
  ['fillRect', 4], ['strokeRect', 4], ['clearRect', 4], ['rect', 4],
  ['translate', 2], ['rotate', 1], ['scale', 2], ['transform', 6], ['setTransform', 6],
])
const canvasSettings = new Map([
  ['setLineCap', 'lineCap'], ['setLineJoin', 'lineJoin'], ['setTextAlign', 'textAlign'], ['setTextBaseline', 'textBaseline'],
  ['setGlobalCompositeOperation', 'globalCompositeOperation'], ['setGlobalAlpha', 'globalAlpha'], ['setLineWidth', 'lineWidth'],
  ['setMiterLimit', 'miterLimit'], ['setImageSmoothing', 'imageSmoothingEnabled'],
])
const canvasScalar = value => Number.isFinite(value) && Math.abs(value) <= 1000000
export function canvasCoordinates(args, start = 0, end = args.length) {
  for (let i = start; i < end; i++) checkCanvas(canvasScalar(args[i]), 'invalid canvas coordinate')
}
function canvasColor(paint, key, value) {
  checkCanvas(typeof value === 'string' && value.length <= 128, 'invalid canvas color')
  // Browsers silently ignore unparseable paints. Distinguish a valid black
  // from an ignored assignment using two distinct initial values.
  paint[key] = '#000000'
  paint[key] = value
  if (paint[key] !== '#000000') return
  paint[key] = '#ffffff'
  paint[key] = value
  checkCanvas(paint[key] !== '#ffffff', 'invalid canvas color')
}

// Admission may probe browser paint/enum parsing but never draws or changes
// the current path. The node caller protects these probes with save/restore.
function validateCanvasCommand(paint, op, args, node) {
  const value = args[0]
  if (node && (op === 'fill' || op === 'clip') && args.length === 1) {
    checkCanvas(value === 'nonzero' || value === 'evenodd', 'invalid canvas winding rule')
  } else if (canvasPaths.has(op)) {
    checkCanvas(args.length === canvasPaths.get(op), 'invalid canvas path arguments')
    canvasCoordinates(args)
    if (op === 'arcTo') checkCanvas(args[4] >= 0, 'invalid canvas arc radius')
  } else if (canvasSettings.has(op)) {
    const key = canvasSettings.get(op)
    checkCanvas(args.length === 1 && typeof value === typeof paint[key], 'invalid canvas setting')
    if (typeof value === 'number') checkCanvas(canvasScalar(value) && (key === 'globalAlpha' ? value >= 0 && value <= 1 : value > 0), 'invalid canvas setting')
    if (typeof value === 'string') {
      checkCanvas(value.length <= 32, 'invalid canvas enum')
      paint[key] = value
      checkCanvas(paint[key] === value, 'unsupported canvas setting')
    }
  } else if (op === 'arc') {
    checkCanvas((args.length === 5 || args.length === 6 && typeof args[5] === 'boolean') && args[2] >= 0, 'invalid canvas arc')
    canvasCoordinates(args, 0, 5)
  } else if (op === 'setFillStyle' || op === 'setStrokeStyle') {
    checkCanvas(args.length === 1, 'invalid canvas style')
    canvasColor(paint, op === 'setFillStyle' ? 'fillStyle' : 'strokeStyle', value)
  } else if (op === 'setFontSize') {
    checkCanvas(canvasScalar(value) && value > 0 && value <= 1024, 'invalid canvas font size')
    if (node && args.length === 2) {
      const font = args[1]
      checkCanvas(typeof font === 'string' && font.length <= 512 && !/[\\;{}()\x00-\x1f]/.test(font)
        && Number(/(?:^|\s)(\d+(?:\.\d+)?)px(?:\s|$)/i.exec(font)?.[1]) === value, 'invalid canvas font')
    } else checkCanvas(args.length === 1, 'invalid canvas font arguments')
  } else if (op === 'setLineDash') {
    checkCanvas(args.length === 2 && Array.isArray(value) && value.length <= 1024 && value.every(n => canvasScalar(n) && n >= 0)
      && canvasScalar(args[1]), 'invalid canvas line dash')
  } else if (op === 'setShadow') {
    checkCanvas(args.length === 4 && canvasScalar(value) && canvasScalar(args[1]) && canvasScalar(args[2]) && args[2] >= 0 && args[2] <= 128, 'invalid canvas shadow')
    canvasColor(paint, 'shadowColor', args[3])
  } else if (op === 'fillText' || op === 'strokeText') {
    checkCanvas((args.length === 3 || args.length === 4) && typeof value === 'string' && value.length <= 8192, 'invalid canvas text')
    canvasCoordinates(args, 1, node && args[3] == null ? 3 : args.length)
  } else throw new Error('unsupported canvas command')
}

function paintCanvasCommand(paint, op, args) {
  if (canvasPaths.has(op) || op === 'arc') paint[op](...args)
  else if (canvasSettings.has(op)) paint[canvasSettings.get(op)] = args[0]
  else if (op === 'setFillStyle') paint.fillStyle = args[0]
  else if (op === 'setStrokeStyle') paint.strokeStyle = args[0]
  else if (op === 'setFontSize') paint.font = args[1] ?? `${args[0]}px sans-serif`
  else if (op === 'setLineDash') {
    paint.setLineDash(args[0])
    paint.lineDashOffset = args[1]
  } else if (op === 'setShadow') {
    paint.shadowOffsetX = args[0]; paint.shadowOffsetY = args[1]
    paint.shadowBlur = args[2]; paint.shadowColor = args[3]
  } else if (op === 'fillText' || op === 'strokeText') {
    if (args[3] == null) paint[op](args[0], args[1], args[2])
    else paint[op](...args)
  } else throw new Error('unsupported canvas command')
}

export function applyCanvasCommand(paint, op, args) {
  validateCanvasCommand(paint, op, args, false)
  paintCanvasCommand(paint, op, args)
}

// Node drawImage accepts only pixels from this exact frame. Never look up a
// URL, a named DOM canvas or a bitmap retained by another declaration.
function decodeCanvasBitmaps(document, entries, bitmaps, pixels) {
  let bytes = 0
  for (const entry of entries) {
    const { id, width, height, rgba } = entry
    const size = width * height * 4
    checkCanvas((integer(id) && id > 0 && id <= 0xffffffff || nonempty(id) && id.length <= 256) && !bitmaps.has(id)
      && integer(width) && width > 0 && width <= 2048 && integer(height) && height > 0 && height <= 2048
      && size <= 4194304 && (bytes += size) <= 33554432
      && (pixels ? rgba === undefined && pixels instanceof Uint8ClampedArray && bytes <= pixels.length
        : typeof rgba === 'string' && rgba.length === Math.ceil(size / 3) * 4), 'invalid canvas bitmap')
    const canvas = document.createElement('canvas')
    bitmaps.set(id, canvas)
    canvas.width = width; canvas.height = height
    const paint = canvas.getContext('2d')
    const image = paint.createImageData(width, height)
    if (pixels) image.data.set(pixels.subarray(bytes - size, bytes))
    else {
      const binary = globalThis.atob(rgba)
      checkCanvas(binary.length === size, 'invalid canvas RGBA length')
      for (let i = 0; i < size; ++i) image.data[i] = binary.charCodeAt(i)
    }
    paint.putImageData(image, 0, 0)
  }
  if (pixels) checkCanvas(bytes === pixels.length, 'invalid canvas RGBA length')
}

export function replayCanvas2dCommands(canvas, payload, depth = 0) {
  const { width, height, reserve, commands, bitmaps } = payload
  canvasDimensions(width, height)
  checkCanvas(typeof reserve === 'boolean' && Array.isArray(commands) && commands.length <= 16384
    && Array.isArray(bitmaps) && bitmaps.length <= 32, 'invalid node canvas batch')
  const images = bitmaps.length ? new Map() : null
  try {
    if (images) decodeCanvasBitmaps(canvas.ownerDocument, bitmaps, images, payload.rgba)
    const reset = !reserve || canvas.width !== width || canvas.height !== height
    if (reset) depth = 0
    const paint = canvas.getContext('2d')
    checkCanvas(paint && !paint.isContextLost?.(), '2D canvas unavailable')
    // Validate the entire delta before mutating even the retained backing.
    // Otherwise a rejected prefix could leak into a later reserve or setData.
    paint.save()
    try {
      let bytes = 0, draws = 0
      for (const { op, args } of commands) {
        checkCanvas(typeof op === 'string' && Array.isArray(args) && args.length <= 10, 'invalid canvas command')
        bytes += 8 * args.length
        if (typeof args[0] === 'string') bytes += args[0].length * 2
        if (Array.isArray(args[0])) bytes += args[0].length * 8
        if (typeof args[1] === 'string') bytes += args[1].length * 2
        checkCanvas(bytes <= 4194304, 'canvas command byte budget exceeded')
        if (op === 'save') checkCanvas(++depth <= 256, 'canvas save depth exceeded')
        if (op === 'restore' && depth) depth--
        if (op === 'drawImage') {
          checkCanvas(args[0] === 'bitmap' && images?.has(args[1]) && args.length === 10 && ++draws <= 32, 'invalid canvas bitmap reference')
          canvasCoordinates(args, 2)
        } else validateCanvasCommand(paint, op, args, true)
      }
    } finally { paint.restore() }

    // A node flush is incremental, unlike a legacy draw(). The native
    // transform, clip, path and save stack survive until an intrinsic resize.
    if (reset) {
      canvas.width = width
      if (canvas.height !== height) canvas.height = height
    }
    for (const { op, args } of commands) {
      if (op === 'drawImage') paint.drawImage(images.get(args[1]), args[2], args[3], args[4], args[5], args[6], args[7], args[8], args[9])
      else paintCanvasCommand(paint, op, args)
    }
    checkCanvas(!paint.isContextLost?.(), 'canvas bitmap unavailable')
    return depth
  } finally {
    if (images) for (const image of images.values()) image.width = image.height = 0
  }
}

function iconState(node) {
  const type = scalar(attr(node, 'type') ?? 'success', 'icon type');
  if (!['success', 'circle'].includes(type)) unsupported(`icon type ${type}`);
  const raw = attr(node, 'size');
  const size = raw == null ? 23 : Number(scalar(raw, 'icon size'));
  if (!Number.isFinite(size) || size <= 0 || size > 1024) fail('invalid icon size');
  const color = attr(node, 'color');
  return { type, size, color: color == null ? null : scalar(color, 'icon color') };
}
/** A tap on a checkbox, or inside a label that contains one, must reach the
 * runtime even when that node declares no other listener. The runtime owns
 * the checked set and emits `change`. */
export function declaresCheckboxToggle(tables, occurrenceId) {
  const containsCheckbox = id => {
    const pending = [id], seen = new Set();
    while (pending.length) {
      const current = pending.pop();
      if (!seen.add(current)) continue;
      for (const [childId, child] of tables.nodes) {
        if (child.parent !== current) continue;
        if (child.node.kind === 'element' && child.node.tag === 'checkbox') return true;
        pending.push(childId);
      }
    }
    return false;
  };
  let entry = tables.nodes.get(occurrenceId);
  while (entry) {
    if (entry.node.kind === 'element' && entry.node.tag === 'checkbox') return true;
    if (entry.node.kind === 'element' && entry.node.tag === 'label' && containsCheckbox(entry.node.occurrenceId)) return true;
    entry = tables.nodes.get(entry.parent);
  }
  return false;
}
function hoverState(node) {
  const button = node.tag === 'button';
  const name = scalar(attr(node, 'hover-class') ?? (button ? 'button-hover' : ''), 'hover-class').trim();
  const classes = name && name !== 'none' ? name.split(/\s+/) : [];
  if (classes.some(token => !/^[a-zA-Z_-][\w-]*$/.test(token))) fail(`invalid ${node.tag} hover-class`);
  const stop = attr(node, 'hover-stop-propagation');
  scalar(stop, 'hover-stop-propagation');
  const delay = (key, fallback) => {
    const value = attr(node, key);
    if (value == null || value === '') return fallback;
    const ms = Number(scalar(value, key));
    if (!Number.isFinite(ms) || ms < 0 || ms > 60000) fail(`invalid ${key}`);
    return ms;
  };
  return { classes, stop: truth(stop),
    start: delay('hover-start-time', button ? 20 : 50), stay: delay('hover-stay-time', button ? 70 : 400) };
}
function buttonState(node) {
  const openType = attr(node, 'open-type');
  if (openType != null && openType !== 'getPhoneNumber' && openType !== 'share') unsupported(`button open-type ${openType}`);
  const type = scalar(attr(node, 'type') ?? 'default', 'button type');
  const size = scalar(attr(node, 'size') ?? 'default', 'button size');
  if (!['default', 'primary', 'warn'].includes(type)) unsupported(`button type ${type}`);
  if (!['default', 'mini'].includes(size)) unsupported(`button size ${size}`);
  for (const name of ['plain', 'disabled', 'loading']) scalar(attr(node, name), `button ${name}`);
  return { type, size, plain: truth(attr(node, 'plain')), disabled: truth(attr(node, 'disabled')), loading: truth(attr(node, 'loading')) };
}
/** Native editing state is identified by the declaration as well as the
 * occurrence. Reused occurrence IDs must not transfer edits between owners or
 * control kinds. Offsets use the browser/JS UTF-16 convention. */
export function domTextControlState(node) {
  if (!textControls.has(node.tag)) fail('text control adapter requires input or textarea');
  const value = scalar(attr(node, 'value'), 'value');
  const type = node.tag === 'textarea' ? 'textarea'
    : truth(attr(node, 'password')) ? 'password' : scalar(attr(node, 'type') ?? 'text', 'type');
  if (node.tag === 'input' && !['text', 'password'].includes(type)) unsupported(`input type ${type}`);
  for (const name of ['disabled', 'password', 'focus']) if (attr(node, name) != null) scalar(attr(node, name), name);
  if (truth(attr(node, 'focus'))) unsupported('declarative input focus before presentation acknowledgement');
  const offset = name => {
    const raw = attr(node, name);
    if (raw == null) return -1;
    scalar(raw, name);
    const number = Number(raw);
    if (!Number.isInteger(number) || number < -1 || number > 2147483647) fail(`invalid ${node.tag} ${name}`);
    return number;
  };
  const maximum = attr(node, 'maxlength') == null ? null : offset('maxlength');
  const cursor = offset('cursor'), start = offset('selection-start'), end = offset('selection-end');
  if ((start >= 0) !== (end >= 0) || (start >= 0 && end < start)) fail('text selection requires an ordered start/end pair');
  const selection = start >= 0 ? { start, end, direction: 'none' }
    : cursor >= 0 ? { start: cursor, end: cursor, direction: 'none' } : null;
  const ownership = node.ownership ?? {};
  return { value, type, placeholder: scalar(attr(node, 'placeholder'), 'placeholder'), disabled: truth(attr(node, 'disabled')), maximum, selection,
    identity: JSON.stringify([node.tag, type, node.key ?? null, ownership.documentId, ownership.eventOwner ?? null, ownership.componentScope ?? null, ownership.slotOwner ?? null]) };
}

export function restoreDomTextControlState(control, previous) {
  const same = previous?.controlIdentity === control.identity;
  const value = same && previous.sourceValue === control.value ? previous.value : control.value;
  const priorSelection = same && previous.selectionStart != null && previous.selectionEnd != null
    ? { start: previous.selectionStart, end: previous.selectionEnd, direction: previous.selectionDirection ?? 'none' } : null;
  const requested = control.selection ?? priorSelection;
  const selection = requested ? { start: Math.min(requested.start, value.length), end: Math.min(requested.end, value.length), direction: requested.direction } : null;
  return { value, selection, focus: same && previous.focus === true && !control.disabled };
}
export function validateDomViewDocument(document) {
  exact(document, ['version', 'sessionId', 'pageId', 'revision', 'routePath', 'profile', 'nodes', 'styleRoots', 'styles', 'resources'], 'ViewDocument');
  if (document.version !== '1.0') throw new DomViewError('ERR_PROTOCOL_VERSION', 'unsupported ViewDocument version');
  if (document.profile !== 'webview') unsupported('DOM presenter requires the explicit webview profile');
  if (!nonempty(document.sessionId) || !integer(document.pageId) || !integer(document.revision)
    || !canonical(document.routePath) || ![document.nodes, document.styleRoots, document.styles, document.resources].every(Array.isArray)) fail('invalid ViewDocument identity or tables');
  const nodes = new Map(), pending = document.nodes.map(node => ({ node, parent: null, depth: 0, buttonAncestor: null }));
  let canvases = 0;
  while (pending.length) {
    const { node, parent, depth, buttonAncestor } = pending.pop();
    if (depth > 256 || nodes.size >= 100000 || !record(node) || !nonempty(node.occurrenceId) || nodes.has(node.occurrenceId)) fail('invalid or over-budget occurrence graph');
    exact(node, node.kind === 'element'
      ? ['kind', 'occurrenceId', 'tag', 'attrs', 'typedAttrs', 'key', 'ownership', 'events', 'children']
      : ['kind', 'occurrenceId', 'value', 'ownership'], 'ViewNode');
    exact(node.ownership, ['eventOwner', 'componentScope', 'slotOwner', 'documentId'], 'ownership');
    if (!canonical(node.ownership.documentId) || !node.ownership.documentId.endsWith('.wxml')
      || ['eventOwner', 'componentScope', 'slotOwner'].some(key => node.ownership[key] != null && !nonempty(node.ownership[key]))) fail('invalid occurrence ownership');
    nodes.set(node.occurrenceId, { node, parent });
    if (node.kind === 'text') { if (typeof node.value !== 'string') fail('invalid text occurrence'); continue; }
    if (node.kind !== 'element' || !nonempty(node.tag) || !record(node.attrs) || !record(node.typedAttrs ?? {})
      || !Array.isArray(node.children) || !Array.isArray(node.events)) fail('invalid element occurrence');
    if (Object.values(node.attrs).some(value => typeof value !== 'string')) fail('invalid legacy attribute projection');
    if (!builtins.has(node.tag) && !nonempty(node.ownership.componentScope)) unsupported(`component ${node.tag} has no DOM adapter`);
    if (['image', 'input', 'textarea', 'canvas'].includes(node.tag) && node.children.length) unsupported(`${node.tag} children`);
    if (node.tag === 'canvas' && ++canvases > 64) fail('canvas count budget exceeded');
    // Native buttons cannot contain independent controls. Preflight the whole
    // evaluated graph before acquiring resources or creating a DOM candidate.
    if (buttonAncestor && (['button', 'input', 'textarea'].includes(node.tag) || attr(node, 'tabindex') != null)) unsupported(`interactive descendant of button ${buttonAncestor}`);
    if (node.tag === 'button') buttonState(node);
    if (node.tag === 'icon') iconState(node);
    if (node.tag === 'canvas') validateCanvasDeclaration(node);
    if (textControls.has(node.tag)) domTextControlState(node);
    const bindings = new Set();
    for (const binding of node.events) {
      exact(binding, ['event', 'handler', 'phase', 'catch'], 'event binding');
      if (!supportedEvents.has(binding.event)) unsupported(`event ${binding.event}`);
      if (node.tag === 'button' && !buttonEvents.has(binding.event)) unsupported(`button event ${binding.event}`);
      const key = `${binding.phase}:${binding.event}`;
      if (!nonempty(binding.handler) || !['capture', 'bubble'].includes(binding.phase) || typeof binding.catch !== 'boolean' || bindings.has(key)) fail('invalid or duplicate event binding');
      bindings.add(key);
    }
    pending.push(...node.children.map(child => ({ node: child, parent: node.occurrenceId, depth: depth + 1,
      buttonAncestor: buttonAncestor ?? (node.tag === 'button' ? node.occurrenceId : null) })));
  }
  if (document.styles.length > 16384 || document.resources.length > 100000) fail('ViewDocument table budget exceeded');
  const sheets = new Map(), sources = new Map(), resources = new Map();
  for (const sheet of document.styles) {
    exact(sheet, ['id', 'scopeId', 'ir'], 'stylesheet');
    const path = sheet.id?.replace(/^style:/, ''), key = JSON.stringify([sheet.id, sheet.scopeId ?? null]);
    if (!sheet.id?.startsWith('style:') || !canonical(path) || !/\.(wxss|css)$/.test(path)
      || (sheet.scopeId != null && !nonempty(sheet.scopeId)) || sheets.has(key)) fail('invalid stylesheet identity');
    const encoded = JSON.stringify(sheet.ir);
    if (sources.has(sheet.id) && sources.get(sheet.id) !== encoded) fail('scoped stylesheet sources differ');
    sources.set(sheet.id, encoded); sheets.set(key, sheet);
  }
  if (document.styleRoots.some(root => !sources.has(root))) fail('missing stylesheet root');
  for (const resource of document.resources) {
    if (!record(resource) || !canonical(resource.path) || !/^[a-f0-9]{64}$/.test(resource.sha256)
      || !integer(resource.size) || !nonempty(resource.mime) || resources.has(resource.path)) fail('invalid resource descriptor');
    resources.set(resource.path, resource);
  }
  return { nodes, sheets, resources };
}

function resolvePath(owner, reference) {
  if (!nonempty(reference) || /[\\?#:\x00-\x1f\x7f-\x9f]/.test(reference) || reference.startsWith('//')) unsupported(`resource reference ${reference}`);
  const parts = reference.startsWith('/') ? [] : owner.split('/').slice(0, -1);
  for (const part of reference.split('/')) {
    if (!part || part === '.') continue;
    if (part === '..') { if (!parts.length) fail('resource escapes portable package'); parts.pop(); }
    else parts.push(part);
  }
  const path = parts.join('/'); if (!canonical(path)) fail('invalid resolved resource path'); return path;
}

// As in the native image resolver, only the decoded path identifies an asset.
// Resolve after decoding so encoded schemes and parent segments cannot bypass it.
function imagePath(owner, reference) {
  let path = reference.split(/[?#]/, 1)[0];
  if (path.includes('%')) {
    try { path = decodeURIComponent(path); } catch { fail('invalid image path encoding'); }
  }
  return resolvePath(owner, path);
}

// Preserve string escapes (e.g. icon glyphs), but never accept escaped
// identifiers/functions: those could disguise selectors or resource tokens.
function splitCss(value, delimiter) {
  if (typeof value !== 'string' || /[{}\x00]/.test(value) || value.includes('/*')) unsupported('commented or block-valued CSS');
  const parts = []; let start = 0, quote = '', bracket = 0, paren = 0;
  for (let index = 0; index < value.length; index++) {
    const c = value[index];
    if (quote) {
      if (c === '\\') index++;
      else if (c === quote) quote = '';
      continue;
    }
    if (c === '\\') unsupported('escaped CSS outside a string');
    if (c === '"' || c === "'") { quote = c; continue; }
    if (c === '[') bracket++; if (c === ']') bracket--;
    if (c === '(') paren++; if (c === ')') paren--;
    if (bracket < 0 || paren < 0) fail('unbalanced CSS token');
    if (!bracket && !paren && delimiter(c)) { parts.push(value.slice(start, index)); parts.push(c); start = index + 1; }
  }
  if (quote || bracket || paren) fail('unterminated CSS token');
  parts.push(value.slice(start)); return parts;
}
export function scopeDomSelector(selector, scopeToken) {
  if (!/^[a-z0-9]+$/.test(scopeToken)) fail('invalid internal scope token');
  return scopedSelector(selector, scopeToken, 0);
}
function scopedSelector(selector, scopeToken, depth) {
  if (depth > 8) fail('selector nesting limit exceeded');
  if (selector.includes('\\')) unsupported('escaped selector');
  const parts = splitCss(selector, c => /[\s>+~,]/.test(c));
  return parts.map(part => {
    if (!part || /^[\s>+~,]$/.test(part)) return part;
    const type = part.match(/^(\*|[a-zA-Z][\w-]*)/), tag = type?.[1];
    let rest = type ? part.slice(type[0].length) : part;
    let output = tag === '*' ? '*' : tag ? `${domTag(tag)}${builtins.has(tag) || tag === 'page' ? '' : `:where([data-wc-tag=${cssQuote(tag)}])`}` : '';
    let pseudoElement = '';
    while (rest) {
      if (/^:root(?![\w-])/.test(rest)) {
        // The mini-program root is not the host's documentElement. Component
        // variables belong only to the outermost nodes in that owner scope.
        output += scopeToken === 'p' ? '[data-wc-tag="page"]' : `[data-wc-owner="${scopeToken}"]:not(:where([data-wc-owner="${scopeToken}"] > *))`;
        rest = rest.slice(5); continue;
      }
      const logical = rest.match(/^:(not|is|where)\(/);
      if (logical) {
        const end = splitCss(rest, c => c === ')')[0].length;
        const argument = rest.slice(logical[0].length, end);
        if (!argument.trim() || end === rest.length) fail('empty or invalid selector function');
        output += `${logical[0]}${scopedSelector(argument, scopeToken, depth + 1)})`;
        rest = rest.slice(end + 1); continue;
      }
      const token = rest.match(/^(?:[.#][a-zA-Z_][\w-]*|\[(?:[a-zA-Z_][\w-]*)(?:[~|^$*]?=(?:[\w-]+|"[^"\n]*"|'[^'\n]*'))?(?:\s+[is])?\]|:(?:hover|active|focus-visible|focus-within|focus|enabled|disabled|read-only|read-write|placeholder-shown|checked|empty|first-child|last-child|only-child|first-of-type|last-of-type|only-of-type)(?![\w-])|:nth-(?:last-)?(?:child|of-type)\((?:odd|even|[-+0-9n\s]+)\))/);
      if (token) {
        const sourceType = token[0].match(/^\[type(?=\]|[~|^$*]?=)(.*)\]$/i);
        if (sourceType && tag === 'button') output += `[data-wc-button-source-type${sourceType[1]}]`;
        else if (sourceType && (!tag || tag === '*')) {
          // Preserve attribute-selector specificity and generic input[type]
          // matching while keeping WXML appearance independent of HTML type.
          output += `:is(${token[0]}:where(:not(button)),[data-wc-button-source-type${sourceType[1]}]:where(button))`;
        } else output += token[0];
        rest = rest.slice(token[0].length); continue;
      }
      if (/^::?(?:before|after|first-letter|first-line)$/.test(rest)
          || /^::(?:placeholder|selection|-webkit-scrollbar(?:-thumb|-track|-corner)?)$/.test(rest)) {
        pseudoElement = rest; rest = ''; continue;
      }
      unsupported(`selector fragment ${rest}`);
    }
    if (!output) fail('empty CSS selector');
    return `${output}:where([data-wc-owner="${scopeToken}"])${pseudoElement}`;
  }).join('');
}

async function cssValue(value, viewport, resourceUrl, owner) {
  // Some generators minify away the required whitespace on both sides
  // of the binary +/- in calc(). Do not touch strings, URLs or identifiers.
  if (/^(?:calc|min|max|clamp)\(/i.test(value) && !/["'\\]|url\s*\(/i.test(value)) {
    value = value.replace(/(^|[\s(,*/+-])(\d*\.?\d+(?:r?px|em|rem|[dls]?v[hw]|%))\s*([+-])\s*(?=\d|\.|var\(|env\(|constant\()/gi, '$1$2 $3 ');
  }
  if (splitCss(value, c => c === ';').length !== 1) fail('unexpected CSS declaration separator');
  let result = '', quote = '';
  for (let index = 0; index < value.length;) {
    const c = value[index];
    if (quote) {
      result += c;
      if (c === '\\') result += value[++index];
      else if (c === quote) quote = '';
      index++; continue;
    }
    if (c === '"' || c === "'") { quote = c; result += c; index++; continue; }
    const before = value[index - 1] ?? '';
    if (!/[\w-]/.test(before)) {
      const url = value.slice(index).match(/^url\(\s*(?:"([^"]*)"|'([^']*)'|([^\s)'"(]+))\s*\)/i);
      if (url) {
        const reference = url[1] ?? url[2] ?? url[3];
        result += `url(${cssQuote(await resourceUrl(owner, reference))})`; index += url[0].length; continue;
      }
      const inset = value.slice(index).match(/^constant\(\s*(safe-area-inset-(?:top|right|bottom|left))\s*\)/i);
      if (inset) { result += `env(${inset[1].toLowerCase()})`; index += inset[0].length; continue; }
      const size = value.slice(index).match(/^(-?(?:\d+(?:\.\d*)?|\.\d+)(?:[eE][+-]?\d+)?)rpx\b/i);
      if (size) { const pixels = Number(size[1]) * viewport.width / 750; if (!Number.isFinite(pixels)) fail('rpx overflow'); result += `${pixels}px`; index += size[0].length; continue; }
    }
    result += c; index++;
  }
  if (/\b(?:url|image-set|expression)\s*\(/i.test(result.replace(/url\("[^"\n]*"\)/g, ''))) unsupported('unresolved CSS resource or executable value');
  return result;
}
// Keyframes are document-global, unlike our scoped selectors. Rewrite names
// on both sides, without treating timing functions or shorthand keywords as names.
const animationIdentifier = /^-?[a-z_][\w-]*$/i;
const animationKeyword = /^(?:infinite|normal|reverse|alternate|alternate-reverse|forwards|backwards|both|paused|running|ease|ease-in|ease-out|ease-in-out|linear|step-start|step-end)$/i;
function scopeAnimation(value, scope, shorthand) {
  return splitCss(value, c => /[\s,]/.test(c)).map(part => {
    if (!animationIdentifier.test(part) || /^(?:none|initial|inherit|unset|revert|revert-layer)$/i.test(part)
      || (shorthand && animationKeyword.test(part))) return part;
    return `wc-${scope}-${part}`;
  }).join('');
}
function keyframeSelector(value) {
  return typeof value === 'string' && (/^(?:from|to)$/i.test(value)
    || (/^(?:\d+(?:\.\d+)?|\.\d+)%$/.test(value) && parseFloat(value) <= 100));
}
function importPrelude(value) {
  const match = value.trim().match(/^(?:"([^"]+)"|'([^']+)'|url\(\s*(?:"([^"]+)"|'([^']+)'|([^\s()'";]+))\s*\))\s*(.*)$/i);
  if (!match) unsupported('WXSS import syntax');
  return [match[1] ?? match[2] ?? match[3] ?? match[4] ?? match[5], match[6]];
}

const canonicalProperty = name => name.startsWith('--') ? name : name.toLowerCase().replace(/^-(?:webkit|moz|ms|o)-/, '');

// Try the author's spelling first. Only substitute a declaration the actual
// CSS engine accepts. Do not strip prefixes from custom properties or URLs.
function compatibleDeclaration(property, canonical, value, supports) {
  if (property.startsWith('--')) return;
  if (canonical !== property.toLowerCase() && supports(canonical, value)) return [canonical, value];
  if (canonical === 'position' && value === '-webkit-sticky' && supports('position', 'sticky')) return ['position', 'sticky'];
  if (canonical === 'font-weight') {
    const weight = { __proto__: null, regular: '400', medium: '500', semibold: '600' }[value.toLowerCase()];
    if (weight && supports(canonical, weight)) return [canonical, weight];
  }
  // Some emitted WXSS leaves a preprocessor division unevaluated. A valid
  // elliptical radius (two lengths) was accepted above and never reaches here.
  if (/^border(?:-(?:top|bottom)-(?:left|right))?-radius$/.test(canonical)) {
    const ratio = /^(\d*\.?\d+(?:px|rem|em|%))\s*\/\s*(\d*\.?\d+)$/.exec(value);
    if (ratio && Number(ratio[2]) > 0 && supports(canonical, `calc(${value})`)) return [canonical, `calc(${value})`];
  }
  if (/^(?:appearance|user-select|line-clamp|box-orient|font-smoothing|text-size-adjust|background-clip|backdrop-filter|box-decoration-break|mask(?:-[a-z-]+)?)$/.test(canonical)) {
    const alias = `-webkit-${canonical}`;
    if (property !== alias && supports(alias, value)) return [alias, value];
  }
}

const reportedCss = new Set();
export function warnUnsupportedCss(property, owner) {
  // One unavailable browser hint must not discard every other declaration.
  // Diagnostics omit values (possibly user data) and are bounded across HMR.
  const key = property.slice(0, 128);
  if (reportedCss.size < 64 && !reportedCss.has(key)) {
    reportedCss.add(key);
    console.warn(`[WXSS] ${owner.slice(0, 256)}: browser ignored unsupported declaration ${key}`);
  }
}

/** Pure semantic preparation plus an explicitly provided content-addressed
 * resource resolver. It never obtains URLs from source attributes directly. */
export async function prepareDomDocument(document, viewport, { resolveResource, supports = () => true, validateSelector = () => {}, onUnsupportedCss, signal, presentationKey, releaseAfter, animation } = {}) {
  const tables = validateDomViewDocument(document);
  animation = copyAnimationRequest(animation);
  // Every consumed runtime binding has a baseline descriptor, including
  // retained runs which need no new properties. Style patches alone do not
  // authorize a directive, and metadata may only identify actual elements.
  const animationOccurrences = new Set(animation?.baselines.map(item => item.occurrenceId));
  for (const id of animationOccurrences) if (tables.nodes.get(id)?.node.kind !== 'element') fail('animation directive metadata must identify an element occurrence');
  const resourceKey = freeze(clone(validateDomPresentationKey(presentationKey ?? { sessionId: document.sessionId, pageId: String(document.pageId), documentRevision: String(document.revision), presentationRevision: String(document.revision), surfaceGeneration: '0', profile: document.profile }, document)));
  if (!record(viewport) || !['width', 'height'].every(key => Number.isFinite(viewport[key]) && viewport[key] > 0 && viewport[key] <= 4096)) fail('invalid logical viewport');
  const scopes = new Map([[null, 'p']]), leases = [], urls = new Map(), releaseDrains = [], releaseErrors = [];
  let cssBytes = 0, releasePromise;
  const check = () => { if (signal?.aborted) throw cancelled(); };
  const token = scope => { const key = scope ?? null; if (!scopes.has(key)) scopes.set(key, `o${scopes.size}`); return scopes.get(key); };
  // Legacy disposal remains synchronous. Its once-only lease records are
  // shared with the strict asynchronous barrier; returned promises are real
  // owned work, never evidence that cleanup already completed.
  const dispose = () => {
    // A candidate may delegate plan.dispose while its own async disposer still
    // uses the plan. Presenter-owned leases wait for that last-use fence.
    if (releaseAfter && !releaseAfter.ready) return [];
    const errors = [];
    for (const lease of leases.splice(0)) try {
      const result = lease.release?.();
      if (result && typeof result.then === 'function') {
        const drain = Promise.resolve(result).catch(error => { releaseErrors.push(cleanupMessage(error)); throw error; });
        drain.catch(() => {}); releaseDrains.push(drain);
      }
    } catch (error) { const message = cleanupMessage(error); errors.push(message); releaseErrors.push(message); }
    return errors;
  };
  const disposeAsync = () => {
    if (!releasePromise) releasePromise = Promise.resolve(releaseAfter?.promise).then(async () => {
      dispose();
      await Promise.allSettled(releaseDrains);
      if (releaseErrors.length) {
        const error = new DomViewError('ERR_RENDER', 'DOM resource lease cleanup failed');
        error.cleanupErrors = [...new Set(releaseErrors)]; throw error;
      }
    });
    releasePromise.catch(() => {}); return releasePromise;
  };
  async function resourceUrl(owner, reference, media = false) {
    check(); const path = media ? resolvePath(owner, reference) : imagePath(owner, reference), resource = tables.resources.get(path);
    if (!resource || !(media ? mediaMimes : imageMimes).has(resource.mime)) unsupported(`undeclared or unsupported ${media ? 'media' : 'image'} resource ${path}`);
    if (urls.has(path)) return urls.get(path);
    if (resource.size > 16 * 1024 * 1024 || urls.size >= 1024) fail('DOM resource budget exceeded');
    if (typeof resolveResource !== 'function') unsupported('content-addressed DOM resource resolver');
    const lease = await resolveResource(Object.freeze({ ...resource }), Object.freeze({ sessionId: document.sessionId, pageId: document.pageId, revision: document.revision, presentationKey: resourceKey, signal }));
    if (record(lease)) leases.push(lease);
    check(); const url = typeof lease === 'string' ? lease : lease?.url;
    if (!nonempty(url) || /[\x00-\x20"<>]/.test(url) || !/^(?:blob:|https?:\/\/|\/(?!\/)|data:image\/(?:png|jpeg|webp|gif);base64,)/.test(url)) fail('resolver returned an invalid image URL');
    urls.set(path, url); return url;
  }
  // An iframe replacement has no native before-change style. Retain just
  // the authored property names for `transition: all`, never entire rules.
  const properties = new Set();
  let transitions = false;
  async function declarations(entries, owner, scope, conditional = false) {
    if (!Array.isArray(entries)) fail('invalid WXSS declarations');
    const output = [];
    let rejected;
    for (const declaration of entries) {
      if (!record(declaration) || !/^(?:--[\w-]+|-?[a-z][a-z0-9-]*)$/i.test(declaration.property) || typeof declaration.value !== 'string' || typeof declaration.important !== 'boolean') fail('invalid WXSS declaration');
      let property = declaration.property;
      const canonical = canonicalProperty(property);
      if (canonical === 'behavior' || canonical === 'binding') unsupported(`CSS ${property}`);
      let value = await cssValue(declaration.value, viewport, resourceUrl, owner);
      if (!supports(property, value)) {
        // Vendor aliases, feature queries and fallback stacks are deliberate
        // alternatives. Validate resources first, even in inactive branches.
        const alternative = compatibleDeclaration(property, canonical, value, supports);
        if (!alternative) {
          if (!conditional) (rejected ??= []).push({ property, canonical, value });
          continue;
        }
        [property, value] = alternative;
        if (canonical === 'line-clamp' && /^\d+$/.test(value)) {
          output.push('display:-webkit-box;-webkit-box-orient:vertical;overflow:hidden;');
        }
      }
      if (/^animation(?:-name)?$/.test(canonical)) {
        value = scopeAnimation(value, scope, canonical === 'animation');
      }
      if (/^transition(?:-|$)/.test(canonical)) transitions = true;
      else if (!canonical.startsWith('--')) properties.add(canonical);
      output.push(`${property}:${value}${declaration.important ? '!important' : ''};`);
    }
    if (rejected) {
      const accepted = new Set(output.map(css => canonicalProperty(css.slice(0, css.indexOf(':')))));
      for (const { property, canonical, value } of rejected) {
        if (accepted.has(canonical)) continue;
        if (!onUnsupportedCss) unsupported(`CSS ${property}: ${value}`);
        onUnsupportedCss(property, owner);
      }
    }
    return output.join('');
  }
  async function inline(value, owner, scope) {
    if (!value) return '';
    const entries = splitCss(scalar(value, 'style'), c => c === ';').filter(part => part !== ';' && part.trim());
    return declarations(entries.map(entry => {
      const parts = splitCss(entry, c => c === ':'), at = parts.indexOf(':');
      if (at < 0) fail('invalid inline style');
      const raw = parts.slice(at + 1).join('').trim(), important = /!important\s*$/i.test(raw);
      return { property: parts.slice(0, at).join('').trim(), value: raw.replace(/!important\s*$/i, '').trim(), important };
    }), owner, scope);
  }
  const allElements = new Map();
  async function nodes(input) {
    const output = [];
    for (const node of input) {
      check();
      if (node.kind === 'text') { output.push({ ...node }); continue; }
      const builtin = builtins.has(node.tag), known = new Set(['id', 'class', 'style', 'hidden', 'aria-label', 'role', 'tabindex']);
      const extra = tagAttributes.get(node.tag) ?? [];
      const consumedAttributes = new Set();
      for (const name of Object.keys({ ...node.attrs, ...node.typedAttrs })) {
        if (evaluatedStructuralAttributes.has(name)) { consumedAttributes.add(name); continue; }
        // WebP is a decoding hint, not an HTML attribute or resource authority.
        if (node.tag === 'image' && name === 'webp') { scalar(attr(node, name), name); consumedAttributes.add(name); continue; }
        if (/^wx:/i.test(name)) unsupported(`${node.tag} attribute ${name}`);
        if (name === 'animation') {
          if (!animationOccurrences.has(node.occurrenceId)) unsupported(`${node.tag} attribute ${name} has no matching consumed animation metadata`);
          if (!own(node.typedAttrs ?? {}, name)) unsupported('animation requires a typed evaluator binding');
          consumedAttributes.add(name);
          continue;
        }
        if (/^data-wc-/i.test(name)) unsupported('reserved presenter attribute');
        if (known.has(name) || extra.includes(name) || /^(?:data-|mark[:\-]|aria-)/.test(name) || /^(?:capture-)?(?:bind|catch)(?::|[\w])/.test(name)) continue;
        if (!builtin && !/^(?:wx:|on|data-wc-)/i.test(name)) continue; // component props remain data, never DOM attributes
        unsupported(`${node.tag} attribute ${name}`);
      }
      // Component properties are runtime data, even when their names overlap
      // native control attributes. Project only the adapter for this exact tag.
      const domAttributes = {};
      for (const name of nativeAttributes.get(node.tag) ?? []) {
        const value = attr(node, name); if (value != null) domAttributes[name] = scalar(value, name);
      }
      if (node.tag === 'scroll-view') {
        const enabled = attr(node, 'enable-flex');
        scalar(enabled, 'enable-flex');
        if (truth(enabled)) domAttributes['enable-flex'] = '';
      }
      const scopeToken = token(node.ownership.eventOwner);
      const planned = { ...node, domAttributes, domTag: domTag(node.tag), scopeToken, inlineStyle: await inline(attr(node, 'style'), node.ownership.documentId, scopeToken) };
      if (node.tag === 'button' || (node.tag === 'view' && hoverAttributes.some(name => attr(node, name) != null))) planned.hover = hoverState(node);
      planned.clickable = !truth(attr(node, 'disabled'))
        && (node.events.some(binding => binding.event === 'tap') || Boolean(planned.hover?.classes.length));
      // Runtime samples must measure a stable baseline, not a moving CSS frame.
      if (animationOccurrences.has(node.occurrenceId)) {
        planned.inlineStyle += 'transition-property:none!important;animation-name:none!important;';
      }
      // Keep consumed runtime data out of the browser projection altogether.
      // The source document remains intact for runtime identity/event facts.
      if (consumedAttributes.size) {
        planned.attrs = { ...node.attrs }; planned.typedAttrs = { ...node.typedAttrs };
        for (const name of consumedAttributes) { delete planned.attrs[name]; delete planned.typedAttrs[name]; }
      }
      if (node.tag === 'image') {
        const mode = scalar(attr(node, 'mode') ?? 'scaleToFill', 'mode');
        if (!['scaleToFill', 'aspectFit', 'aspectFill'].includes(mode)) unsupported(`image mode ${mode}`);
        const src = attr(node, 'src'); if (src != null && src !== '') planned.imageUrl = await resourceUrl(node.ownership.documentId, scalar(src, 'src'));
      }
      if (node.tag === 'camera' || node.tag === 'video') {
        const src = attr(node, 'src');
        planned.nativeComponent = { type: node.tag, nodeId: node.occurrenceId, publicId: scalar(attr(node,'id'), 'id'),
          devicePosition: scalar(attr(node,'device-position') ?? 'back','device-position'),
          flash: scalar(attr(node,'flash') ?? 'auto','flash'), muted: truth(attr(node,'muted')),
          loop: truth(attr(node,'loop')), controls: attr(node,'controls') === undefined || truth(attr(node,'controls')),
          autoplay: truth(attr(node,'autoplay')), initialTime: Number(attr(node,'initial-time') || 0),
          objectFit: scalar(attr(node,'object-fit') ?? 'contain','object-fit'),
          ...(node.tag === 'video' && src ? { resolvedSrc: await resourceUrl(node.ownership.documentId, scalar(src,'src'), true) } : {}) };
      }
      if (textControls.has(node.tag)) { planned.textControl = domTextControlState(node); if (node.tag === 'input') planned.inputType = planned.textControl.type; }
      if (node.tag === 'button') planned.button = buttonState(node);
      if (node.tag === 'icon') planned.icon = iconState(node);
      if (node.tag === 'canvas') {
        planned.canvasIdentity = validateCanvasDeclaration(node, domAttributes);
        if (domAttributes['data-wc-canvas-type']) {
          // A node's pixel ratio changes the backing size, not its WXML box.
          planned.inlineStyle += `--wc-canvas-width:${domAttributes.width ?? 300}px;--wc-canvas-height:${domAttributes.height ?? 150}px;`;
        }
      }
      allElements.set(node.occurrenceId, planned);
      planned.children = await nodes(node.children); output.push(planned);
    }
    return output;
  }
  async function sheetCss(id, scope, active = []) {
    check(); if (active.length >= 128 || active.includes(id)) fail('WXSS import cycle or depth limit');
    const sheet = tables.sheets.get(JSON.stringify([id, scope ?? null]));
    if (!sheet) unsupported(`unavailable scoped stylesheet ${id}`);
    const ir = sheet.ir;
    if (!record(ir) || ![1, 2].includes(ir.version) || !Array.isArray(ir.imports) || !Array.isArray(ir.rules) || (ir.version === 2 && ir.imports.length)) fail('invalid WXSS IR');
    const owner = id.slice(6), chain = [...active, id];
    async function imported(prelude) {
      const [reference, condition] = importPrelude(prelude), target = `style:${resolvePath(owner, reference)}`;
      const css = await sheetCss(target, scope, chain);
      return condition ? `@media ${await cssValue(condition, viewport, resourceUrl, owner)}{${css}}` : css;
    }
    async function rules(values, depth = 0, conditional = false) {
      if (!Array.isArray(values) || depth > 128) fail('invalid WXSS rule graph');
      let output = '', importsOpen = depth === 0;
      for (const rule of values) {
        if (!record(rule) || !Array.isArray(rule.selectors) || !Array.isArray(rule.declarations) || !Array.isArray(rule.nested)) fail('invalid WXSS rule');
        if (rule.atRule != null) {
          const match = rule.atRule.match(/^@(-?\w[\w-]*)\s*(.*)$/s); if (!match) fail('invalid at-rule');
          const kind = match[1].toLowerCase(), argument = match[2];
          if (kind === 'import') { if (!importsOpen || rule.nested.length || rule.declarations.length || rule.selectors.length) unsupported('late or nested WXSS import'); output += await imported(argument); }
          else if (kind === 'charset' && importsOpen && /^['"]utf-8['"]$/i.test(argument)) { /* already decoded UTF-8 */ }
          else if (kind === 'keyframes' || kind === '-webkit-keyframes') {
            importsOpen = false;
            if (rule.selectors.length || rule.declarations.length || !animationIdentifier.test(argument)) fail('invalid WXSS keyframes');
            output += `@keyframes wc-${token(scope)}-${argument}{`;
            for (const frame of rule.nested) {
              if (!record(frame) || frame.atRule != null || !Array.isArray(frame.nested) || frame.nested.length
                || !Array.isArray(frame.selectors) || !frame.selectors.length || !frame.selectors.every(keyframeSelector)) fail('invalid WXSS keyframe step');
              output += `${frame.selectors.join(',')}{${await declarations(frame.declarations, owner, token(scope), conditional)}}`;
            }
            output += '}';
          }
          else if (kind === 'layer') {
            importsOpen = false;
            if (rule.declarations.length || rule.selectors.length) fail('invalid WXSS layer');
            const names = argument.trim() ? argument.split(',').map(name => name.trim()) : [];
            if (!names.every(name => /^-?[a-z_][\w-]*(?:\.-?[a-z_][\w-]*)*$/i.test(name))
                || (rule.nested.length && names.length > 1)) fail('invalid WXSS layer name');
            const layers = names.map(name => `wc-${token(scope)}-${name}`).join(',');
            output += rule.nested.length ? `@layer ${layers}{${await rules(rule.nested, depth + 1, conditional)}}` : `@layer ${layers};`;
          }
          else if (['media', 'supports', 'container'].includes(kind)) {
            importsOpen = false;
            if (rule.declarations.length || rule.selectors.length) fail('invalid conditional WXSS group');
            output += `@${kind} ${await cssValue(argument, viewport, resourceUrl, owner)}{${await rules(rule.nested, depth + 1, conditional || kind === 'supports')}}`;
          } else unsupported(`WXSS @${kind}`);
        } else {
          importsOpen = false;
          if (rule.nested.length || !rule.selectors.length) unsupported('CSS nesting or empty selector');
          const selector = rule.selectors.map(value => scopeDomSelector(value, token(scope))).join(','); validateSelector(selector);
          output += `${selector}{${await declarations(rule.declarations, owner, token(scope), conditional)}}`;
        }
      }
      return output;
    }
    let css = ''; for (const prelude of ir.imports) css += await imported(prelude);
    css += await rules(ir.rules);
    cssBytes += css.length; if (cssBytes > 4 * 1024 * 1024) fail('expanded DOM stylesheet budget exceeded');
    return css;
  }
  try {
    const plannedNodes = await nodes(document.nodes); let css = '';
    for (const root of document.styleRoots) {
      for (const sheet of document.styles.filter(sheet => sheet.id === root)) css += await sheetCss(root, sheet.scopeId);
    }
    check();
    return { document, viewport: { ...viewport }, nodes: plannedNodes, tables, allElements, css, properties, transitions, urls: [...urls.values()], dispose, disposeAsync };
  } catch (error) {
    const errors = dispose(); if (errors.length) error.cleanupErrors = errors;
    error.cleanupDrain = disposeAsync();
    throw error;
  }
}

function dataset(node, prefix = 'data-') {
  return Object.fromEntries(Object.keys({ ...node.attrs, ...node.typedAttrs }).filter(key => key.startsWith(prefix))
    .map(key => [key.slice(prefix.length).replace(/-([a-z])/g, (_, letter) => letter.toUpperCase()), clone(attr(node, key))]));
}
function targetInfo(node) { return { occurrenceId: node.occurrenceId, id: scalar(attr(node, 'id'), 'id'), dataset: dataset(node), ownerScopeId: node.ownership.eventOwner ?? null }; }
function buttonOnPath(tables, targetOccurrenceId, predicate = () => true) {
  let entry = tables.nodes.get(targetOccurrenceId);
  while (entry) {
    if (entry.node.kind === 'element' && entry.node.tag === 'button' && predicate(entry.node)) return entry.node;
    entry = tables.nodes.get(entry.parent);
  }
  return null;
}
/** Local listener/catch plan only. Runtime input never trusts this plan's
 * handler names, ownership, propagation path or dataset projection. */
export function planDomEvent(document, targetOccurrenceId, type, detail = {}, tables = validateDomViewDocument(document)) {
  if (!supportedEvents.has(type)) unsupported(`event ${type}`);
  const { nodes } = tables, path = [];
  let entry = nodes.get(targetOccurrenceId);
  if (!entry || entry.node.kind !== 'element') fail('event target is not a live element');
  const target = targetInfo(entry.node);
  if (textControls.has(entry.node.tag) && truth(attr(entry.node, 'disabled'))) {
    return { type, targetOccurrenceId, target, detail: clone(detail), listeners: [], caught: false, disabled: true };
  }
  while (entry) { if (entry.node.kind === 'element') path.push(entry.node); entry = nodes.get(entry.parent); }
  if (buttonInteractions.has(type) && path.some(node => node.tag === 'button' && truth(attr(node, 'disabled')))) {
    return { type, targetOccurrenceId, target, detail: clone(detail), listeners: [], caught: false, disabled: true };
  }
  const listeners = []; let caught = false;
  for (const [phase, order] of [['capture', [...path].reverse()], ['bubble', path]]) {
    for (const node of order) {
      const binding = node.events.find(binding => binding.phase === phase && binding.event === type);
      if (!binding) continue;
      listeners.push({ ...binding, currentTarget: targetInfo(node), ownerScopeId: node.ownership.eventOwner ?? null });
      if (binding.catch) { caught = true; break; }
    }
    if (caught) break;
  }
  return { type, targetOccurrenceId, target, detail: clone(detail), listeners, caught };
}

// Zero-specificity button defaults let authored WXSS and inline declarations
// override every visual choice. Native type/disabled semantics stay separate.
const baseCss = `html,body{margin:0;padding:0;width:100%;height:100%;font-size:16px;}body{overflow:hidden;}wx-page{display:block;min-height:100%;}:where(wx-view,wx-scroll-view,wx-component,canvas){display:block;}:where(wx-scroll-view[enable-flex]){display:flex;}wx-text{display:inline;white-space:pre-wrap;}img{display:inline-block;width:320px;height:240px;vertical-align:middle;}input,textarea{display:block;box-sizing:border-box;padding:0;border:0;background:transparent;color:inherit;font:inherit;outline:0;}input{height:1.4em;}textarea{resize:none;}
:where(wx-text){-webkit-user-select:none;user-select:none;}
:where(wx-text[selectable]:not([selectable="false"],[selectable="0"])){-webkit-user-select:text;user-select:text;}
:where(img[mode="aspectFit"]){object-fit:contain;}:where(img[mode="aspectFill"]){object-fit:cover;}
:where(wx-scroll-view){overflow:hidden;}
:where(wx-scroll-view[scroll-x]:not([scroll-x="false"],[scroll-x="0"])){overflow-x:auto;}
:where(wx-scroll-view[scroll-y]:not([scroll-y="false"],[scroll-y="0"])){overflow-y:auto;}
:where(canvas[data-wc-disable-scroll]){touch-action:none;}
:where(canvas[data-wc-canvas-type]){width:var(--wc-canvas-width);height:var(--wc-canvas-height);overflow:hidden;}
:where(button[data-wc-tag="button"]){appearance:none;box-sizing:border-box;display:block;width:100%;min-height:46px;margin:0 auto;padding:0 14px;border:1px solid #ddd;border-radius:5px;background:#f8f8f8;color:#000;font:inherit;font-size:18px;line-height:2.5;text-align:center;cursor:pointer;}
:where(button[data-wc-button-type="primary"]){background:#07c160;border-color:#07c160;color:#fff;}
:where(button[data-wc-button-type="warn"]){background:#fa5151;border-color:#fa5151;color:#fff;}
:where(button[data-wc-button-size="mini"]){display:inline-block;width:auto;min-height:32px;font-size:14px;line-height:2.2;}
:where(button[data-wc-button-plain="true"]){background:transparent;border-color:currentColor;color:#000;}
:where(button[data-wc-button-plain="true"][data-wc-button-type="primary"]){color:#07c160;}
:where(button[data-wc-button-plain="true"][data-wc-button-type="warn"]){color:#fa5151;}
:where(button[data-wc-tag="button"].button-hover:not(:disabled)){filter:brightness(.9);}
:where(button[data-wc-tag="button"]:disabled){opacity:.5;cursor:default;}
:where([data-wc-clickable="true"]){cursor:pointer;}
:where([data-wc-clickable="true"]:disabled,[data-wc-clickable="true"][aria-disabled="true"]){cursor:default;}
:where(button[data-wc-tag="button"]:focus-visible){outline:2px solid currentColor;outline-offset:2px;}
:where(button[data-wc-button-loading="true"])::before{content:"";display:inline-block;width:.8em;height:.8em;margin-right:.4em;border:2px solid currentColor;border-right-color:transparent;border-radius:50%;vertical-align:-.1em;animation:wc-dom-button-spin .8s linear infinite;}
@keyframes wc-dom-button-spin{to{transform:rotate(360deg);}}
@media(prefers-reduced-motion:reduce){:where(button[data-wc-button-loading="true"])::before{animation:none;}}
wx-checkbox-group,wx-label,wx-checkbox{display:block;}
wx-icon{display:inline-block;position:relative;box-sizing:border-box;vertical-align:middle;color:inherit;}
wx-icon[data-wc-icon="success"],wx-icon[data-wc-icon="circle"]{border:1px solid currentColor;border-radius:50%;}
wx-icon[data-wc-icon="success"]::after{content:"";position:absolute;left:28%;top:46%;width:28%;height:14%;border-left:2px solid currentColor;border-bottom:2px solid currentColor;transform:rotate(-45deg);}
[hidden]{display:none!important;}`;

// Shared by the iframe and persistent-Document presenters so native controls
// and mini-program tags have the same baseline layout in either protocol.
export const DOM_BASE_CSS = baseCss;

async function aborted(promise, signal) {
  if (signal.aborted) throw cancelled();
  let listener;
  try { return await Promise.race([promise, new Promise((_, reject) => { listener = () => reject(cancelled()); signal.addEventListener('abort', listener, { once: true }); })]); }
  finally { signal.removeEventListener('abort', listener); }
}

/** Presentation correlation is separate from the unchanged ViewDocument v1.
 * Wire integers are decimal strings, including values beyond JS safe integers. */
export function validateDomPresentationKey(key, document) {
  exact(key, ['sessionId', 'pageId', 'documentRevision', 'presentationRevision', 'surfaceGeneration', 'profile'], 'presentation key');
  if (!nonempty(key.sessionId) || key.profile !== 'webview'
    || !['pageId', 'documentRevision', 'presentationRevision', 'surfaceGeneration'].every(field => decimal(key[field]))) fail('invalid presentation key');
  if (document && (key.sessionId !== document.sessionId || key.pageId !== String(document.pageId)
    || key.documentRevision !== String(document.revision) || key.profile !== document.profile)) fail('presentation key does not identify ViewDocument');
  return key;
}
const sameKey = (a, b) => a && b && ['sessionId', 'pageId', 'documentRevision', 'presentationRevision', 'surfaceGeneration', 'profile'].every(field => a[field] === b[field]);
function geometryNodes(measured) {
  if (!Array.isArray(measured)) fail('invalid browser geometry');
  const seen = new Set();
  return measured.map(value => {
    const box = value.borderBox ?? { x: value.x, y: value.y, width: value.width, height: value.height };
    const offset = value.scrollOffset ?? { x: value.scrollLeft ?? 0, y: value.scrollTop ?? 0 };
    const extent = value.scrollExtent ?? { width: value.scrollWidth ?? box.width, height: value.scrollHeight ?? box.height };
    const size = value.clientSize ?? { width: value.clientWidth ?? box.width, height: value.clientHeight ?? box.height };
    if (!nonempty(value.occurrenceId) || seen.has(value.occurrenceId)
      || ![box.x, box.y, box.width, box.height, offset.x, offset.y, extent.width, extent.height, size.width, size.height].every(Number.isFinite)
      || [box.width, box.height, extent.width, extent.height, size.width, size.height].some(number => number < 0)) fail('invalid browser geometry node');
    seen.add(value.occurrenceId);
    return { occurrenceId: value.occurrenceId, borderBox: { ...box }, scrollOffset: { ...offset }, scrollExtent: { ...extent }, clientSize: { ...size } };
  });
}
const legacyGeometry = nodes => nodes.map(node => ({ occurrenceId: node.occurrenceId, ...node.borderBox, scrollLeft: node.scrollOffset.x, scrollTop: node.scrollOffset.y,
  scrollWidth: node.scrollExtent.width, scrollHeight: node.scrollExtent.height, clientWidth: node.clientSize.width, clientHeight: node.clientSize.height }));

const touchFields = ['identifier', 'x', 'y', 'clientX', 'clientY', 'pageX', 'pageY'];
/** Validate facts independently from the local listener plan. These are browser
 * measurements; the runtime still derives target ownership and dispatch. */
export function validateDomInputFacts(facts) {
  exact(facts, ['timeStamp', 'touches', 'changedTouches'], 'input facts');
  if (!Number.isFinite(facts.timeStamp)) fail('input timeStamp must be finite');
  const output = { timeStamp: facts.timeStamp };
  for (const field of ['touches', 'changedTouches']) if (own(facts, field)) {
    if (!Array.isArray(facts[field]) || facts[field].length > 1024) fail(`invalid input ${field}`);
    const seen = new Set();
    output[field] = facts[field].map(touch => {
      exact(touch, touchFields, 'touch facts');
      if (!Number.isSafeInteger(touch.identifier) || !touchFields.every(key => Number.isFinite(touch[key])) || seen.has(touch.identifier)) fail('invalid touch facts');
      seen.add(touch.identifier);
      return Object.fromEntries(touchFields.map(key => [key, touch[key]]));
    });
  }
  return output;
}

/** One registry per candidate. Freezing or retiring that candidate clears the
 * registry; resumed pointermove/up cannot resurrect a pre-freeze contact. */
export class DomPointerContacts {
  constructor() { this.contacts = new Map(); }
  clear() { this.contacts.clear(); }
  update(type, event) {
    const timeStamp = event.timeStamp ?? 0;
    if (!touchEvents.has(type)) return validateDomInputFacts({ timeStamp });
    const touch = { identifier: event.pointerId, x: event.clientX, y: event.clientY, clientX: event.clientX, clientY: event.clientY,
      pageX: event.pageX ?? event.clientX, pageY: event.pageY ?? event.clientY };
    validateDomInputFacts({ timeStamp, changedTouches: [touch] });
    if (type !== 'touchstart' && !this.contacts.has(touch.identifier)) return null;
    if (type === 'touchstart' && this.contacts.has(touch.identifier)) fail('duplicate active pointer');
    if (type === 'touchstart' && this.contacts.size >= 1024) fail('active pointer budget exceeded');
    if (type === 'touchend' || type === 'touchcancel') this.contacts.delete(touch.identifier);
    else this.contacts.set(touch.identifier, touch);
    return validateDomInputFacts({ timeStamp, touches: [...this.contacts.values()], changedTouches: [touch] });
  }
}

const candidateReleaseContract = Object.freeze({
  version: '1.0', exactHandle: true, pendingAcquisitions: true,
  asynchronousDisposal: true, asynchronousConfirmation: true, asynchronousShutdown: true,
});
// Worker owners negotiate this separately from generic strict release 1.0.
// A guard stays attached to the confirmed entry and is checked synchronously at
// activation and every subsequent event/geometry ingress until retirement.
const inputGuardContract = Object.freeze({ version: '1.0', synchronous: true, durable: true });
const releaseOwners = new WeakMap();
const cleanupMessage = value => { try { return value instanceof Error ? value.message : String(value); } catch { return 'DOM cleanup failure could not be serialized'; } };
function cleanupFailure(entry, failure) {
  const values = Array.isArray(failure?.cleanupErrors) && failure.cleanupErrors.length ? failure.cleanupErrors : [failure];
  for (const value of values) {
    const message = cleanupMessage(value);
    if (!entry.cleanupErrors.includes(message)) {
      entry.cleanupErrors.push(message);
      try { entry.reportCleanup?.(new DomViewError('ERR_RENDER', message)); } catch { entry.cleanupErrors.push('DOM cleanup diagnostic delivery failed'); }
    }
  }
}
function ownDrain(entry, promise) {
  const drain = Promise.resolve(promise).catch(failure => { cleanupFailure(entry, failure); throw failure; });
  // The original rejecting promise stays in the exact handle's real drain.
  // This observer only prevents an unhandled rejection before release starts.
  drain.catch(() => {}); entry.drains.push(drain); return drain;
}
function asyncResourceDrain(entry, resource, after = Promise.resolve()) {
  let disposeAsync;
  try { disposeAsync = resource?.disposeAsync; } catch (failure) { return ownDrain(entry, Promise.reject(failure)); }
  if (typeof disposeAsync !== 'function') return Promise.resolve();
  const previous = entry.asyncResources.get(resource); if (previous) return previous;
  // A candidate with an asynchronous disposer may still use its plan until
  // that disposer settles. Do not revoke plan leases before its last local use.
  const drain = ownDrain(entry, Promise.resolve(after).then(() => disposeAsync.call(resource), () => disposeAsync.call(resource)));
  entry.asyncResources.set(resource, drain); return drain;
}
function disposeOwned(entry, resource) {
  if (!resource) return [];
  const previous = entry.disposedResources.get(resource);
  if (previous) return previous.errors;
  const state = { errors: [], dispose: Promise.resolve(), done: Promise.resolve(), asynchronous: false };
  entry.disposedResources.set(resource, state);
  const resultErrors = result => {
    if (result != null && !Array.isArray(result)) throw new DomViewError('ERR_PROTOCOL_VERSION', 'DOM disposer must return an error array, a promise of one, or nothing');
    for (const failure of result ?? []) { const message = cleanupMessage(failure); state.errors.push(message); cleanupFailure(entry, message); }
  };
  try {
    const result = resource.dispose();
    if (result && typeof result.then === 'function') { state.asynchronous = true; state.dispose = ownDrain(entry, Promise.resolve(result).then(resultErrors)); }
    else resultErrors(result);
  } catch (failure) { const message = cleanupMessage(failure); state.errors.push(message); cleanupFailure(entry, failure); }
  try { state.asynchronous ||= typeof resource.disposeAsync === 'function'; } catch (failure) { state.asynchronous = true; cleanupFailure(entry, failure); }
  const asynchronous = asyncResourceDrain(entry, resource, state.dispose);
  state.done = Promise.allSettled([state.dispose, asynchronous]);
  return state.errors;
}

function acquisition(entry, promise, retireLate) {
  const original = Promise.resolve(promise);
  const drain = original.then(value => {
    if (entry.controller.signal.aborted) retireLate?.(value);
  }, failure => {
    if (Array.isArray(failure?.cleanupErrors)) cleanupFailure(entry, failure);
    if (failure?.cleanupDrain && typeof failure.cleanupDrain.then === 'function') return ownDrain(entry, failure.cleanupDrain);
  });
  ownDrain(entry, drain); return original;
}
function settleEntry(entry) {
  const actualDrain = Promise.resolve().then(async () => {
    let observed = 0;
    // Late acquisition callbacks can register the disposal of the resource they
    // just received. Drain to a fixed point, not merely one initial snapshot.
    while (observed < entry.drains.length) {
      const batch = entry.drains.slice(observed); observed = entry.drains.length;
      const settled = await Promise.allSettled(batch);
      for (const value of settled) if (value.status === 'rejected') cleanupFailure(entry, value.reason);
    }
    if (entry.cleanupErrors.length) {
      const failure = new DomViewError('ERR_RENDER', 'DOM candidate cleanup failed');
      failure.cleanupErrors = [...entry.cleanupErrors];
      failure.releaseOutcome = Object.freeze({ version: '1.0', handle: entry.handle, key: entry.key, status: 'failed', cleanupPending: false });
      throw failure;
    }
    return Object.freeze({ version: '1.0', handle: entry.handle, key: entry.key, status: 'settled', cleanupPending: false });
  });
  actualDrain.catch(() => {}); return actualDrain;
}
function releaseDeadline(timeoutMs) {
  if (!Number.isFinite(timeoutMs) || timeoutMs <= 0 || timeoutMs > 60000) throw new DomViewError('ERR_PROTOCOL_VERSION', 'invalid DOM release timeout');
}
function boundedRelease(promise, timeoutMs, identity) {
  try { releaseDeadline(timeoutMs); } catch (failure) { return Promise.reject(failure); }
  let timer;
  const expired = new Promise((_, reject) => {
    timer = setTimeout(() => {
      const failure = new DomViewError('ERR_TIMEOUT', 'DOM cleanup drain is still pending');
      failure.releaseOutcome = Object.freeze({ version: '1.0', ...identity, cleanupPending: true });
      reject(failure);
    }, timeoutMs);
  });
  return Promise.race([promise, expired]).finally(() => clearTimeout(timer));
}

export { fail, unsupported, cancelled, record, nonempty, integer, decimal, freeze, canonical, textControls, builtins, domTag, supportedEvents, touchEvents, buttonInteractions, buttonEvents, maxEventBatch, editAttributes, evaluatedStructuralAttributes, nativeAttributes, tagAttributes, imageMimes, mediaMimes, own, attr, truth, scalar, clone, exact, buttonState, resolvePath, splitCss, cssValue, importPrelude, baseCss, aborted, sameKey, geometryNodes, legacyGeometry, buttonOnPath, touchFields, candidateReleaseContract, inputGuardContract, releaseOwners, cleanupMessage, cleanupFailure, ownDrain, asyncResourceDrain, disposeOwned, acquisition, settleEntry, releaseDeadline, boundedRelease };
