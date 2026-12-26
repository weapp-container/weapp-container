import type { BuildResult, PackOptions, Diagnostic, CapabilityOverrides, CapabilityStatus, JsonObject, Route, WxmlDocument, WxmlNode, ViewDocument, ViewScript } from './types.ts';
import { errorInfo } from './types.ts';
export type { BuildResult, PackOptions, Diagnostic, Manifest, WxmlDocument, WxmlNode, CssRule, CapabilityOverrides } from './types.ts';
import { promises as fs } from 'node:fs';
import path from 'node:path';
import { parse as parseJavaScript } from '@babel/parser';
import { canonicalize, compareUtf8, sha256 } from './json-integrity.ts';
import { buildRendererProfiles, RENDERING_MANIFEST_SCHEMA_VERSION } from './rendering.ts';
import { extractWxsDependencySpecifiers } from './wxs-dependencies.ts';
import { compileWxsModule, compileWxmlExpression, WXS_COMPILER_NAME, WXS_COMPILER_VERSION, WXS_HELPER_ABI_VERSION } from './wxs-compiler.ts';
import { loadModernViewConfig, compileModernView } from './modern-view.ts';
import { eraseTypeScriptModule, isTypeScriptModule, MODULE_SOURCE_EXTENSIONS, scriptEntry } from './script-modules.ts';

export { canonicalize, sha256 } from './json-integrity.ts';

/**
 * The portable manifest is deliberately kept independent of the Rust runtime.
 * This module is the reference packer used by CI and by the Rust loader's
 * golden tests. Do not use locale dependent sorting or JSON.stringify directly
 * when adding fields to the manifest.
 */

export const MANIFEST_SCHEMA_VERSION = 1;
export const GAME_MANIFEST_SCHEMA_VERSION = 4;
export const MANIFEST_PROTOCOL_VERSION = '1.0';
const GAME_CAPABILITIES = Object.freeze([
  'wx.createCanvas',
  'wx.createImage',
  'wx.createCanvasContext',
  'wx.canvas.draw',
  'wx.getWindowInfo',
  'wx.createInnerAudioContext',
  'wx.vibrateShort',
  'wx.onTouchStart', 'wx.offTouchStart',
  'wx.onTouchMove', 'wx.offTouchMove',
  'wx.onTouchEnd', 'wx.offTouchEnd',
  'wx.onTouchCancel', 'wx.offTouchCancel',
  // Game input and lifecycle events are delivered through the portable
  // `game.event` bridge operation. Hosts normalize native events to this
  // contract instead of selecting a platform-specific JavaScript facade.
  'wx.onShow', 'wx.offShow',
  'wx.onHide', 'wx.offHide',
  'wx.onAudioInterruptionBegin', 'wx.offAudioInterruptionBegin',
  'wx.onAudioInterruptionEnd', 'wx.offAudioInterruptionEnd',
  'wx.onMemoryWarning', 'wx.offMemoryWarning',
  'wx.onDeviceMotionChange', 'wx.offDeviceMotionChange',
  'wx.onAccelerometerChange', 'wx.offAccelerometerChange',
  'wx.onKeyboardHeightChange', 'wx.offKeyboardHeightChange',
  'wx.onKeyDown', 'wx.offKeyDown',
  'wx.onKeyUp', 'wx.offKeyUp',
  'requestAnimationFrame', 'cancelAnimationFrame',
]);

const STATUS = new Set(['full', 'partial', 'unsupported']);
// Release matrix uses explicit desktop targets; `desktop` remains a CLI/surface
// alias elsewhere but is not a conformance host.
const HOSTS = ['web', 'desktop'];
const ENGINES = ['quickjs', 'v8'];
const PRESENTER_REQUIRED_CAPABILITIES = new Set([
  'wx.setTabBarBadge', 'wx.removeTabBarBadge', 'wx.showTabBarRedDot',
  'wx.hideTabBarRedDot', 'wx.setTabBarStyle',
]);

/**
 * Core API inventory. The manifest stores the compact status map while this
 * richer matrix is emitted as a separately versioned file for tooling and
 * wx.canIUse. Values are intentionally conservative until a host conformance
 * test promotes an API from partial to full.
 */
const SHARED_CAPABILITIES: Readonly<Record<string, CapabilityStatus>> = Object.freeze({
  'wx.canIUse': 'full',
  'wx.getSystemInfoSync': 'partial',
  'wx.getSystemInfo': 'partial',
  'wx.getAppBaseInfo': 'partial',
  'wx.getDeviceInfo': 'partial',
  'wx.getWindowInfo': 'partial',
  'wx.onWindowResize': 'partial', 'wx.offWindowResize': 'partial',
  'wx.getSystemSetting': 'partial',
  'wx.getMenuButtonBoundingClientRect': 'partial',
  // Account metadata is a complete portable provider snapshot. Native host
  // identity injection remains tracked in the host coverage matrix below.
  'wx.getAccountInfoSync': 'full',
  'wx.getExtConfigSync': 'partial',
  'wx.getExtConfig': 'partial',
  'wx.getRandomValues': 'full',
  'wx.getLaunchOptionsSync': 'partial',
  'wx.getEnterOptionsSync': 'partial',
  'wx.getBatteryInfo': 'partial',
  // The synchronous battery snapshot is exposed by the same typed provider
  // boundary. Hosts may lower it when a battery service is unavailable.
  'wx.getBatteryInfoSync': 'partial',
  'wx.getScreenBrightness': 'partial',
  'wx.setScreenBrightness': 'partial',
  'wx.authorize': 'partial',
  'wx.openSetting': 'partial',
  'wx.getSetting': 'partial',
  'wx.getAppAuthorizeSetting': 'partial',
  'wx.onAppShow': 'partial',
  'wx.onAppHide': 'partial',
  'wx.onError': 'partial',
  'wx.offError': 'partial',
  'wx.onPageNotFound': 'partial',
  'wx.onNetworkStatusChange': 'partial',
  'getCurrentPages': 'partial',
  // Session-owned component references; selector/export/host parity stays partial.
  'Page.selectComponent': 'partial',
  'Page.selectAllComponents': 'partial',
  'Component.selectComponent': 'partial',
  'Component.selectAllComponents': 'partial',
  'Component.selectOwnerComponent': 'partial',
  'Component.triggerEvent': 'partial',
  // Composed-tree relations and behavior identity have limited oracle coverage.
  'Component.relations': 'partial',
  'Component.getRelationNodes': 'partial',
  'Component.hasBehavior': 'partial',
  // The portable runtime provides a session-scoped memory store. Hosts may
  // lower this negotiated level when they do not expose persistence.
  'wx.setStorage': 'partial',
  'wx.setStorageSync': 'partial',
  'wx.getStorage': 'partial',
  'wx.getStorageSync': 'partial',
  'wx.getStorageInfo': 'partial',
  'wx.getStorageInfoSync': 'partial',
  'wx.removeStorage': 'partial',
  'wx.removeStorageSync': 'partial',
  'wx.clearStorage': 'partial',
  'wx.clearStorageSync': 'partial',
  // Timers are driven by the host event loop through Session::poll_timers.
  'wx.timer': 'partial',
  'wx.request': 'partial',
  'wx.uploadFile': 'partial',
  'wx.downloadFile': 'partial',
  // SocketTask uses a deterministic provider-backed state machine in the
  // portable runtime. Native hosts replace transport and inbound events;
  // keep the negotiated baseline partial until host conformance evidence.
  'wx.connectSocket': 'partial',
  'wx.getFileSystemManager': 'partial',
  // Legacy global file APIs remain available through the same provider
  // boundary as getFileSystemManager. Keep them explicit in new manifests;
  // the runtime also aliases them for older manifests.
  'wx.saveFile': 'partial',
  'wx.removeSavedFile': 'partial',
  'wx.getFileInfo': 'partial',
  'wx.getSavedFileInfo': 'partial',
  'wx.getSavedFileList': 'partial',
  // Selector geometry is available against the committed portable render
  // tree.  Hosts still need hit-test/layout conformance before promotion to
  // full, so the portable baseline remains partial.
  'wx.createSelectorQuery': 'partial',
  // Observer registration is implemented through the provider boundary. The
  // portable baseline reports partial until every host supplies real viewport
  // and layout conformance evidence.
  'wx.createIntersectionObserver': 'partial',
  'wx.onBeforeAppRoute': 'partial',
  'wx.offBeforeAppRoute': 'partial',
  'wx.onAppRoute': 'partial',
  'wx.offAppRoute': 'partial',
  'wx.rewriteRoute': 'partial',
  'wx.createMediaQueryObserver': 'partial',
  'wx.nextTick': 'partial',
  'wx.setNavigationBarTitle': 'partial',
  // Admit the runtime contract in default packs. This does not attach a host
  // presenter: every default SDK host still negotiates these to unsupported
  // until a real system tab-bar consumer explicitly opts in.
  'wx.setTabBarBadge': 'partial',
  'wx.removeTabBarBadge': 'partial',
  'wx.showTabBarRedDot': 'partial',
  'wx.hideTabBarRedDot': 'partial',
  'wx.setTabBarStyle': 'partial',
  'wx.navigateTo': 'partial',
  'wx.redirectTo': 'partial',
  'wx.reLaunch': 'partial',
  'wx.switchTab': 'partial',
  'wx.navigateBack': 'partial',
  'wx.preloadPage': 'partial',
  // Cross-mini-program navigation is provider-backed. The sandbox validates
  // the target and records an accepted handoff; native hosts may replace that
  // branch with their platform navigation surface.
  'wx.redirectToMiniProgram': 'partial',
  'wx.createCanvasContext': 'partial',
  'wx.canvas.draw': 'partial',
  'wx.createAnimation': 'partial',
  // Sandbox and native hosts share an isolated CanvasFrame surface contract.
  // Keep the status partial until GPU resource lifetime evidence is complete.
  'wx.createOffscreenCanvas': 'partial',
  'wx.createCameraContext': 'partial',
  'wx.cameraContext': 'partial',
  'wx.createVideoContext': 'partial',
  'wx.createAudioContext': 'partial',
  'wx.chooseImage': 'partial',
  'wx.chooseMedia': 'partial',
  'wx.getLocation': 'partial',
  'wx.chooseLocation': 'partial',
  'wx.openLocation': 'partial',
  'wx.startLocationUpdate': 'partial',
  'wx.stopLocationUpdate': 'partial',
  'wx.onLocationChange': 'partial',
  'wx.offLocationChange': 'partial',
  'wx.scanCode': 'partial',
  'wx.login': 'partial',
  'wx.checkSession': 'partial',
  'wx.getUserProfile': 'partial',
  // Public nick and avatar only. The sandbox default is an empty profile,
  // not a WeChat session, and never returns signature or encryptedData.
  'wx.getUserInfo': 'partial',
  // Compatibility surface only. Private business integrations remain host-owned
  // from the portable runtime and this API always returns unsupported.
  'wx.shareAppMessage': 'partial',
  'wx.shareTimeline': 'partial',
  'wx.vibrateShort': 'partial',
  'wx.vibrateLong': 'partial',
  'wx.setClipboardData': 'partial',
  'wx.getClipboardData': 'partial',
  'wx.setKeepScreenOn': 'partial',
  'wx.getNetworkType': 'partial',
  // Host-owned transient UI APIs. The sandbox records state and returns the
  // documented result shapes; native hosts replace the provider branch with
  // their overlay/dialog implementation.
  'wx.showToast': 'partial',
  'wx.hideToast': 'partial',
  'wx.showLoading': 'partial',
  'wx.hideLoading': 'partial',
  'wx.showModal': 'partial',
  'wx.showActionSheet': 'partial',
  // Local flags only. No share sheet and no home icon.
  'wx.showShareMenu': 'partial',
  'wx.hideShareMenu': 'partial',
  'wx.hideHomeButton': 'partial',
  'wx.pageScrollTo': 'partial',
  'wx.setNavigationBarColor': 'partial',
});

// AppService additions are not implicit grants to schema-v4 games.
export const DEFAULT_CAPABILITIES: Readonly<Record<string, CapabilityStatus>> = Object.freeze({
  ...SHARED_CAPABILITIES,
  'wx.getSystemInfoAsync': 'partial',
  'wx.arrayBufferToBase64': 'partial', 'wx.base64ToArrayBuffer': 'partial',
  'wx.batchSetStorage': 'partial', 'wx.batchSetStorageSync': 'partial',
  'wx.createBufferURL': 'partial', 'wx.revokeBufferURL': 'partial',
  'wx.requestIdleCallback': 'partial', 'wx.cancelIdleCallback': 'partial',
  'wx.offAppShow': 'partial', 'wx.offAppHide': 'partial',
  'wx.offPageNotFound': 'partial',
  'wx.onBeforePageUnload': 'partial', 'wx.offBeforePageUnload': 'partial',
  'wx.onAfterPageUnload': 'partial', 'wx.offAfterPageUnload': 'partial',
  'wx.onUnhandledRejection': 'partial', 'wx.offUnhandledRejection': 'partial',
  'wx.getPerformance': 'partial',
  'object:Performance.getEntries': 'partial', 'object:EntryList.getEntries': 'partial',
  'object:Performance.getEntriesByName': 'partial', 'object:EntryList.getEntriesByName': 'partial',
  'object:Performance.getEntriesByType': 'partial', 'object:EntryList.getEntriesByType': 'partial',
  'wx.getLogManager': 'partial',
  'object:LogManager.debug': 'partial', 'object:LogManager.info': 'partial',
  'object:LogManager.log': 'partial', 'object:LogManager.warn': 'partial',
});

const DEFAULT_PERMISSIONS: Readonly<Record<string, string>> = Object.freeze({
  'wx.getLocation': 'location',
  'wx.chooseLocation': 'location',
  'wx.openLocation': 'location',
  'wx.startLocationUpdate': 'location',
  'wx.onLocationChange': 'location',
  'wx.offLocationChange': 'location',
  'wx.chooseImage': 'photos',
  'wx.chooseMedia': 'photos/camera',
  'wx.createCameraContext': 'photos/camera',
  'wx.cameraContext': 'photos/camera',
  'wx.scanCode': 'camera',
  'wx.login': 'account',
  'wx.getUserProfile': 'profile',
  'wx.getUserInfo': 'profile',
  'wx.authorize': 'user-granted',
});

// Keep the aggregate status in DEFAULT_CAPABILITIES separate from evidence
// for native hosts. The sandbox and both engine facades implement the account
// snapshot end to end, while seven-host identity injection is still awaiting
// host evidence and therefore remains partial in the generated matrix.
const DEFAULT_COVERAGE_OVERRIDES: Readonly<Record<string, { hosts?: Record<string, string>; engines?: Record<string, string> }>> = Object.freeze({
  'wx.getAccountInfoSync': Object.freeze({
    hosts: Object.freeze(Object.fromEntries(HOSTS.map((host) => [host, 'partial']))),
    engines: Object.freeze({ quickjs: 'full', v8: 'full' }),
  }),
});

const MIME_TYPES: Readonly<Record<string, string>> = Object.freeze({
  '.png': 'image/png',
  '.jpg': 'image/jpeg',
  '.jpeg': 'image/jpeg',
  '.gif': 'image/gif',
  '.webp': 'image/webp',
  '.svg': 'image/svg+xml',
  '.ico': 'image/x-icon',
  '.mp3': 'audio/mpeg',
  '.wav': 'audio/wav',
  '.m4a': 'audio/mp4',
  '.mp4': 'video/mp4',
  '.webm': 'video/webm',
  '.woff': 'font/woff',
  '.woff2': 'font/woff2',
  '.ttf': 'font/ttf',
  '.otf': 'font/otf',
  '.wasm': 'application/wasm',
  '.txt': 'text/plain',
  '.xml': 'application/xml',
  '.html': 'text/html',
});

function normalizeRelative(value: string) {
  const normalized = value.replaceAll('\\', '/').replace(/^\.\//, '');
  const parts = normalized.split('/');
  if (parts.includes('..') || normalized.startsWith('/')) {
    throw new Error(`Path escapes the package root: ${value}`);
  }
  return parts.filter(Boolean).join('/');
}

function scopeFor(file: string, gameMode = false) {
  const normalized = file.toLowerCase();
  if (normalized === 'app.json' || normalized === 'app.wxss' || normalized === 'game.json'
    || /^(?:app|game)\.(?:js|mjs|cjs|ts|mts|cts)$/.test(normalized)) return 'app';
  if (gameMode && !normalized.endsWith('.wxml') && !normalized.endsWith('.wxss') && !normalized.endsWith('.wxs')) return 'app';
  if (normalized.startsWith('components/') || normalized.includes('/components/')) return 'component';
  return 'page';
}

function formatFor(file: string, source: string) {
  const ext = path.posix.extname(file).toLowerCase();
  if (ext === '.json') return 'json';
  if (ext === '.mjs' || ext === '.mts' || file.toLowerCase().endsWith('.esm.js')) return 'esm';
  if (ext === '.cjs' || ext === '.cts') return 'commonjs';
  if (ext === '.js' || ext === '.ts') {
    const ast = parseJavaScript(source, {
      sourceType: 'unambiguous', allowReturnOutsideFunction: true, allowNewTargetOutsideFunction: true,
    });
    if (ast.program.body.some(node => node.type === 'ImportDeclaration'
      || node.type === 'ExportNamedDeclaration' || node.type === 'ExportDefaultDeclaration'
      || node.type === 'ExportAllDeclaration')) return 'esm';
  }
  return 'commonjs';
}

function typescriptTwin(file: string, extension: string) {
  if (extension === '.mjs') return `${file.slice(0, -'.mjs'.length)}.mts`;
  if (extension === '.cjs') return `${file.slice(0, -'.cjs'.length)}.cts`;
  if (extension === '.js') return `${file.slice(0, -'.js'.length)}.ts`;
  return null;
}

function isJsIdentifierStart(byte: string) {
  return byte === '_' || byte === '$' || /[A-Za-z]/.test(byte);
}

function isJsIdentifierPart(byte: string) {
  return isJsIdentifierStart(byte) || /[0-9]/.test(byte);
}

/**
 * Tokenize only the pieces needed for static module extraction. This is
 * intentionally a small lexical pass instead of a JavaScript parser: it
 * ignores comments, quoted strings and template literals while retaining
 * identifier/punctuation boundaries so text such as `// require('x')` or
 * `const value = "import('x')"` cannot create a dependency edge.
 */
function scanModuleTokens(source: string) {
  const tokens: { kind: string; value: string; start: number; end: number; lineBreakBefore: boolean }[] = [];
  let cursor = 0;
  let lineBreakBefore = false;
  const push = (kind: string, value: string, start: number, end: number) => {
    tokens.push({ kind, value, start, end, lineBreakBefore });
    lineBreakBefore = false;
  };
  while (cursor < source.length) {
    const byte = source[cursor];
    if (/\s/.test(byte)) {
      lineBreakBefore ||= byte === '\n' || byte === '\r';
      cursor += 1;
      continue;
    }
    if (source.startsWith('//', cursor)) {
      const end = source.indexOf('\n', cursor + 2);
      lineBreakBefore = true;
      cursor = end < 0 ? source.length : end + 1;
      continue;
    }
    if (source.startsWith('/*', cursor)) {
      const end = source.indexOf('*/', cursor + 2);
      const comment = end < 0 ? source.slice(cursor + 2) : source.slice(cursor + 2, end);
      lineBreakBefore ||= /[\r\n]/.test(comment);
      cursor = end < 0 ? source.length : end + 2;
      continue;
    }
    if (byte === '"' || byte === "'") {
      const quote = byte;
      const start = cursor;
      let value = '';
      cursor += 1;
      while (cursor < source.length) {
        const next = source[cursor];
        if (next === quote) {
          cursor += 1;
          break;
        }
        if (next === '\\' && cursor + 1 < source.length) {
          const escaped = source[cursor + 1];
          value += ({ n: '\n', r: '\r', t: '\t', b: '\b', f: '\f', v: '\v' })[escaped] ?? escaped;
          cursor += 2;
        } else {
          value += next;
          cursor += 1;
        }
      }
      push('string', value, start, cursor);
      continue;
    }
    // Template literals may contain `${require('...')}` expressions, but
    // those are runtime-evaluated and are deliberately outside this static
    // dependency graph. Skip the complete literal as one token.
    if (byte === '`') {
      const start = cursor;
      cursor += 1;
      while (cursor < source.length) {
        if (source[cursor] === '\\') {
          cursor += 2;
          continue;
        }
        const closed = source[cursor] === '`';
        lineBreakBefore ||= source[cursor] === '\n' || source[cursor] === '\r';
        cursor += 1;
        if (closed) break;
      }
      push('template', '', start, cursor);
      continue;
    }
    if (isJsIdentifierStart(byte)) {
      const start = cursor;
      cursor += 1;
      while (cursor < source.length && isJsIdentifierPart(source[cursor])) cursor += 1;
      push('identifier', source.slice(start, cursor), start, cursor);
      continue;
    }
    const start = cursor;
    cursor += 1;
    push('punctuation', byte, start, cursor);
  }
  return tokens;
}

/** Return deterministic static import/require specifiers from JS source. */
export function extractStaticModuleSpecifiers(source: string) {
  const tokens = scanModuleTokens(source);
  const specifiers = new Set<string>();
  const addFrom = (index: number) => {
    for (let cursor = index + 1; cursor < tokens.length; cursor += 1) {
      const token = tokens[cursor];
      if (token.value === ';') break;
      if (token.kind === 'identifier' && token.value === 'from' && tokens[cursor + 1]?.kind === 'string') {
        specifiers.add(tokens[cursor + 1].value);
        return;
      }
    }
  };
  for (let index = 0; index < tokens.length; index += 1) {
    const token = tokens[index];
    if (token.kind !== 'identifier') continue;
    const next = tokens[index + 1];
    if (token.value === 'require' && next?.value === '(' && tokens[index + 2]?.kind === 'string' && tokens[index + 3]?.value === ')') {
      specifiers.add(tokens[index + 2].value);
    } else if (token.value === 'import') {
      if (next?.kind === 'string') specifiers.add(next.value);
      else if (next?.value !== '(' && next?.value !== '.') addFrom(index);
    } else if (token.value === 'export') {
      addFrom(index);
    }
  }
  return [...specifiers].sort(compareUtf8);
}

function moduleCandidates(base: string) {
  const normalized = normalizeRelative(base);
  const extension = path.posix.extname(normalized).toLowerCase();
  if (!extension) {
    return [
      normalized,
      ...MODULE_SOURCE_EXTENSIONS.map((suffix) => `${normalized}${suffix}`),
      ...MODULE_SOURCE_EXTENSIONS.map((suffix) => `${normalized}/index${suffix}`),
    ];
  }
  // `import './helper.js'` is the TypeScript convention for `helper.ts`.
  const twin = typescriptTwin(normalized, extension);
  return twin ? [normalized, twin] : [normalized];
}

/** Resolve a static specifier against files emitted into the package root. */
export function resolveModuleDependency(fromFile: string, specifier: string, files: Iterable<string>) {
  const fileSet = files instanceof Set ? files : new Set(files);
  const candidates: string[] = [];
  const pushCandidates = (base: string) => {
    try {
      candidates.push(...moduleCandidates(base));
    } catch {
      // Invalid/escaping paths are reported by the caller as undeclared.
    }
  };
  if (specifier.startsWith('.')) {
    pushCandidates(path.posix.join(path.posix.dirname(fromFile), specifier));
  } else if (specifier.startsWith('/')) {
    pushCandidates(specifier.slice(1));
  } else {
    // Built output may preserve npm dependencies under one of these roots.
    // Exact paths are checked first so a package can intentionally emit a
    // top-level module without requiring a node_modules directory.
    pushCandidates(specifier);
    pushCandidates(path.posix.join('miniprogram_npm', specifier));
    pushCandidates(path.posix.join('node_modules', specifier));
  }
  return candidates.find((candidate) => fileSet.has(candidate)) ?? null;
}

const WXS_RESERVED_NAMES = new Set([
  'break', 'case', 'catch', 'class', 'const', 'continue', 'debugger', 'default',
  'delete', 'do', 'else', 'enum', 'export', 'extends', 'false', 'finally', 'for',
  'function', 'if', 'implements', 'import', 'in', 'instanceof', 'interface', 'let',
  'new', 'null', 'package', 'private', 'protected', 'public', 'return', 'static',
  'super', 'switch', 'this', 'throw', 'true', 'try', 'typeof', 'var', 'void',
  'while', 'with', 'yield', 'await',
]);

function validWxsModuleName(value: unknown): value is string {
  return typeof value === 'string' && /^[A-Za-z_$][A-Za-z0-9_$]*$/.test(value)
    && !WXS_RESERVED_NAMES.has(value);
}

function validWxsSourcePath(value: string, suffix = '.wxs') {
  return value.endsWith(suffix) && !/[\\#?:\x00-\x1f\x7f-\x9f]/.test(value)
    && !value.startsWith('/') && value.split('/').every(part => part && part !== '.' && part !== '..');
}

function resolveWxsSource(fromFile: string, request: unknown, files: Set<string>, isRequire = false) {
  if (typeof request !== 'string' || !request.endsWith('.wxs')
    || /[\\#?:\x00-\x1f\x7f-\x9f]/.test(request)
    || (isRequire && ((!request.startsWith('./') && !request.startsWith('../'))
      || request.split('/').some(part => !part)))) return null;
  const resolved = request.startsWith('/')
    ? path.posix.normalize(request.slice(1))
    : path.posix.join(path.posix.dirname(fromFile), request);
  return validWxsSourcePath(resolved) && files.has(resolved) ? resolved : null;
}

/** Parse every lexical require reference without executing or rewriting WXS. */
function wxsDependencies(source: string, owner: string, files: Set<string>, diagnostics: Diagnostic[]) {
  const graph = extractWxsDependencySpecifiers(source);
  for (const issue of graph.diagnostics) {
    diagnostics.push(diagnostic('error', issue.code, issue.message, owner, issue.location));
  }
  const dependencies = new Set<string>();
  for (const specifier of graph.specifiers) {
    const resolved = resolveWxsSource(owner, specifier, files, true);
    if (!resolved) {
      diagnostics.push(diagnostic('error', 'ERR_INVALID_WXS_DEPENDENCY', `WXS require target must be a declared package-relative .wxs file: ${specifier}`, owner, { specifier }));
      continue;
    }
    dependencies.add(`wxs:${resolved}`);
  }
  return [...dependencies].sort(compareUtf8);
}

function collectWxsBindings(ast: WxmlDocument, owner: string, files: Set<string>, viewScripts: ViewScript[], blobs: Map<string, Buffer>, diagnostics: Diagnostic[]) {
  const bindings = new Map<string, string>();
  const visit = (nodes: WxmlNode[]) => {
    for (const node of nodes) {
      if (node.kind !== 'element') continue;
      if (node.tag !== 'wxs') { visit(node.children); continue; }
      const alias = node.attrs.module;
      if (!validWxsModuleName(alias) || bindings.has(alias)) {
        diagnostics.push(diagnostic('error', 'ERR_INVALID_MANIFEST', `Invalid or duplicate WXS module alias: ${String(alias)}`, owner));
        continue;
      }
      if (!validWxsSourcePath(owner, '.wxml')) {
        diagnostics.push(diagnostic('error', 'ERR_INVALID_MANIFEST', 'WXS declarations require a canonical WXML source path', owner));
        continue;
      }
      if (node.children.some(child => child.kind !== 'text')) {
        diagnostics.push(diagnostic('error', 'ERR_INVALID_MANIFEST', 'Inline WXS source must be raw text', owner));
        continue;
      }
      const source = node.children.map(child => child.kind === 'text' ? child.value : '').join('');
      if (Object.hasOwn(node.attrs, 'src')) {
        const resolved = resolveWxsSource(owner, node.attrs.src, files);
        if (!resolved || source.trim()) {
          diagnostics.push(diagnostic('error', 'ERR_INVALID_MANIFEST', `Invalid WXS source or mixed inline/external declaration: ${node.attrs.src}`, owner));
          continue;
        }
        bindings.set(alias, `wxs:${resolved}`);
      } else {
        const bytes = Buffer.from(source, 'utf8');
        const hash = sha256(bytes);
        blobs.set(hash, bytes);
        const id = `wxs:${owner}#${alias}`;
        viewScripts.push({ id, sha256: hash, dependencies: wxsDependencies(source, owner, files, diagnostics) });
        bindings.set(alias, id);
      }
    }
  };
  visit(ast.nodes);
  return Object.fromEntries([...bindings].sort(([left], [right]) => compareUtf8(left, right)));
}

function wxmlBindingsWithoutWxs(ast: WxmlDocument) {
  const bindings = new Set<string>();
  const visit = (nodes: WxmlNode[]) => {
    for (const node of nodes) {
      if (node.kind === 'element' && node.tag === 'wxs') continue;
      for (const binding of node.bindings ?? []) bindings.add(binding);
      if (node.kind === 'element') visit(node.children);
    }
  };
  visit(ast.nodes);
  return [...bindings].sort(compareUtf8);
}

function mimeType(file: string) {
  const ext = path.posix.extname(file).toLowerCase();
  return MIME_TYPES[ext] ?? 'application/octet-stream';
}

function diagnostic(severity: Diagnostic['severity'], code: string, message: string, file?: string, details?: unknown): Diagnostic {
  return { severity, code, message, ...(file ? { path: file } : {}), ...(details ? { details } : {}) };
}

async function walk(root: string, current = ''): Promise<string[]> {
  const absolute = path.join(root, current);
  const entries = await fs.readdir(absolute, { withFileTypes: true });
  const result = [];
  for (const entry of entries.sort((a, b) => compareUtf8(a.name, b.name))) {
    // Managed build and release state can contain complete prior app trees.
    // Only scan a generated payload when the caller selects it as the root.
    if (entry.name === '.weapp-container' ||
      entry.name === '.git' || entry.name === 'blobs' || entry.name === 'manifest.json' ||
      entry.name === 'capability-matrix.json' || entry.name === 'diagnostics.json') continue;
    const relative = normalizeRelative(path.posix.join(current.replaceAll('\\', '/'), entry.name));
    if (entry.isDirectory()) result.push(...await walk(root, relative));
    else if (entry.isFile()) result.push(relative);
  }
  return result.sort(compareUtf8);
}

function isClientExcludedGamePath(file: string, gameMode: boolean) {
  return gameMode && (file === 'cloudfunctions' || file.startsWith('cloudfunctions/'));
}

async function readJson(file: string, relative: string, diagnostics: Diagnostic[]): Promise<{ value: JsonObject | null; source: string }> {
  try {
    const source = await fs.readFile(file, 'utf8');
    // JSON.parse does not accept a UTF-8 BOM, while DevTools accepts one.
    return { value: JSON.parse(source.replace(/^\uFEFF/, '')), source };
  } catch (caught) { const error = errorInfo(caught);
    diagnostics.push(diagnostic('error', 'ERR_INVALID_MANIFEST', `Invalid JSON: ${error.message}`, relative));
    return { value: null, source: '' };
  }
}

function validateAppJson(appJson: JsonObject | null, diagnostics: Diagnostic[]) {
  if (!appJson || typeof appJson !== 'object' || Array.isArray(appJson)) {
    diagnostics.push(diagnostic('error', 'ERR_INVALID_MANIFEST', 'app.json must contain a JSON object', 'app.json'));
    return { pages: [], subpackages: [] };
  }
  const pages = Array.isArray(appJson.pages) ? appJson.pages : [];
  if (!Array.isArray(appJson.pages)) {
    diagnostics.push(diagnostic('warning', 'APP_PAGES_MISSING', 'app.json.pages is missing; no top-level routes were emitted', 'app.json'));
  }
  const validPages = pages.filter((page, index) => {
    if (typeof page !== 'string' || !page || page.startsWith('/') || page.includes('..')) {
      diagnostics.push(diagnostic('error', 'ERR_INVALID_MANIFEST', `pages[${index}] must be a relative route string`, 'app.json'));
      return false;
    }
    return true;
  });
  const rawSubpackages = appJson.subpackages ?? appJson.subPackages ?? [];
  if (!Array.isArray(rawSubpackages)) {
    diagnostics.push(diagnostic('error', 'ERR_INVALID_MANIFEST', 'subpackages must be an array', 'app.json'));
  }
  const subpackages = Array.isArray(rawSubpackages) ? rawSubpackages.filter((subpackage, index) => {
    if (!subpackage || typeof subpackage !== 'object' || typeof subpackage.root !== 'string' || !Array.isArray(subpackage.pages)) {
      diagnostics.push(diagnostic('error', 'ERR_INVALID_MANIFEST', `subpackages[${index}] needs root and pages[]`, 'app.json'));
      return false;
    }
    return true;
  }) : [];
  return { pages: validPages, subpackages };
}

function tabPages(appJson: JsonObject | null) {
  const list = appJson?.tabBar?.list;
  if (!Array.isArray(list)) return new Set();
  return new Set(list.filter((entry) => entry && typeof entry.pagePath === 'string').map((entry) => entry.pagePath));
}

function createRoute(id: string, route: string, kind: string, inputRoot: string, files: Set<string>, _diagnostics: Diagnostic[], _configPrefix = '') {
  const entryModule = scriptEntry(route, files) ?? `${route}.js`;
  const configPath = `${route}.json`;
  const absoluteConfig = path.join(inputRoot, configPath);
  const result: Route = { id, path: route, kind, entryModule };
  return fs.stat(absoluteConfig).then((stat) => {
    if (stat.isFile()) result.config = configPath;
    return result;
  }).catch(() => result);
}

async function routeRecords(appJson: JsonObject | null, inputRoot: string, files: Set<string>, diagnostics: Diagnostic[]) {
  const { pages, subpackages } = validateAppJson(appJson, diagnostics);
  const tabs = tabPages(appJson);
  const routes: Route[] = [];
  const seen = new Set();
  const add = async (route: string, kind: string) => {
    const normalized = normalizeRelative(route);
    if (seen.has(normalized)) {
      diagnostics.push(diagnostic('warning', 'DUPLICATE_ROUTE', `Route emitted more than once: ${normalized}`, 'app.json'));
      return;
    }
    seen.add(normalized);
    const record = await createRoute(`route:${normalized}`, normalized, kind, inputRoot, files, diagnostics);
    routes.push(record);
    try {
      const entry = await fs.stat(path.join(inputRoot, record.entryModule));
      if (!entry.isFile()) throw new Error('not a file');
    } catch {
      diagnostics.push(diagnostic('warning', 'ROUTE_ENTRY_MISSING', `Route entry module is missing: ${record.entryModule}`, 'app.json'));
    }
  };
  for (const page of pages) await add(page, tabs.has(page) ? 'tab' : 'page');
  for (const subpackage of subpackages) {
    let root;
    try {
      root = normalizeRelative(subpackage.root);
    } catch {
      diagnostics.push(diagnostic('error', 'ERR_INVALID_MANIFEST', `Subpackage root must be a relative path: ${subpackage.root}`, 'app.json'));
      continue;
    }
    for (const page of subpackage.pages) {
      if (typeof page !== 'string' || !page || page.startsWith('/') || page.includes('..')) {
        diagnostics.push(diagnostic('error', 'ERR_INVALID_MANIFEST', `Subpackage page must be a relative route string: ${page}`, 'app.json'));
        continue;
      }
      await add(path.posix.join(root, page), 'subpage');
    }
  }
  return routes;
}

function pointer(hash: string) {
  return `sha256:${hash}`;
}

function componentTarget(owner: string, target: string) {
  if (typeof target !== 'string' || target.length === 0) return target;
  // Root-relative component paths are common in app.json; preserve plugin and
  // npm component specifiers because they are resolved by the runtime host.
  if (target.startsWith('plugin://') || target.startsWith('npm:')) return target;
  const relative = target.startsWith('/') ? target.slice(1) : path.posix.join(path.posix.dirname(owner), target);
  return normalizeRelative(relative);
}

import { parseWxml, viewExpressions } from "./parsers/wxml-parser.ts";
import { parseWxss } from "./parsers/wxss-parser.ts";
export { WXML_IR_VERSION, parseWxml } from "./parsers/wxml-parser.ts";
export { WXSS_IR_VERSION, parseWxss } from "./parsers/wxss-parser.ts";

function bindingsFor(source: string) {
  const ast = parseWxml(source);
  const bindings = new Set<string>();
  const visit = (node: WxmlNode) => {
    for (const binding of node.bindings ?? []) bindings.add(binding);
    for (const child of (node.kind === 'element' ? node.children : [])) visit(child);
  };
  ast.nodes.forEach(visit);
  return [...bindings].sort(compareUtf8);
}

/**
 * Read the static `options.multipleSlots` flag from a component registration.
 * Component options commonly live in the JavaScript `Component({ ... })`
 * module rather than in the adjacent JSON config.  Reuse the module lexer so
 * comments and quoted strings cannot accidentally advertise the capability.
 */
function extractStaticMultipleSlots(source: string) {
  const tokens = scanModuleTokens(source);
  for (let index = 0; index + 2 < tokens.length; index += 1) {
    if (tokens[index].kind !== 'identifier' || tokens[index].value !== 'multipleSlots') continue;
    if (tokens[index + 1].value !== ':' || tokens[index + 2].kind !== 'identifier') continue;
    if (tokens[index + 2].value === 'true') return true;
    if (tokens[index + 2].value === 'false') return false;
  }
  return undefined;
}

function classifyFiles(files: string[], gameMode = false) {
  const modules = [];
  const viewScripts: string[] = [];
  const templates = [];
  const styles = [];
  const assets = [];
  for (const file of files) {
    const ext = path.posix.extname(file).toLowerCase();
    if (ext === '.wxs') viewScripts.push(file);
    else if (isTypeScriptModule(file) || ['.js', '.mjs', '.cjs', '.json'].includes(ext)) modules.push(file);
    else if (ext === '.wxml') templates.push(file);
    else if ((ext === '.wxss' || ext === '.css') && !gameMode) styles.push(file);
    else assets.push(file);
  }
  return { modules, viewScripts, templates, styles, assets };
}

function applyCapabilities(overrides?: CapabilityOverrides, gameMode = false): Record<string, CapabilityStatus> {
  const values: Record<string, CapabilityStatus> = { ...(gameMode ? SHARED_CAPABILITIES : DEFAULT_CAPABILITIES) };
  if (gameMode) for (const name of GAME_CAPABILITIES) values[name] = 'partial';
  if (!overrides) return values;
  const records = overrides.capabilities && typeof overrides.capabilities === 'object' && !Array.isArray(overrides.capabilities)
    ? overrides.capabilities : overrides;
  for (const [name, value] of Object.entries(records)) {
    if (!/^(wx\.[A-Za-z0-9]+(?:\.[A-Za-z0-9]+)*|(?:Page|Component)\.[A-Za-z_$][A-Za-z0-9_$]*|object:[A-Za-z_$][A-Za-z0-9_$]*\.[A-Za-z_$][A-Za-z0-9_$]*|component:[A-Za-z_$][A-Za-z0-9_$]*(?:-[A-Za-z_$][A-Za-z0-9_$]*)*(?:\.[A-Za-z_$][A-Za-z0-9_$]*(?:-[A-Za-z_$][A-Za-z0-9_$]*)*)*|weappContainer\.[A-Za-z_$][A-Za-z0-9_$]*(?:\.[A-Za-z_$][A-Za-z0-9_$]*)*|[A-Za-z_$][A-Za-z0-9_$]*)$/.test(name)) {
      throw new Error(`Invalid capability name: ${name}`);
    }
    const status = typeof value === 'string' ? value : value?.status;
    if (!STATUS.has(status)) throw new Error(`Invalid capability status for ${name}: ${status}`);
    values[name] = status;
  }
  return values;
}

export function capabilityMatrix(capabilities?: CapabilityOverrides) {
  return matrixFor(applyCapabilities(capabilities));
}

function matrixFor(map: Record<string, CapabilityStatus>) {
  // Coverage overrides describe the evidence behind an aggregate `full`
  // status. If a caller explicitly lowers a capability, its host/engine
  // records must lower with it rather than retaining the default evidence.
  const coverageFor = (name: string) => map[name] === 'full' ? DEFAULT_COVERAGE_OVERRIDES[name] : undefined;
  return {
    schemaVersion: 1,
    protocolVersion: MANIFEST_PROTOCOL_VERSION,
    hosts: HOSTS,
    engines: ENGINES,
    capabilities: Object.fromEntries(Object.keys(map).sort(compareUtf8).map((name) => [name, {
      status: map[name],
      hosts: Object.fromEntries(HOSTS.map((host) => [
        host,
        // The manifest admits candidate operations, while this diagnostic
        // matrix describes default hosts without a presenter. Opt-in is an
        // actual consumer decision, never inferred from a platform name.
        PRESENTER_REQUIRED_CAPABILITIES.has(name)
          ? 'unsupported' : coverageFor(name)?.hosts?.[host] ?? map[name],
      ])),
      // The V8 adapter is an explicit host-supplied boundary until a pinned
      // provider is linked. Never advertise a manifest capability as V8-ready
      // merely because the portable API itself is available.
      engines: Object.fromEntries(ENGINES.map((engine) => [
        engine,
        coverageFor(name)?.engines?.[engine]
          ?? (engine === 'v8' ? 'unsupported' : map[name]),
      ])),
      ...(DEFAULT_PERMISSIONS[name] ? { permission: DEFAULT_PERMISSIONS[name] } : {}),
      minManifestVersion: 1,
      minProtocolVersion: MANIFEST_PROTOCOL_VERSION,
      conformance: [`capability/${name}`],
    }])),
  };
}

/**
 * Build an in-memory manifest and its content-addressed blobs. No files are
 * written by this function, making it suitable for tests and Rust FFI callers.
 */
export async function buildManifest(inputRoot: string, options: PackOptions = {}): Promise<BuildResult> {
  const root = path.resolve(inputRoot);
  const diagnostics: Diagnostic[] = [];
  const compilerCommit = options.compilerCommit ?? 'unknown';
  const platform = options.platform ?? 'weapp';
  let modernConfig;
  if (platform !== 'weapp') {
    diagnostics.push(diagnostic('error', 'ERR_UNSUPPORTED_PLATFORM', `Portable IR currently accepts only the weapp output platform, got ${platform}`));
  }
  let files;
  try {
    files = await walk(root);
  } catch (caught) { const error = errorInfo(caught);
    diagnostics.push(diagnostic('error', 'ERR_INPUT_NOT_FOUND', `Cannot scan input directory: ${error.message}`));
    return { manifest: null, blobs: new Map(), diagnostics };
  }
  const gameMode = options.mode === 'game' || (options.mode !== 'app' && files.includes('game.json') && !files.includes('app.json'));
  if (!gameMode) {
    try { modernConfig = await loadModernViewConfig(options); }
    catch (caught) { const error = errorInfo(caught); diagnostics.push(diagnostic('error', error.code ?? 'ERR_MODERN_VIEW_CONFIG', error.message, error.path, error.location)); }
  }
  const configName = gameMode ? 'game.json' : 'app.json';
  const fileSet = new Set(files);
  const entryStem = gameMode ? 'game' : 'app';
  const resolvedEntry = scriptEntry(entryStem, fileSet);
  const entryName = resolvedEntry ?? `${entryStem}.js`;
  const appJsonFile = path.join(root, configName);
  let appJson;
  let appJsonSource = '';
  try {
    const result = await readJson(appJsonFile, configName, diagnostics);
    appJson = result.value;
    appJsonSource = result.source;
  } catch (caught) { const error = errorInfo(caught);
    diagnostics.push(diagnostic('error', 'ERR_INVALID_MANIFEST', `Cannot read ${configName}: ${error.message}`, configName));
    appJson = null;
  }
  if (!files.includes(configName)) diagnostics.push(diagnostic('error', 'ERR_INVALID_MANIFEST', `微信产物缺少 ${configName}`, configName));
  if (gameMode && (!appJson || typeof appJson !== 'object' || Array.isArray(appJson))) {
    diagnostics.push(diagnostic('error', 'ERR_INVALID_MANIFEST', 'game.json 顶层必须是 JSON 对象', 'game.json'));
  }
  const routeList = gameMode ? [] : await routeRecords(appJson, root, fileSet, diagnostics);
  const forbiddenGameViewFiles = gameMode
    ? files.filter((file) => ['.wxml', '.wxss', '.wxs'].includes(path.posix.extname(file).toLowerCase()))
    : [];
  const clientFiles = gameMode
    ? files.filter((file) => !forbiddenGameViewFiles.includes(file) && !isClientExcludedGamePath(file, true))
    : files;
  const classified = classifyFiles(clientFiles, gameMode);
  if (forbiddenGameViewFiles.length) {
    diagnostics.push(diagnostic(
      'error',
      'ERR_GAME_VIEW_RESOURCES',
      '小游戏产物不能包含 WXML、WXSS 或 WXS 页面 View 资源',
      forbiddenGameViewFiles[0],
    ));
  }
  const blobs = new Map<string, Buffer>();
  const contentFor = async (file: string) => {
    const bytes = await fs.readFile(path.join(root, file));
    const hash = sha256(bytes);
    if (!blobs.has(hash)) blobs.set(hash, bytes);
    return { bytes, hash };
  };
  const irContentFor = (value: unknown) => {
    const bytes = Buffer.from(canonicalize(value), 'utf8');
    const hash = sha256(bytes);
    if (!blobs.has(hash)) blobs.set(hash, bytes);
    return { bytes, hash };
  };
  const modules = [];
  const executableSource = new Map<string, string>();
  for (const file of classified.modules) {
    let source;
    let hash;
    if (isTypeScriptModule(file)) {
      let original;
      try {
        original = new TextDecoder('utf-8', { fatal: true }).decode(await fs.readFile(path.join(root, file)));
        source = eraseTypeScriptModule(original, file);
      } catch (caught) { const error = errorInfo(caught);
        diagnostics.push(diagnostic('error', error.code ?? 'ERR_TYPESCRIPT_MODULE', `Cannot compile TypeScript module: ${error.message}`, file, error.loc));
        continue;
      }
      const erased = Buffer.from(source, 'utf8');
      hash = sha256(erased);
      if (!blobs.has(hash)) blobs.set(hash, erased);
    } else {
      const loaded = await contentFor(file);
      hash = loaded.hash;
      source = loaded.bytes.toString('utf8');
    }
    executableSource.set(file, source);
    let format;
    try {
      format = formatFor(file, source);
    } catch (caught) { const error = errorInfo(caught);
      diagnostics.push(diagnostic('error', 'ERR_INVALID_MANIFEST', `Cannot classify AppService module: ${error.message}`, file));
      continue;
    }
    const dependencies = [];
    if (format !== 'json') {
      for (const specifier of extractStaticModuleSpecifiers(source)) {
        const resolved = resolveModuleDependency(file, specifier, classified.modules);
        if (!resolved) {
          diagnostics.push(diagnostic(
            'error',
            'ERR_UNDECLARED_MODULE_DEPENDENCY',
            `Static dependency ${specifier} from ${file} is not declared in the package output`,
            file,
            { specifier },
          ));
          continue;
        }
        dependencies.push(`module:${resolved}`);
      }
    }
    modules.push({
      id: `module:${file}`,
      sha256: hash,
      format,
      scope: scopeFor(file, gameMode),
      ...(dependencies.length ? { dependencies: [...new Set(dependencies)].sort(compareUtf8) } : {}),
    });
  }
  const templates = [];
  const viewDocuments: ViewDocument[] = [];
  const viewScripts: ViewScript[] = [];
  const wxsFiles = new Set(classified.viewScripts);
  for (const file of classified.viewScripts) {
    if (!validWxsSourcePath(file)) {
      diagnostics.push(diagnostic('error', 'ERR_INVALID_MANIFEST', 'WXS source path must use a canonical package-relative .wxs extension', file));
      continue;
    }
    const { bytes, hash } = await contentFor(file);
    let source;
    try { source = new TextDecoder('utf-8', { fatal: true }).decode(bytes); }
    catch {
      diagnostics.push(diagnostic('error', 'ERR_INVALID_WXS_SOURCE', 'WXS source must be valid UTF-8', file));
      continue;
    }
    viewScripts.push({ id: `wxs:${file}`, sha256: hash, dependencies: wxsDependencies(source, file, wxsFiles, diagnostics) });
  }
  for (const file of classified.templates) {
    const bytes = await fs.readFile(path.join(root, file));
    try {
      const ast = parseWxml(new TextDecoder('utf-8', { fatal: true }).decode(bytes));
      const wxsModules = modernConfig?.documents.has(file) ? {}
        : collectWxsBindings(ast, file, wxsFiles, viewScripts, blobs, diagnostics);
      const { hash } = irContentFor(ast);
      templates.push({ id: `template:${file}`, wxmlAst: pointer(hash), bindings: Object.keys(wxsModules).length
        ? wxmlBindingsWithoutWxs(ast) : bindingsFor(bytes.toString('utf8')),
        ...(Object.keys(wxsModules).length ? { wxsModules } : {}),
      });
      viewDocuments.push({ documentId: file, wxmlAst: pointer(hash), ast, expressions: viewExpressions(ast) });
    } catch (caught) { const error = errorInfo(caught);
      diagnostics.push(diagnostic('error', 'ERR_INVALID_MANIFEST', `Invalid WXML: ${error.message}`, file));
    }
  }
  const executableFor = ({ code, helper }: { code: string; helper: string }) => {
    const bytes = Buffer.from(code, 'utf8');
    const executableSha256 = sha256(bytes);
    blobs.set(executableSha256, bytes);
    return { executableSha256, helper };
  };
  const compiledModules = [];
  const compiledDocuments = [];
  let modernView;
  try { modernView = await compileModernView(viewDocuments, modernConfig, blobs); }
  catch (caught) { const error = errorInfo(caught); diagnostics.push(diagnostic('error', error.code ?? 'ERR_MODERN_VIEW_DEPENDENCY', error.message, error.path, error.location)); }
  for (const module of viewScripts) {
    try {
      const source = blobs.get(module.sha256)!.toString('utf8');
      compiledModules.push({ id: module.id, sourceSha256: module.sha256, ...executableFor(compileWxsModule(source)) });
    } catch (caught) { const error = errorInfo(caught);
      diagnostics.push(diagnostic('error', error.code ?? 'ERR_UNSUPPORTED_WXS_SYNTAX', `Cannot compile WXS: ${error.message}`, module.id));
    }
  }
  for (const document of viewDocuments) {
    if (modernConfig?.documents.has(document.documentId)) continue;
    try {
      const expressions = viewExpressions(document.ast).map(({ source, shorthand }) => ({
        source, shorthand, ...executableFor(compileWxmlExpression(source, { shorthand })),
      }));
      compiledDocuments.push({ documentId: document.documentId, wxmlAst: document.wxmlAst, expressions });
    } catch (caught) { const error = errorInfo(caught);
      diagnostics.push(diagnostic('error', error.code ?? 'ERR_UNSUPPORTED_WXS_SYNTAX', `Cannot compile WXML expression: ${error.message}`, document.documentId));
    }
  }
  const viewCompilation = compiledModules.length || compiledDocuments.some(document => document.expressions.length)
    ? { compiler: WXS_COMPILER_NAME, version: WXS_COMPILER_VERSION, abi: WXS_HELPER_ABI_VERSION,
      modules: compiledModules.sort((a, b) => compareUtf8(a.id, b.id)),
      documents: compiledDocuments.sort((a, b) => compareUtf8(a.documentId, b.documentId)) } : undefined;
  const styles = [];
  for (const file of classified.styles) {
    const bytes = await fs.readFile(path.join(root, file));
    try {
      const ir = parseWxss(bytes.toString('utf8'));
      const { hash } = irContentFor(ir);
      styles.push({ id: `style:${file}`, wxssIr: pointer(hash), scope: scopeFor(file, gameMode) });
    } catch (caught) { const error = errorInfo(caught);
      diagnostics.push(diagnostic('error', 'ERR_INVALID_MANIFEST', `Invalid WXSS: ${error.message}`, file));
    }
  }
  const assets = [];
  for (const file of classified.assets) {
    const { bytes, hash } = await contentFor(file);
    assets.push({ path: file, sha256: hash, mime: mimeType(file), size: bytes.byteLength });
  }
  const components = [];
  const sourceConfigs = new Map<string, JsonObject>();
  // Preserve usingComponents declarations as an explicit relation table. The
  // original JSON remains a content-addressed module; this table is the
  // normalized index used by hosts to resolve component templates.
  const jsonFiles = [configName, ...classified.modules.filter((file) => file.endsWith('.json') && file !== configName)];
  for (const file of jsonFiles.sort(compareUtf8)) {
    let config;
    if (file === configName) config = appJson;
    else {
      const result = await readJson(path.join(root, file), file, diagnostics);
      config = result.value;
    }
    if (!config || typeof config !== 'object' || Array.isArray(config)) continue;
    sourceConfigs.set(file, config);
    const hasUsingComponents = config.usingComponents
      && typeof config.usingComponents === 'object'
      && !Array.isArray(config.usingComponents);
    let multipleSlots = config.options?.multipleSlots ?? config.multipleSlots;
    if (typeof multipleSlots !== 'boolean' && file.endsWith('.json')) {
      const script = scriptEntry(file.slice(0, -'.json'.length), fileSet);
      const source = script ? executableSource.get(script) : undefined;
      if (source) multipleSlots = extractStaticMultipleSlots(source);
    }
    if (!hasUsingComponents && typeof multipleSlots !== 'boolean') continue;
    const entries = Object.entries(hasUsingComponents ? config.usingComponents : {})
      .filter(([name, target]) => typeof name === 'string' && name.length > 0 && typeof target === 'string')
      .sort(([left], [right]) => compareUtf8(left, right));
    const resolvedEntries = entries.map(([name, target]) => {
      try {
        return [name, componentTarget(file, target as string)];
      } catch {
        diagnostics.push(diagnostic('error', 'ERR_INVALID_MANIFEST', `Component path escapes package root: ${target}`, file));
        return [name, target];
      }
    });
    components.push({
      id: `components:${file}`,
      owner: file,
      usingComponents: Object.fromEntries(resolvedEntries),
      ...(typeof multipleSlots === 'boolean' ? { multipleSlots } : {}),
    });
  }
  let capabilities;
  try {
    capabilities = applyCapabilities(options.capabilities, gameMode);
  } catch (caught) { const error = errorInfo(caught);
    diagnostics.push(diagnostic('error', 'ERR_INVALID_CAPABILITY', error.message));
    return { manifest: null, blobs, diagnostics, appJsonSource };
  }
  let rendering;
  try { rendering = gameMode ? undefined : buildRendererProfiles(routeList, appJson, sourceConfigs, modernConfig); }
  catch (caught) { const error = errorInfo(caught); diagnostics.push(diagnostic('error', error.code ?? 'ERR_RENDERER_CONFIG', error.message, error.path)); }
  const manifest = {
    schemaVersion: gameMode ? GAME_MANIFEST_SCHEMA_VERSION : rendering ? RENDERING_MANIFEST_SCHEMA_VERSION : modernView ? 2 : MANIFEST_SCHEMA_VERSION,
    protocolVersion: MANIFEST_PROTOCOL_VERSION,
    compiler: { name: 'weapp-vite', commit: compilerCommit, platform },
    app: { appJson: configName, entryModule: entryName },
    routes: routeList,
    modules: modules.sort((a, b) => compareUtf8(a.id, b.id)),
    ...(viewScripts.length ? { viewScripts: viewScripts.sort((a, b) => compareUtf8(a.id, b.id)) } : {}),
    ...(viewCompilation ? { viewCompilation } : {}),
    ...(modernView ? { modernView } : {}),
    ...(rendering ? { rendering } : {}),
    templates: templates.sort((a, b) => compareUtf8(a.id, b.id)),
    styles: styles.sort((a, b) => compareUtf8(a.id, b.id)),
    components: components.sort((a, b) => compareUtf8(a.id, b.id)),
    assets: assets.sort((a, b) => compareUtf8(a.path, b.path)),
    capabilities: Object.fromEntries(Object.keys(capabilities).sort(compareUtf8).map((name) => [name, capabilities[name]])),
    integrity: { algorithm: 'sha256', root: '' },
  };
  if (!resolvedEntry) diagnostics.push(diagnostic(gameMode ? 'error' : 'warning', gameMode ? 'GAME_ENTRY_MISSING' : 'APP_ENTRY_MISSING', `微信产物缺少 ${entryName}; manifest reserves it as the entry module`, entryName));
  const rootInput = { ...manifest, integrity: { algorithm: 'sha256', root: '' } };
  manifest.integrity.root = sha256(Buffer.from(canonicalize(rootInput), 'utf8'));
  return { manifest, blobs, diagnostics, appJsonSource,
    ...(modernConfig ? { watchDependencies: [...modernConfig.watchDependencies.entries()]
      .sort(([a], [b]) => compareUtf8(a, b)).map(([file, hash]) => ({ path: file, sha256: hash })) } : {}),
  };
}

export async function writePack(result: BuildResult, outputRoot: string, _options: PackOptions = {}) {
  const output = path.resolve(outputRoot);
  const errors = result.diagnostics.filter((entry) => entry.severity === 'error');
  if (!result.manifest || errors.length > 0) {
    const error = errorInfo(new Error(`Cannot write an invalid manifest (${errors.length} error${errors.length === 1 ? '' : 's'})`));
    error.code = 'ERR_INVALID_MANIFEST';
    error.diagnostics = result.diagnostics;
    throw error;
  }
  await fs.mkdir(path.join(output, 'blobs', 'sha256'), { recursive: true });
  // A pack directory is owned by this command. Remove only old digest-named
  // blobs so a second pack cannot leave unreachable bytes behind while any
  // user-created files beside the output remain untouched.
  const blobRoot = path.join(output, 'blobs', 'sha256');
  const expectedBlobs = new Set(result.blobs.keys());
  const existingBlobs = await fs.readdir(blobRoot, { withFileTypes: true });
  await Promise.all(existingBlobs
    .filter((entry) => entry.isFile() && /^[a-f0-9]{64}$/.test(entry.name) && !expectedBlobs.has(entry.name))
    .map((entry) => fs.unlink(path.join(blobRoot, entry.name))));
  const writes = [];
  for (const [hash, bytes] of [...result.blobs.entries()].sort(([a], [b]) => compareUtf8(a, b))) {
    const target = path.join(output, 'blobs', 'sha256', hash);
    writes.push(fs.writeFile(target, bytes));
  }
  writes.push(fs.writeFile(path.join(output, 'manifest.json'), `${canonicalize(result.manifest)}\n`, 'utf8'));
  const matrix = matrixFor(applyCapabilities(result.manifest.capabilities, result.manifest.schemaVersion === GAME_MANIFEST_SCHEMA_VERSION));
  writes.push(fs.writeFile(path.join(output, 'capability-matrix.json'), `${canonicalize(matrix)}\n`, 'utf8'));
  const report = { schemaVersion: 1, diagnostics: result.diagnostics };
  writes.push(fs.writeFile(path.join(output, 'diagnostics.json'), `${canonicalize(report)}\n`, 'utf8'));
  await Promise.all(writes);
  return { output, manifestPath: path.join(output, 'manifest.json'), blobCount: result.blobs.size };
}

export async function packContainer(inputRoot: string, outputRoot: string, options: PackOptions = {}) {
  const result = await buildManifest(inputRoot, options);
  const written = await writePack(result, outputRoot, options);
  return { ...result, ...written };
}

