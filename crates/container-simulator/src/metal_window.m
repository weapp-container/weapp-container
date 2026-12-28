// Main-thread AppKit host. Rust owns the event loop, presentation identity and
// texture lifetime; WebKit only submits bounded geometry, never Metal objects.
#import <AppKit/AppKit.h>
#import <Metal/Metal.h>
#import <QuartzCore/CAMetalLayer.h>
#import <QuartzCore/CATransaction.h>
#import <WebKit/WebKit.h>
#include <arpa/inet.h>
#include <math.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>

static NSString *const WCMessageName = @"weappMetal";
enum { WCSlotCount = 4, WCMaxGeometryBytes = 65536 };

static void WCError(NSString *operation, NSError *error) {
    fprintf(stderr, "Weapp Metal Preview: %s%s%s\n", operation.UTF8String,
            error ? ": " : "", error ? error.localizedDescription.UTF8String : "");
}

// WebSurface::url serializes a bound IP address, not a DNS name. Foundation
// and WebKit may differ on whether an IPv6 host includes square brackets.
static NSString *WCHost(NSString *host) {
    return [host isEqualToString:@"[::1]"] ? @"::1" : host;
}

static BOOL WCIsPreviewURL(NSURL *url) {
    if (![url.scheme isEqualToString:@"http"] || url.user || url.password ||
        url.port.integerValue < 1 || url.port.integerValue > 65535) return NO;
    NSString *host = WCHost(url.host);
    struct in_addr address;
    return [host isEqualToString:@"::1"] ||
           (host && inet_pton(AF_INET, host.UTF8String, &address) == 1 &&
            (ntohl(address.s_addr) >> 24) == 127);
}

static BOOL WCSameOrigin(NSURL *preview, NSURL *url) {
    return [url.scheme isEqualToString:preview.scheme] && !url.user && !url.password &&
           [WCHost(url.host) isEqualToString:WCHost(preview.host)] &&
           (url.port ? url.port.integerValue : 80) == preview.port.integerValue;
}

// Navigation policy alone does not cover fetch, images or scripts. Install
// the allowlist before issuing the first request, including the trailing '/'
// so neither a host suffix nor a longer port can match.
static WKContentRuleList *WCPreviewRules(NSURL *url) {
    NSString *host = [WCHost(url.host) isEqualToString:@"::1"] ? @"[::1]" : url.host;
    NSString *port = url.port.integerValue == 80 ? @"" : [@":" stringByAppendingString:url.port.stringValue];
    NSString *pattern = [NSString stringWithFormat:@"^http://%@%@/",
                         [NSRegularExpression escapedPatternForString:host], port];
    NSMutableArray *rules = [NSMutableArray arrayWithObject:@{
        @"trigger": @{@"url-filter": @".*"}, @"action": @{@"type": @"block"}
    }];
    for (NSString *allowed in @[pattern, @"^about:", @"^blob:", @"^data:"]) {
        [rules addObject:@{@"trigger": @{@"url-filter": allowed},
                           @"action": @{@"type": @"ignore-previous-rules"}}];
    }
    NSData *json = [NSJSONSerialization dataWithJSONObject:rules options:0 error:nil];
    NSString *encoded = [[NSString alloc] initWithData:json encoding:NSUTF8StringEncoding];
    WKContentRuleListStore *store = WKContentRuleListStore.defaultStore;
    NSString *identifier = NSUUID.UUID.UUIDString;
    __block WKContentRuleList *result = nil;
    __block BOOL finished = NO;
    [store compileContentRuleListForIdentifier:identifier encodedContentRuleList:encoded
                            completionHandler:^(WKContentRuleList *list, NSError *error) {
        result = list;
        finished = YES;
        if (!list) WCError(@"cannot restrict WebKit to the preview origin", error);
        else [store removeContentRuleListForIdentifier:identifier completionHandler:^(NSError *removeError) {
            if (removeError) WCError(@"cannot remove cached preview rules", removeError);
        }];
    }];
    NSDate *deadline = [NSDate dateWithTimeIntervalSinceNow:5];
    while (!finished && deadline.timeIntervalSinceNow > 0) {
        CFRunLoopRunInMode(kCFRunLoopDefaultMode, 0.01, true);
    }
    if (!finished) WCError(@"timed out installing WebKit preview restrictions", nil);
    return result;
}

// WKUserContentController strongly retains its handlers. Keep this mailbox
// independent of the window and never retain the message or its web view.
@interface WCGeometryMailbox : NSObject <WKScriptMessageHandler>
@property(nonatomic, weak) WKWebView *view;
@property(nonatomic, strong) NSURL *preview;
@property(nonatomic, strong) NSData *latest;
@property(nonatomic) BOOL accepting;
@end

@implementation WCGeometryMailbox
- (void)userContentController:(WKUserContentController *)controller
      didReceiveScriptMessage:(WKScriptMessage *)message {
    if (!_accepting || message.webView != _view || !message.frameInfo.isMainFrame ||
        ![message.name isEqualToString:WCMessageName]) return;
    WKSecurityOrigin *origin = message.frameInfo.securityOrigin;
    if (![origin.protocol isEqualToString:_preview.scheme] ||
        ![WCHost(origin.host) isEqualToString:WCHost(_preview.host)] ||
        (origin.port ?: 80) != _preview.port.integerValue) return;

    // The Rust consumer validates the JSON schema and accepted presentation
    // key. The transport must not truncate either a UTF-8 sequence or a NUL.
    _latest = nil;
    if (![message.body isKindOfClass:NSString.class]) return;
    NSString *body = message.body;
    if (body.length > WCMaxGeometryBytes) return;
    NSUInteger count = [body lengthOfBytesUsingEncoding:NSUTF8StringEncoding];
    if (!count || count > WCMaxGeometryBytes) return;
    NSMutableData *bytes = [NSMutableData dataWithLength:count + 1];
    if ([body getCString:bytes.mutableBytes maxLength:bytes.length encoding:NSUTF8StringEncoding] &&
        !memchr(bytes.bytes, 0, count)) _latest = bytes;
}
@end

// Metal's top screen edge is NDC +1. Mapping it to texture v=1 flips
// OpenGL's bottom row (v=0) to the bottom of the displayed drawable.
static NSString *const WCShader =
    @"#include <metal_stdlib>\n"
     "using namespace metal;\n"
     "struct Vertex { float4 position [[position]]; float2 uv; };\n"
     "vertex Vertex fullscreen(uint i [[vertex_id]]) {\n"
     "    float2 uv = float2((i << 1) & 2u, i & 2u);\n"
     "    return { float4(uv * 2.0f - 1.0f, 0.0f, 1.0f), uv };\n"
     "}\n"
     "fragment float4 canvas(Vertex in [[stage_in]], texture2d<float> source [[texture(0)]],\n"
     "                       constant uint &premultiplied [[buffer(0)]]) {\n"
     "    constexpr sampler s(coord::normalized, address::clamp_to_edge, filter::linear);\n"
     "    float4 color = source.sample(s, in.uv);\n"
     "    if (!premultiplied) color.rgb *= color.a;\n"
     "    return color;\n"
     "}\n";

static id<MTLRenderPipelineState> WCPipeline(id<MTLDevice> device) {
    NSError *error = nil;
    id<MTLLibrary> library = [device newLibraryWithSource:WCShader options:nil error:&error];
    if (!library) {
        WCError(@"cannot compile the Metal canvas shader", error);
        return nil;
    }
    MTLRenderPipelineDescriptor *descriptor = [MTLRenderPipelineDescriptor new];
    descriptor.vertexFunction = [library newFunctionWithName:@"fullscreen"];
    descriptor.fragmentFunction = [library newFunctionWithName:@"canvas"];
    descriptor.colorAttachments[0].pixelFormat = MTLPixelFormatBGRA8Unorm;
    id<MTLRenderPipelineState> pipeline = [device newRenderPipelineStateWithDescriptor:descriptor error:&error];
    if (!pipeline) WCError(@"cannot create the Metal canvas pipeline", error);
    return pipeline;
}

static void WCBeginLayerChanges(void) {
    [CATransaction begin];
    [CATransaction setDisableActions:YES];
}

static BOOL WCValidRect(CGRect rect) {
    // Bound even finite positions before Core Animation converts to floats.
    return fabs(rect.origin.x) <= 1e6 && fabs(rect.origin.y) <= 1e6 &&
           rect.size.width > 0 && rect.size.width <= 1e6 &&
           rect.size.height > 0 && rect.size.height <= 1e6;
}

@interface WCMetalOverlay : NSView {
    id<MTLCommandQueue> _queue;
    id<MTLRenderPipelineState> _pipeline;
    CAMetalLayer *_canvases[WCSlotCount];
}
- (BOOL)hasPresentedLayer;
- (void)hide:(uint32_t)slot;
- (BOOL)present:(id<MTLTexture>)texture slot:(uint32_t)slot premultiplied:(BOOL)premultiplied
          frame:(CGRect)frame clip:(CGRect)clip radius:(CGFloat)radius;
@end

@implementation WCMetalOverlay
- (instancetype)initWithFrame:(NSRect)frame {
    self = [super initWithFrame:frame];
    if (!self) return nil;
    id<MTLDevice> device = MTLCreateSystemDefaultDevice();
    _queue = [device newCommandQueue];
    if (!_queue) {
        WCError(@"no Metal device or command queue is available", nil);
        return nil;
    }
    _pipeline = WCPipeline(device);
    if (!_pipeline) return nil;
    // A layer-hosting, unflipped sibling keeps WebKit's layer tree private.
    self.layer = [CALayer layer];
    self.wantsLayer = YES;
    self.layer.masksToBounds = YES;
    return self;
}

- (NSView *)hitTest:(NSPoint)point { return nil; }

- (BOOL)hasPresentedLayer {
    for (uint32_t slot = 0; slot < WCSlotCount; ++slot) {
        if (_canvases[slot] && !_canvases[slot].superlayer.hidden) return YES;
    }
    return NO;
}

- (void)hide:(uint32_t)slot {
    if (slot >= WCSlotCount || !_canvases[slot] || _canvases[slot].superlayer.hidden) return;
    WCBeginLayerChanges();
    _canvases[slot].superlayer.hidden = YES;
    [CATransaction commit];
}

- (CAMetalLayer *)canvasAtSlot:(uint32_t)slot {
    if (!_canvases[slot]) {
        CALayer *mask = [CALayer layer];
        mask.hidden = YES;
        mask.zPosition = slot;
        mask.masksToBounds = YES;
        [self.layer addSublayer:mask];
        CAMetalLayer *canvas = [CAMetalLayer layer];
        canvas.device = _queue.device;
        canvas.pixelFormat = MTLPixelFormatBGRA8Unorm;
        canvas.framebufferOnly = YES;
        canvas.opaque = NO;
        canvas.masksToBounds = YES;
        canvas.presentsWithTransaction = YES;
        [mask addSublayer:canvas];
        _canvases[slot] = canvas;
    }
    return _canvases[slot];
}

- (BOOL)draw:(id<MTLTexture>)texture into:(CAMetalLayer *)canvas premultiplied:(BOOL)premultiplied {
    id<CAMetalDrawable> drawable = [canvas nextDrawable];
    if (!drawable) {
        WCError(@"no drawable available for the Metal canvas", nil);
        return NO;
    }
    MTLRenderPassDescriptor *pass = [MTLRenderPassDescriptor renderPassDescriptor];
    pass.colorAttachments[0].texture = drawable.texture;
    pass.colorAttachments[0].loadAction = MTLLoadActionDontCare;
    pass.colorAttachments[0].storeAction = MTLStoreActionStore;
    id<MTLCommandBuffer> command = [_queue commandBuffer];
    id<MTLRenderCommandEncoder> encoder = [command renderCommandEncoderWithDescriptor:pass];
    if (!encoder) {
        WCError(@"cannot encode the Metal canvas draw", command.error);
        return NO;
    }
    uint32_t flag = premultiplied;
    [encoder setRenderPipelineState:_pipeline];
    [encoder setFragmentTexture:texture atIndex:0];
    [encoder setFragmentBytes:&flag length:sizeof(flag) atIndex:0];
    [encoder drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:3];
    [encoder endEncoding];
    [command commit];
    // Rust may let the GL producer reuse this IOSurface as soon as we return.
    [command waitUntilCompleted];
    if (command.status != MTLCommandBufferStatusCompleted) {
        WCError(@"Metal failed to sample the shared canvas texture", command.error);
        return NO;
    }
    // With presentsWithTransaction the drawable and its clip move together.
    [drawable present];
    return YES;
}

- (BOOL)present:(id<MTLTexture>)texture slot:(uint32_t)slot premultiplied:(BOOL)premultiplied
          frame:(CGRect)frame clip:(CGRect)clip radius:(CGFloat)radius {
    if (slot >= WCSlotCount || !WCValidRect(frame) || !WCValidRect(clip) ||
        !isfinite(radius) || radius < 0) return NO;
    CGRect visible = CGRectIntersection(CGRectIntersection(frame, clip), self.bounds);
    if (CGRectIsEmpty(visible)) return NO;
    if (texture.device != _queue.device || texture.textureType != MTLTextureType2D ||
        texture.framebufferOnly || (texture.usage && !(texture.usage & MTLTextureUsageShaderRead)) ||
        (texture.pixelFormat != MTLPixelFormatBGRA8Unorm && texture.pixelFormat != MTLPixelFormatRGBA8Unorm)) {
        WCError(@"expected a shader-readable RGBA8/BGRA8 texture on the preview device", nil);
        return NO;
    }
    WCBeginLayerChanges();
    CAMetalLayer *canvas = [self canvasAtSlot:slot];
    CALayer *mask = canvas.superlayer;
    // Convert top-left CSS coordinates to AppKit's bottom-left geometry. The
    // rounded canvas is clipped by its parent, not rounded at the cut edges.
    mask.frame = CGRectMake(visible.origin.x, self.bounds.size.height - CGRectGetMaxY(visible),
                            visible.size.width, visible.size.height);
    canvas.frame = CGRectMake(frame.origin.x - visible.origin.x,
                              CGRectGetMaxY(visible) - CGRectGetMaxY(frame),
                              frame.size.width, frame.size.height);
    canvas.cornerRadius = MIN(radius, MIN(frame.size.width, frame.size.height) * 0.5);
    // Keep allocation independent of untrusted CSS dimensions and page zoom.
    CGSize pixels = CGSizeMake(texture.width, texture.height);
    if (!CGSizeEqualToSize(canvas.drawableSize, pixels)) canvas.drawableSize = pixels;
    BOOL success = [self draw:texture into:canvas premultiplied:premultiplied];
    mask.hidden = !success;
    [CATransaction commit];
    return success;
}
@end

@interface WCMetalWindow : NSObject <NSWindowDelegate, WKNavigationDelegate, WKUIDelegate>
@property(nonatomic, strong) NSWindow *window;
@property(nonatomic, strong) WKWebView *web;
@property(nonatomic, strong) WCMetalOverlay *overlay;
@property(nonatomic, strong) WCGeometryMailbox *mailbox;
@property(nonatomic, strong) NSData *published;
@property(nonatomic) BOOL closed;
@property(nonatomic) BOOL reportedMetal;
@end

@implementation WCMetalWindow
- (BOOL)open:(NSURL *)url script:(NSString *)script {
    WKContentRuleList *rules = WCPreviewRules(url);
    if (!rules) return NO;
    NSRect available = NSScreen.mainScreen.visibleFrame;
    NSRect frame = NSMakeRect(0, 0, MIN(1220, NSWidth(available)), MIN(900, NSHeight(available) - 48));
    _overlay = [[WCMetalOverlay alloc] initWithFrame:frame];
    if (!_overlay) return NO;
    _mailbox = [WCGeometryMailbox new];
    _mailbox.preview = url;
    WKWebViewConfiguration *configuration = [WKWebViewConfiguration new];
    configuration.websiteDataStore = WKWebsiteDataStore.nonPersistentDataStore;
    configuration.preferences.javaScriptCanOpenWindowsAutomatically = NO;
    if (@available(macOS 14.0, *)) {
        // A local preview owns a heartbeat. Suspending the document while a
        // different application is active would retire the owner's lease.
        configuration.preferences.inactiveSchedulingPolicy = WKInactiveSchedulingPolicyNone;
    }
    WKUserContentController *content = configuration.userContentController;
    [content addContentRuleList:rules];
    [content addScriptMessageHandler:_mailbox name:WCMessageName];
    [content addUserScript:[[WKUserScript alloc] initWithSource:script
        injectionTime:WKUserScriptInjectionTimeAtDocumentStart forMainFrameOnly:YES]];
    _web = [[WKWebView alloc] initWithFrame:frame configuration:configuration];
    _web.navigationDelegate = self;
    _web.UIDelegate = self;
    _web.allowsMagnification = NO;
    _mailbox.view = _web;
    NSWindowStyleMask style = NSWindowStyleMaskTitled | NSWindowStyleMaskClosable |
                              NSWindowStyleMaskResizable | NSWindowStyleMaskMiniaturizable;
    _window = [[NSWindow alloc] initWithContentRect:frame styleMask:style
                                          backing:NSBackingStoreBuffered defer:NO];
    _window.releasedWhenClosed = NO;
    _window.hidesOnDeactivate = NO;
    _window.collectionBehavior = NSWindowCollectionBehaviorMoveToActiveSpace |
                                 NSWindowCollectionBehaviorFullScreenAuxiliary;
    _window.delegate = self;
    _window.title = @"Weapp Metal Preview";
    _window.contentMinSize = NSMakeSize(420, 360);
    _web.autoresizingMask = _overlay.autoresizingMask = NSViewWidthSizable | NSViewHeightSizable;
    [_window.contentView addSubview:_web];
    [_window.contentView addSubview:_overlay positioned:NSWindowAbove relativeTo:_web];
    if (![_web loadRequest:[NSURLRequest requestWithURL:url]]) {
        WCError(@"cannot start loading the loopback simulator UI", nil);
        return NO;
    }
    [_window center];
    [_window makeFirstResponder:_web];
    [_window makeKeyAndOrderFront:nil];
    return YES;
}

- (void)resetDocument {
    _mailbox.accepting = NO;
    _mailbox.latest = nil;
    for (uint32_t slot = 0; slot < WCSlotCount; ++slot) [_overlay hide:slot];
}

- (void)windowWillClose:(NSNotification *)notification {
    _closed = YES;
    [self resetDocument];
}

- (void)stop {
    [self resetDocument];
    _web.navigationDelegate = nil;
    _web.UIDelegate = nil;
    [_web.configuration.userContentController removeScriptMessageHandlerForName:WCMessageName];
    [_web stopLoading];
    [_web removeFromSuperview];
    [_overlay removeFromSuperview];
    _window.delegate = nil;
    if (!_closed) [_window close];
    _closed = YES;
}

// The DOM renderer uses a sandboxed, same-origin srcdoc iframe. Neither
// internal document URL is allowed at the top level or in a new window.
- (BOOL)allowsURL:(NSURL *)url mainFrame:(BOOL)main {
    return WCSameOrigin(_mailbox.preview, url) ||
           (!main && ([url.absoluteString isEqualToString:@"about:srcdoc"] ||
                      [url.absoluteString isEqualToString:@"about:blank"]));
}

- (void)webView:(WKWebView *)webView decidePolicyForNavigationAction:(WKNavigationAction *)action
 decisionHandler:(void (^)(WKNavigationActionPolicy))decide {
    BOOL allow = action.targetFrame &&
                 [self allowsURL:action.request.URL mainFrame:action.targetFrame.isMainFrame];
    if (@available(macOS 11.3, *)) allow = allow && !action.shouldPerformDownload;
    decide(allow ? WKNavigationActionPolicyAllow : WKNavigationActionPolicyCancel);
}

- (void)webView:(WKWebView *)webView decidePolicyForNavigationResponse:(WKNavigationResponse *)response
 decisionHandler:(void (^)(WKNavigationResponsePolicy))decide {
    BOOL allow = response.canShowMIMEType &&
                 [self allowsURL:response.response.URL mainFrame:response.isForMainFrame];
    decide(allow ? WKNavigationResponsePolicyAllow : WKNavigationResponsePolicyCancel);
}

- (WKWebView *)webView:(WKWebView *)webView createWebViewWithConfiguration:(WKWebViewConfiguration *)configuration
   forNavigationAction:(WKNavigationAction *)action windowFeatures:(WKWindowFeatures *)features {
    return nil;
}

- (void)webView:(WKWebView *)webView didStartProvisionalNavigation:(WKNavigation *)navigation {
    [self resetDocument];
}

- (void)webView:(WKWebView *)webView didCommitNavigation:(WKNavigation *)navigation {
    [self resetDocument];
    _mailbox.accepting = !_closed && WCSameOrigin(_mailbox.preview, webView.URL);
}

- (void)webView:(WKWebView *)webView didFinishNavigation:(WKNavigation *)navigation {
    const char *trace = getenv("WEAPP_CONTAINER_WEBGL_TRACE");
    if (trace && strcmp(trace, "1") == 0) {
        fprintf(stderr, "metal-preview: WebKit loaded, activeSpace=%d visible=%d occluded=%d\n",
                (int)_window.onActiveSpace, (int)_window.visible,
                !(_window.occlusionState & NSWindowOcclusionStateVisible));
    }
}

- (void)webView:(WKWebView *)webView didFailNavigation:(WKNavigation *)navigation withError:(NSError *)error {
    if ([error.domain isEqualToString:NSURLErrorDomain] && error.code == NSURLErrorCancelled) return;
    [self resetDocument];
    WCError(@"failed to load the loopback simulator UI", error);
}

- (void)webView:(WKWebView *)webView didFailProvisionalNavigation:(WKNavigation *)navigation withError:(NSError *)error {
    [self webView:webView didFailNavigation:navigation withError:error];
}

- (void)webViewWebContentProcessDidTerminate:(WKWebView *)webView {
    [self resetDocument];
    WCError(@"WebKit content process terminated; restart the preview", nil);
}
@end

void *wc_metal_open(const char *url, const char *js) {
    @autoreleasepool {
        NSString *address = url ? [NSString stringWithUTF8String:url] : nil;
        NSURL *preview = address ? [NSURL URLWithString:address] : nil;
        NSString *script = js ? [NSString stringWithUTF8String:js] : nil;
        if (!NSThread.isMainThread || !WCIsPreviewURL(preview) || !script.length) {
            WCError(@"open on the main thread with an HTTP loopback IP, port and UTF-8 geometry script", nil);
            return NULL;
        }
        NSApplication *app = [NSApplication sharedApplication];
        // A CLI preview is an auxiliary window, not a second foreground
        // application. In particular, do not activate it over the editor.
        [app setActivationPolicy:NSApplicationActivationPolicyAccessory];
        [app finishLaunching];
        if (!NSScreen.mainScreen) {
            WCError(@"an active macOS desktop is required", nil);
            return NULL;
        }
        WCMetalWindow *host = [WCMetalWindow new];
        if (![host open:preview script:script]) {
            [host stop];
            return NULL;
        }
        return (__bridge_retained void *)host;
    }
}

bool wc_metal_pump(void *window) {
    @autoreleasepool {
        WCMetalWindow *host = (__bridge WCMetalWindow *)window;
        if (!host || host.closed) return false;
        // Drain WebKit's main-queue callbacks as well as NSEvents, but bound
        // the batch so a stream of input cannot starve Rust's local server.
        CFRunLoopRunInMode(kCFRunLoopDefaultMode, 0.0005, true);
        for (int i = 0; i < 64 && !host.closed; ++i) {
            NSEvent *event = [NSApp nextEventMatchingMask:NSEventMaskAny untilDate:NSDate.distantPast
                                                  inMode:NSDefaultRunLoopMode dequeue:YES];
            if (!event) break;
            [NSApp sendEvent:event];
        }
        [NSApp updateWindows];
        // We pump events manually instead of calling NSApplication.run. A
        // busy socket loop may otherwise never reach CA's before-wait phase.
        [CATransaction flush];
        BOOL presented = host.overlay.hasPresentedLayer;
        if (host.reportedMetal != presented) {
            host.reportedMetal = presented;
            if (host.mailbox.accepting) {
                [host.web evaluateJavaScript:presented ? @"reportNativeMetal(true)" : @"reportNativeMetal(false)"
                           completionHandler:nil];
            }
        }
        host.published = host.mailbox.latest;
        return !host.closed;
    }
}

const char *wc_metal_geometry(void *window) {
    WCMetalWindow *host = (__bridge WCMetalWindow *)window;
    return host.published.bytes;
}

bool wc_metal_present(void *window, uint32_t slot, void *texture, bool premultiplied,
                      double x, double y, double width, double height,
                      double clipX, double clipY, double clipWidth, double clipHeight, double radius) {
    @autoreleasepool {
        WCMetalWindow *host = (__bridge WCMetalWindow *)window;
        if (!host || host.closed || slot >= WCSlotCount) return false;
        BOOL success = host.mailbox.accepting && host.published && texture &&
            [host.overlay present:(__bridge id<MTLTexture>)texture slot:slot premultiplied:premultiplied
                            frame:CGRectMake(x, y, width, height)
                             clip:CGRectMake(clipX, clipY, clipWidth, clipHeight) radius:radius];
        if (!success) [host.overlay hide:slot];
        return success;
    }
}

void wc_metal_hide(void *window, uint32_t slot) {
    @autoreleasepool {
        WCMetalWindow *host = (__bridge WCMetalWindow *)window;
        [host.overlay hide:slot];
    }
}

void wc_metal_close(void *window) {
    @autoreleasepool {
        WCMetalWindow *host = (__bridge_transfer WCMetalWindow *)window;
        [host stop];
    }
}
