#pragma once

#include "metal_layers.h"
#include <stddef.h>
#include <stdbool.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

// The simulator owns the producer on its GL thread. Geometry is immutable
// until the next pump, including while a frame waits for GPU completion.
void *wc_embed_open(const char *endpoint, const char *url);
bool wc_embed_pump(void *producer);
const char *wc_embed_geometry(void *producer);
uint64_t wc_embed_geometry_generation(void *producer, uint32_t *binding);

enum {
    WCEmbedFatal = -1,     // No fence: stop before another guest write.
    WCEmbedFallback = 0,   // No outstanding read; the bitmap path is safe.
    WCEmbedPresented = 1,
    WCEmbedCancelled = 2,  // Placement superseded; wait for the next pump.
};
int wc_embed_present(void *producer, uint32_t slot, void *texture, bool premultiplied,
                     double x, double y, double width, double height,
                     double clipX, double clipY, double clipWidth, double clipHeight, double radius,
                     const WCCover *covers, uint32_t count);
void wc_embed_hide(void *producer, uint32_t slot);
void wc_embed_close(void *producer);

#ifdef __cplusplus
}
#endif

#ifdef __OBJC__
#import <CoreGraphics/CoreGraphics.h>
#import <Foundation/Foundation.h>
#import <Metal/Metal.h>

// Configure before publishing endpoint. Thereafter the host API and callbacks
// run on the main queue. present must finish all GPU reads even on failure.
@interface WCMetalServer : NSObject
- (instancetype)init NS_UNAVAILABLE;
- (instancetype)initWithSimulatorPath:(NSString *)path;
@property(nonatomic, readonly) NSString *endpoint;
@property(nonatomic, copy) BOOL (^present)(NSURL *url, uint32_t slot, id<MTLTexture> texture,
                                          BOOL premultiplied, CGRect frame, CGRect clip, CGFloat radius,
                                          const WCCover *covers, uint32_t count);
@property(nonatomic, copy) void (^hide)(NSURL *url, uint32_t slot);
- (BOOL)sendGeometry:(NSData *)json forURL:(NSURL *)url resetBinding:(BOOL)reset;
- (void)close;
@end
#endif

#ifdef WC_METAL_TRANSPORT_INTERNAL
#import <IOSurface/IOSurface.h>
#include <bsm/libbsm.h>
#include <libproc.h>
#include <mach/mach.h>
#include <servers/bootstrap.h>
#include <string.h>
#include <unistd.h>

// Only Hello uses the bootstrap service. Hello and Welcome exchange private
// receive queues (as send rights); a new pair is a new session, even for the
// same PID and URL. Each producer has at most one frame in flight.
#define WC_SERVICE_PREFIX "dev.eta.weapp."
enum { WCSlots = 4, WCMaxJSON = 65536 };
enum {
    WCHello = 0x57430100, WCWelcome, WCGeometry, WCGeometryAck, WCFrame, WCFrameAck, WCHide,
};

typedef struct {
    mach_msg_header_t header;
    mach_msg_body_t body;
    mach_msg_port_descriptor_t right; // One send right if complex; otherwise empty.
    uint64_t generation;
    uint32_t slot;  // Layer index, binding epoch (geometry), or capabilities (welcome).
    uint32_t value; // HTTP port, geometry length, frame flags, or frame result.
} WCPacket;

typedef struct {
    WCPacket packet;
    CGRect frame, clip;
    CGFloat radius;
    WCCover covers[WCMaxCovers];
} WCFramePacket;

// Keep the original fixed-size prefix for peers without the layer capability.
// Only the live covers travel on the wire. A relayout never carries a right
// or grants permission to sample a retained IOSurface.
enum {
    WCFramePrefix = offsetof(WCFramePacket, covers),
    WCFrameLayout = 2,
    WCLayerCapability = 1,
};

typedef struct {
    WCPacket packet;
    uint8_t json[WCMaxJSON];
} WCGeometryPacket;

static inline bool WCMatchesProcess(audit_token_t token, pid_t pid, const char *executable) {
    if (pid <= 0 || audit_token_to_pid(token) != pid || audit_token_to_euid(token) != geteuid() ||
        audit_token_to_ruid(token) != getuid()) return false;
    // Pin the path check to the kernel's process incarnation, not a reusable PID.
    if (@available(macOS 11.0, *)) {
        char path[PROC_PIDPATHINFO_MAXSIZE];
        return proc_pidpath_audittoken(&token, path, sizeof(path)) > 0 && !strcmp(path, executable);
    }
    return false;
}

static inline bool WCLive(mach_port_t port) {
    mach_port_type_t type;
    return MACH_PORT_VALID(port) && mach_port_type(mach_task_self(), port, &type) == KERN_SUCCESS &&
           (type & MACH_PORT_TYPE_SEND);
}

static inline void WCDropReceive(mach_port_t port) {
    mach_port_mod_refs(mach_task_self(), port, MACH_PORT_RIGHT_RECEIVE, -1);
}

static inline mach_port_t WCTakeRight(WCPacket *packet) {
    mach_port_t right = packet->right.name;
    packet->right.name = MACH_PORT_NULL;
    return right;
}

// The sender retains both its destination and any attached right. A timed-out
// send can return extra references via Mach's pseudo-receive; destroy those too.
static inline bool WCSend(mach_port_t destination, WCPacket *packet, mach_msg_size_t size,
                          mach_msg_timeout_t timeout) {
    packet->header.msgh_bits = MACH_MSGH_BITS(MACH_MSG_TYPE_COPY_SEND, 0);
    packet->header.msgh_remote_port = destination;
    packet->header.msgh_size = size;
    if (packet->right.name) {
        packet->header.msgh_bits |= MACH_MSGH_BITS_COMPLEX;
        packet->body.msgh_descriptor_count = 1;
        packet->right.type = MACH_MSG_PORT_DESCRIPTOR;
    }
    mach_msg_return_t result = mach_msg(&packet->header, MACH_SEND_MSG | MACH_SEND_TIMEOUT,
                                        size, 0, MACH_PORT_NULL, timeout, MACH_PORT_NULL);
    if (result == MACH_SEND_TIMED_OUT || result == MACH_SEND_INTERRUPTED || result == MACH_SEND_INVALID_DEST)
        mach_msg_destroy(&packet->header);
    return result == MACH_MSG_SUCCESS;
}

// All callers provide a buffer with trailer space and destroy every successful
// receive after taking ownership of any expected capability. No MACH_RCV_LARGE:
// oversized traffic must be discarded rather than wedging the receive queue.
static inline mach_msg_return_t WCReceive(mach_port_t port, WCPacket *packet, mach_msg_size_t capacity,
                                          mach_msg_timeout_t timeout, audit_token_t *token) {
    mach_msg_header_t *header = &packet->header;
    mach_msg_return_t result = mach_msg(header, MACH_RCV_MSG | MACH_RCV_TIMEOUT |
        MACH_RCV_TRAILER_TYPE(MACH_MSG_TRAILER_FORMAT_0) | MACH_RCV_TRAILER_ELEMENTS(MACH_RCV_TRAILER_AUDIT),
        0, capacity, port, timeout, MACH_PORT_NULL);
    if (result != MACH_MSG_SUCCESS) {
        if ((result & ~MACH_MSG_MASK) == MACH_RCV_BODY_ERROR) mach_msg_destroy(header);
        return result;
    }
    mach_msg_size_t size = header->msgh_size;
    if (size < sizeof(*packet) || size > capacity - sizeof(mach_msg_audit_trailer_t) ||
        size != round_msg(size) || header->msgh_remote_port != MACH_PORT_NULL) goto invalid;
    if (header->msgh_bits & MACH_MSGH_BITS_COMPLEX) {
        if (packet->body.msgh_descriptor_count != 1 || packet->right.type != MACH_MSG_PORT_DESCRIPTOR ||
            packet->right.disposition != MACH_MSG_TYPE_PORT_SEND || !MACH_PORT_VALID(packet->right.name))
            goto invalid;
    } else if (packet->body.msgh_descriptor_count || packet->right.name) {
        goto invalid; // An inline integer is never a right in this task.
    }
    const mach_msg_audit_trailer_t *trailer = (const void *)((const uint8_t *)header + size);
    if (trailer->msgh_trailer_type != MACH_MSG_TRAILER_FORMAT_0 ||
        trailer->msgh_trailer_size != sizeof(*trailer)) goto invalid;
    *token = trailer->msgh_audit;
    return MACH_MSG_SUCCESS;
invalid:
    mach_msg_destroy(header);
    return MACH_RCV_INVALID_DATA;
}
#endif
