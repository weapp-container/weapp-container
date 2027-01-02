// Eta supplies a ready, authenticated simulator URL. NSH continues to own
// the window, WebView, navigation delegates, keyboard and pointer routing.
#import "metal_overlay.h"
#import "metal_transport.h"
#import <QuartzCore/CALayer.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static void WCTrace(const char *event) {
    const char *enabled = getenv("WEAPP_CONTAINER_WEBGL_TRACE");
    if (enabled && !strcmp(enabled, "1")) fprintf(stderr, "eta-metal: %s\n", event);
}

static NSURL *WCPlayerURL(const char *address) {
    NSString *text = address ? [NSString stringWithUTF8String:address] : nil;
    NSURL *url = text.length ? [NSURL URLWithString:text] : nil;
    NSInteger port = url.port.integerValue;
    if (port < 1 || port > 65535) return nil;
    NSString *root = [NSString stringWithFormat:@"http://127.0.0.1:%ld/", (long)port];
    return [text isEqualToString:root] ? url : nil;
}

// NSH puts testID on its node, not on the hosted WKWebView. Its body can
// introduce an extra container, so don't assume a fixed number of parents.
static NSView *WCPlayerAncestor(WKWebView *web) {
    for (NSView *view = web.superview; view; view = view.superview) {
        if ([view.accessibilityIdentifier isEqualToString:@"weapp-player"]) return view;
    }
    return nil;
}

static BOOL WCVisible(WKWebView *web) {
    NSWindow *window = web.window;
    if (!window.visible || !(window.occlusionState & NSWindowOcclusionStateVisible) ||
        web.isHiddenOrHasHiddenAncestor || NSIsEmptyRect(web.visibleRect)) return NO;
    // NSH applies visibility and opacity directly to ancestor layers.
    for (CALayer *layer = web.layer; layer; layer = layer.superlayer) {
        if (layer.hidden || layer.opacity <= 0) return NO;
    }
    return YES;
}

static void WCFindPlayers(NSView *view, NSURL *url, NSMutableArray<WKWebView *> *matches) {
    if ([view isKindOfClass:WKWebView.class]) {
        WKWebView *web = (WKWebView *)view;
        if ([web.URL isEqual:url] && WCPlayerAncestor(web)) [matches addObject:web];
        return; // Never inspect WebKit's internal view hierarchy.
    }
    for (NSView *child in view.subviews) WCFindPlayers(child, url, matches);
}

static WKWebView *WCFindPlayer(NSURL *url) {
    NSMutableArray<WKWebView *> *matches = [NSMutableArray array];
    for (NSWindow *window in NSApp.windows) WCFindPlayers(window.contentView, url, matches);
    if (matches.count == 1) return matches.firstObject;
    // During a transition an old and a new player may briefly coexist.
    // Never guess between two possible owners.
    WKWebView *visible = nil;
    for (WKWebView *web in matches) {
        if (!WCVisible(web)) continue;
        if (visible) return nil;
        visible = web;
    }
    return visible;
}

@class WCEtaPlayer;
@interface WCEtaMetalHost : NSObject
@property(nonatomic, strong) WCMetalServer *server;
@property(nonatomic, strong) NSString *script;
@property(nonatomic, strong) NSMutableDictionary<NSURL *, WCEtaPlayer *> *players;
- (void)bind:(NSURL *)url;
- (void)close;
@end

// Only the main queue touches these registries. A controller retains its
// handler, so neither the view nor the controller may be held by the player.
static NSMutableDictionary<NSString *, WCEtaMetalHost *> *WCHosts;
static NSMapTable<WKUserContentController *, WCEtaPlayer *> *WCHandlers;
static char WCNavigationContext;

@interface WCEtaPlayer : WCMetalOverlay <WKScriptMessageHandler>
@property(nonatomic, weak) WCEtaMetalHost *host;
@property(nonatomic, weak) WKWebView *web;
@property(nonatomic, weak) WKUserContentController *controller;
@property(nonatomic, weak) NSView *ancestor;
@property(nonatomic, strong) NSURL *url;
- (void)attach:(WKWebView *)web url:(NSURL *)url host:(WCEtaMetalHost *)host;
- (BOOL)ownsView;
- (void)detach;
- (void)updateVisibility;
- (void)hideSlot:(uint32_t)slot;
@end

@implementation WCEtaPlayer {
    BOOL _active;
    BOOL _retiring;
    uint32_t _placements;
    BOOL _reportedMetal;
    BOOL _enabledFrameNotifications;
}

- (BOOL)ownsView {
    WKWebView *web = _web;
    NSView *ancestor = _ancestor;
    return !_retiring && ancestor && web.window && self.superview == web &&
           [web.URL isEqual:_url] && [web isDescendantOf:ancestor] &&
           [ancestor.accessibilityIdentifier isEqualToString:@"weapp-player"];
}

// Evaluate only in this exact player document, even if a navigation commits
// between enqueue and execution. WCPlayerURL admits only a decimal port.
- (void)evaluate:(NSString *)source {
    WKWebView *web = _web;
    if (![web.URL isEqual:_url]) return;
    NSString *script = [NSString stringWithFormat:@"if (location.href === '%@') {\n%@\n}",
                        _url.absoluteString, source];
    [web evaluateJavaScript:script completionHandler:^(__unused id value, NSError *error) {
        if (error) WCTrace("player script evaluation failed");
    }];
}

- (void)report {
    BOOL presented = self.hasPresentedLayer;
    if (_reportedMetal == presented) return;
    _reportedMetal = presented;
    if (presented) WCTrace("presented IOSurface drawable");
    [self evaluate:presented ? @"reportNativeMetal(true)" : @"reportNativeMetal(false)"];
}

- (void)hideSlot:(uint32_t)slot {
    [self hide:slot];
    [self report];
}

- (void)clearGeometry {
    _placements = 0;
    [self hideAll];
    [self report];
    // Advance the transport generation before any subsequent bind, even if
    // a new document happens to produce byte-for-byte identical geometry.
    NSData *empty = [@"{\"key\":null,\"items\":[]}" dataUsingEncoding:NSUTF8StringEncoding];
    [_host.server sendGeometry:empty forURL:_url resetBinding:YES];
}

- (void)suspend {
    if (!_active) return;
    _active = NO;
    [self clearGeometry];
    [self evaluate:@"globalThis.__weappMetalDetach?.()"];
}

// A native layout transaction or KVO callback can still be walking the
// hierarchy. Revoke immediately but remove the subview after it unwinds.
- (void)retire {
    if (_retiring) return;
    _retiring = YES;
    [self suspend];
    dispatch_async(dispatch_get_main_queue(), ^{ [self detach]; });
}

- (void)updateVisibility {
    if (![self ownsView]) {
        [self retire];
    } else if (!WCVisible(_web)) {
        [self suspend];
    } else if (!_active) {
        _active = YES;
        [self evaluate:_host.script];
    }
}

- (void)windowUpdated:(NSNotification *)notification {
    // A bound player can be mounted before its first visible layout, or be
    // hidden by an NSH layer without an AppKit viewDidUnhide event.
    if (!_active || _reportedMetal) [self updateVisibility];
}

- (void)occlusionChanged:(NSNotification *)notification { [self updateVisibility]; }
- (void)windowClosing:(NSNotification *)notification { [self retire]; }

- (void)viewWillMoveToWindow:(NSWindow *)window {
    if (self.window && self.window != window) [self retire];
    [super viewWillMoveToWindow:window];
}

- (void)viewDidHide {
    [super viewDidHide];
    [self suspend];
}

- (void)viewDidUnhide {
    [super viewDidUnhide];
    if (_host) [self updateVisibility];
}

- (void)webResized:(NSNotification *)notification {
    self.frame = _web.bounds;
    [self updateVisibility];
}

- (void)observeValueForKeyPath:(NSString *)keyPath ofObject:(id)object
                       change:(NSDictionary *)change context:(void *)context {
    if (context != &WCNavigationContext) {
        [super observeValueForKeyPath:keyPath ofObject:object change:change context:context];
        return;
    }
    // A reload can replace a document without changing its URL. The next
    // authenticated ready message will bind that document afresh.
    if (_web.loading || ![_web.URL isEqual:_url]) [self retire];
}

- (void)attach:(WKWebView *)web url:(NSURL *)url host:(WCEtaMetalHost *)host {
    _url = url;
    _web = web;
    _ancestor = WCPlayerAncestor(web);
    _controller = web.configuration.userContentController;
    _host = host;
    host.players[url] = self;
    [WCHandlers setObject:self forKey:_controller];
    [_controller addScriptMessageHandler:self name:WCMessageName];
    // Staying inside the WKWebView inherits NSH's transforms, clips, and
    // lifetime, including removal animations. Do not touch WebKit layers.
    self.autoresizingMask = NSViewWidthSizable | NSViewHeightSizable;
    [web addSubview:self positioned:NSWindowAbove relativeTo:nil];
    [web addObserver:self forKeyPath:@"URL" options:0 context:&WCNavigationContext];
    [web addObserver:self forKeyPath:@"loading" options:0 context:&WCNavigationContext];
    _enabledFrameNotifications = !web.postsFrameChangedNotifications;
    if (_enabledFrameNotifications) web.postsFrameChangedNotifications = YES;
    NSNotificationCenter *center = NSNotificationCenter.defaultCenter;
    [center addObserver:self selector:@selector(webResized:) name:NSViewFrameDidChangeNotification object:web];
    [center addObserver:self selector:@selector(windowUpdated:) name:NSWindowDidUpdateNotification object:web.window];
    [center addObserver:self selector:@selector(occlusionChanged:) name:NSWindowDidChangeOcclusionStateNotification object:web.window];
    [center addObserver:self selector:@selector(windowClosing:) name:NSWindowWillCloseNotification object:web.window];
    WCTrace("bound NSH player");
    [self updateVisibility];
}

- (void)detach {
    WCEtaMetalHost *host = _host;
    if (!host) return;
    _retiring = YES;
    [self suspend];
    _host = nil;
    [host.players removeObjectForKey:_url];
    WKWebView *web = _web;
    NSNotificationCenter *center = NSNotificationCenter.defaultCenter;
    [center removeObserver:self name:NSViewFrameDidChangeNotification object:web];
    [center removeObserver:self name:NSWindowDidUpdateNotification object:nil];
    [center removeObserver:self name:NSWindowDidChangeOcclusionStateNotification object:nil];
    [center removeObserver:self name:NSWindowWillCloseNotification object:nil];
    [web removeObserver:self forKeyPath:@"URL" context:&WCNavigationContext];
    [web removeObserver:self forKeyPath:@"loading" context:&WCNavigationContext];
    if (_enabledFrameNotifications) web.postsFrameChangedNotifications = NO;
    WKUserContentController *controller = _controller;
    if (controller) {
        [controller removeScriptMessageHandlerForName:WCMessageName];
        [WCHandlers removeObjectForKey:controller];
    }
    [self removeFromSuperview];
    WCTrace("detached NSH player");
}

- (void)userContentController:(WKUserContentController *)controller
      didReceiveScriptMessage:(WKScriptMessage *)message {
    if (!_active || controller != _controller || !WCIsGeometryMessage(message, _web, _url)) return;
    [self updateVisibility];
    if (!_active) return;
    NSData *json = WCGeometryPayload(message.body, NO);
    id data = json ? [NSJSONSerialization JSONObjectWithData:json options:0 error:nil] : nil;
    id items = [data isKindOfClass:NSDictionary.class] ? data[@"items"] : nil;
    if (![items isKindOfClass:NSArray.class] || [items count] > WCSlotCount) {
        WCTrace("rejected invalid geometry");
        [self clearGeometry];
        return;
    }
    BOOL sent = [_host.server sendGeometry:json forURL:_url resetBinding:NO];
    if (!sent) WCTrace("geometry delivery failed");
    _placements = sent ? (uint32_t)[items count] : 0;
    for (uint32_t slot = _placements; slot < WCSlotCount; ++slot) [self hide:slot];
    [self report];
}

- (BOOL)present:(id<MTLTexture>)texture slot:(uint32_t)slot premultiplied:(BOOL)premultiplied
          frame:(CGRect)frame clip:(CGRect)clip radius:(CGFloat)radius
         covers:(const WCCover *)covers count:(uint32_t)count {
    if (!_active || slot >= _placements) return NO;
    [self updateVisibility];
    if (!_active) return NO;
    BOOL success = [super present:texture slot:slot premultiplied:premultiplied frame:frame clip:clip
                           radius:radius covers:covers count:count];
    if (!success && texture) {
        [self hide:slot];
        WCTrace("drawable presentation failed");
    }
    [self report];
    return success;
}
@end

@implementation WCEtaMetalHost
- (instancetype)initWithServer:(WCMetalServer *)server script:(NSString *)script {
    self = [super init];
    if (!self) return nil;
    _server = server;
    _script = script;
    _players = [NSMutableDictionary dictionary];
    __weak WCEtaMetalHost *owner = self;
    server.present = ^BOOL(NSURL *url, uint32_t slot, id<MTLTexture> texture, BOOL premultiplied,
                           CGRect frame, CGRect clip, CGFloat radius, const WCCover *covers, uint32_t count) {
        return [owner.players[url] present:texture slot:slot premultiplied:premultiplied
                                    frame:frame clip:clip radius:radius covers:covers count:count];
    };
    server.hide = ^(NSURL *url, uint32_t slot) { [owner.players[url] hideSlot:slot]; };
    return self;
}

- (void)bind:(NSURL *)url {
    WKWebView *web = WCFindPlayer(url);
    WCEtaPlayer *old = _players[url];
    if (old.web == web && [old ownsView]) {
        [old updateVisibility];
        return;
    }
    [old detach];
    if (!web) {
        WCTrace("no unique matching NSH player");
        return;
    }
    WCEtaPlayer *other = [WCHandlers objectForKey:web.configuration.userContentController];
    if ([other ownsView]) {
        WCTrace("player already bound");
        return;
    }
    [other detach];
    WCEtaPlayer *player = [[WCEtaPlayer alloc] initWithFrame:web.bounds];
    if (!player) {
        WCTrace("cannot create Metal overlay");
        return;
    }
    [player attach:web url:url host:self];
}

- (void)close {
    for (WCEtaPlayer *player in _players.allValues) [player detach];
    [_server close];
}
@end

// NSH may synchronously invoke the extension on a worker while AppKit is
// waiting for that worker. Set up only IPC before returning the endpoint;
// all UI and registry work is FIFO on main, never dispatch_sync to AppKit.
char *wc_eta_metal_start(const char *geometry_js) {
    @autoreleasepool {
        NSString *script = geometry_js ? [NSString stringWithUTF8String:geometry_js] : nil;
        if (!script.length) return NULL;
        NSString *path = [NSBundle.mainBundle.resourcePath
            stringByAppendingPathComponent:@"nsh/weapp/bin/local-patch/weapp-simulator"];
        WCMetalServer *server = [[WCMetalServer alloc] initWithSimulatorPath:path];
        NSString *endpoint = server.endpoint;
        char *result = endpoint.length ? strdup(endpoint.UTF8String) : NULL;
        if (!result) {
            WCTrace("cannot start Metal transport");
            if (server) dispatch_async(dispatch_get_main_queue(), ^{ [server close]; });
            return NULL;
        }
        WCEtaMetalHost *host = [[WCEtaMetalHost alloc] initWithServer:server script:script];
        dispatch_async(dispatch_get_main_queue(), ^{
            if (!WCHosts) WCHosts = [NSMutableDictionary dictionary];
            if (!WCHandlers) WCHandlers = [NSMapTable weakToWeakObjectsMapTable];
            WCHosts[endpoint] = host;
        });
        return result;
    }
}

void wc_eta_metal_bind(const char *endpoint, const char *url) {
    @autoreleasepool {
        NSString *key = endpoint ? [NSString stringWithUTF8String:endpoint] : nil;
        NSURL *preview = WCPlayerURL(url);
        if (key.length && preview) dispatch_async(dispatch_get_main_queue(), ^{ [WCHosts[key] bind:preview]; });
    }
}

void wc_eta_metal_detach(const char *endpoint, const char *url) {
    @autoreleasepool {
        NSString *key = endpoint ? [NSString stringWithUTF8String:endpoint] : nil;
        NSURL *preview = WCPlayerURL(url);
        if (key.length && preview) dispatch_async(dispatch_get_main_queue(), ^{
            [WCHosts[key].players[preview] detach];
        });
    }
}

void wc_eta_metal_stop(const char *endpoint) {
    @autoreleasepool {
        NSString *key = endpoint ? [NSString stringWithUTF8String:endpoint] : nil;
        if (key.length) dispatch_async(dispatch_get_main_queue(), ^{
            [WCHosts[key] close];
            [WCHosts removeObjectForKey:key];
        });
    }
}
