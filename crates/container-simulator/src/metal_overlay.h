#pragma once

#import <AppKit/AppKit.h>
#import <Metal/Metal.h>
#import <WebKit/WebKit.h>
#import "metal_layers.h"

enum { WCSlotCount = 4 };
extern NSString *const WCMessageName;
void WCError(NSString *operation, NSError *error);
NSString *WCHost(NSString *host);
BOOL WCIsGeometryMessage(WKScriptMessage *message, WKWebView *view, NSURL *preview);
NSData *WCGeometryPayload(id body, BOOL nulTerminated);

// Main-thread, click-through compositor. The caller may reuse the shared
// source texture immediately after present returns, even on draw failure.
@interface WCMetalOverlay : NSView
- (BOOL)hasPresentedLayer;
- (void)hide:(uint32_t)slot;
- (void)hideAll;
// A nil texture only relayouts this slot's last drawable. On NO, the caller
// must present a fresh frame or hide the slot.
- (BOOL)present:(id<MTLTexture>)texture slot:(uint32_t)slot premultiplied:(BOOL)premultiplied
          frame:(CGRect)frame clip:(CGRect)clip radius:(CGFloat)radius
         covers:(const WCCover *)covers count:(uint32_t)count;
@end
