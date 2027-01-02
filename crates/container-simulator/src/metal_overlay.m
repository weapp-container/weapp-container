#import "metal_overlay.h"
#import <QuartzCore/CAMetalLayer.h>
#import <QuartzCore/CAShapeLayer.h>
#import <QuartzCore/CATransaction.h>
#include <math.h>
#include <stdio.h>
#include <stdlib.h>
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
     "float4 associated(float4 c) { return float4(c.rgb * c.a, c.a); }\n"
     // Resampling straight RGBA first would bleed the color of transparent
     // texels into an adjacent opaque pixel. Associate each tap separately.
     "float4 resampleStraight(float2 uv, texture2d<float> source) {\n"
     "    int2 size = int2(source.get_width(), source.get_height());\n"
     "    float2 pos = uv * float2(size) - 0.5f;\n"
     "    int2 base = int2(floor(pos));\n"
     "    uint2 lo = uint2(clamp(base, int2(0), size - 1));\n"
     "    uint2 hi = uint2(clamp(base + 1, int2(0), size - 1));\n"
     "    float2 w = fract(pos);\n"
     "    return mix(mix(associated(source.read(lo)), associated(source.read(uint2(hi.x,lo.y))), w.x),\n"
     "               mix(associated(source.read(uint2(lo.x,hi.y))), associated(source.read(hi)), w.x), w.y);\n"
     "}\n"
     "float4 sampleCanvas(float2 uv, texture2d<float> source, uint premultiplied) {\n"
     "    constexpr sampler s(coord::normalized, address::clamp_to_edge, filter::linear);\n"
     "    float4 color = source.sample(s, uv);\n"
     "    if (!premultiplied) color.rgb *= color.a;\n"
     "    return color;\n"
     "}\n"
     "fragment float4 canvas(Vertex in [[stage_in]], texture2d<float> source [[texture(0)]],\n"
     "                       constant uint &premultiplied [[buffer(0)]]) {\n"
     "    return sampleCanvas(in.uv, source, premultiplied);\n"
     "}\n"
     // WebKit blends in display space on wide-gamut windows. Convert
     // straight sRGB through linear light before premultiplying again.
     "float4 displayP3(float4 p) {\n"
     "    if (p.a <= 0.0f) return p;\n"
     "    float3 s = saturate(p.rgb / p.a);\n"
     "    float3 rgb = select(powr((s + 0.055f) / 1.055f, float3(2.4f)),\n"
     "                        s / 12.92f, s <= 0.04045f);\n"
     "    float3 p3 = float3(dot(rgb, float3(0.822462f, 0.177538f, 0.0f)),\n"
     "                       dot(rgb, float3(0.033194f, 0.966806f, 0.0f)),\n"
     "                       dot(rgb, float3(0.017083f, 0.072397f, 0.910520f)));\n"
     "    float3 encoded = select(1.055f * powr(p3, float3(1.0f / 2.4f)) - 0.055f,\n"
     "                            12.92f * p3, p3 <= 0.0031308f);\n"
     "    return float4(encoded * p.a, p.a);\n"
     "}\n"
     "struct Fill { float4 rect; float4 color; };\n"
     "struct Corner { float4 position [[position]]; float4 color; };\n"
     "vertex Corner rectangle(uint i [[vertex_id]], uint n [[instance_id]],\n"
     "                        constant Fill *fills [[buffer(0)]], constant uint &flags [[buffer(1)]]) {\n"
     "    float4 r = fills[n].rect;\n"
     "    float2 xy = mix(r.xy, r.zw, float2(i & 1u, i >> 1));\n"
     "    float4 color = fills[n].color;\n"
     "    return { float4(xy * float2(2, -2) + float2(-1, 1), 0, 1),\n"
     "             flags & 2u ? displayP3(color) : color };\n"
     "}\n"
     "fragment float4 fillColor(Corner in [[stage_in]]) { return in.color; }\n"
     "fragment float4 layered(Vertex in [[stage_in]], texture2d<float> source [[texture(0)]],\n"
     "                        texture2d<float, access::read> foreground [[texture(1)]],\n"
     "                        constant uint &flags [[buffer(0)]]) {\n"
     "    float4 p = flags & 4u ? resampleStraight(in.uv, source) : sampleCanvas(in.uv, source, flags & 1u);\n"
     "    if (flags & 2u) p = displayP3(p);\n"
     // WebKit already contains the foreground behind this overlay. Only
     // apply its contribution over the part occupied by the canvas.
     "    float4 f = foreground.read(uint2(in.position.xy));\n"
     "    return float4((1.0f - f.a) * p.rgb + p.a * f.rgb, p.a);\n"
     "}\n";

static id<MTLRenderPipelineState> WCPipeline(id<MTLLibrary> library, NSString *vertex,
                                             NSString *fragment, BOOL blend) {
    MTLRenderPipelineDescriptor *descriptor = [MTLRenderPipelineDescriptor new];
    descriptor.vertexFunction = [library newFunctionWithName:vertex];
    descriptor.fragmentFunction = [library newFunctionWithName:fragment];
    MTLRenderPipelineColorAttachmentDescriptor *color = descriptor.colorAttachments[0];
    color.pixelFormat = MTLPixelFormatBGRA8Unorm;
    if (blend) {
        color.blendingEnabled = YES;
        color.sourceRGBBlendFactor = color.sourceAlphaBlendFactor = MTLBlendFactorOne;
        color.destinationRGBBlendFactor = color.destinationAlphaBlendFactor = MTLBlendFactorOneMinusSourceAlpha;
    }
    NSError *error = nil;
    id<MTLRenderPipelineState> pipeline = [library.device newRenderPipelineStateWithDescriptor:descriptor error:&error];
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

// Packed like the shader's Fill. Translation leaves the normalized edges unchanged.
typedef struct {
    float rect[4];
    float color[4];
} WCFill;

typedef struct {
    uint32_t holeCount, fillCount;
    BOOL wide;
    CGRect holes[WCMaxCovers];
    WCFill fills[WCMaxCovers];
} WCComposition;

static BOOL WCPrepare(WCComposition *out, const WCCover *covers, uint32_t count,
                      CGRect frame, CGRect visible) {
    if (count > WCMaxCovers || (count && !covers)) return NO;
    out->holeCount = out->fillCount = 0;
    for (uint32_t i = 0; i < count; ++i) {
        const WCCover *cover = &covers[i];
        CGRect rect = CGRectMake(cover->x, cover->y, cover->width, cover->height);
        if (!WCValidRect(rect)) return NO;
        const float *color = cover->color;
        for (int j = 0; j < 4; ++j) {
            if (!(color[j] >= 0 && color[j] <= 1)) return NO;
        }
        float alpha = color[3];
        if (alpha == 0) return NO;
        if (alpha == 1) {
            rect = CGRectIntersection(rect, visible);
            if (CGRectIsEmpty(rect)) continue;
            out->holes[out->holeCount++] = CGRectMake(rect.origin.x - visible.origin.x,
                CGRectGetMaxY(visible) - CGRectGetMaxY(rect), rect.size.width, rect.size.height);
        } else {
            rect = CGRectIntersection(rect, frame);
            if (CGRectIsEmpty(rect)) continue;
            out->fills[out->fillCount++] = (WCFill){
                { (rect.origin.x - frame.origin.x) / frame.size.width,
                  (rect.origin.y - frame.origin.y) / frame.size.height,
                  (CGRectGetMaxX(rect) - frame.origin.x) / frame.size.width,
                  (CGRectGetMaxY(rect) - frame.origin.y) / frame.size.height },
                { color[0] * alpha, color[1] * alpha, color[2] * alpha, alpha }
            };
        }
    }
    return YES;
}

static int WCCompareEdges(const void *a, const void *b) {
    CGFloat x = *(const CGFloat *)a, y = *(const CGFloat *)b;
    return (x > y) - (x < y);
}

// Sweep the visible clip in vertical strips and emit only uncovered spans.
// Even-odd holes would cancel wherever two opaque rectangles overlap.
static void WCSetCutouts(CALayer *clip, const WCComposition *layout, CGFloat scale) {
    if (!layout->holeCount) {
        clip.mask = nil;
        return;
    }
    CGFloat edges[2 * WCMaxCovers + 2] = { 0, clip.bounds.size.width };
    const CGRect *sorted[WCMaxCovers];
    for (uint32_t i = 0; i < layout->holeCount; ++i) {
        const CGRect *rect = &layout->holes[i];
        edges[2 + 2 * i] = rect->origin.x;
        edges[3 + 2 * i] = CGRectGetMaxX(*rect);
        uint32_t j = i;
        while (j && sorted[j - 1]->origin.y > rect->origin.y) {
            sorted[j] = sorted[j - 1];
            --j;
        }
        sorted[j] = rect;
    }
    uint32_t edgeCount = 2 + 2 * layout->holeCount;
    qsort(edges, edgeCount, sizeof(CGFloat), WCCompareEdges);
    CGMutablePathRef path = CGPathCreateMutable();
    for (uint32_t i = 1; i < edgeCount; ++i) {
        CGFloat left = edges[i - 1], right = edges[i], y = 0;
        if (left == right) continue;
        for (uint32_t j = 0; j < layout->holeCount; ++j) {
            CGRect rect = *sorted[j];
            if (rect.origin.x >= right || CGRectGetMaxX(rect) <= left) continue;
            if (rect.origin.y > y)
                CGPathAddRect(path, NULL, CGRectMake(left, y, right - left, rect.origin.y - y));
            y = MAX(y, CGRectGetMaxY(rect));
        }
        if (y < clip.bounds.size.height)
            CGPathAddRect(path, NULL, CGRectMake(left, y, right - left, clip.bounds.size.height - y));
    }
    CAShapeLayer *shape = (CAShapeLayer *)clip.mask ?: [CAShapeLayer layer];
    shape.frame = clip.bounds;
    shape.contentsScale = scale;
    shape.path = path;
    CGPathRelease(path);
    clip.mask = shape;
}

@implementation WCMetalOverlay {
    id<MTLCommandQueue> _queue;
    id<MTLLibrary> _library;
    id<MTLRenderPipelineState> _pipeline, _fillPipeline, _layeredPipeline;
    CAMetalLayer *_canvases[WCSlotCount];
    WCComposition _layouts[WCSlotCount];
    id<MTLTexture> _foregrounds[WCSlotCount];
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
    NSError *error = nil;
    _library = [device newLibraryWithSource:WCShader options:nil error:&error];
    if (!_library) {
        WCError(@"cannot compile the Metal canvas shader", error);
        return nil;
    }
    _pipeline = WCPipeline(_library, @"fullscreen", @"canvas", NO);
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

- (void)clearSlot:(uint32_t)slot {
    CALayer *clip = _canvases[slot].superlayer;
    clip.hidden = YES;
    clip.mask = nil;
    _layouts[slot].holeCount = _layouts[slot].fillCount = 0;
    _foregrounds[slot] = nil;
}

- (void)hide:(uint32_t)slot {
    if (slot >= WCSlotCount || !_canvases[slot] || _canvases[slot].superlayer.hidden) return;
    WCBeginLayerChanges();
    [self clearSlot:slot];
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

- (BOOL)draw:(id<MTLTexture>)texture slot:(uint32_t)slot premultiplied:(BOOL)premultiplied
      layout:(const WCComposition *)layout pixels:(CGSize)pixels refresh:(BOOL)refresh {
    CAMetalLayer *canvas = _canvases[slot];
    if (layout->wide != _layouts[slot].wide) {
        // Setting NULL selects unmanaged device RGB, not a fresh layer's
        // default sRGB behavior. Keep the tag across hides until it changes.
        NSColorSpace *space = layout->wide ? NSColorSpace.displayP3ColorSpace : NSColorSpace.sRGBColorSpace;
        canvas.colorspace = space.CGColorSpace;
        _layouts[slot].wide = layout->wide;
    }
    // At most one bounded private attachment per translucent slot.
    if (!layout->fillCount) {
        _foregrounds[slot] = nil;
    } else if (!_foregrounds[slot] || _foregrounds[slot].width != pixels.width ||
               _foregrounds[slot].height != pixels.height) {
        if (!_fillPipeline) _fillPipeline = WCPipeline(_library, @"rectangle", @"fillColor", YES);
        if (!_layeredPipeline) _layeredPipeline = WCPipeline(_library, @"fullscreen", @"layered", NO);
        if (!_fillPipeline || !_layeredPipeline) return NO;
        MTLTextureDescriptor *descriptor = [MTLTextureDescriptor
            texture2DDescriptorWithPixelFormat:MTLPixelFormatBGRA8Unorm
            width:(NSUInteger)pixels.width height:(NSUInteger)pixels.height mipmapped:NO];
        descriptor.storageMode = MTLStorageModePrivate;
        descriptor.usage = MTLTextureUsageRenderTarget | MTLTextureUsageShaderRead;
        _foregrounds[slot] = [_queue.device newTextureWithDescriptor:descriptor];
        if (!_foregrounds[slot]) return NO;
        refresh = YES;
    }
    if (!CGSizeEqualToSize(canvas.drawableSize, pixels)) canvas.drawableSize = pixels;
    id<CAMetalDrawable> drawable = [canvas nextDrawable];
    if (!drawable) {
        WCError(@"no drawable available for the Metal canvas", nil);
        return NO;
    }
    id<MTLCommandBuffer> command = [_queue commandBuffer];
    MTLRenderPassDescriptor *pass = [MTLRenderPassDescriptor renderPassDescriptor];
    MTLRenderPassColorAttachmentDescriptor *target = pass.colorAttachments[0];
    target.storeAction = MTLStoreActionStore;
    id<MTLTexture> foreground = _foregrounds[slot];
    uint32_t flag = (premultiplied ? 1 : 0) | (layout->wide ? 2 : 0);
    if (foreground && !premultiplied && (pixels.width != texture.width || pixels.height != texture.height)) {
        flag |= 4;
    }
    if (foreground && refresh) {
        target.texture = foreground;
        target.loadAction = MTLLoadActionClear;
        target.clearColor = MTLClearColorMake(0, 0, 0, 0);
        id<MTLRenderCommandEncoder> fills = [command renderCommandEncoderWithDescriptor:pass];
        if (!fills) return NO;
        [fills setRenderPipelineState:_fillPipeline];
        [fills setVertexBytes:layout->fills length:layout->fillCount * sizeof(WCFill) atIndex:0];
        [fills setVertexBytes:&flag length:sizeof(flag) atIndex:1];
        [fills drawPrimitives:MTLPrimitiveTypeTriangleStrip vertexStart:0 vertexCount:4 instanceCount:layout->fillCount];
        [fills endEncoding];
    }
    target.texture = drawable.texture;
    target.loadAction = MTLLoadActionDontCare;
    id<MTLRenderCommandEncoder> encoder = [command renderCommandEncoderWithDescriptor:pass];
    if (!encoder) {
        WCError(@"cannot encode the Metal canvas draw", command.error);
        return NO;
    }
    [encoder setRenderPipelineState:foreground ? _layeredPipeline : _pipeline];
    [encoder setFragmentTexture:texture atIndex:0];
    if (foreground) [encoder setFragmentTexture:foreground atIndex:1];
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
          frame:(CGRect)frame clip:(CGRect)clip radius:(CGFloat)radius
         covers:(const WCCover *)covers count:(uint32_t)count {
    if (slot >= WCSlotCount || !WCValidRect(frame) || !WCValidRect(clip) ||
        !isfinite(radius) || radius < 0) return NO;
    CGRect visible = CGRectIntersection(CGRectIntersection(frame, clip), self.bounds);
    if (CGRectIsEmpty(visible)) return NO;
    WCComposition layout;
    if (!WCPrepare(&layout, covers, count, frame, visible)) return NO;
    WCComposition *last = &_layouts[slot];
    size_t fillBytes = layout.fillCount * sizeof(WCFill);
    // A CSS foreground may be much finer than the GL drawing buffer.
    // Rasterize it at display resolution, subject to the same 2048 limit
    // as a canvas, otherwise leave the entire blend to WebKit.
    CGSize pixels = CGSizeMake(texture.width, texture.height);
    layout.wide = layout.fillCount && [self.window.screen canRepresentDisplayGamut:NSDisplayGamutP3];
    if (layout.fillCount) {
        CGFloat scale = self.window.backingScaleFactor ?: self.layer.contentsScale;
        pixels = CGSizeMake(ceil(frame.size.width * scale), ceil(frame.size.height * scale));
        if (pixels.width > 2048 || pixels.height > 2048) return NO;
    }
    BOOL refresh = layout.fillCount != last->fillCount || layout.wide != last->wide ||
        memcmp(layout.fills, last->fills, fillBytes) ||
        (layout.fillCount && !CGSizeEqualToSize(_canvases[slot].drawableSize, pixels));
    // Never sample the producer's storage outside a fenced frame callback.
    if (!texture && (refresh || !_canvases[slot] || _canvases[slot].superlayer.hidden)) return NO;
    if (texture && (texture.device != _queue.device || texture.textureType != MTLTextureType2D ||
        texture.framebufferOnly || (texture.usage && !(texture.usage & MTLTextureUsageShaderRead)) ||
        (texture.pixelFormat != MTLPixelFormatBGRA8Unorm && texture.pixelFormat != MTLPixelFormatRGBA8Unorm))) {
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
    BOOL success = !texture || [self draw:texture slot:slot premultiplied:premultiplied
                                  layout:&layout pixels:pixels refresh:refresh];
    if (success) {
        CGFloat scale = layout.holeCount ? (self.window.backingScaleFactor ?: self.layer.contentsScale) : 0;
        size_t holeBytes = layout.holeCount * sizeof(CGRect);
        if (layout.holeCount != last->holeCount || memcmp(layout.holes, last->holes, holeBytes) ||
            (layout.holeCount && (!CGSizeEqualToSize(mask.mask.bounds.size, visible.size) ||
                                  mask.mask.contentsScale != scale))) {
            WCSetCutouts(mask, &layout, scale);
            last->holeCount = layout.holeCount;
            memcpy(last->holes, layout.holes, holeBytes);
        }
        if (refresh) {
            last->fillCount = layout.fillCount;
            memcpy(last->fills, layout.fills, fillBytes);
        }
        mask.hidden = NO;
    } else {
        [self clearSlot:slot];
    }
    [CATransaction commit];
    return success;
}
@end
