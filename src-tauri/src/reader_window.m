#import <AppKit/AppKit.h>
#import <CoreGraphics/CoreGraphics.h>
#import <ScreenCaptureKit/ScreenCaptureKit.h>
#import <objc/runtime.h>

typedef NS_ENUM(int, ReaderMode) {
    ReaderModeNormal = 0,
    ReaderModeImmersive = 1,
    ReaderModeCompact = 2,
};

typedef NS_ENUM(NSInteger, CompactVisibility) {
    CompactVisible,
    CompactHiddenTemporarily,
    CompactHiddenUntilToggled,
};

typedef void (*SampleCompletion)(void *, int);
static const CGFloat compactHeight = 30.0;
static const CGFloat compactMinimumWidth = 220.0;
static const CGFloat compactMaximumWidth = 800.0;
static const CGFloat compactInitialWidth = 440.0;
static const char readerWindowStateKey = 0;

@interface ReaderWindowState : NSObject
@property ReaderMode mode;
@property NSWindowStyleMask normalStyle;
@property NSWindowCollectionBehavior normalCollectionBehavior;
@property NSWindowLevel normalLevel;
@property NSSize normalMinSize;
@property NSSize normalMaxSize;
@property BOOL normalShadow;
@property NSRect readerFrame;
@property NSRect compactFrame;
@property CompactVisibility compactVisibility;
@property NSRect hiddenFrame;
@property (strong, nullable) NSTimer *revealTimer;
@property NSUInteger modeRevision;
@property CGDirectDisplayID filterDisplay;
@property CGWindowID filterWindow;
@property (strong, nullable) SCContentFilter *filter;
@end

@implementation ReaderWindowState
@end

static ReaderWindowState *windowState(NSWindow *window) {
    ReaderWindowState *state = objc_getAssociatedObject(window, &readerWindowStateKey);
    if (state == nil) {
        state = [ReaderWindowState new];
        state.normalStyle = window.styleMask;
        state.normalCollectionBehavior = window.collectionBehavior;
        state.normalLevel = window.level;
        state.normalMinSize = window.minSize;
        state.normalMaxSize = window.maxSize;
        state.normalShadow = window.hasShadow;
        objc_setAssociatedObject(window, &readerWindowStateKey, state, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
    }
    return state;
}

static CGFloat clamp(CGFloat value, CGFloat lower, CGFloat upper) {
    return MAX(lower, MIN(value, upper));
}

static NSScreen *screenForFrame(NSRect frame, NSScreen *fallback) {
    NSScreen *best = fallback;
    CGFloat largestIntersection = 0;
    for (NSScreen *screen in NSScreen.screens) {
        NSRect visible = NSIntersectionRect(frame, screen.frame);
        CGFloat area = NSWidth(visible) * NSHeight(visible);
        if (area > largestIntersection) {
            largestIntersection = area;
            best = screen;
        }
    }
    return best ?: NSScreen.mainScreen;
}

static NSRect compactFrameOnScreen(NSRect proposed, NSRect visible) {
    CGFloat maxWidth = MIN(compactMaximumWidth, NSWidth(visible));
    CGFloat minWidth = MIN(compactMinimumWidth, maxWidth);
    CGFloat width = clamp(NSWidth(proposed), minWidth, maxWidth);
    CGFloat x = clamp(NSMinX(proposed), NSMinX(visible), NSMaxX(visible) - width);
    CGFloat y = clamp(NSMinY(proposed), NSMinY(visible), NSMaxY(visible) - compactHeight);
    return NSMakeRect(x, y, width, compactHeight);
}

static void setWindowLimits(NSWindow *window, NSSize minimum, NSSize maximum) {
    // Remove the previous size floor before applying a new fixed height.
    window.minSize = NSZeroSize;
    window.maxSize = maximum;
    window.minSize = minimum;
}

static void setCompactLimits(NSWindow *window, CGFloat availableWidth) {
    CGFloat maxWidth = MIN(compactMaximumWidth, availableWidth);
    CGFloat minWidth = MIN(compactMinimumWidth, maxWidth);
    setWindowLimits(window, NSMakeSize(minWidth, compactHeight), NSMakeSize(maxWidth, compactHeight));
}

static NSRect placeReaderFrame(NSRect frame, NSScreen *fallback, NSSize minimum) {
    NSScreen *sourceScreen = screenForFrame(frame, fallback);
    if (sourceScreen == nil) {
        return frame;
    }
    NSRect visible = sourceScreen.visibleFrame;
    CGFloat width = MAX(minimum.width, MIN(NSWidth(frame), NSWidth(visible)));
    CGFloat height = MAX(minimum.height, MIN(NSHeight(frame), NSHeight(visible)));
    CGFloat x = clamp(NSMinX(frame), NSMinX(visible), NSMaxX(visible) - width);
    CGFloat top = clamp(NSMaxY(frame), NSMinY(visible) + height, NSMaxY(visible));
    return NSMakeRect(x, top - height, width, height);
}

static void cancelCompactReveal(ReaderWindowState *state) {
    [state.revealTimer invalidate];
    state.revealTimer = nil;
}

static void restoreCompactWindow(NSWindow *window, ReaderWindowState *state) {
    cancelCompactReveal(state);
    NSRect frame = state.hiddenFrame;
    NSScreen *screen = screenForFrame(frame, window.screen);
    if (screen != nil && NSIsEmptyRect(NSIntersectionRect(screen.frame, frame))) {
        frame = compactFrameOnScreen(frame, screen.visibleFrame);
    }
    [window setFrame:frame display:NO];
    state.compactVisibility = CompactVisible;
    [window orderFrontRegardless];
}

void zj_handle_reader_hide_shortcut(void *nativeWindow, int permanent, unsigned int seconds) {
    NSWindow *window = (__bridge NSWindow *)nativeWindow;
    ReaderWindowState *state = windowState(window);
    if (state.mode != ReaderModeCompact) {
        return;
    }

    if (state.compactVisibility == CompactHiddenUntilToggled) {
        if (permanent) {
            restoreCompactWindow(window, state);
        }
        return;
    }

    if (state.compactVisibility == CompactVisible) {
        state.hiddenFrame = window.frame;
        state.modeRevision++;
        [window orderOut:nil];
    }
    cancelCompactReveal(state);
    if (permanent) {
        state.compactVisibility = CompactHiddenUntilToggled;
        return;
    }

    state.compactVisibility = CompactHiddenTemporarily;
    __weak NSWindow *weakWindow = window;
    state.revealTimer = [NSTimer timerWithTimeInterval:(NSTimeInterval)seconds repeats:NO
                                                block:^(NSTimer *timer) {
        NSWindow *window = weakWindow;
        if (window == nil) {
            return;
        }
        ReaderWindowState *state = windowState(window);
        if (state.mode == ReaderModeCompact && state.compactVisibility == CompactHiddenTemporarily
            && state.revealTimer == timer) {
            restoreCompactWindow(window, state);
        }
    }];
    [NSRunLoop.mainRunLoop addTimer:state.revealTimer forMode:NSRunLoopCommonModes];
}

int zj_set_reader_window_mode(void *nativeWindow, int requestedMode) {
    NSWindow *window = (__bridge NSWindow *)nativeWindow;
    ReaderWindowState *state = windowState(window);
    if (state.mode == requestedMode) {
        return 0;
    }
    if ((window.styleMask & NSWindowStyleMaskFullScreen) != 0) {
        return 1;
    }

    NSRect oldFrame = window.frame;
    BOOL restoreVisibility = state.mode == ReaderModeCompact
        && state.compactVisibility != CompactVisible;
    if (restoreVisibility) {
        oldFrame = state.hiddenFrame;
    }
    NSScreen *currentScreen = window.screen ?: NSScreen.mainScreen;
    NSWindowStyleMask borderlessStyle = state.normalStyle
        & ~(NSWindowStyleMaskTitled | NSWindowStyleMaskFullSizeContentView);
    if (requestedMode == ReaderModeCompact) {
        NSRect proposed = state.compactFrame;
        if (NSIsEmptyRect(proposed)) {
            proposed = NSMakeRect(NSMinX(oldFrame), NSMaxY(oldFrame) - compactHeight,
                                  compactInitialWidth, compactHeight);
        }
        NSScreen *display = screenForFrame(proposed, currentScreen);
        NSRect visible = display.visibleFrame;
        if (display == nil || NSHeight(visible) < compactHeight || NSWidth(visible) < 100.0) {
            return 3;
        }
        state.readerFrame = oldFrame;
        window.styleMask = borderlessStyle;
        setCompactLimits(window, NSWidth(visible));
        window.collectionBehavior = NSWindowCollectionBehaviorCanJoinAllSpaces
            | NSWindowCollectionBehaviorFullScreenAuxiliary
            | NSWindowCollectionBehaviorIgnoresCycle;
        window.level = NSFloatingWindowLevel;
        window.hasShadow = NO;
        [window setFrame:compactFrameOnScreen(proposed, visible) display:YES];
    } else {
        NSRect requestedFrame = oldFrame;
        if (state.mode == ReaderModeCompact) {
            state.compactFrame = oldFrame;
            cancelCompactReveal(state);
            state.compactVisibility = CompactVisible;
            requestedFrame = placeReaderFrame(state.readerFrame, currentScreen, state.normalMinSize);
            setWindowLimits(window, state.normalMinSize, state.normalMaxSize);
            window.collectionBehavior = state.normalCollectionBehavior;
            window.level = state.normalLevel;
            window.hasShadow = state.normalShadow;
        }
        window.styleMask = requestedMode == ReaderModeNormal ? state.normalStyle : borderlessStyle;
        [window setFrame:requestedFrame display:YES];
        state.filter = nil;
    }
    state.mode = requestedMode;
    state.modeRevision++;
    if (restoreVisibility) {
        [window orderFrontRegardless];
    }
    return 0;
}

int zj_resize_compact_window(void *nativeWindow, double delta) {
    NSWindow *window = (__bridge NSWindow *)nativeWindow;
    if (windowState(window).mode != ReaderModeCompact) {
        return 2;
    }
    NSScreen *screen = window.screen ?: NSScreen.mainScreen;
    if (screen == nil) {
        return 3;
    }
    NSRect proposed = window.frame;
    proposed.size.width += clamp(delta, -compactMaximumWidth, compactMaximumWidth);
    setCompactLimits(window, NSWidth(screen.visibleFrame));
    [window setFrame:compactFrameOnScreen(proposed, screen.visibleFrame) display:YES];
    return 0;
}

int zj_reader_capture_status(void) {
    if (@available(macOS 14.0, *)) {
        return CGPreflightScreenCaptureAccess() ? 0 : 1;
    }
    return 2;
}

int zj_request_reader_capture_permission(void) {
    if (@available(macOS 14.0, *)) {
        return CGPreflightScreenCaptureAccess() || CGRequestScreenCaptureAccess();
    }
    return 0;
}

typedef struct {
    unsigned int count;
    unsigned int red;
    unsigned int green;
    unsigned int blue;
} ColorBucket;

enum { SAMPLE_WIDTH = 160, SAMPLE_HEIGHT = 24, BUCKET_COUNT = 512 };

static int dominantColor(CGImageRef image) {
    if (image == NULL) {
        return -1;
    }
    uint8_t pixels[SAMPLE_WIDTH * SAMPLE_HEIGHT * 4] = {0};
    CGColorSpaceRef space = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
    if (space == NULL) {
        return -1;
    }
    CGContextRef context = CGBitmapContextCreate(pixels, SAMPLE_WIDTH, SAMPLE_HEIGHT, 8,
                                                SAMPLE_WIDTH * 4, space,
                                                kCGImageAlphaPremultipliedLast | kCGBitmapByteOrder32Big);
    CGColorSpaceRelease(space);
    if (context == NULL) {
        return -1;
    }
    CGContextSetInterpolationQuality(context, kCGInterpolationLow);
    CGContextDrawImage(context, CGRectMake(0, 0, SAMPLE_WIDTH, SAMPLE_HEIGHT), image);
    CGContextRelease(context);

    // Favor the area's predominant surface over letters, icons, and small highlights.
    ColorBucket buckets[BUCKET_COUNT] = {0};
    for (size_t i = 0; i < sizeof(pixels); i += 4) {
        if (pixels[i + 3] < 250) {
            continue;
        }
        unsigned int red = pixels[i], green = pixels[i + 1], blue = pixels[i + 2];
        size_t bin = ((red >> 5) << 6) | ((green >> 5) << 3) | (blue >> 5);
        buckets[bin].count++;
        buckets[bin].red += red;
        buckets[bin].green += green;
        buckets[bin].blue += blue;
    }
    ColorBucket best = {0};
    for (size_t i = 0; i < BUCKET_COUNT; i++) {
        if (buckets[i].count > best.count) {
            best = buckets[i];
        }
    }
    if (best.count == 0) {
        return -1;
    }
    return (int)(((best.red / best.count) << 16)
                 | ((best.green / best.count) << 8)
                 | (best.blue / best.count));
}

static void captureRegion(SCContentFilter *filter, CGRect region, void (^finish)(int))
    API_AVAILABLE(macos(14.0));

static void captureRegion(SCContentFilter *filter, CGRect region, void (^finish)(int)) {
    SCStreamConfiguration *configuration = [SCStreamConfiguration new];
    configuration.sourceRect = region;
    configuration.width = SAMPLE_WIDTH;
    configuration.height = SAMPLE_HEIGHT;
    configuration.showsCursor = NO;
    configuration.scalesToFit = YES;
    configuration.preservesAspectRatio = NO;
    [SCScreenshotManager captureImageWithFilter:filter configuration:configuration
                              completionHandler:^(CGImageRef image, NSError *error) {
        finish(error == nil ? dominantColor(image) : -1);
    }];
}

void zj_sample_reader_backdrop(void *nativeWindow, SampleCompletion completion, void *context) {
    NSWindow *window = (__bridge NSWindow *)nativeWindow;
    ReaderWindowState *state = windowState(window);
    NSScreen *screen = window.screen;
    if (state.mode != ReaderModeCompact || !window.isVisible || screen == nil
        || zj_reader_capture_status() != 0) {
        completion(context, -1);
        return;
    }
    if (@available(macOS 14.0, *)) {
        CGDirectDisplayID displayID = [screen.deviceDescription[@"NSScreenNumber"] unsignedIntValue];
        CGWindowID windowID = (CGWindowID)window.windowNumber;
        NSRect frame = window.frame;
        NSRect visible = NSIntersectionRect(frame, screen.frame);
        if (displayID == 0 || windowID == 0 || NSWidth(visible) < 8 || NSHeight(visible) < 8) {
            completion(context, -1);
            return;
        }

        // AppKit uses a bottom-left origin. The display crop starts at its top-left.
        CGRect region = CGRectMake(NSMinX(visible) - NSMinX(screen.frame),
                                   NSMaxY(screen.frame) - NSMaxY(visible),
                                   NSWidth(visible), NSHeight(visible));
        NSUInteger revision = state.modeRevision;
        __block BOOL completed = NO;
        void (^finish)(int) = ^(int rgb) {
            dispatch_async(dispatch_get_main_queue(), ^{
                if (!completed) {
                    completed = YES;
                    BOOL current = state.modeRevision == revision && NSEqualRects(frame, window.frame);
                    if (current && rgb < 0) {
                        state.filter = nil;
                    }
                    completion(context, current ? rgb : -1);
                }
            });
        };
        dispatch_after(dispatch_time(DISPATCH_TIME_NOW, 2 * NSEC_PER_SEC),
                       dispatch_get_main_queue(), ^{ finish(-1); });

        if (state.filter != nil && state.filterDisplay == displayID && state.filterWindow == windowID) {
            captureRegion(state.filter, region, finish);
            return;
        }
        [SCShareableContent getShareableContentExcludingDesktopWindows:NO onScreenWindowsOnly:YES
                                                     completionHandler:^(SCShareableContent *content, NSError *error) {
            if (error != nil || content == nil) {
                finish(-1);
                return;
            }
            SCDisplay *display = nil;
            SCWindow *overlay = nil;
            for (SCDisplay *candidate in content.displays) {
                if (candidate.displayID == displayID) {
                    display = candidate;
                    break;
                }
            }
            for (SCWindow *candidate in content.windows) {
                if (candidate.windowID == windowID) {
                    overlay = candidate;
                    break;
                }
            }
            if (display == nil || overlay == nil) {
                finish(-1);
                return;
            }
            SCContentFilter *filter = [[SCContentFilter alloc] initWithDisplay:display excludingWindows:@[overlay]];
            dispatch_async(dispatch_get_main_queue(), ^{
                if (completed || state.modeRevision != revision || !NSEqualRects(frame, window.frame)) {
                    finish(-1);
                    return;
                }
                state.filter = filter;
                state.filterDisplay = displayID;
                state.filterWindow = windowID;
                captureRegion(filter, region, finish);
            });
        }];
    } else {
        completion(context, -1);
    }
}
