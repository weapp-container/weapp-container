// Only style the host's preview shell. Guest content (including the WebView
// iframe), native navigation controls and their event handlers stay intact.
const chromeCss = `
#previewNavigationLoading {
  flex: none; width: 14px; height: 14px; border: 2px solid currentColor;
  border-right-color: transparent; border-radius: 50%; pointer-events: none;
}
#surfaceViewport[data-preview-colors] {
  --preview-base: var(--preview-background, #fff);
  --preview-edge: min(40px, 50%);
  background-color: var(--preview-base);
  background-image: linear-gradient(to bottom,
    var(--preview-top, var(--preview-base)) 0 var(--preview-edge),
    var(--preview-base) var(--preview-edge) calc(100% - var(--preview-edge)),
    var(--preview-bottom, var(--preview-base)) calc(100% - var(--preview-edge)) 100%);
}
/* The simulator's WebView placeholder has an inline white background. */
#surfaceViewport[data-preview-colors] > :is(#domScreen, #screen) {
  background-color: transparent !important;
}
#surfaceViewport[data-preview-refresh] {
  --preview-pull-height: min(40px, 15%); overflow: clip;
}
#surfaceViewport[data-preview-refresh] > :is(#domScreen, #screen) {
  position: relative; top: var(--preview-pull-height);
}
#previewPullDownRefresh {
  position: absolute; inset: 0 0 auto; height: var(--preview-pull-height);
  display: grid; place-items: center; overflow: hidden; pointer-events: none;
  background-color: var(--preview-top, var(--preview-background, #fff)); color: #222;
}
#previewPullDownRefresh[data-light] { color: #fff; --preview-contrast: #222; }
#previewPullDownRefresh::after {
  content: ''; width: 5px; height: 5px; border-radius: 50%; background: currentColor;
  box-shadow: -10px 0 currentColor, 10px 0 currentColor;
  filter: drop-shadow(0 0 1px var(--preview-contrast, #fff));
}
@media (prefers-reduced-motion: no-preference) {
  #previewNavigationLoading { animation: preview-spin .8s linear infinite; }
  #previewPullDownRefresh::after { animation: preview-pulse .65s ease-in-out infinite alternate; }
}
@keyframes preview-spin { to { transform: rotate(1turn); } }
@keyframes preview-pulse { from { opacity: .4; } to { opacity: 1; } }
`;

function indicator(document, parent, id, label, visible) {
  const existing = document.getElementById(id);
  if (!visible) {
    existing?.remove();
    return;
  }
  if (existing) return existing;
  const node = document.createElement('span');
  node.id = id;
  node.setAttribute('role', 'status');
  node.setAttribute('aria-label', label);
  parent.append(node);
  return node;
}

function color(value) {
  return typeof value === 'string' && /^#(?:[0-9a-f]{3}){1,2}$/i.test(value) ? value : '';
}

export function renderPreviewChrome(document, state) {
  const snapshot = state.previewChrome;
  const chrome = !state.gameSurface && state.status !== 'stopped' && snapshot
    && state.sessionId && snapshot.sessionId === state.sessionId
    && state.currentPageId && snapshot.pageId === state.currentPageId ? snapshot : null;
  const loading = chrome?.navigationBarLoading === true && state.pageChrome
    && state.pageChrome.navigationStyle !== 'custom';
  const refreshing = chrome?.pullDownRefreshing === true;
  const background = color(chrome?.backgroundColor);
  const top = color(chrome?.backgroundColorTop);
  const bottom = color(chrome?.backgroundColorBottom);
  const colored = Boolean(background || top || bottom);
  if (!document.getElementById('previewChromeStyle')) {
    if (!loading && !refreshing && !colored) return;
    const style = document.createElement('style');
    style.id = 'previewChromeStyle';
    style.textContent = chromeCss;
    document.head.append(style);
  }

  const viewport = document.getElementById('surfaceViewport');
  // Empty values remove only our custom properties; switching pages restores
  // the original canvas and DOM surface styles through the CSS cascade.
  viewport.style.setProperty('--preview-background', background);
  viewport.style.setProperty('--preview-top', top);
  viewport.style.setProperty('--preview-bottom', bottom);
  viewport.toggleAttribute('data-preview-colors', colored);
  viewport.toggleAttribute('data-preview-refresh', refreshing);
  indicator(document, document.getElementById('navBar'), 'previewNavigationLoading', 'Loading', loading);
  const pull = indicator(document, viewport, 'previewPullDownRefresh', 'Refreshing', refreshing);
  pull?.toggleAttribute('data-light', chrome.backgroundTextStyle === 'light');
}
