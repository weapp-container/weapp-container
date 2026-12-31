import type { CapabilityStatus } from './types.ts';

export const GAME_CAPABILITIES = Object.freeze([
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
  'wx.onDeviceMotionChange', 'wx.offDeviceMotionChange',
  'wx.onAccelerometerChange', 'wx.offAccelerometerChange',
  'wx.onKeyboardHeightChange', 'wx.offKeyboardHeightChange',
  'wx.onKeyDown', 'wx.offKeyDown',
  'wx.onKeyUp', 'wx.offKeyUp',
  'requestAnimationFrame', 'cancelAnimationFrame',
]);

export const PRESENTER_REQUIRED_CAPABILITIES = new Set([
  'wx.setTabBarBadge', 'wx.removeTabBarBadge', 'wx.showTabBarRedDot',
  'wx.hideTabBarRedDot', 'wx.setTabBarStyle',
  'wx.showTabBar', 'wx.hideTabBar', 'wx.setTabBarItem',
  'wx.showNavigationBarLoading', 'wx.hideNavigationBarLoading',
  'wx.startPullDownRefresh', 'wx.stopPullDownRefresh',
  'wx.setBackgroundColor', 'wx.setBackgroundTextStyle',
]);

/**
 * Core API inventory. The manifest stores the compact status map while this
 * richer matrix is emitted as a separately versioned file for tooling and
 * wx.canIUse. Values are intentionally conservative until a host conformance
 * test promotes an API from partial to full.
 */
export const SHARED_CAPABILITIES: Readonly<Record<string, CapabilityStatus>> = Object.freeze({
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
  'wx.onMemoryWarning': 'partial',
  'wx.offMemoryWarning': 'partial',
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
  'wx.batchGetStorage': 'partial', 'wx.batchGetStorageSync': 'partial',
  'wx.offNetworkStatusChange': 'partial',
  'wx.onSocketOpen': 'partial', 'wx.onSocketClose': 'partial',
  'wx.onSocketMessage': 'partial', 'wx.onSocketError': 'partial',
  'wx.sendSocketMessage': 'partial', 'wx.closeSocket': 'partial',
  'wx.showTabBar': 'partial', 'wx.hideTabBar': 'partial', 'wx.setTabBarItem': 'partial',
  'wx.showNavigationBarLoading': 'partial', 'wx.hideNavigationBarLoading': 'partial',
  'wx.startPullDownRefresh': 'partial', 'wx.stopPullDownRefresh': 'partial',
  'wx.setBackgroundColor': 'partial', 'wx.setBackgroundTextStyle': 'partial',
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
