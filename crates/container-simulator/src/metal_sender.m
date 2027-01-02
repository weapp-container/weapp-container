#define WC_METAL_TRANSPORT_INTERNAL
#import "metal_transport.h"
#include <limits.h>
#include <time.h>
#include <uuid/uuid.h>

enum { WCSendTimeout = 100, WCReplyTimeout = 2000 };

// Parse only the exact native endpoint and a canonical loopback URL. The
// handshake sends the numeric HTTP port, never a URL to navigate or evaluate.
static uint32_t WCDecimal(const char **cursor, uint32_t maximum) {
    const char *p = *cursor;
    if (*p < '1' || *p > '9') return 0;
    uint32_t value = 0;
    do {
        uint32_t digit = *p++ - '0';
        if (value > (maximum - digit) / 10) return 0;
        value = value * 10 + digit;
    } while (*p >= '0' && *p <= '9');
    *cursor = p;
    return value;
}

static pid_t WCHostPID(const char *endpoint) {
    if (!endpoint || strncmp(endpoint, WC_SERVICE_PREFIX, sizeof(WC_SERVICE_PREFIX) - 1)) return 0;
    const char *p = endpoint + sizeof(WC_SERVICE_PREFIX) - 1;
    pid_t pid = (pid_t)WCDecimal(&p, INT_MAX);
    uuid_t uuid;
    return pid && *p++ == '.' && strnlen(p, 37) == 36 && uuid_parse(p, uuid) == 0 ? pid : 0;
}

static uint32_t WCPreviewPort(const char *url) {
    static const char prefix[] = "http://127.0.0.1:";
    if (!url || strncmp(url, prefix, sizeof(prefix) - 1)) return 0;
    const char *p = url + sizeof(prefix) - 1;
    uint32_t port = WCDecimal(&p, UINT16_MAX);
    return port && !strcmp(p, "/") ? port : 0;
}

// The launcher can include several intermediary processes. Derive Eta's
// identity from this executable, not from argv, environment, or getppid().
static bool WCHostPath(pid_t pid, char expected[PROC_PIDPATHINFO_MAXSIZE]) {
    static const char simulator[] = ".app/Contents/Resources/nsh/weapp/bin/local-patch/weapp-simulator";
    static const char host[] = ".app/Contents/MacOS/Eta";
    if (proc_pidpath(getpid(), expected, PROC_PIDPATHINFO_MAXSIZE) <= 0) return false;
    size_t length = strlen(expected);
    if (length < sizeof(simulator)) return false;
    char *suffix = expected + length - (sizeof(simulator) - 1);
    if (strcmp(suffix, simulator)) return false;
    memcpy(suffix, host, sizeof(host));
    char actual[PROC_PIDPATHINFO_MAXSIZE];
    return proc_pidpath(pid, actual, sizeof(actual)) > 0 && !strcmp(expected, actual);
}

@interface WCMetalProducer : NSObject {
    mach_port_t _inbox, _host;
    audit_token_t _identity;
    struct {
        WCGeometryPacket message;
        mach_msg_audit_trailer_t trailer;
    } _incoming;
    NSData *_pending;
    uint64_t _pendingGeneration;
    uint32_t _pendingBinding;
    BOOL _layers;
    // Keep only the backing identities alive to prevent pointer reuse. Never
    // retain the producer's borrowed Metal texture beyond its synchronous draw.
    IOSurfaceRef _storage[WCSlots];
}
@property(nonatomic, readonly) NSData *geometry;
@property(nonatomic, readonly) uint64_t generation;
@property(nonatomic, readonly) uint32_t binding;
- (BOOL)connect:(const char *)endpoint url:(const char *)url;
- (BOOL)pump;
- (int)sendFrame:(WCFramePacket *)frame texture:(id<MTLTexture>)texture count:(uint32_t)count;
- (void)hide:(uint32_t)slot;
@end

@implementation WCMetalProducer
- (void)forget:(uint32_t)slot {
    if (_storage[slot]) CFRelease(_storage[slot]);
    _storage[slot] = NULL;
}

- (void)disconnect {
    if (_inbox) WCDropReceive(_inbox);
    if (_host) mach_port_deallocate(mach_task_self(), _host);
    _inbox = _host = MACH_PORT_NULL;
}

- (void)dealloc {
    [self disconnect];
    for (uint32_t slot = 0; slot < WCSlots; ++slot) [self forget:slot];
}

- (BOOL)connect:(const char *)endpoint url:(const char *)url {
    pid_t pid = WCHostPID(endpoint);
    uint32_t port = WCPreviewPort(url);
    char expected[PROC_PIDPATHINFO_MAXSIZE];
    if (!pid || !port || !WCHostPath(pid, expected)) return NO;
    if (mach_port_allocate(mach_task_self(), MACH_PORT_RIGHT_RECEIVE, &_inbox) != KERN_SUCCESS) return NO;
    mach_port_t service = MACH_PORT_NULL;
    if (bootstrap_look_up(bootstrap_port, endpoint, &service) != BOOTSTRAP_SUCCESS) return NO;
    WCPacket hello = { .header.msgh_id = WCHello, .value = port,
        .right = { .name = _inbox, .disposition = MACH_MSG_TYPE_MAKE_SEND } };
    bool sent = WCSend(service, &hello, sizeof(hello), WCSendTimeout);
    mach_port_deallocate(mach_task_self(), service);
    if (!sent) return NO;

    WCPacket *reply = &_incoming.message.packet;
    if (WCReceive(_inbox, reply, sizeof(_incoming), WCReplyTimeout, &_identity) != MACH_MSG_SUCCESS) return NO;
    if (reply->header.msgh_id == WCWelcome && reply->header.msgh_size == sizeof(*reply) &&
        reply->right.name && reply->value == port && WCMatchesProcess(_identity, pid, expected)) {
        _host = WCTakeRight(reply);
        _layers = reply->slot == WCLayerCapability;
    }
    mach_msg_destroy(&reply->header);
    return WCLive(_host);
}

// The host coalesces geometry behind a single unacknowledged update. It may
// arrive ahead of a frame fence, but must not change this pump's placements.
- (BOOL)queueGeometry {
    WCGeometryPacket *message = &_incoming.message;
    WCPacket *packet = &message->packet;
    uint32_t length = packet->value;
    if (_pending || packet->header.msgh_id != WCGeometry || packet->right.name ||
        packet->generation <= _generation || !length || length > WCMaxJSON ||
        packet->header.msgh_size != sizeof(*packet) + round_msg(length) ||
        memchr(message->json, 0, length)) return NO;
    NSMutableData *data = [NSMutableData dataWithLength:length + 1];
    memcpy(data.mutableBytes, message->json, length);
    _pending = data; // The extra byte is zero-filled for Rust's CStr.
    _pendingGeneration = packet->generation;
    _pendingBinding = packet->slot;
    return YES;
}

- (BOOL)pump {
    if (!WCLive(_host)) return NO;
    if (!_pending) {
        audit_token_t token;
        WCPacket *packet = &_incoming.message.packet;
        mach_msg_return_t result = WCReceive(_inbox, packet, sizeof(_incoming), 0, &token);
        if (result == MACH_RCV_TIMED_OUT) return YES;
        if (result != MACH_MSG_SUCCESS) return NO;
        BOOL received = !memcmp(&token, &_identity, sizeof(token)) && [self queueGeometry];
        mach_msg_destroy(&packet->header);
        if (!received) return NO;
    }
    _geometry = _pending;
    _pending = nil;
    _generation = _pendingGeneration;
    _binding = _pendingBinding;
    WCPacket ack = { .header.msgh_id = WCGeometryAck, .generation = _generation };
    return WCSend(_host, &ack, sizeof(ack), WCSendTimeout);
}

- (int)waitForFrame:(uint32_t)slot {
    uint64_t start = clock_gettime_nsec_np(CLOCK_UPTIME_RAW);
    mach_msg_timeout_t timeout = WCReplyTimeout;
    for (;;) {
        audit_token_t token;
        WCPacket *reply = &_incoming.message.packet;
        if (WCReceive(_inbox, reply, sizeof(_incoming), timeout, &token) != MACH_MSG_SUCCESS)
            return WCEmbedFatal;
        BOOL trusted = !memcmp(&token, &_identity, sizeof(token));
        BOOL queued = trusted && [self queueGeometry];
        int result = WCEmbedFatal;
        if (trusted && reply->header.msgh_id == WCFrameAck && reply->header.msgh_size == sizeof(*reply) &&
            !reply->right.name && reply->generation == _generation && reply->slot == slot &&
            reply->value <= WCEmbedCancelled) result = (int)reply->value;
        mach_msg_destroy(&reply->header);
        if (!queued) return result;
        uint64_t elapsed = (clock_gettime_nsec_np(CLOCK_UPTIME_RAW) - start) / NSEC_PER_MSEC;
        if (elapsed >= WCReplyTimeout) return WCEmbedFatal;
        timeout = WCReplyTimeout - (mach_msg_timeout_t)elapsed;
    }
}

- (int)sendFrame:(WCFramePacket *)frame texture:(id<MTLTexture>)texture count:(uint32_t)count {
    if (!_host) return WCEmbedFatal;
    if (!_generation || _pending) return WCEmbedCancelled;
    uint32_t slot = frame->packet.slot;
    if (slot >= WCSlots || (!_layers && (count || !texture))) return WCEmbedFallback;
    IOSurfaceRef storage = texture.iosurface;
    if (texture ? (!storage || texture.pixelFormat != MTLPixelFormatBGRA8Unorm || texture.iosurfacePlane)
                : !_storage[slot]) return WCEmbedFallback;
    mach_port_t right = MACH_PORT_NULL;
    if (texture && _storage[slot] != storage) {
        right = IOSurfaceCreateMachPort(storage);
        if (!MACH_PORT_VALID(right)) return WCEmbedFallback;
        frame->packet.right.name = right;
        frame->packet.right.disposition = MACH_MSG_TYPE_COPY_SEND;
    }
    frame->packet.generation = _generation;
    mach_msg_size_t size = WCFramePrefix + count * sizeof(WCCover);
    bool sent = WCSend(_host, &frame->packet, size, WCSendTimeout);
    if (right) mach_port_deallocate(mach_task_self(), right);
    if (!sent) {
        [self disconnect];
        // Do not turn a disconnected layout into a new texture submission.
        return texture ? WCEmbedFallback : WCEmbedCancelled;
    }
    // After enqueue, even a host timeout cannot authorize another GL write.
    int result = [self waitForFrame:slot];
    if (result == WCEmbedFatal) [self disconnect];
    if (result == WCEmbedFallback && texture) [self forget:slot];
    if (result == WCEmbedPresented && right) {
        [self forget:slot];
        _storage[slot] = (IOSurfaceRef)CFRetain(storage);
    }
    return result;
}

- (void)hide:(uint32_t)slot {
    if (!_host || slot >= WCSlots) return;
    WCPacket hide = { .header.msgh_id = WCHide, .slot = slot };
    if (!WCSend(_host, &hide, sizeof(hide), WCSendTimeout)) [self disconnect];
    [self forget:slot];
}
@end

void *wc_embed_open(const char *endpoint, const char *url) {
    @autoreleasepool {
        WCMetalProducer *producer = [WCMetalProducer new];
        if (![producer connect:endpoint url:url]) return NULL;
        return (__bridge_retained void *)producer;
    }
}

bool wc_embed_pump(void *producer) {
    @autoreleasepool { return [(__bridge WCMetalProducer *)producer pump]; }
}

const char *wc_embed_geometry(void *producer) {
    WCMetalProducer *sender = (__bridge WCMetalProducer *)producer;
    return sender.geometry.bytes;
}

uint64_t wc_embed_geometry_generation(void *producer, uint32_t *binding) {
    WCMetalProducer *sender = (__bridge WCMetalProducer *)producer;
    *binding = sender.binding;
    return sender.generation;
}

int wc_embed_present(void *producer, uint32_t slot, void *texture, bool premultiplied,
                     double x, double y, double width, double height,
                     double clipX, double clipY, double clipWidth, double clipHeight, double radius,
                     const WCCover *covers, uint32_t count) {
    @autoreleasepool {
        if (count > WCMaxCovers || (count && !covers)) return WCEmbedFallback;
        WCFramePacket frame;
        frame.packet = (WCPacket){ .header.msgh_id = WCFrame, .slot = slot,
                                    .value = texture ? premultiplied : WCFrameLayout };
        frame.frame = CGRectMake(x, y, width, height);
        frame.clip = CGRectMake(clipX, clipY, clipWidth, clipHeight);
        frame.radius = radius;
        if (count) memcpy(frame.covers, covers, count * sizeof(WCCover));
        return [(__bridge WCMetalProducer *)producer sendFrame:&frame texture:(__bridge id<MTLTexture>)texture count:count];
    }
}

void wc_embed_hide(void *producer, uint32_t slot) {
    @autoreleasepool { [(__bridge WCMetalProducer *)producer hide:slot]; }
}

void wc_embed_close(void *producer) {
    @autoreleasepool { (void)(__bridge_transfer WCMetalProducer *)producer; }
}
