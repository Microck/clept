// ScreenCaptureKit supplies the composited display, including nonactivating panels.
#import <Cocoa/Cocoa.h>
#import <ScreenCaptureKit/ScreenCaptureKit.h>
#import <Carbon/Carbon.h>

static NSWindow *cover, *list;
static NSTextField *field, *rows;
static SCStream *stream;
static CGEventSourceRef keyboard;
static size_t width, height;
static CGRect bounds;
static unsigned char *latest;
static bool received;

@interface Frames : NSObject <SCStreamOutput, SCStreamDelegate>
@end

@implementation Frames
- (void)stream:(SCStream *)sender didStopWithError:(NSError *)error {
    NSLog(@"Lost screen capture: %@", error);
    exit(2);
}

- (void)stream:(SCStream *)sender didOutputSampleBuffer:(CMSampleBufferRef)sample ofType:(SCStreamOutputType)type {
    CVPixelBufferRef image = CMSampleBufferGetImageBuffer(sample);
    if (!image) return;
    if (CVPixelBufferGetWidth(image) != width || CVPixelBufferGetHeight(image) != height ||
        CVPixelBufferGetPixelFormatType(image) != kCVPixelFormatType_32BGRA) abort();
    if (CVPixelBufferLockBaseAddress(image, kCVPixelBufferLock_ReadOnly) != kCVReturnSuccess) abort();
    @synchronized (self) {
        const unsigned char *base = CVPixelBufferGetBaseAddress(image);
        for (size_t y = 0; y < height; ++y) {
            const unsigned char *p = base + y * CVPixelBufferGetBytesPerRow(image);
            for (size_t x = 0; x < width; ++x) latest[y * width + x] = p[x * 4 + 1];
        }
        received = true;
    }
    CVPixelBufferUnlockBaseAddress(image, kCVPixelBufferLock_ReadOnly);
}
@end

static Frames *frames;

bool capture(unsigned char *gray) {
    @synchronized (frames) {
        if (!received) return false;
        memcpy(gray, latest, width * height);
        return true;
    }
}

void pump(void) {
    @autoreleasepool {
        NSEvent *event;
        while ((event = [NSApp nextEventMatchingMask:NSEventMaskAny untilDate:NSDate.distantPast
                                            inMode:NSDefaultRunLoopMode dequeue:YES])) [NSApp sendEvent:event];
        [NSApp updateWindows];
    }
}

static bool observe(void) {
    __block SCDisplay *display;
    dispatch_semaphore_t done = dispatch_semaphore_create(0);
    [SCShareableContent getShareableContentExcludingDesktopWindows:NO onScreenWindowsOnly:YES
        completionHandler:^(SCShareableContent *content, NSError *error) {
            for (SCDisplay *screen in content.displays) {
                if (screen.displayID == CGMainDisplayID()) display = screen;
            }
            if (error) NSLog(@"Cannot enumerate screens: %@", error);
            dispatch_semaphore_signal(done);
        }];
    if (dispatch_semaphore_wait(done, dispatch_time(DISPATCH_TIME_NOW, 10 * NSEC_PER_SEC)) || !display) return false;
    SCStreamConfiguration *config = [SCStreamConfiguration new];
    config.width = width;
    config.height = height;
    config.minimumFrameInterval = CMTimeMake(1, 120);
    config.pixelFormat = kCVPixelFormatType_32BGRA;
    config.showsCursor = NO;
    SCContentFilter *filter = [[SCContentFilter alloc] initWithDisplay:display excludingWindows:@[]];
    frames = [Frames new];
    latest = malloc(width * height);
    stream = [[SCStream alloc] initWithFilter:filter configuration:config delegate:frames];
    dispatch_queue_t queue = dispatch_queue_create("clept.screen", DISPATCH_QUEUE_SERIAL);
    NSError *error;
    if (![stream addStreamOutput:frames type:SCStreamOutputTypeScreen sampleHandlerQueue:queue error:&error]) {
        NSLog(@"Cannot add screen output: %@", error);
        return false;
    }
    [stream startCaptureWithCompletionHandler:^(NSError *err) {
        if (err) NSLog(@"Cannot start screen capture: %@", err);
    }];
    for (int i = 0; i < 500; ++i) {
        @synchronized (frames) { if (received) return true; }
        pump();
        usleep(10000);
    }
    return false;
}

@interface FieldWindow : NSWindow
@end
@implementation FieldWindow
- (BOOL)canBecomeKeyWindow { return YES; }
@end

void front(void) {
    @autoreleasepool {
        field.stringValue = @"";
        [NSApp activateIgnoringOtherApps:YES];
        [cover makeKeyAndOrderFront:nil];
        [cover makeFirstResponder:field];
        CGWarpMouseCursorPosition(CGPointMake(bounds.size.width / 2, 200));
    }
}

void panel(bool visible, bool ink) {
    @autoreleasepool {
        rows.hidden = !ink;
        if (visible) {
            [list orderFront:nil];
            [list display];
        } else {
            [list orderOut:nil];
        }
    }
}

bool setup(size_t *w, size_t *h, bool show) {
    @autoreleasepool {
        if (!getuid() || !CGPreflightScreenCaptureAccess() || !CGPreflightPostEventAccess() || !AXIsProcessTrusted()) return false;
        [NSApplication sharedApplication];
        [NSApp setActivationPolicy:NSApplicationActivationPolicyAccessory];
        [NSApp finishLaunching];
        bounds = CGDisplayBounds(CGMainDisplayID());
        CGDisplayModeRef mode = CGDisplayCopyDisplayMode(CGMainDisplayID());
        *w = width = CGDisplayModeGetPixelWidth(mode);
        *h = height = CGDisplayModeGetPixelHeight(mode);
        CGDisplayModeRelease(mode);
        if (!show) return true;
        // Use the same HID state for the whole chord, just like the desktop integration tests.
        keyboard = CGEventSourceCreate(kCGEventSourceStateHIDSystemState);
        if (!keyboard || !observe()) return false;
        NSRect area = NSScreen.mainScreen.visibleFrame;
        cover = [[FieldWindow alloc] initWithContentRect:area styleMask:NSWindowStyleMaskBorderless
                                                backing:NSBackingStoreBuffered defer:NO];
        cover.backgroundColor = NSColor.grayColor;
        cover.hasShadow = NO;
        field = [[NSTextField alloc] initWithFrame:NSMakeRect(300, area.size.height - 278, 600, 28)];
        [cover.contentView addSubview:field];
        list = [[NSWindow alloc] initWithContentRect:NSMakeRect(300, NSMaxY(area) - 710, 560, 420)
                    styleMask:NSWindowStyleMaskBorderless backing:NSBackingStoreBuffered defer:NO];
        list.backgroundColor = NSColor.whiteColor;
        list.animationBehavior = NSWindowAnimationBehaviorNone;
        list.level = NSFloatingWindowLevel;
        NSString *line = @"Some text on the clipboard, ready to read and paste.\n\n";
        rows = [NSTextField wrappingLabelWithString:[@"" stringByPaddingToLength:line.length * 11 withString:line startingAtIndex:0]];
        rows.frame = NSMakeRect(16, 8, 530, 400);
        rows.textColor = NSColor.blackColor;
        rows.font = [NSFont systemFontOfSize:15];
        [list.contentView addSubview:rows];
        [NSEvent addLocalMonitorForEventsMatchingMask:NSEventMaskKeyDown handler:^NSEvent *(NSEvent *e) {
            if (e.keyCode == kVK_ANSI_K && (e.modifierFlags & NSEventModifierFlagControl)) {
                panel(true, true);
                return nil;
            }
            if (e.keyCode == kVK_Escape && list.visible) {
                panel(false, false);
                return nil;
            }
            if (e.keyCode == kVK_ANSI_3) NSLog(@"Search key reached the test field instead of the list");
            return e;
        }];
        return true;
    }
}

int owner(size_t x, size_t y) {
    @autoreleasepool {
        // A transparent system overlay can cover the display in the window list.
        // Ask AppKit which window actually takes input at the changed pixel.
        NSPoint point = NSMakePoint((x + 0.5) * bounds.size.width / width,
                                    (height - y - 0.5) * bounds.size.height / height);
        NSInteger window = [NSWindow windowNumberAtPoint:point belowWindowWithWindowNumber:0];
        if (window <= 0) return -1;
        NSArray *info = CFBridgingRelease(CGWindowListCopyWindowInfo(kCGWindowListOptionIncludingWindow, (CGWindowID)window));
        NSNumber *pid = info.firstObject[(__bridge NSString *)kCGWindowOwnerPID];
        return pid ? pid.intValue : -1;
    }
}

static bool edge(CGKeyCode code, CGEventFlags flags, bool down) {
    // Temporary Mac setup check only. Compare the stream with a separate display capture
    // after the timed observation ends, before dismissing the picker.
    if (down && code == kVK_Escape && !access("search.pgm", F_OK)) {
        static unsigned number;
        NSString *file = [NSString stringWithFormat:@"display-%u.png", ++number];
        NSTask *task = [NSTask new];
        task.executableURL = [NSURL fileURLWithPath:@"/usr/sbin/screencapture"];
        task.arguments = @[@"-x", file];
        if ([task launchAndReturnError:nil]) [task waitUntilExit];
    }
    CGEventRef event = CGEventCreateKeyboardEvent(keyboard, code, down);
    if (!event) return false;
    CGEventSetFlags(event, flags);
    CGEventPost(kCGHIDEventTap, event);
    CFRelease(event);
    return true;
}

bool key(const char *name, unsigned mods, bool down) {
    static const struct { const char *name; CGKeyCode code; } keys[] = {
        {"enter", kVK_Return}, {"backspace", kVK_Delete}, {"escape", kVK_Escape}, {"slash", kVK_ANSI_Slash},
        {"f10", kVK_F10}, {"a", kVK_ANSI_A}, {"c", kVK_ANSI_C}, {"d", kVK_ANSI_D}, {"e", kVK_ANSI_E},
        {"f", kVK_ANSI_F}, {"k", kVK_ANSI_K}, {"r", kVK_ANSI_R}, {"v", kVK_ANSI_V}, {"x", kVK_ANSI_X},
        {"0", kVK_ANSI_0}, {"1", kVK_ANSI_1}, {"2", kVK_ANSI_2}, {"3", kVK_ANSI_3}, {"4", kVK_ANSI_4},
        {"5", kVK_ANSI_5}, {"6", kVK_ANSI_6}, {"7", kVK_ANSI_7}, {"8", kVK_ANSI_8}, {"9", kVK_ANSI_9},
    };
    const CGKeyCode held[] = { kVK_Control, kVK_Shift, kVK_Option, kVK_Command };
    const CGEventFlags flags[] = { kCGEventFlagMaskControl, kCGEventFlagMaskShift, kCGEventFlagMaskAlternate, kCGEventFlagMaskCommand };
    CGEventFlags all = 0;
    for (int i = 0; i < 4; ++i) {
        if (!(mods & (1u << i))) continue;
        all |= flags[i];
        if (down && !edge(held[i], all, true)) return false;
    }
    for (size_t i = 0; i < sizeof(keys)/sizeof(*keys); ++i) {
        if (strcmp(keys[i].name, name)) continue;
        if (!edge(keys[i].code, all, down)) return false;
        if (!down) for (int j = 3; j >= 0; --j) {
            if (!(mods & (1u << j))) continue;
            all &= ~flags[j];
            if (!edge(held[j], all, false)) return false;
        }
        return true;
    }
    return false;
}

bool copy_text(const char *text) {
    @autoreleasepool {
        NSPasteboard *board = NSPasteboard.generalPasteboard;
        [board clearContents];
        return [board setString:@(text) forType:NSPasteboardTypeString];
    }
}

bool copy_picture(const unsigned char *pixels) {
    @autoreleasepool {
        unsigned char *planes[] = {(unsigned char *)pixels, NULL, NULL, NULL, NULL};
        NSBitmapImageRep *rep = [[NSBitmapImageRep alloc] initWithBitmapDataPlanes:planes pixelsWide:640 pixelsHigh:360
            bitsPerSample:8 samplesPerPixel:4 hasAlpha:YES isPlanar:NO colorSpaceName:NSDeviceRGBColorSpace bytesPerRow:2560 bitsPerPixel:32];
        NSData *png = [rep representationUsingType:NSBitmapImageFileTypePNG properties:@{}];
        NSPasteboard *board = NSPasteboard.generalPasteboard;
        [board clearContents];
        return png && [board setData:png forType:NSPasteboardTypePNG];
    }
}

bool holds(const char *text) {
    @autoreleasepool {
        return [[NSPasteboard.generalPasteboard stringForType:NSPasteboardTypeString] isEqualToString:@(text)];
    }
}
