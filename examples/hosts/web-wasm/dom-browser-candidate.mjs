import { computedAnimationBaseline, stageAnimationStyles } from './dom-animation-sample.mjs'
import { DOM_BASE_CSS, DomPointerContacts, aborted, buttonInteractions, buttonOnPath, cancelled, canvasDimensions, clone, fail, record, replayCanvas2dCommands, restoreDomTextControlState, scalar, truth, unsupported, attr } from './dom-presenter-support.mjs'

// A setData publication replaces the sandbox. Seed the next instance with
// the previous *computed* values, then let the browser apply the new cascade,
// delays and easing only after the geometry transaction has been accepted.
// No rule text, custom properties or leased resources cross document owners.
function transitionStarts(elements, plan, previous, view) {
  if (!previous || !plan.transitions) return;
  const starts = [];
  let all;
  for (const [id, element] of elements) {
    const snapshot = previous.get(id), old = snapshot?.source;
    if (!old?.isConnected || element.nodeType !== 1 || old.localName !== element.localName
        || old.id !== element.id || old.hidden || element.hidden) continue;
    const node = plan.allElements.get(id), before = snapshot.owner;
    if (before.documentId !== node.ownership.documentId || before.componentScope !== node.ownership.componentScope
        || before.eventOwner !== node.ownership.eventOwner || before.slotOwner !== node.ownership.slotOwner) continue;
    const next = view.getComputedStyle(element);
    if (next.transitionProperty === 'none' || next.display === 'none'
        || ![next.transitionDuration, next.transitionDelay].some(list => list.split(',').some(time => parseFloat(time) > 0))) continue;
    const prior = old.ownerDocument.defaultView.getComputedStyle(old);
    if (prior.display === 'none') continue;
    const list = next.transitionProperty.split(',').map(name => name.trim());
    const names = list.includes('all') ? (all ??= new Set([...plan.properties, ...previous.properties])) : list;
    let start;
    for (const name of names) {
      const key = name === 'background' ? 'background-color' : name;
      if (/^(?:--|(?:-webkit-)?(?:animation|transition)|display$|visibility$|pointer-events$|content$|cursor$|all$|none$)/i.test(key)) continue;
      const value = prior.getPropertyValue(key);
      if (!value || value === next.getPropertyValue(key) || /(?:url|image-set)\s*\(/i.test(value)) continue;
      (start ??= []).push([key, value]);
    }
    if (start) starts.push({ element, start, style: element.getAttribute('style') });
  }
  // Read all values before writing any: a parent's temporary width or color
  // must not affect its children's target values or force per-node layouts.
  for (const { element, start } of starts) {
    element.style.setProperty('transition-property', 'none', 'important');
    for (const [name, value] of start) element.style.setProperty(name, value, 'important');
  }
  return starts;
}

// Press feedback belongs to one interactive iframe, never to the evaluated
// document. Several contacts can hold the same ancestor at once.
function hoverFeedback() {
  const active = new Map(), presses = new Map();
  function reset(state) {
    clearTimeout(state.timer);
    if (state.shown) {
      if (state.original === null) state.element.removeAttribute('class');
      else state.element.setAttribute('class', state.original);
    }
    active.delete(state.element);
  }
  function start(element, hover) {
    const state = { element, original: element.getAttribute('class'), count: 0, shown: false, stay: hover.stay };
    active.set(element, state);
    const show = () => {
      for (const name of hover.classes) element.classList.add(name);
      state.shown = true;
    };
    if (hover.start) state.timer = setTimeout(show, hover.start);
    else show();
    return state;
  }
  function end(pointerId, cancel) {
    const press = presses.get(pointerId);
    if (!press) return;
    presses.delete(pointerId);
    for (const state of press.targets) {
      if (--state.count) continue;
      if (cancel || !state.shown || !state.stay) reset(state);
      else state.timer = setTimeout(() => reset(state), state.stay);
    }
  }
  return {
    down(event, path, nativeNodes, plan) {
      if (event.button !== 0) return;
      let press;
      for (const element of path) {
        const hover = plan.allElements.get(nativeNodes.get(element))?.hover;
        if (!hover) continue;
        if (hover.classes.length) {
          if (!press) {
            press = { x: event.clientX, y: event.clientY, targets: [] };
            presses.set(event.pointerId, press);
          }
          const state = active.get(element) ?? start(element, hover);
          if (state.shown) clearTimeout(state.timer);
          state.count++; press.targets.push(state);
        }
        if (hover.stop) break;
      }
    },
    move(event) {
      const press = presses.get(event.pointerId);
      if (press && (Math.abs(event.clientX - press.x) > 10 || Math.abs(event.clientY - press.y) > 10)) end(event.pointerId, true);
    },
    end,
    clear() { presses.clear(); for (const state of active.values()) reset(state); },
  };
}

// Some WKWebViews suppress even the embedding realm's listeners when the
// child sandbox disables scripts. Probe before mounting any application data.
const listenerModeHosts = new WeakSet();
const viewportScroll = Symbol('viewport scroll');
const surfaceDocument = `<!doctype html><html><head><meta charset="utf-8"><meta http-equiv="Content-Security-Policy" content="default-src 'none'; script-src 'none'; base-uri 'none'; form-action 'none'; style-src 'unsafe-inline'; img-src blob: data: http: https:; media-src blob:;"></head><body></body></html>`;

function deliversEvents(document) {
  let received = false;
  const mark = () => { received = true; };
  const probe = new Event('weapp-listener-probe');
  document.addEventListener(probe.type, mark);
  try { document.dispatchEvent(probe); }
  finally { document.removeEventListener(probe.type, mark); }
  return received;
}

async function openSurface(container, viewport, signal) {
  const owner = container.ownerDocument;
  let listenerMode = listenerModeHosts.has(owner);
  for (;;) {
    const iframe = owner.createElement('iframe');
    // Only this fixed, CSP-locked srcdoc may use listener mode. Never navigate
    // it to an app URL or interpolate markup into the document.
    iframe.setAttribute('sandbox', listenerMode ? 'allow-same-origin allow-scripts' : 'allow-same-origin');
    iframe.setAttribute('title', 'Weapp Container DOM surface');
    iframe.inert = true;
    iframe.style.cssText = `border:0;width:${viewport.width}px;height:${viewport.height}px;position:absolute;visibility:hidden;pointer-events:none;`;
    const loaded = Promise.withResolvers();
    iframe.addEventListener('load', loaded.resolve, { once: true });
    iframe.addEventListener('error', () => loaded.reject(new Error('DOM surface load failed')), { once: true });
    iframe.srcdoc = surfaceDocument;
    container.append(iframe);
    try {
      await aborted(loaded.promise, signal);
      if (!iframe.contentDocument?.body || !iframe.contentWindow?.CSS?.supports) unsupported('same-origin isolated DOM and CSS.supports');
      if (deliversEvents(iframe.contentDocument)) {
        if (listenerMode) listenerModeHosts.add(owner);
        return iframe;
      }
      if (listenerMode) unsupported('embedded DOM event delivery');
    } catch (error) { iframe.remove(); throw error; }
    iframe.remove();
    listenerMode = true;
  }
}

// A scriptless WebKit document can expose a functioning getContext() but
// lay out only the canvas's fallback children. Detect actual layout rather
// than granting script permission or encoding images on a normal canvas.
function canvasFallback(element) {
  const probe = element.ownerDocument.createElement('span');
  probe.style.cssText = 'display:block;width:1px;height:1px;';
  element.append(probe);
  const visible = probe.getClientRects().length > 0;
  probe.remove();
  if (!visible) return null;
  const image = element.ownerDocument.createElement('img');
  image.alt = ''; image.draggable = false;
  image.style.cssText = 'display:block;width:100%;height:100%;pointer-events:none;';
  element.append(image);
  return image;
}

function publishCanvas({ element, fallback }, backing, src) {
  const paint = element.getContext('2d');
  if (paint && !paint.isContextLost?.()) {
    if (element.width !== backing.width) element.width = backing.width;
    if (element.height !== backing.height) element.height = backing.height;
    paint.save();
    try {
      paint.globalCompositeOperation = 'copy';
      paint.drawImage(backing, 0, 0);
    } finally { paint.restore(); }
  } else if (!fallback) fail('canvas bitmap presentation unavailable');
  if (fallback) fallback.src = src || backing.toDataURL('image/png');
}

export async function createBrowserCandidate(container, viewport, signal) {
  if (!record(viewport) || !['width', 'height'].every(key => Number.isFinite(viewport[key]) && viewport[key] > 0 && viewport[key] <= 4096)) fail('invalid logical viewport');
  const iframe = await openSurface(container, viewport, signal);
  const document = iframe.contentDocument, window = iframe.contentWindow;
  const elements = new Map(), nativeNodes = new WeakMap(), listeners = [], images = [], decodeDrains = [], contacts = new DomPointerContacts();
  const canvasNodes = new Map(), composing = new Set();
  let canvasPixels = 0;
  const population = new AbortController();
  const hover = hoverFeedback();
  let transitions;
  let root, plan, disposed = false, activated = false, interactive = false, restoringFocus = false, observer, disposalResult;
  const notifyNativeSurface = () => {
    const CustomEvent = container.ownerDocument?.defaultView?.CustomEvent;
    if (CustomEvent && typeof container.dispatchEvent === 'function') container.dispatchEvent(new CustomEvent('weapp-native-surface', { bubbles: true }));
  };
  const cancelPopulation = () => {
    population.abort();
    // Removing src asks the browser to cancel image decode/fetch, but is not
    // itself proof of settlement. Actual decoder promises stay in decodeDrains.
    for (const image of images) image.removeAttribute('src');
  };
  signal?.addEventListener('abort', cancelPopulation, { once: true });
  if (signal?.aborted) cancelPopulation();
  // WebKit suspends RAF in a visibility:hidden iframe. The embedding window
  // must own both the layout checkpoint and its cancellation before commit.
  const frameWindow = container.ownerDocument.defaultView;
  const nextFrame = () => new Promise((resolve, reject) => {
    if (population.signal.aborted) { reject(cancelled()); return; }
    let frameId;
    const cancel = () => { frameWindow.cancelAnimationFrame(frameId); population.signal.removeEventListener('abort', cancel); reject(cancelled()); };
    frameId = frameWindow.requestAnimationFrame(() => { population.signal.removeEventListener('abort', cancel); resolve(); });
    population.signal.addEventListener('abort', cancel, { once: true });
  });
  const candidate = {
    iframe, cancel: cancelPopulation, supports: (property, value) => window.CSS.supports(property, value),
    animationBaselines(descriptors) { return descriptors.map(descriptor => {
      const element = elements.get(descriptor.occurrenceId);
      if (element?.nodeType !== 1 || element.ownerDocument !== document || !element.isConnected) fail('animation baseline target is not an exact connected element');
      return computedAnimationBaseline(descriptor, window.getComputedStyle(element));
    }); },
    stageAnimation(styles, isCurrent) { return stageAnimationStyles(styles, { elementFor: id => elements.get(id), document,
      isCurrent: () => !disposed && iframe.isConnected && container.isConnected && isCurrent(), supports: (name, value) => window.CSS.supports(name, value) }); },
    isConnected: () => !disposed && iframe.isConnected && container.isConnected,
    setVisible(visible) {
      iframe.style.position = visible ? 'relative' : 'absolute'; iframe.style.visibility = visible ? 'visible' : 'hidden'; iframe.style.display = 'block';
      iframe.setAttribute('data-weapp-native-accepted', String(visible));
      notifyNativeSurface();
    },
    setInteractive(value) {
      if (!value) { contacts.clear(); hover.clear(); composing.clear(); }
      if (value) root.removeAttribute('data-wc-preparing');
      interactive = value; iframe.inert = !value; iframe.style.pointerEvents = value ? 'auto' : 'none';
      notifyNativeSurface();
      if (value && candidate.focus) {
        const { element, selection } = candidate.focus; candidate.focus = null;
        // Restoring an accepted editor is adapter work, not another user focus.
        // In particular bindfocus -> setData must not recurse on each frame.
        restoringFocus = true;
        try { element.focus({ preventScroll: true }); if (selection) element.setSelectionRange(selection.start, selection.end, selection.direction); }
        finally { restoringFocus = false; }
      }
    },
    validateSelector: selector => { try { document.querySelector(selector); } catch { unsupported(`browser selector ${selector}`); } },
    async populate(value) {
      if (population.signal.aborted || disposed) throw cancelled();
      plan = value;
      // The permit binds exact rectangles. Transform keyframes must not move
      // the candidate between measurement and the runtime acknowledgement.
      const style = document.createElement('style');
      style.textContent = DOM_BASE_CSS + plan.css
        + 'wx-page[data-wc-preparing],wx-page[data-wc-preparing] *{animation-play-state:paused!important;}'
        + 'wx-page[data-wc-preparing]::before,wx-page[data-wc-preparing]::after,wx-page[data-wc-preparing] *::before,wx-page[data-wc-preparing] *::after{animation-play-state:paused!important;transition:none!important;}';
      document.head.append(style);
      root = document.createElement('wx-page'); root.setAttribute('data-wc-owner', 'p'); root.setAttribute('data-wc-tag', 'page');
      root.setAttribute('data-wc-preparing', ''); document.body.append(root);
      function append(parent, nodes) {
        for (const node of nodes) {
          if (node.kind === 'text') { const text = document.createTextNode(node.value); parent.append(text); elements.set(node.occurrenceId, text); continue; }
          const element = document.createElement(node.domTag); elements.set(node.occurrenceId, element); nativeNodes.set(element, node.occurrenceId);
          element.setAttribute('data-wc-id', node.occurrenceId); element.setAttribute('data-wc-tag', node.tag); element.setAttribute('data-wc-owner', node.scopeToken);
          for (const name of ['id', 'class', 'role', 'tabindex', 'aria-label']) { const value = attr(node, name); if (value != null) element.setAttribute(name, scalar(value, name)); }
          for (const name of Object.keys({ ...node.attrs, ...node.typedAttrs }).filter(name => /^(?:data-|aria-)/.test(name))) {
            const value = attr(node, name); if (value != null) element.setAttribute(name, typeof value === 'object' ? JSON.stringify(value) : scalar(value, name));
          }
          for (const [name, value] of Object.entries(node.domAttributes)) element.setAttribute(name, value);
          element.style.cssText = node.inlineStyle; element.hidden = truth(attr(node, 'hidden'));
          if (node.clickable) element.setAttribute('data-wc-clickable', 'true');
          if (node.tag === 'image') {
            element.alt = scalar(attr(node, 'alt'), 'alt');
            if (node.imageUrl) { element.src = node.imageUrl; images.push(element); }
          }
          if (node.textControl) {
            const control = node.textControl;
            if (node.tag === 'input') element.type = control.type;
            element.value = control.value; element.placeholder = control.placeholder; element.disabled = control.disabled;
            element.setAttribute('aria-disabled', String(control.disabled));
            if (control.maximum != null && control.maximum >= 0) element.maxLength = control.maximum;
            else element.removeAttribute('maxlength');
          }
          if (node.icon) {
            element.setAttribute('data-wc-icon', node.icon.type);
            element.style.width = `${node.icon.size}px`;
            element.style.height = `${node.icon.size}px`;
            if (node.icon.color) element.style.color = node.icon.color;
          }
          if (node.tag === 'button') {
            // WXML type controls appearance, never browser submit/reset.
            element.type = 'button'; element.disabled = node.button.disabled;
            if (attr(node, 'type') != null) element.setAttribute('data-wc-button-source-type', scalar(attr(node, 'type'), 'type'));
            for (const name of ['type', 'size', 'plain', 'loading']) element.setAttribute(`data-wc-button-${name}`, String(node.button[name]));
            element.setAttribute('aria-disabled', String(node.button.disabled));
            element.setAttribute('aria-busy', String(node.button.loading));
            if (attr(node,'open-type') != null) element.setAttribute('data-wc-open-type', scalar(attr(node,'open-type'),'open-type'));
          }
          if (node.nativeComponent) element.setAttribute('data-wc-native-component', JSON.stringify(node.nativeComponent));
          parent.append(element); append(element, node.children);
        }
      }
      append(root, plan.nodes);
      // Preload resolved background URLs too, so a receipt cannot precede a
      // broken or still undecoded image used only by CSS.
      for (const url of plan.urls) if (!images.some(image => image.src === url)) { const image = document.createElement('img'); image.src = url; images.push(image); }
      for (const image of images) {
        const decoding = Promise.resolve(image.decode());
        decoding.catch(() => {}); decodeDrains.push(decoding);
      }
      await aborted(Promise.all(decodeDrains), population.signal);
      // fonts.ready observes browser-owned work. Cancellation ends this local
      // continuation without pretending the browser's global font set settled.
      await aborted(document.fonts.ready, population.signal);
      await nextFrame();
    },
    drawCanvas(payload) {
      const surface = canvasNodes.get(payload.occurrenceId);
      if (disposed || !interactive || !surface || !surface.element.isConnected || surface.element.ownerDocument !== document
        || iframe.contentDocument !== document) return false;
      const { width, height } = payload;
      canvasDimensions(width, height);
      const pixels = canvasPixels - surface.pixels + width * height;
      if (pixels > 8388608) fail('canvas bitmap budget exceeded');
      // The embedding document owns the incremental context across setData
      // iframe swaps. Only the accepted declaration may advance that context.
      const backing = surface.backing ?? container.ownerDocument.createElement('canvas');
      const depth = replayCanvas2dCommands(backing, payload, surface.depth);
      publishCanvas(surface, backing);
      surface.backing = backing; surface.depth = depth; surface.pixels = width * height;
      canvasPixels = pixels;
      return true;
    },
    snapshot({ editorsOnly = false } = {}) {
      const state = new Map();
      if (!editorsOnly) {
        state.properties = plan.properties;
        const scroller = document.scrollingElement;
        if (scroller) state.set(viewportScroll, { scrollTop: scroller.scrollTop, scrollLeft: scroller.scrollLeft });
      }
      for (const [id, node] of elements) if (node.nodeType === 1) {
        const planned = plan.allElements.get(id), control = planned.textControl;
        if (editorsOnly && !control) continue;
        const input = control ? node : null;
        const focusable = input ?? (node.tagName === 'BUTTON' ? node : null);
        state.set(id, { source: editorsOnly ? undefined : node, owner: planned.ownership,
          scrollTop: node.scrollTop, scrollLeft: node.scrollLeft, value: input?.value, sourceValue: control?.value, controlIdentity: control?.identity,
          ...(planned.canvasIdentity ? { canvas: node, canvasIdentity: planned.canvasIdentity, canvasNode: canvasNodes.get(id) } : {}),
          focus: focusable !== null && document.activeElement === focusable, selectionStart: input?.selectionStart, selectionEnd: input?.selectionEnd, selectionDirection: input?.selectionDirection });
      }
      return state;
    },
    startTransitions() {
      if (!transitions) return;
      for (const { element, style } of transitions) {
        if (style === null) element.removeAttribute('style');
        else element.setAttribute('style', style);
      }
      transitions = undefined;
    },
    restore(state) {
      transitions = transitionStarts(elements, plan, state, window);
      canvasPixels = 0;
      for (const [id, element] of elements) if (element.nodeType === 1) {
        const node = plan.allElements.get(id), previous = state?.get(id);
        // A new button or scroller can reuse a former editor's occurrence.
        // Do not carry focus or scroll offsets across a control identity change.
        const old = previous?.controlIdentity === node.textControl?.identity ? previous : undefined;
        if (node.domAttributes['data-wc-canvas-type']) {
          const retained = old?.canvasIdentity === node.canvasIdentity ? old.canvasNode : null;
          const backing = retained?.backing;
          const width = backing?.width ?? element.width, height = backing?.height ?? element.height;
          canvasDimensions(width, height);
          if ((canvasPixels += width * height) > 8388608) fail('canvas bitmap budget exceeded');
          const surface = { element, fallback: canvasFallback(element), backing, depth: retained?.depth ?? 0, pixels: width * height };
          canvasNodes.set(id, surface);
          if (backing) publishCanvas(surface, backing, retained.fallback?.src);
        } else if (node.canvasIdentity) {
          // A legacy WXML canvas with no intrinsic size paints in layout pixels.
          // clientWidth/Height ignore CSS transforms, unlike its bounding box.
          const css = window.getComputedStyle(element);
          const width = element.hasAttribute('width') || !element.clientWidth ? element.width
            : Math.round(element.clientWidth - parseFloat(css.paddingLeft) - parseFloat(css.paddingRight));
          const height = element.hasAttribute('height') || !element.clientHeight ? element.height
            : Math.round(element.clientHeight - parseFloat(css.paddingTop) - parseFloat(css.paddingBottom));
          if (!(width > 0 && height > 0 && width <= 4096 && height <= 4096 && width * height <= 4194304)
            || (canvasPixels += width * height) > 8388608) fail('canvas bitmap budget exceeded');
          if (element.width !== width) element.width = width;
          if (element.height !== height) element.height = height;
          // The presenter snapshots only the same session/page/generation. Copy
          // before it retires the predecessor, never merely by public canvas-id.
          if (old?.canvasIdentity === node.canvasIdentity && old.canvas.width === width && old.canvas.height === height) {
            const context = element.getContext('2d');
            if (!context) fail('canvas bitmap restoration unavailable');
            context.drawImage(old.canvas, 0, 0);
          }
        }
        if (node.textControl) {
          const restored = restoreDomTextControlState(node.textControl, old);
          element.value = restored.value;
          if (restored.selection) element.setSelectionRange(restored.selection.start, restored.selection.end, restored.selection.direction);
          if (restored.focus) candidate.focus = { element, selection: restored.selection };
        } else if (element.tagName === 'BUTTON' && old?.focus && !element.disabled) candidate.focus = { element };
        // Restore content before offsets: the browser clamps scroll against
        // the current value. A reused occurrence is not an editing identity.
        for (const [attribute, property] of [['scroll-top', 'scrollTop'], ['scroll-left', 'scrollLeft']]) {
          const value = node.tag === 'scroll-view' ? attr(node, attribute) : undefined, offset = value == null ? old?.[property] ?? 0 : Number(value);
          if (!Number.isFinite(offset)) fail('invalid scroll offset'); element[property] = offset;
        }
      }
      // Restore after control contents, before measuring the hidden candidate.
      // Browser layout owns clamping when a page shrinks between renders.
      const viewportOffset = state?.get(viewportScroll), scroller = document.scrollingElement;
      if (viewportOffset && scroller) {
        scroller.scrollTop = viewportOffset.scrollTop;
        scroller.scrollLeft = viewportOffset.scrollLeft;
      }
    },
    measureViewportScroll() {
      const scroller = document.scrollingElement;
      return { x: Number.isFinite(window.scrollX) ? window.scrollX : scroller?.scrollLeft,
        y: Number.isFinite(window.scrollY) ? window.scrollY : scroller?.scrollTop };
    },
    measureViewportExtent() {
      // The scrolling element owns document content dimensions; the iframe
      // viewport and a root component border box cannot substitute for them.
      const scroller = document.scrollingElement;
      return { width: scroller?.scrollWidth, height: scroller?.scrollHeight };
    },
    measure() {
      const geometry = [];
      for (const [id, element] of elements) {
        let rect;
        if (element.nodeType === 3) { const range = document.createRange(); range.selectNodeContents(element); rect = range.getBoundingClientRect(); }
        else rect = element.getBoundingClientRect();
        if (![rect.x, rect.y, rect.width, rect.height].every(Number.isFinite)) fail('non-finite browser geometry');
        const node = plan.tables.nodes.get(id).node;
        geometry.push({ occurrenceId: id, x: rect.x, y: rect.y, width: rect.width, height: rect.height, scrollLeft: element.scrollLeft ?? 0, scrollTop: element.scrollTop ?? 0,
          scrollWidth: element.scrollWidth ?? 0, scrollHeight: element.scrollHeight ?? 0, clientWidth: element.clientWidth ?? 0, clientHeight: element.clientHeight ?? 0, ownership: clone(node.ownership) });
      }
      return geometry;
    },
    activate(send, changed) {
      if (activated) fail('DOM candidate listeners already activated'); activated = true;
      const onCompositionStart = event => {
        if (!interactive) return;
        const target = event.composedPath().find(element => nativeNodes.has(element)); if (!target) return;
        const id = nativeNodes.get(target), element = elements.get(id), control = plan.allElements.get(id)?.textControl;
        if (!control || control.disabled) return;
        composing.add(element);
      };
      const onCompositionEnd = event => {
        const target = event.composedPath().find(element => nativeNodes.has(element)); if (!target) return;
        const id = nativeNodes.get(target), element = elements.get(id), control = plan.allElements.get(id)?.textControl;
        composing.delete(element);
        if (!interactive || !control || control.disabled) return;
        const facts = contacts.update('input', event); if (!facts) return;
        const detail = { value: element.value, cursor: element.selectionEnd, selectionStart: element.selectionStart, selectionEnd: element.selectionEnd };
        send(id, 'input', detail, event, facts);
      };
      document.addEventListener('compositionstart', onCompositionStart, { capture: true, passive: false }); listeners.push(['compositionstart', onCompositionStart]);
      document.addEventListener('compositionend', onCompositionEnd, { capture: true, passive: false }); listeners.push(['compositionend', onCompositionEnd]);
      const types = { click: 'tap', pointerdown: 'touchstart', pointermove: 'touchmove', pointerup: 'touchend', pointercancel: 'touchcancel', lostpointercapture: 'touchcancel', scroll: 'scroll', input: 'input', focusin: 'focus', focusout: 'blur', keydown: 'confirm' };
      for (const [native, type] of Object.entries(types)) {
        const listener = event => {
          if (!interactive) { event.stopImmediatePropagation(); if (event.cancelable) event.preventDefault(); return; }
          if (restoringFocus && ['focusin', 'focusout'].includes(native)) return;
          // Viewport scrolls target the document, not a WXML occurrence.
          // Refresh client rectangles without inventing an application event.
          if (native === 'scroll' && event.target === document) { changed?.(); return; }
          if (native === 'keydown' && !['Enter', ' ', 'Spacebar'].includes(event.key)) return;
          if (native === 'pointermove' && !event.buttons && event.pointerType !== 'touch') return;
          if (type === 'touchend' || type === 'touchcancel') hover.end(event.pointerId, type === 'touchcancel');
          if (type === 'touchmove') hover.move(event);
          const path = event.composedPath(), target = path.find(element => nativeNodes.has(element)); if (!target) return;
          const id = nativeNodes.get(target), element = elements.get(id);
          const control = plan.allElements.get(id).textControl;
          if (control?.disabled) { event.stopImmediatePropagation(); if (event.cancelable) event.preventDefault(); return; }
          if (native === 'focusout') composing.delete(element);
          // Defer runtime input dispatch while IME composition is active so
          // bindinput -> setData writebacks do not interrupt candidate selection.
          if (native === 'input' && (event.isComposing || composing.has(element))) return;
          if (buttonInteractions.has(type) && buttonOnPath(plan.tables, id, node => truth(attr(node, 'disabled')))) {
            event.stopImmediatePropagation(); if (event.cancelable) event.preventDefault(); return;
          }
          // Native buttons emit one click for Enter/Space. Do not additionally
          // synthesize an input confirm event from the same key press.
          if (native === 'keydown' && buttonOnPath(plan.tables, id)) return;
          if (native === 'keydown' && event.key !== 'Enter') return;
          // The IME candidate-selection key is never an application confirm.
          // A multiline editor keeps the browser's normal newline behavior.
          if (native === 'keydown' && (event.isComposing || event.keyCode === 229 || !control || control.type === 'textarea')) return;
          const facts = contacts.update(type, event); if (!facts) return;
          if (native === 'pointerdown') {
            hover.down(event, path, nativeNodes, plan);
            try { target.setPointerCapture(event.pointerId); } catch { /* Detached targets cannot capture; registry is still cleared on freeze. */ }
          }
          const detail = control && ['input', 'focus', 'blur', 'confirm'].includes(type)
            ? { value: element.value, cursor: element.selectionEnd, selectionStart: element.selectionStart, selectionEnd: element.selectionEnd }
            : { x: event.clientX ?? 0, y: event.clientY ?? 0, pointerId: event.pointerId ?? null, value: event.target.value ?? null, scrollTop: element.scrollTop, scrollLeft: element.scrollLeft };
          send(id, type, detail, event, facts);
        };
        document.addEventListener(native, listener, { capture: true, passive: false }); listeners.push([native, listener]);
      }
      // Transforms do not trigger ResizeObserver. Refresh the accepted
      // rectangles when CSS settles, including interrupted hover transitions.
      if (plan.transitions) for (const type of ['transitionend', 'transitioncancel']) {
        const refresh = () => { if (interactive) changed?.(); };
        document.addEventListener(type, refresh, true);
        listeners.push([type, refresh]);
      }
      window.addEventListener('blur', hover.clear);
      if (typeof window.ResizeObserver === 'function') {
        observer = new window.ResizeObserver(() => changed?.());
        observer.observe(root); for (const element of elements.values()) if (element.nodeType === 1) observer.observe(element);
      }
    },
    dispose() {
      if (disposed) return disposalResult ?? []; disposed = true;
      interactive = false; contacts.clear(); hover.clear(); composing.clear(); observer?.disconnect(); cancelPopulation();
      window.removeEventListener('blur', hover.clear);
      signal?.removeEventListener('abort', cancelPopulation);
      for (const [type, listener] of listeners) document.removeEventListener(type, listener, true);
      for (const { fallback } of canvasNodes.values()) fallback?.removeAttribute('src');
      canvasNodes.clear();
      for (const element of document.querySelectorAll?.('[data-weapp-native-media]') || []) element.__weappNativeDispose?.();
      iframe.inert = true; iframe.style.visibility = 'hidden'; iframe.style.pointerEvents = 'none';
      const finish = () => { iframe.remove(); return plan?.dispose() ?? []; };
      // Removing an iframe must not strand an owned RAF. cancelPopulation has
      // already canceled+settled it. Decoder last use is a separate real drain.
      disposalResult = decodeDrains.length ? Promise.allSettled(decodeDrains).then(finish) : finish();
      return disposalResult;
    },
  };
  return candidate;
}
