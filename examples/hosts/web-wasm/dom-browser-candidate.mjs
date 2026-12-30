import { computedAnimationBaseline, stageAnimationStyles } from './dom-animation-sample.mjs'
import { DOM_BASE_CSS, DomPointerContacts, aborted, buttonInteractions, buttonOnPath, cancelled, clone, fail, record, replayCanvas2dCommands, restoreDomTextControlState, scalar, truth, unsupported, attr } from './dom-presenter-support.mjs'

export async function createBrowserCandidate(container, viewport, signal) {
  if (!record(viewport) || !['width', 'height'].every(key => Number.isFinite(viewport[key]) && viewport[key] > 0 && viewport[key] <= 4096)) fail('invalid logical viewport');
  const iframe = container.ownerDocument.createElement('iframe');
  iframe.setAttribute('sandbox', 'allow-same-origin'); iframe.setAttribute('title', 'Weapp Container DOM surface');
  iframe.inert = true;
  iframe.style.cssText = `border:0;width:${viewport.width}px;height:${viewport.height}px;position:absolute;visibility:hidden;pointer-events:none;`;
  const loaded = new Promise((resolve, reject) => { iframe.addEventListener('load', resolve, { once: true }); iframe.addEventListener('error', () => reject(new Error('DOM surface load failed')), { once: true }); });
  iframe.srcdoc = '<!doctype html><html><head><meta charset="utf-8"><meta http-equiv="Content-Security-Policy" content="default-src \'none\'; style-src \'unsafe-inline\'; img-src blob: data: http: https:; media-src blob:;"></head><body></body></html>';
  container.append(iframe);
  try { await aborted(loaded, signal); } catch (error) { iframe.remove(); throw error; }
  const document = iframe.contentDocument, window = iframe.contentWindow;
  if (!document?.body || !window?.CSS?.supports) { iframe.remove(); unsupported('same-origin isolated DOM and CSS.supports'); }
  document.documentElement?.setAttribute('data-wc-presenting', 'pending');
  const elements = new Map(), nativeNodes = new WeakMap(), canvasSurfaces = new Map(), listeners = [], images = [], decodeDrains = [], contacts = new DomPointerContacts();
  const hoverRecords = new Map();
  const clearHover = () => {
    for (const record of hoverRecords.values()) {
      for (const item of record) {
        if (item.startTimer) window.clearTimeout(item.startTimer);
        if (item.stayTimer) window.clearTimeout(item.stayTimer);
        if (item.applied) item.element.classList.remove(...item.classes);
      }
    }
    hoverRecords.clear();
  };
  const startHover = (pointerId, event) => {
    const entries = [];
    for (const element of event.composedPath()) {
      const id = nativeNodes.get(element);
      if (!id) continue;
      const planned = plan.allElements.get(id);
      if (!planned?.hover) continue;
      if (planned.tag === 'button' && planned.button?.disabled) continue;
      const item = { element, classes: planned.hover.classes, stayTime: planned.hover.stayTime, applied: false, startTimer: null, stayTimer: null };
      const apply = () => { if (!interactive || disposed) return; item.applied = true; element.classList.add(...item.classes); };
      if (planned.hover.startTime <= 0) apply();
      else item.startTimer = window.setTimeout(apply, planned.hover.startTime);
      entries.push(item);
      if (planned.hover.stopPropagation) break;
    }
    if (entries.length) hoverRecords.set(pointerId, entries);
  };
  const endHover = pointerId => {
    const entries = hoverRecords.get(pointerId);
    if (!entries) return;
    hoverRecords.delete(pointerId);
    for (const item of entries) {
      if (item.startTimer) { window.clearTimeout(item.startTimer); item.startTimer = null; }
      if (!item.applied) continue;
      const remove = () => { item.applied = false; item.element.classList.remove(...item.classes); };
      if (item.stayTime <= 0) remove();
      else item.stayTimer = window.setTimeout(remove, item.stayTime);
    }
  };
  const population = new AbortController();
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
  const nextFrame = () => new Promise((resolve, reject) => {
    if (population.signal.aborted) { reject(cancelled()); return; }
    let frameId;
    const cancel = () => { window.cancelAnimationFrame(frameId); population.signal.removeEventListener('abort', cancel); reject(cancelled()); };
    frameId = window.requestAnimationFrame(() => { population.signal.removeEventListener('abort', cancel); resolve(); });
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
      if (visible) document.documentElement?.removeAttribute('data-wc-presenting');
      else document.documentElement?.setAttribute('data-wc-presenting', 'pending');
      iframe.style.position = visible ? 'relative' : 'absolute'; iframe.style.visibility = visible ? 'visible' : 'hidden'; iframe.style.display = 'block';
      iframe.setAttribute('data-weapp-native-accepted', String(visible));
      notifyNativeSurface();
    },
    setInteractive(value) {
      if (!value) { contacts.clear(); clearHover(); }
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
      const style = document.createElement('style'); style.textContent = DOM_BASE_CSS + plan.css; document.head.append(style);
      root = document.createElement('wx-page'); root.setAttribute('data-wc-owner', 'p'); root.setAttribute('data-wc-tag', 'page'); document.body.append(root);
      function append(parent, nodes) {
        for (const node of nodes) {
          if (node.kind === 'text') { const text = document.createTextNode(node.value); parent.append(text); elements.set(node.occurrenceId, text); continue; }
          const element = document.createElement(node.domTag); elements.set(node.occurrenceId, element); nativeNodes.set(element, node.occurrenceId);
          element.setAttribute('data-wc-id', node.occurrenceId); element.setAttribute('data-wc-tag', node.tag); element.setAttribute('data-wc-owner', node.scopeToken);
          if (node.clickable) element.setAttribute('data-wc-clickable', 'true');
          for (const name of ['id', 'class', 'role', 'tabindex', 'aria-label']) { const value = attr(node, name); if (value != null) element.setAttribute(name, scalar(value, name)); }
          for (const name of Object.keys({ ...node.attrs, ...node.typedAttrs }).filter(name => /^(?:data-|aria-)/.test(name))) {
            const value = attr(node, name); if (value != null) element.setAttribute(name, typeof value === 'object' ? JSON.stringify(value) : scalar(value, name));
          }
          for (const [name, value] of Object.entries(node.domAttributes)) element.setAttribute(name, value);
          element.style.cssText = node.inlineStyle; element.hidden = truth(attr(node, 'hidden'));
          if (node.tag === 'text') element.style.userSelect = truth(attr(node, 'selectable')) ? 'text' : 'none';
          if (node.tag === 'image') {
            element.alt = scalar(attr(node, 'alt'), 'alt'); element.style.objectFit = { scaleToFill: 'fill', aspectFit: 'contain', aspectFill: 'cover' }[node.imageMode];
            if (node.imageUrl) { element.src = node.imageUrl; images.push(element); }
          }
          if (node.tag === 'scroll-view') {
            element.style.overflowX = truth(attr(node, 'scroll-x')) ? 'auto' : 'hidden';
            element.style.overflowY = truth(attr(node, 'scroll-y')) ? 'auto' : 'hidden';
            if (truth(attr(node, 'enable-flex'))) element.setAttribute('data-wc-enable-flex', 'true');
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
          if (node.canvas) {
            if (node.canvas.type) element.setAttribute('data-wc-canvas-type', node.canvas.type);
            if (node.canvas.canvasId) element.setAttribute('data-wc-canvas-id', node.canvas.canvasId);
            if (node.canvas.disableScroll) element.style.touchAction = 'none';
            const backing = container.ownerDocument.createElement('canvas');
            backing.width = node.canvas.width;
            backing.height = node.canvas.height;
            const display = document.createElement('img');
            display.alt = '';
            display.draggable = false;
            display.style.cssText = 'display:block;width:100%;height:100%;pointer-events:none;border-radius:inherit;';
            element.append(display);
            canvasSurfaces.set(node.occurrenceId, { backing, display });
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
      if (disposed || !record(payload) || typeof payload.occurrenceId !== 'string') return false;
      const surface = canvasSurfaces.get(payload.occurrenceId);
      if (!surface) return false;
      const ok = replayCanvas2dCommands(surface.backing, payload);
      if (ok && surface.backing.width > 0 && surface.backing.height > 0) {
        try { surface.display.src = surface.backing.toDataURL('image/webp', 0.92); }
        catch { surface.display.src = surface.backing.toDataURL('image/png'); }
      }
      return ok;
    },
    snapshot() {
      const state = new Map();
      for (const [id, node] of elements) if (node.nodeType === 1) {
        const input = ['INPUT', 'TEXTAREA'].includes(node.tagName) ? node : null;
        const focusable = input ?? (node.tagName === 'BUTTON' ? node : null);
        const surface = canvasSurfaces.get(id) ?? null;
        const control = plan.allElements.get(id)?.textControl;
        state.set(id, { scrollTop: node.scrollTop, scrollLeft: node.scrollLeft, value: input?.value, sourceValue: control?.value, controlIdentity: control?.identity,
          focus: focusable !== null && document.activeElement === focusable, selectionStart: input?.selectionStart, selectionEnd: input?.selectionEnd, selectionDirection: input?.selectionDirection,
          canvas: surface ? { source: surface.backing, src: surface.display.getAttribute('src'), width: surface.backing.width, height: surface.backing.height } : null });
      }
      return state;
    },
    restore(state) {
      for (const [id, element] of elements) if (element.nodeType === 1) {
        const node = plan.allElements.get(id), old = state?.get(id);
        if (node.textControl) {
          const restored = restoreDomTextControlState(node.textControl, old);
          element.value = restored.value;
          if (restored.selection) element.setSelectionRange(restored.selection.start, restored.selection.end, restored.selection.direction);
          if (restored.focus) candidate.focus = { element, selection: restored.selection };
        } else if (element.tagName === 'BUTTON' && old?.focus && !element.disabled) candidate.focus = { element };
        else if (node.canvas && old?.canvas?.source) {
          const surface = canvasSurfaces.get(id);
          if (surface) {
            surface.backing.width = old.canvas.width;
            surface.backing.height = old.canvas.height;
            if (old.canvas.width > 0 && old.canvas.height > 0) {
              const ctx = surface.backing.getContext('2d');
              if (ctx) ctx.drawImage(old.canvas.source, 0, 0);
            }
            if (old.canvas.src) surface.display.src = old.canvas.src;
          }
        }
        // Restore content before offsets: the browser clamps scroll against
        // the current value. A reused occurrence is not an editing identity.
        const scroll = node.textControl && old?.controlIdentity !== node.textControl.identity ? undefined : old;
        for (const [attribute, property] of [['scroll-top', 'scrollTop'], ['scroll-left', 'scrollLeft']]) {
          const value = node.tag === 'scroll-view' ? attr(node, attribute) : undefined, offset = value == null ? scroll?.[property] ?? 0 : Number(value);
          if (!Number.isFinite(offset)) fail('invalid scroll offset'); element[property] = offset;
        }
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
      const types = { click: 'tap', pointerdown: 'touchstart', pointermove: 'touchmove', pointerup: 'touchend', pointercancel: 'touchcancel', lostpointercapture: 'touchcancel', scroll: 'scroll', input: 'input', focusin: 'focus', focusout: 'blur', keydown: 'confirm' };
      for (const [native, type] of Object.entries(types)) {
        const listener = event => {
          if (!interactive) { event.stopImmediatePropagation(); if (event.cancelable) event.preventDefault(); return; }
          if (restoringFocus && ['focusin', 'focusout'].includes(native)) return;
          if (native === 'keydown' && !['Enter', ' ', 'Spacebar'].includes(event.key)) return;
          if (native === 'pointermove' && !event.buttons && event.pointerType !== 'touch') return;
          const target = event.composedPath().find(element => nativeNodes.has(element)); if (!target) return;
          const id = nativeNodes.get(target), element = elements.get(id);
          const control = plan.allElements.get(id).textControl;
          if (control?.disabled) { event.stopImmediatePropagation(); if (event.cancelable) event.preventDefault(); return; }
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
            startHover(event.pointerId, event);
            try { target.setPointerCapture(event.pointerId); } catch { /* Detached targets cannot capture; registry is still cleared on freeze. */ }
          } else if (native === 'pointerup' || native === 'pointercancel' || native === 'lostpointercapture') {
            endHover(event.pointerId);
          }
          const detail = control && ['input', 'focus', 'blur', 'confirm'].includes(type)
            ? { value: element.value, cursor: element.selectionEnd, selectionStart: element.selectionStart, selectionEnd: element.selectionEnd }
            : { x: event.clientX ?? 0, y: event.clientY ?? 0, pointerId: event.pointerId ?? null, value: event.target.value ?? null, scrollTop: element.scrollTop, scrollLeft: element.scrollLeft };
          send(id, type, detail, event, facts);
        };
        document.addEventListener(native, listener, { capture: true, passive: false }); listeners.push([native, listener]);
      }
      if (typeof window.ResizeObserver === 'function') {
        observer = new window.ResizeObserver(() => changed?.());
        observer.observe(root); for (const element of elements.values()) if (element.nodeType === 1) observer.observe(element);
      }
    },
    dispose() {
      if (disposed) return disposalResult ?? []; disposed = true;
      interactive = false; contacts.clear(); clearHover(); observer?.disconnect(); cancelPopulation();
      signal?.removeEventListener('abort', cancelPopulation);
      for (const [type, listener] of listeners) document.removeEventListener(type, listener, true);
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
