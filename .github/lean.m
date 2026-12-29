// Unranked: what one AppKit process keeps after it has shown a key panel once. No Clept, no clipboard,
// no timer. Usage: lean menu|plain|text|traits|nocontext|nokeys
#import <Cocoa/Cocoa.h>
#import <Carbon/Carbon.h>
#import <QuartzCore/QuartzCore.h>
#include <libproc.h>
#include <malloc/malloc.h>
#include <sys/resource.h>

static NSString *arm;
static double kib(void) {
    struct rusage_info_v4 use = {0};
    proc_pid_rusage(getpid(), RUSAGE_INFO_V4, (rusage_info_t *)&use);
    return use.ri_phys_footprint / 1024.0;
}
static void report(NSString *phase) {
    malloc_statistics_t heap; malloc_zone_statistics(NULL, &heap);
    printf("{\"arm\":\"%s\",\"phase\":\"%s\",\"kib\":%.0f,\"heap_kib\":%.0f}\n", arm.UTF8String, phase.UTF8String, kib(), heap.size_in_use / 1024.0);
    fflush(stdout);
}
static void spin(double seconds) {
    NSDate *end = [NSDate dateWithTimeIntervalSinceNow:seconds];
    while (end.timeIntervalSinceNow > 0) @autoreleasepool {
        NSEvent *event = [NSApp nextEventMatchingMask:NSEventMaskAny untilDate:end inMode:NSDefaultRunLoopMode dequeue:YES];
        if (event) [NSApp sendEvent:event];
    }
}
static CGImageRef picture(void) CF_RETURNS_RETAINED {
    CGColorSpaceRef space = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
    CGContextRef draw = CGBitmapContextCreate(NULL, 720, 900, 8, 0, space, kCGImageAlphaPremultipliedFirst | kCGBitmapByteOrder32Little);
    CGContextSetRGBFillColor(draw, .9, .9, .95, 1); CGContextFillRect(draw, CGRectMake(0, 0, 720, 900));
    CGImageRef image = CGBitmapContextCreateImage(draw);
    CGContextRelease(draw); CGColorSpaceRelease(space);
    return image;
}

@interface Panel : NSPanel @end
@implementation Panel
- (BOOL)canBecomeKeyWindow { return YES; }
@end
@interface Plain : NSView { @public NSUInteger keys; } @end
@implementation Plain
- (BOOL)acceptsFirstResponder { return YES; }
- (BOOL)wantsUpdateLayer { return YES; }
- (void)updateLayer { CGImageRef image = picture(); self.layer.contents = (__bridge id)image; CGImageRelease(image); }
- (void)keyDown:(NSEvent *)event { keys += event.characters.length; }
@end
@interface Text : Plain <NSTextInputClient> @end
@implementation Text
- (void)keyDown:(NSEvent *)event { [self interpretKeyEvents:@[event]]; }
- (void)insertText:(id)text replacementRange:(NSRange)range { keys += [text length]; }
- (void)doCommandBySelector:(SEL)selector {}
- (void)setMarkedText:(id)text selectedRange:(NSRange)a replacementRange:(NSRange)b {}
- (void)unmarkText {}
- (NSRange)selectedRange { return NSMakeRange(0, 0); }
- (NSRange)markedRange { return NSMakeRange(NSNotFound, 0); }
- (BOOL)hasMarkedText { return NO; }
- (NSAttributedString *)attributedSubstringForProposedRange:(NSRange)r actualRange:(NSRangePointer)a { return nil; }
- (NSArray *)validAttributesForMarkedText { return @[]; }
- (NSRect)firstRectForCharacterRange:(NSRange)r actualRange:(NSRangePointer)a { return self.window.frame; }
- (NSUInteger)characterIndexForPoint:(NSPoint)p { return 0; }
@end

// Says that a search field wants no guesses. Documented since macOS 14.
@interface Traits : Text <NSTextInputTraits> @end
@implementation Traits
- (NSTextInputTraitType)autocorrectionType { return NSTextInputTraitTypeNo; }
- (NSTextInputTraitType)spellCheckingType { return NSTextInputTraitTypeNo; }
- (NSTextInputTraitType)grammarCheckingType { return NSTextInputTraitTypeNo; }
- (NSTextInputTraitType)smartQuotesType { return NSTextInputTraitTypeNo; }
- (NSTextInputTraitType)smartDashesType { return NSTextInputTraitTypeNo; }
- (NSTextInputTraitType)smartInsertDeleteType { return NSTextInputTraitTypeNo; }
- (NSTextInputTraitType)textReplacementType { return NSTextInputTraitTypeNo; }
- (NSTextInputTraitType)dataDetectionType { return NSTextInputTraitTypeNo; }
- (NSTextInputTraitType)linkDetectionType { return NSTextInputTraitTypeNo; }
- (NSTextInputTraitType)textCompletionType { return NSTextInputTraitTypeNo; }
- (NSTextInputTraitType)inlinePredictionType { return NSTextInputTraitTypeNo; }
- (NSTextInputTraitType)mathExpressionCompletionType { return NSTextInputTraitTypeNo; }
- (NSWritingToolsBehavior)writingToolsBehavior { return NSWritingToolsBehaviorNone; }
@end
// The bound: a client that never gets a context.
@interface NoContext : Text @end
@implementation NoContext
- (NSTextInputContext *)inputContext { return nil; }
- (void)keyDown:(NSEvent *)event { keys += event.characters.length; }
@end
// The context exists, but nothing is interpreted through it.
@interface NoKeys : Text @end
@implementation NoKeys
- (void)keyDown:(NSEvent *)event { keys += event.characters.length; }
@end

static void show(Class kind, BOOL last) {
    @autoreleasepool {
        Panel *panel = [[Panel alloc] initWithContentRect:NSMakeRect(300, 200, 360, 450)
            styleMask:NSWindowStyleMaskBorderless | NSWindowStyleMaskNonactivatingPanel backing:NSBackingStoreBuffered defer:NO];
        panel.releasedWhenClosed = NO; panel.level = NSPopUpMenuWindowLevel; panel.animationBehavior = NSWindowAnimationBehaviorNone;
        Plain *view = [kind new];
        view.wantsLayer = YES; panel.contentView = view; [panel makeFirstResponder:view];
        [panel makeKeyAndOrderFront:nil];
        spin(1);
        BOOL key = panel.keyWindow;
        for (NSString *letter in @[@"c", @"l", @"i", @"p"]) {
            NSEvent *down = [NSEvent keyEventWithType:NSEventTypeKeyDown location:NSZeroPoint modifierFlags:0 timestamp:NSProcessInfo.processInfo.systemUptime
                windowNumber:panel.windowNumber context:nil characters:letter charactersIgnoringModifiers:letter isARepeat:NO keyCode:8];
            [panel sendEvent:down]; spin(.1);
        }
        if (last) report(@"visible");
        printf("{\"arm\":\"%s\",\"key\":%d,\"keys\":%lu}\n", arm.UTF8String, key, (unsigned long)view->keys);
        [panel orderOut:nil]; view.layer.contents = nil; panel.contentView = nil; [panel close];
    }
}

int main(int argc, char **argv) {
    @autoreleasepool {
        arm = @(argv[1]);
        report(@"main");
        [NSApplication sharedApplication];
        [NSApp setActivationPolicy:NSApplicationActivationPolicyAccessory];
        NSStatusItem *item = [NSStatusBar.systemStatusBar statusItemWithLength:NSSquareStatusItemLength];
        item.button.image = [[NSImage alloc] initWithSize:NSMakeSize(18, 18)];
        NSMenu *menu = [NSMenu new]; [menu addItemWithTitle:@"Quit" action:@selector(terminate:) keyEquivalent:@""]; item.menu = menu;
        EventHotKeyRef hotkey; EventHotKeyID name = {'lean', 1};
        RegisterEventHotKey(kVK_ANSI_V, cmdKey | shiftKey | controlKey, name, GetApplicationEventTarget(), 0, &hotkey);
        [NSApp finishLaunching];
        spin(8);
    }
    malloc_zone_pressure_relief(NULL, 0);
    spin(2); report(@"menu");
    if (![arm isEqual:@"menu"]) {
        for (int i = 1; i <= 12; i++) {
            show(@{@"plain": Plain.class, @"text": Text.class, @"traits": Traits.class, @"nocontext": NoContext.class, @"nokeys": NoKeys.class}[arm], i == 1);
            if (i == 1 || i == 12) {
                spin(5); report([NSString stringWithFormat:@"closed-%d", i]);
                malloc_zone_pressure_relief(NULL, 0); [CATransaction flush];
                spin(1); report([NSString stringWithFormat:@"relieved-%d", i]);
            }
        }
    }
    spin(15); report(@"end");
    printf("READY %d\n", getpid()); fflush(stdout);
    spin(60);
}
