#pragma once

#import <CoreGraphics/CoreGraphics.h>
#import <Foundation/Foundation.h>

typedef struct {
    int foreground;
    CGFloat pointSize;
} ReaderTextStyle;

// The target uses top-left image pixel coordinates and may be outside the crop.
// The background and returned foreground use 0xRRGGBB sRGB. When no readable
// nearby color is found, the foreground falls back to black or white.
// Run off the main thread. A successful estimate yields a size of 11–23 points.
BOOL zj_analyze_reader_text(CGImageRef image, CGFloat pixelsPerPoint, CGRect targetRectInImagePixels,
                            int backgroundRGB, ReaderTextStyle *style);
