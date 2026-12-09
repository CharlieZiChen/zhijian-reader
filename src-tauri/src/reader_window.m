#import <AppKit/AppKit.h>
#import <CoreGraphics/CoreGraphics.h>
#import <ScreenCaptureKit/ScreenCaptureKit.h>
#import <objc/runtime.h>
#import <os/log.h>
#include <stdatomic.h>
#import "reader_text_style.h"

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

typedef void (*SampleCompletion)(void *, int, int, double);
static const CGFloat compactHeight = 30.0;
static const CGFloat compactMinimumWidth = 220.0;
static const CGFloat compactMaximumWidth = 800.0;
static const CGFloat compactInitialWidth = 440.0;
static const char readerWindowStateKey = 0;
static const ReaderTextStyle noTextStyle = { -1, 0 };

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
@property (weak, nullable) NSMenu *compactAppearanceMenu;
@property NSRect hiddenFrame;
@property (strong, nullable) NSTimer *revealTimer;
@property NSUInteger modeRevision;
@property CGDirectDisplayID filterDisplay;
@property CGWindowID filterWindow;
@property (strong, nullable) SCContentFilter *filter;
@property ReaderTextStyle textStyle;
@property NSRect textStyleFrame;
@property CGDirectDisplayID textStyleDisplay;
@property NSTimeInterval nextTextSample;
@property BOOL captureSampleReported;
@end

@implementation ReaderWindowState
@end

static os_log_t readerCaptureLog(void) {
    static os_log_t log;
    static dispatch_once_t once;
    dispatch_once(&once, ^{
        log = os_log_create("local.codex.zhijian-reader", "appearance");
    });
    return log;
}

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

typedef NS_ENUM(int, CompactMenuAction) {
    CompactMenuActionMode = 1,
    CompactMenuActionSize = 2,
    CompactMenuActionFont = 3,
};

typedef void (*CompactMenuCompletion)(void *, int, int, const char *);

@interface CompactAppearanceMenuTarget : NSObject <NSMenuDelegate>
@property (copy) NSString *currentFont;
@property (weak) NSMenu *moreFontsMenu;
@property BOOL listedMoreFonts;
@property (strong) NSMenuItem *selection;
- (void)chooseItem:(NSMenuItem *)item;
@end

static NSMenuItem *compactMenuItem(CompactAppearanceMenuTarget *target, NSString *title,
                                   CompactMenuAction action, id value, BOOL checked) {
    NSMenuItem *item = [[NSMenuItem alloc] initWithTitle:title action:@selector(chooseItem:) keyEquivalent:@""];
    item.target = target;
    item.tag = action;
    item.representedObject = value;
    item.state = checked ? NSControlStateValueOn : NSControlStateValueOff;
    return item;
}

@implementation CompactAppearanceMenuTarget
- (void)chooseItem:(NSMenuItem *)item {
    self.selection = item;
}

- (void)menuNeedsUpdate:(NSMenu *)menu {
    if (menu != self.moreFontsMenu || self.listedMoreFonts) {
        return;
    }
    self.listedMoreFonts = YES;
    [menu removeAllItems];
    NSSet<NSString *> *favorites = [NSSet setWithArray:@[@"PingFang SC", @"Songti SC", @"Menlo"]];
    NSArray<NSString *> *families = [NSFontManager.sharedFontManager.availableFontFamilies
        sortedArrayUsingSelector:@selector(localizedStandardCompare:)];
    for (NSString *family in families) {
        if (family.length == 0 || [family hasPrefix:@"."] || [favorites containsObject:family]) {
            continue;
        }
        [menu addItem:compactMenuItem(self, family, CompactMenuActionFont, family,
                                      [family isEqualToString:self.currentFont])];
    }
    if (menu.numberOfItems == 0) {
        [menu addItemWithTitle:@"无其他字体" action:NULL keyEquivalent:@""].enabled = NO;
    }
}
@end

void zj_show_compact_appearance_menu(void *nativeWindow, int mode, const char *font, int size,
                                     int typographyOnly, CompactMenuCompletion completion, void *context) {
    NSWindow *window = (__bridge NSWindow *)nativeWindow;
    ReaderWindowState *state = windowState(window);
    if (state.mode != ReaderModeCompact || state.compactVisibility != CompactVisible ||
        !window.isVisible || NSApp.isHidden || window.isMiniaturized || state.compactAppearanceMenu != nil) {
        return;
    }

    CompactAppearanceMenuTarget *target = [CompactAppearanceMenuTarget new];
    target.currentFont = [NSString stringWithUTF8String:font];
    NSMenu *menu = [[NSMenu alloc] initWithTitle:@""];
    menu.autoenablesItems = NO;
    if (!typographyOnly) {
        NSArray<NSString *> *modes = @[@"自动排版", @"仅锁定排版（默认）", @"锁定排版和配色"];
        for (int index = 0; index < (int)modes.count; index++) {
            [menu addItem:compactMenuItem(target, modes[index], CompactMenuActionMode, @(index), mode == index)];
        }
    }
    if (typographyOnly || mode != 0) {
        if (!typographyOnly) {
            [menu addItem:NSMenuItem.separatorItem];
        }
        NSMenuItem *sizeLabel = [menu addItemWithTitle:[NSString stringWithFormat:@"当前字号 %d", size]
                                               action:NULL keyEquivalent:@""];
        sizeLabel.enabled = NO;
        NSMenuItem *increase = compactMenuItem(target, @"增大字号", CompactMenuActionSize, @1, NO);
        increase.enabled = size < 23;
        [menu addItem:increase];
        NSMenuItem *decrease = compactMenuItem(target, @"减小字号", CompactMenuActionSize, @(-1), NO);
        decrease.enabled = size > 11;
        [menu addItem:decrease];

        NSMenu *fonts = typographyOnly ? menu : [[NSMenu alloc] initWithTitle:@"字体"];
        if (typographyOnly) {
            [fonts addItem:NSMenuItem.separatorItem];
        }
        fonts.autoenablesItems = NO;
        NSArray<NSArray<NSString *> *> *choices = @[
            @[@"系统无衬线", @"__reader-sans"],
            @[@"苹方", @"PingFang SC"],
            @[@"宋体", @"Songti SC"],
            @[@"等宽（Menlo）", @"Menlo"],
        ];
        for (NSArray<NSString *> *choice in choices) {
            [fonts addItem:compactMenuItem(target, choice[0], CompactMenuActionFont, choice[1],
                                           [choice[1] isEqualToString:target.currentFont])];
        }
        NSMenu *moreFonts = [[NSMenu alloc] initWithTitle:@"更多字体"];
        moreFonts.autoenablesItems = NO;
        moreFonts.delegate = target;
        target.moreFontsMenu = moreFonts;
        [moreFonts addItemWithTitle:@"载入字体" action:NULL keyEquivalent:@""].enabled = NO;
        [fonts addItemWithTitle:@"更多字体" action:NULL keyEquivalent:@""].submenu = moreFonts;
        if (!typographyOnly) {
            [menu addItemWithTitle:@"字体" action:NULL keyEquivalent:@""].submenu = fonts;
        }
    }

    state.compactAppearanceMenu = menu;
    NSRect frame = window.frame;
    NSPoint origin = typographyOnly ? NSMakePoint(NSMinX(frame) + 12, NSMinY(frame)) : NSEvent.mouseLocation;
    BOOL choseItem = [menu popUpMenuPositioningItem:nil atLocation:origin inView:nil];
    state.compactAppearanceMenu = nil;
    NSMenuItem *selection = target.selection;
    if (!choseItem || selection == nil || state.mode != ReaderModeCompact ||
        state.compactVisibility != CompactVisible || !window.isVisible) {
        return;
    }
    if (selection.tag == CompactMenuActionFont) {
        NSString *family = selection.representedObject;
        completion(context, CompactMenuActionFont, 0, family.UTF8String);
    } else {
        NSNumber *value = selection.representedObject;
        completion(context, (int)selection.tag, value.intValue, NULL);
    }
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
    state.nextTextSample = 0;
    [window orderFrontRegardless];
}

void zj_reopen_reader_window(void *nativeWindow) {
    NSWindow *window = (__bridge NSWindow *)nativeWindow;
    ReaderWindowState *state = windowState(window);
    if (state.mode == ReaderModeCompact && state.compactVisibility != CompactVisible) {
        restoreCompactWindow(window, state);
    }
}

void zj_focus_reader_window(void *nativeWindow) {
    NSWindow *window = (__bridge NSWindow *)nativeWindow;
    zj_reopen_reader_window(nativeWindow);
    if (NSApp.isHidden) {
        [NSApp unhideWithoutActivation];
    }
    if (window.isMiniaturized) {
        [window deminiaturize:nil];
    }
    [window makeKeyAndOrderFront:nil];
    if (@available(macOS 14.0, *)) {
        [NSApp activate];
    } else {
        [NSApp activateIgnoringOtherApps:YES];
    }
}

int zj_is_reader_window_visible(void *nativeWindow) {
    NSWindow *window = (__bridge NSWindow *)nativeWindow;
    ReaderWindowState *state = windowState(window);
    return !NSApp.isHidden && window.isVisible && !window.isMiniaturized
        && (state.mode != ReaderModeCompact || state.compactVisibility == CompactVisible);
}

int zj_needs_option_hotkey_fallback(void) {
    NSOperatingSystemVersion version = NSProcessInfo.processInfo.operatingSystemVersion;
    return version.majorVersion == 15 && version.minorVersion < 2;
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
        [state.compactAppearanceMenu cancelTracking];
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
        state.captureSampleReported = NO;
        [window setFrame:compactFrameOnScreen(proposed, visible) display:YES];
    } else {
        NSRect requestedFrame = oldFrame;
        if (state.mode == ReaderModeCompact) {
            [state.compactAppearanceMenu cancelTracking];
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
        state.nextTextSample = 0;
    }
    state.mode = requestedMode;
    state.modeRevision++;
    if (requestedMode == ReaderModeCompact) {
        if (NSApp.isHidden) {
            [NSApp unhideWithoutActivation];
        }
        if (window.isMiniaturized) {
            [window deminiaturize:nil];
        }
        [window orderFrontRegardless];
    } else if (restoreVisibility) {
        [window orderFrontRegardless];
    }
    return 0;
}

int zj_resize_compact_window(void *nativeWindow, double delta) {
    NSWindow *window = (__bridge NSWindow *)nativeWindow;
    ReaderWindowState *state = windowState(window);
    if (state.mode != ReaderModeCompact) {
        return 2;
    }
    if (state.compactVisibility != CompactVisible) {
        return 0;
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
    int status = 2;
    if (@available(macOS 14.0, *)) {
        status = CGPreflightScreenCaptureAccess() ? 0 : 1;
    }
    static atomic_int previouslyReported = -1;
    if (atomic_exchange(&previouslyReported, status) != status) {
        const char *label = status == 0 ? "granted" : status == 1 ? "required" : "unsupported";
        os_log_info(readerCaptureLog(), "Screen capture permission: %{public}s", label);
    }
    return status;
}

int zj_request_reader_capture_permission(void) {
    if (@available(macOS 14.0, *)) {
        return CGPreflightScreenCaptureAccess() || CGRequestScreenCaptureAccess();
    }
    return 0;
}

int zj_open_reader_capture_settings(void) {
    NSURL *url = [NSURL URLWithString:@"x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture"];
    return [NSWorkspace.sharedWorkspace openURL:url];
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

// Keep the typography crop within the window underneath the center of the bar.
// The color sample still comes from the actual display composition.
static CGRect nearbyTextRegion(CGDirectDisplayID display, CGWindowID overlay, CGRect bar) {
    CGRect displayBounds = CGDisplayBounds(display);
    CGPoint center = CGPointMake(CGRectGetMidX(bar) + displayBounds.origin.x,
                                 CGRectGetMidY(bar) + displayBounds.origin.y);
    NSArray<NSDictionary *> *windows = CFBridgingRelease(CGWindowListCopyWindowInfo(
        kCGWindowListOptionOnScreenBelowWindow | kCGWindowListExcludeDesktopElements, overlay));
    for (NSDictionary *window in windows) {
        CGRect bounds;
        NSDictionary *description = window[(__bridge NSString *)kCGWindowBounds];
        if ([window[(__bridge NSString *)kCGWindowOwnerPID] intValue] == NSProcessInfo.processInfo.processIdentifier
            || description == nil
            || !CGRectMakeWithDictionaryRepresentation((__bridge CFDictionaryRef)description, &bounds)
            || !CGRectContainsPoint(bounds, center)) {
            continue;
        }
        bounds = CGRectOffset(CGRectIntersection(bounds, displayBounds),
                              -displayBounds.origin.x, -displayBounds.origin.y);
        return CGRectIntersection(bounds, CGRectInset(bar, 0, -56));
    }
    return CGRectNull;
}

typedef void (^CaptureCompletion)(int, ReaderTextStyle);

static void captureRegion(SCContentFilter *filter, CGRect bar, CGRect textRegion,
                          CaptureCompletion finish) API_AVAILABLE(macos(14.0));

static void captureRegion(SCContentFilter *filter, CGRect bar, CGRect textRegion,
                          CaptureCompletion finish) {
    BOOL analyzeText = !CGRectIsEmpty(textRegion);
    CGRect region = analyzeText ? CGRectUnion(bar, textRegion) : bar;
    SCStreamConfiguration *configuration = [SCStreamConfiguration new];
    configuration.sourceRect = region;
    CGFloat scale = MAX(1, filter.pointPixelScale);
    configuration.width = analyzeText ? (size_t)ceil(region.size.width * scale) : SAMPLE_WIDTH;
    configuration.height = analyzeText ? (size_t)ceil(region.size.height * scale) : SAMPLE_HEIGHT;
    configuration.showsCursor = NO;
    configuration.scalesToFit = YES;
    configuration.preservesAspectRatio = analyzeText;
    [SCScreenshotManager captureImageWithFilter:filter configuration:configuration
                              completionHandler:^(CGImageRef image, NSError *error) {
        if (error != nil || image == NULL || !analyzeText) {
            finish(error == nil ? dominantColor(image) : -1, noTextStyle);
            return;
        }
        // Both crops share the same display frame. Keep their top-left pixel coordinates.
        CGFloat scaleX = CGImageGetWidth(image) / region.size.width;
        CGFloat scaleY = CGImageGetHeight(image) / region.size.height;
        CGRect barPixels = CGRectMake((bar.origin.x - region.origin.x) * scaleX,
                                      (bar.origin.y - region.origin.y) * scaleY,
                                      bar.size.width * scaleX, bar.size.height * scaleY);
        CGRect textPixels = CGRectIntegral(CGRectMake((textRegion.origin.x - region.origin.x) * scaleX,
                                                      (textRegion.origin.y - region.origin.y) * scaleY,
                                                      textRegion.size.width * scaleX, textRegion.size.height * scaleY));
        CGImageRef backdrop = CGImageCreateWithImageInRect(image, CGRectIntegral(barPixels));
        int rgb = dominantColor(backdrop);
        if (backdrop != NULL) {
            CGImageRelease(backdrop);
        }
        CGImageRef nearby = rgb < 0 ? NULL : CGImageCreateWithImageInRect(image, textPixels);
        if (nearby == NULL) {
            finish(rgb, noTextStyle);
            return;
        }
        CGRect target = CGRectOffset(barPixels, -textPixels.origin.x, -textPixels.origin.y);
        static dispatch_queue_t textQueue;
        static dispatch_once_t once;
        dispatch_once(&once, ^{
            textQueue = dispatch_queue_create("local.codex.zhijian-reader.text-style", DISPATCH_QUEUE_SERIAL);
        });
        dispatch_async(textQueue, ^{
            ReaderTextStyle style = noTextStyle;
            zj_analyze_reader_text(nearby, scaleY, target, rgb, &style);
            CGImageRelease(nearby);
            finish(rgb, style);
        });
    }];
}

void zj_sample_reader_backdrop(void *nativeWindow, SampleCompletion completion, void *context) {
    NSWindow *window = (__bridge NSWindow *)nativeWindow;
    ReaderWindowState *state = windowState(window);
    NSScreen *screen = window.screen;
    if (state.mode != ReaderModeCompact || state.compactVisibility != CompactVisible
        || !window.isVisible || screen == nil
        || zj_reader_capture_status() != 0) {
        completion(context, -1, -1, 0);
        return;
    }
    if (@available(macOS 14.0, *)) {
        CGDirectDisplayID displayID = [screen.deviceDescription[@"NSScreenNumber"] unsignedIntValue];
        CGWindowID windowID = (CGWindowID)window.windowNumber;
        NSRect frame = window.frame;
        NSRect visible = NSIntersectionRect(frame, screen.frame);
        if (displayID == 0 || windowID == 0 || NSWidth(visible) < 8 || NSHeight(visible) < 8) {
            completion(context, -1, -1, 0);
            return;
        }

        // AppKit uses a bottom-left origin. The display crop starts at its top-left.
        CGRect region = CGRectMake(NSMinX(visible) - NSMinX(screen.frame),
                                   NSMaxY(screen.frame) - NSMaxY(visible),
                                   NSWidth(visible), NSHeight(visible));
        NSTimeInterval now = NSProcessInfo.processInfo.systemUptime;
        BOOL refreshStyle = now >= state.nextTextSample || state.textStyleDisplay != displayID
            || !NSEqualRects(state.textStyleFrame, frame);
        CGRect textRegion = refreshStyle ? nearbyTextRegion(displayID, windowID, region) : CGRectNull;
        NSUInteger revision = state.modeRevision;
        __block BOOL completed = NO;
        CaptureCompletion finish = ^(int rgb, ReaderTextStyle style) {
            dispatch_async(dispatch_get_main_queue(), ^{
                if (!completed) {
                    completed = YES;
                    BOOL current = state.modeRevision == revision && NSEqualRects(frame, window.frame);
                    if (current && rgb < 0) {
                        state.filter = nil;
                    }
                    if (current && rgb >= 0 && !state.captureSampleReported) {
                        state.captureSampleReported = YES;
                        os_log_info(readerCaptureLog(), "Sampled the compact reader background");
                    }
                    if (current && rgb >= 0 && refreshStyle) {
                        state.textStyle = style;
                        state.textStyleFrame = frame;
                        state.textStyleDisplay = displayID;
                        state.nextTextSample = now + 2.5;
                    }
                    ReaderTextStyle result = current && rgb >= 0 ? state.textStyle : noTextStyle;
                    completion(context, current ? rgb : -1, result.foreground, result.pointSize);
                }
            });
        };
        dispatch_after(dispatch_time(DISPATCH_TIME_NOW, 2 * NSEC_PER_SEC),
                       dispatch_get_main_queue(), ^{ finish(-1, noTextStyle); });

        if (state.filter != nil && state.filterDisplay == displayID && state.filterWindow == windowID) {
            captureRegion(state.filter, region, textRegion, finish);
            return;
        }
        [SCShareableContent getShareableContentExcludingDesktopWindows:NO onScreenWindowsOnly:NO
                                                     completionHandler:^(SCShareableContent *content, NSError *error) {
            if (error != nil || content == nil) {
                finish(-1, noTextStyle);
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
            if (display == nil) {
                finish(-1, noTextStyle);
                return;
            }
            SCContentFilter *filter = nil;
            if (overlay != nil) {
                filter = [[SCContentFilter alloc] initWithDisplay:display excludingWindows:@[overlay]];
            } else {
                for (SCRunningApplication *app in content.applications) {
                    if (app.processID == NSProcessInfo.processInfo.processIdentifier) {
                        filter = [[SCContentFilter alloc] initWithDisplay:display excludingApplications:@[app]
                                                         exceptingWindows:@[]];
                        break;
                    }
                }
            }
            if (filter == nil) {
                finish(-1, noTextStyle);
                return;
            }
            dispatch_async(dispatch_get_main_queue(), ^{
                if (completed || state.modeRevision != revision || !NSEqualRects(frame, window.frame)) {
                    finish(-1, noTextStyle);
                    return;
                }
                state.filter = filter;
                state.filterDisplay = displayID;
                state.filterWindow = windowID;
                captureRegion(filter, region, textRegion, finish);
            });
        }];
    } else {
        completion(context, -1, -1, 0);
    }
}
