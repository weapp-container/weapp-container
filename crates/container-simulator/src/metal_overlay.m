#import "metal_overlay.h"
#import <QuartzCore/CAMetalLayer.h>
#import <QuartzCore/CATransaction.h>
#include <math.h>
#include <stdio.h>
#include <string.h>

NSString *const WCMessageName = @"weappMetal";
enum { WCMaxGeometryBytes = 65536 };

void WCError(NSString *operation, NSError *error) {
    fprintf(stderr, "Weapp Metal Preview: %s%s%s\n", operation.UTF8String,
            error ? ": " : "", error ? error.localizedDescription.UTF8String : "");
}

// Foundation and WebKit differ on whether an IPv6 host includes brackets.
NSString *WCHost(NSString *host) {
    return [host isEqualToString:@"[::1]"] ? @"::1" : host;
}

BOOL WCIsGeometryMessage(WKScriptMessage *message, WKWebView *view, NSURL *preview) {
    if (!view || message.webView != view || !message.frameInfo.isMainFrame ||
        ![message.name isEqualToString:WCMessageName]) return NO;
    WKSecurityOrigin *origin = message.frameInfo.securityOrigin;
    return [origin.protocol isEqualToString:preview.scheme] &&
           [WCHost(origin.host) isEqualToString:WCHost(preview.host)] &&
           (origin.port ?: 80) == preview.port.integerValue;
}

// Rust validates the JSON schema and accepted presentation key. Never
// truncate a UTF-8 sequence or allow an embedded NUL at the FFI boundary.
NSData *WCGeometryPayload(id body, BOOL nulTerminated) {
    if (![body isKindOfClass:NSString.class]) return nil;
    NSString *text = body;
    if (text.length > WCMaxGeometryBytes) return nil;
    NSUInteger count = [text lengthOfBytesUsingEncoding:NSUTF8StringEncoding];
    if (!count || count > WCMaxGeometryBytes) return nil;
    NSData *bytes;
    if (nulTerminated) {
        NSMutableData *buffer = [NSMutableData dataWithLength:count + 1];
        if (![text getCString:buffer.mutableBytes maxLength:buffer.length encoding:NSUTF8StringEncoding]) return nil;
        bytes = buffer;
    } else {
        bytes = [text dataUsingEncoding:NSUTF8StringEncoding];
    }
    return bytes && !memchr(bytes.bytes, 0, count) ? bytes : nil;
}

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

@implementation WCMetalOverlay {
    id<MTLCommandQueue> _queue;
    id<MTLRenderPipelineState> _pipeline;
    CAMetalLayer *_canvases[WCSlotCount];
}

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

- (void)hideAll {
    for (uint32_t slot = 0; slot < WCSlotCount; ++slot) [self hide:slot];
}

- (CAMetalLayer *)canvasAtSlot:(uint32_t)slot {
    if (!_canvases[slot]) {
        CALayer *mask = [CALayer layer];
        mask.hidden = YES;
        mask.zPosition = slot;
        mask.masksToBounds = YES;
        // A taller WebView need not change a canvas's top-left CSS rect.
        mask.autoresizingMask = kCALayerMinYMargin;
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
