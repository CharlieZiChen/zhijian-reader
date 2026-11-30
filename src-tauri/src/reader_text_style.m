#import "reader_text_style.h"
#import <Vision/Vision.h>
#include <math.h>

enum { MaxNearbyLines = 5, ColorBucketCount = 512 };

typedef struct {
    CGRect bounds;
    CGFloat distance;
} NearbyLine;

typedef struct {
    unsigned int count;
    unsigned int red;
    unsigned int green;
    unsigned int blue;
} ColorBucket;

static double linearChannel(int channel) {
    double value = channel / 255.0;
    return value <= 0.04045 ? value / 12.92 : pow((value + 0.055) / 1.055, 2.4);
}

static double luminance(int rgb) {
    return 0.2126 * linearChannel((rgb >> 16) & 255)
        + 0.7152 * linearChannel((rgb >> 8) & 255)
        + 0.0722 * linearChannel(rgb & 255);
}

static double contrast(double first, double second) {
    return (fmax(first, second) + 0.05) / (fmin(first, second) + 0.05);
}

static int bucketColor(ColorBucket bucket) {
    return (int)(((bucket.red / bucket.count) << 16)
        | ((bucket.green / bucket.count) << 8) | (bucket.blue / bucket.count));
}

static unsigned int colorIndex(const uint8_t *pixel) {
    return ((pixel[0] >> 5) << 6) | ((pixel[1] >> 5) << 3) | (pixel[2] >> 5);
}

static void countColors(const uint8_t *pixels, size_t stride, CGRect bounds, ColorBucket *buckets) {
    for (size_t y = (size_t)CGRectGetMinY(bounds); y < (size_t)CGRectGetMaxY(bounds); y++) {
        for (size_t x = (size_t)CGRectGetMinX(bounds); x < (size_t)CGRectGetMaxX(bounds); x++) {
            const uint8_t *pixel = pixels + y * stride + x * 4;
            if (pixel[3] < 250) {
                continue;
            }
            ColorBucket *bucket = &buckets[colorIndex(pixel)];
            bucket->count++;
            bucket->red += pixel[0];
            bucket->green += pixel[1];
            bucket->blue += pixel[2];
        }
    }
}

static CGFloat measureInkHeight(const uint8_t *pixels, size_t stride, CGRect bounds, const BOOL *inkColors) {
    size_t minRowInk = (size_t)fmax(2.0, ceil(CGRectGetWidth(bounds) * 0.015));
    size_t firstInkRow = (size_t)CGRectGetMaxY(bounds), lastInkRow = 0;
    for (size_t y = (size_t)CGRectGetMinY(bounds); y < (size_t)CGRectGetMaxY(bounds); y++) {
        size_t rowInk = 0;
        for (size_t x = (size_t)CGRectGetMinX(bounds); x < (size_t)CGRectGetMaxX(bounds); x++) {
            const uint8_t *pixel = pixels + y * stride + x * 4;
            rowInk += pixel[3] >= 250 && inkColors[colorIndex(pixel)];
        }
        if (rowInk >= minRowInk) {
            firstInkRow = MIN(firstInkRow, y);
            lastInkRow = y;
        }
    }
    return lastInkRow >= firstInkRow ? (CGFloat)(lastInkRow - firstInkRow + 1) : 0.0;
}

static int lineForeground(CGImageRef image, CGRect line, CGFloat scale, int backdrop, CGFloat *inkHeight) {
    double backdropLuma = luminance(backdrop);
    int fallback = contrast(backdropLuma, 0.0) >= contrast(backdropLuma, 1.0) ? 0 : 0xffffff;
    size_t width = CGImageGetWidth(image), height = CGImageGetHeight(image);
    CGRect imageBounds = CGRectMake(0, 0, width, height);
    CGColorSpaceRef space = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
    if (space == NULL) {
        return fallback;
    }
    CGContextRef bitmap = CGBitmapContextCreate(NULL, width, height, 8, 0, space,
                                                kCGImageAlphaPremultipliedLast | kCGBitmapByteOrder32Big);
    CGColorSpaceRelease(space);
    if (bitmap == NULL) {
        return fallback;
    }
    CGContextDrawImage(bitmap, imageBounds, image);

    CGRect ink = CGRectIntersection(imageBounds, CGRectIntegral(line));
    CGRect neighborhood = CGRectIntersection(imageBounds, CGRectIntegral(CGRectInset(line, -scale, -2 * scale)));
    ColorBucket surface[ColorBucketCount] = {0};
    ColorBucket letters[ColorBucketCount] = {0};
    const uint8_t *pixels = CGBitmapContextGetData(bitmap);
    size_t stride = CGBitmapContextGetBytesPerRow(bitmap);
    countColors(pixels, stride, neighborhood, surface);
    countColors(pixels, stride, ink, letters);

    ColorBucket background = {0};
    for (size_t i = 0; i < ColorBucketCount; i++) {
        if (surface[i].count > background.count) {
            background = surface[i];
        }
    }
    double area = CGRectGetWidth(neighborhood) * CGRectGetHeight(neighborhood);
    if (background.count < area * 0.38) {
        CGContextRelease(bitmap);
        return fallback;
    }

    double lineBackgroundLuma = luminance(bucketColor(background));
    double minCount = fmax(5.0, CGRectGetWidth(ink) * CGRectGetHeight(ink) * 0.015);
    int foreground = fallback;
    double bestScore = 0.0;
    BOOL inkColors[ColorBucketCount] = {0};
    for (size_t i = 0; i < ColorBucketCount; i++) {
        if (letters[i].count < minCount) {
            continue;
        }
        int candidate = bucketColor(letters[i]);
        double candidateLuma = luminance(candidate);
        double lineContrast = contrast(candidateLuma, lineBackgroundLuma);
        inkColors[i] = lineContrast >= 1.6;
        if (lineContrast < 2.4 || contrast(candidateLuma, backdropLuma) < 4.5) {
            continue;
        }
        // Prefer repeated stroke colors with a strong contrast over faint anti-aliased edges.
        double score = lineContrast * sqrt(letters[i].count);
        if (score > bestScore) {
            foreground = candidate;
            bestScore = score;
        }
    }
    *inkHeight = measureInkHeight(pixels, stride, ink, inkColors);
    CGContextRelease(bitmap);
    return foreground;
}

static CGFloat medianLineHeight(const NearbyLine *nearby, size_t count) {
    CGFloat closestHeight = CGRectGetHeight(nearby[0].bounds);
    CGFloat heights[MaxNearbyLines] = {closestHeight};
    size_t used = 1;
    for (size_t i = 1; i < count; i++) {
        CGFloat height = CGRectGetHeight(nearby[i].bounds);
        if (nearby[i].distance > nearby[0].distance + 24.0
            || height < closestHeight * 0.75 || height > closestHeight * 1.3) {
            continue;
        }
        size_t index = used++;
        while (index > 0 && height < heights[index - 1]) {
            heights[index] = heights[index - 1];
            index--;
        }
        heights[index] = height;
    }
    return (heights[used / 2] + heights[(used - 1) / 2]) / 2.0;
}

BOOL zj_analyze_reader_text(CGImageRef image, CGFloat pixelsPerPoint, CGRect targetRectInImagePixels,
                            int backgroundRGB, ReaderTextStyle *style) {
    if (image == NULL || style == NULL || !isfinite(pixelsPerPoint) || pixelsPerPoint <= 0
        || CGRectIsEmpty(targetRectInImagePixels) || backgroundRGB < 0 || backgroundRGB > 0xffffff) {
        return NO;
    }
    size_t width = CGImageGetWidth(image), height = CGImageGetHeight(image);
    if (width < 20 || height < 12 || width > 4096 || height > 1024) {
        return NO;
    }

    @autoreleasepool {
        VNRecognizeTextRequest *request = [VNRecognizeTextRequest new];
        request.recognitionLevel = VNRequestTextRecognitionLevelAccurate;
        request.usesLanguageCorrection = NO;
        request.automaticallyDetectsLanguage = YES;
        request.minimumTextHeight = (float)fmin(1.0, 6.0 * pixelsPerPoint / height);
        VNImageRequestHandler *handler = [[VNImageRequestHandler alloc] initWithCGImage:image options:@{}];
        if (![handler performRequests:@[request] error:nil]) {
            return NO;
        }

        NearbyLine nearby[MaxNearbyLines];
        size_t count = 0;
        CGRect imageBounds = CGRectMake(0, 0, width, height);
        for (VNRecognizedTextObservation *observation in request.results) {
            CGRect box = observation.boundingBox;
            CGRect line = CGRectIntersection(imageBounds, CGRectMake(CGRectGetMinX(box) * width,
                (1.0 - CGRectGetMaxY(box)) * height, CGRectGetWidth(box) * width, CGRectGetHeight(box) * height));
            CGFloat inkHeight = CGRectGetHeight(line) / pixelsPerPoint;
            if (CGRectIsEmpty(line) || observation.confidence < 0.45 || inkHeight < 7.0 || inkHeight > 50.0
                || CGRectGetWidth(line) < fmax(16.0 * pixelsPerPoint, CGRectGetHeight(line) * 1.4)) {
                continue;
            }
            CGFloat dx = fmax(0.0, fmax(CGRectGetMinX(targetRectInImagePixels) - CGRectGetMaxX(line),
                                       CGRectGetMinX(line) - CGRectGetMaxX(targetRectInImagePixels)));
            CGFloat dy = fmax(0.0, fmax(CGRectGetMinY(targetRectInImagePixels) - CGRectGetMaxY(line),
                                       CGRectGetMinY(line) - CGRectGetMaxY(targetRectInImagePixels)));
            CGFloat distance = (dy + 0.5 * dx) / pixelsPerPoint;
            if (distance > 65.0) {
                continue;
            }
            CGFloat score = distance + (1.0 - observation.confidence) * 10.0 + fmax(0.0, inkHeight - 20.0) * 0.5;
            size_t index = count;
            if (index == MaxNearbyLines) {
                if (score >= nearby[index - 1].distance) {
                    continue;
                }
                index--;
            } else {
                count++;
            }
            while (index > 0 && score < nearby[index - 1].distance) {
                nearby[index] = nearby[index - 1];
                index--;
            }
            nearby[index] = (NearbyLine){line, score};
        }
        if (count == 0) {
            return NO;
        }
        CGFloat inkHeight = 0;
        style->foreground = lineForeground(image, nearby[0].bounds, pixelsPerPoint, backgroundRGB, &inkHeight);
        // Scale the visible glyph height toward the font's em box. OCR bounds
        // provide an approximate size when the crop has no clean ink mask.
        CGFloat fontHeight = inkHeight >= 6.0 * pixelsPerPoint ? inkHeight / 0.89 : medianLineHeight(nearby, count);
        style->pointSize = fmax(11.0, fmin(23.0, round(fontHeight / pixelsPerPoint)));
        return YES;
    }
}
