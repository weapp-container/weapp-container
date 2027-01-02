#define WC_METAL_TRANSPORT_INTERNAL
#import "metal_transport.h"
#include <limits.h>
#include <math.h>
#include <stdlib.h>

enum { WCMaxPeers = 16 };

// Dispatch owns a monitored right until cancellation completes, not merely
// until the last event handler returns. The blocks never retain the server.
static dispatch_source_t WCReadSource(mach_port_t port, dispatch_block_t handler) {
    dispatch_source_t source = dispatch_source_create(DISPATCH_SOURCE_TYPE_MACH_RECV, port, 0,
                                                       dispatch_get_main_queue());
    if (!source) {
        WCDropReceive(port);
        return nil;
    }
    dispatch_source_set_event_handler(source, handler);
    dispatch_source_set_cancel_handler(source, ^{ WCDropReceive(port); });
    dispatch_resume(source);
    return source;
}

// A peer has a private FIFO in each direction. Never key a storage cache by
// URL alone: the same address may be reused by a subsequent simulator.
@interface WCMetalPeer : NSObject {
@public
    NSURL *url;
    audit_token_t identity;
    mach_port_t producer;
    dispatch_source_t input, death;
    uint64_t generation, inFlight;
    uint32_t binding;
    NSData *geometry;
    id<MTLTexture> textures[WCSlots];
}
- (void)invalidate;
@end

@implementation WCMetalPeer
- (void)invalidate {
    if (input) dispatch_source_cancel(input);
    if (death) dispatch_source_cancel(death);
}
- (void)dealloc {
    [self invalidate];
    if (!death && producer) mach_port_deallocate(mach_task_self(), producer);
}
@end

static id<MTLTexture> WCImport(id<MTLDevice> device, mach_port_t right) {
    IOSurfaceRef storage = IOSurfaceLookupFromMachPort(right);
    if (!storage) return nil;
    size_t width = IOSurfaceGetWidth(storage), height = IOSurfaceGetHeight(storage);
    size_t stride = IOSurfaceGetBytesPerRow(storage);
    id<MTLTexture> texture = nil;
    // Match the single-plane, bounded default attachment allocated by CGL.
    if (width && width <= 2048 && height && height <= 2048 && !IOSurfaceGetPlaneCount(storage) &&
        IOSurfaceGetPixelFormat(storage) == 'BGRA' && IOSurfaceGetBytesPerElement(storage) == 4 &&
        stride >= width * 4 && stride <= IOSurfaceGetAllocSize(storage) / height) {
        MTLTextureDescriptor *descriptor = [MTLTextureDescriptor
            texture2DDescriptorWithPixelFormat:MTLPixelFormatBGRA8Unorm width:width height:height mipmapped:NO];
        descriptor.usage = MTLTextureUsageShaderRead;
        texture = [device newTextureWithDescriptor:descriptor iosurface:storage plane:0];
    }
    CFRelease(storage);
    return texture;
}

static BOOL WCPlacementRect(CGRect rect) {
    return fabs(rect.origin.x) <= 65536 && fabs(rect.origin.y) <= 65536 &&
           rect.size.width > 0 && rect.size.width <= 16384 &&
           rect.size.height > 0 && rect.size.height <= 16384;
}

@interface WCMetalServer () {
    char _simulator[PATH_MAX];
    dispatch_source_t _listener;
    NSMutableDictionary<NSURL *, WCMetalPeer *> *_peers;
    id<MTLDevice> _device;
    WCGeometryPacket _outgoing;
}
@end

@implementation WCMetalServer
- (instancetype)initWithSimulatorPath:(NSString *)path {
    self = [super init];
    if (!self || !path.isAbsolutePath || !realpath(path.fileSystemRepresentation, _simulator)) return nil;
    _device = MTLCreateSystemDefaultDevice();
    if (!_device) return nil;
    _peers = [NSMutableDictionary dictionary];
    _endpoint = [NSString stringWithFormat:@WC_SERVICE_PREFIX "%d.%@", getpid(), NSUUID.UUID.UUIDString];
    mach_port_t service = MACH_PORT_NULL;
    if (bootstrap_check_in(bootstrap_port, _endpoint.UTF8String, &service) != BOOTSTRAP_SUCCESS) return nil;
    __weak WCMetalServer *server = self;
    _listener = WCReadSource(service, ^{ [server receive:service peer:nil]; });
    if (!_listener) return nil;
    return self;
}

- (void)hideSlot:(uint32_t)slot peer:(WCMetalPeer *)peer {
    if (!peer->textures[slot]) return;
    peer->textures[slot] = nil;
    if (_hide) _hide(peer->url, slot);
}

- (void)retire:(WCMetalPeer *)peer {
    if (!peer || _peers[peer->url] != peer) return;
    // Revoke even when an enumeration or autorelease pool still owns peer.
    [peer invalidate];
    [_peers removeObjectForKey:peer->url];
    for (uint32_t slot = 0; slot < WCSlots; ++slot) [self hideSlot:slot peer:peer];
}

- (void)close {
    if (!_listener) return;
    dispatch_source_cancel(_listener);
    _listener = nil;
    for (WCMetalPeer *peer in _peers.allValues) [self retire:peer];
    _present = nil;
    _hide = nil;
}

- (void)dealloc {
    if (_listener) dispatch_source_cancel(_listener);
    for (NSURL *url in _peers) [_peers[url] invalidate];
}

- (void)accept:(WCPacket *)hello token:(audit_token_t)token {
    if (hello->header.msgh_id != WCHello || hello->header.msgh_size != sizeof(*hello) ||
        !hello->right.name || !hello->value || hello->value > UINT16_MAX ||
        !WCMatchesProcess(token, audit_token_to_pid(token), _simulator)) return;
    NSURL *url = [NSURL URLWithString:[NSString stringWithFormat:@"http://127.0.0.1:%u/", hello->value]];
    WCMetalPeer *previous = _peers[url];
    if (previous) {
        if (WCLive(previous->producer)) return;
        [self retire:previous];
    }
    if (_peers.count >= WCMaxPeers) return;

    WCMetalPeer *peer = [WCMetalPeer new];
    peer->url = url;
    peer->binding = 1;
    peer->identity = token;
    mach_port_t producer = peer->producer = WCTakeRight(hello);
    peer->death = dispatch_source_create(DISPATCH_SOURCE_TYPE_MACH_SEND, producer, DISPATCH_MACH_SEND_DEAD,
                                          dispatch_get_main_queue());
    if (!peer->death) return;
    __weak WCMetalServer *server = self;
    __weak WCMetalPeer *client = peer;
    dispatch_source_set_event_handler(peer->death, ^{ [server retire:client]; });
    dispatch_source_set_cancel_handler(peer->death, ^{ mach_port_deallocate(mach_task_self(), producer); });
    dispatch_resume(peer->death);

    mach_port_t inbox = MACH_PORT_NULL;
    if (mach_port_allocate(mach_task_self(), MACH_PORT_RIGHT_RECEIVE, &inbox) != KERN_SUCCESS) return;
    peer->input = WCReadSource(inbox, ^{
        WCMetalPeer *live = client;
        if (live) [server receive:inbox peer:live];
    });
    if (!peer->input) return;
    WCPacket welcome = { .header.msgh_id = WCWelcome, .value = hello->value, .slot = WCLayerCapability,
        .right = { .name = inbox, .disposition = MACH_MSG_TYPE_MAKE_SEND } };
    if (WCSend(producer, &welcome, sizeof(welcome), 0)) _peers[url] = peer;
}

// At most one update occupies the producer's queue. If it stops pumping,
// retain only the latest geometry and leave space for a synchronous fence.
- (BOOL)pushGeometry:(WCMetalPeer *)peer {
    if (peer->inFlight) return YES;
    uint32_t length = (uint32_t)peer->geometry.length;
    _outgoing.packet = (WCPacket){ .header.msgh_id = WCGeometry, .generation = peer->generation,
                                   .slot = peer->binding, .value = length };
    memcpy(_outgoing.json, peer->geometry.bytes, length);
    memset(_outgoing.json + length, 0, round_msg(length) - length);
    if (!WCSend(peer->producer, &_outgoing.packet, sizeof(WCPacket) + round_msg(length), 0)) return NO;
    peer->inFlight = peer->generation;
    return YES;
}

- (BOOL)sendGeometry:(NSData *)json forURL:(NSURL *)url resetBinding:(BOOL)reset {
    WCMetalPeer *peer = _peers[url];
    if (!peer || !json.length || json.length > WCMaxJSON || memchr(json.bytes, 0, json.length)) return NO;
    // Coalescing can skip arbitrary layout generations, including the empty
    // message on detach. Carry that ownership boundary on every later update.
    if (reset) {
        if (++peer->binding == 0) peer->binding = 1;
    } else if ([json isEqualToData:peer->geometry]) return YES;
    peer->geometry = [json copy];
    // Invalidate frames immediately, even while an older update is in flight.
    ++peer->generation;
    if ([self pushGeometry:peer]) return YES;
    [self retire:peer];
    return NO;
}

- (uint32_t)draw:(WCFramePacket *)frame peer:(WCMetalPeer *)peer count:(uint32_t)count {
    WCPacket *packet = &frame->packet;
    if (!peer->generation || peer->inFlight || packet->generation != peer->generation) return WCEmbedCancelled;
    uint32_t slot = packet->slot;
    if (_present && WCPlacementRect(frame->frame) && WCPlacementRect(frame->clip) &&
        frame->radius >= 0 && frame->radius <= 8192) {
        if (packet->value == WCFrameLayout) {
            return peer->textures[slot] && _present(peer->url, slot, nil, NO, frame->frame, frame->clip,
                frame->radius, frame->covers, count) ? WCEmbedPresented : WCEmbedFallback;
        }
        id<MTLTexture> texture = packet->right.name ? WCImport(_device, packet->right.name) : peer->textures[slot];
        if (texture && _present(peer->url, slot, texture, packet->value, frame->frame, frame->clip,
                                frame->radius, frame->covers, count)) {
            peer->textures[slot] = texture;
            return WCEmbedPresented;
        }
    }
    [self hideSlot:slot peer:peer];
    return WCEmbedFallback;
}

- (BOOL)handle:(WCFramePacket *)message peer:(WCMetalPeer *)peer {
    WCPacket *packet = &message->packet;
    if (packet->header.msgh_id == WCFrame) {
        mach_msg_size_t size = packet->header.msgh_size;
        if (size < WCFramePrefix || size > sizeof(*message) || (size - WCFramePrefix) % sizeof(WCCover) ||
            packet->slot >= WCSlots || packet->value > WCFrameLayout ||
            (packet->value == WCFrameLayout && packet->right.name)) return NO;
        uint32_t count = (size - WCFramePrefix) / sizeof(WCCover);
        uint32_t result = [self draw:message peer:peer count:count];
        // present returned only after the GPU stopped sampling this storage.
        WCPacket ack = { .header.msgh_id = WCFrameAck, .generation = packet->generation,
                         .slot = packet->slot, .value = result };
        return WCSend(peer->producer, &ack, sizeof(ack), 0);
    }
    if (packet->header.msgh_size != sizeof(*packet) || packet->right.name) return NO;
    if (packet->header.msgh_id == WCGeometryAck && peer->inFlight && packet->generation == peer->inFlight) {
        peer->inFlight = 0;
        return packet->generation == peer->generation || [self pushGeometry:peer];
    }
    if (packet->header.msgh_id == WCHide && packet->slot < WCSlots) {
        // A hide retires the last success on this FIFO even if layout changed.
        [self hideSlot:packet->slot peer:peer];
        return YES;
    }
    return NO;
}

- (void)receive:(mach_port_t)port peer:(WCMetalPeer *)peer {
    // Bound work per main-queue turn, including malformed bootstrap traffic.
    for (unsigned n = 0; n < 8 && _listener; ++n) {
        if (peer && _peers[peer->url] != peer) return;
        struct {
            WCFramePacket message;
            mach_msg_audit_trailer_t trailer;
        } buffer;
        audit_token_t token;
        WCPacket *packet = &buffer.message.packet;
        mach_msg_return_t result = WCReceive(port, packet, sizeof(buffer), 0, &token);
        if (result == MACH_RCV_TIMED_OUT) return;
        if (result != MACH_MSG_SUCCESS) {
            if (peer) [self retire:peer];
            return;
        }
        BOOL keep = YES;
        if (!peer) [self accept:packet token:token];
        else keep = !memcmp(&token, &peer->identity, sizeof(token)) && [self handle:&buffer.message peer:peer];
        mach_msg_destroy(&packet->header);
        if (!keep) {
            [self retire:peer];
            return;
        }
    }
}
@end
