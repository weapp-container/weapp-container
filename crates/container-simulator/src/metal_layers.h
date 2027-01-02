#pragma once

#include <stdint.h>

// Shared by the simulator and native compositor. Top-left viewport points,
// straight sRGB components in [0, 1], back to front. No guest pixel data.
enum { WCMaxCovers = 8 };
typedef struct {
    double x, y, width, height;
    float color[4];
} WCCover;
