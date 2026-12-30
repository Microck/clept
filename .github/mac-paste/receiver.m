// A text window that writes down which keys and pastes reach it, and when. For the paste study only.
// Usage: Receiver <log file> <left edge>. Times are nanoseconds of CLOCK_UPTIME_RAW, which key events use too.
#import <Cocoa/Cocoa.h>
#include <stdarg.h>
#include <time.h>

static FILE *out;

static void note(const char *format, ...) {
    fprintf(out, "%llu ", (unsigned long long)clock_gettime_nsec_np(CLOCK_UPTIME_RAW));
    va_list values;
    va_start(values, format);
    vfprintf(out, format, values);
    va_end(values);
    fputc('\n', out);
    fflush(out);
}

static const char *word(NSString *text) {
    // Never freed, as there are only a few.
    return strdup([text stringByAddingPercentEncodingWithAllowedCharacters:NSCharacterSet.alphanumericCharacterSet].UTF8String);
}

@interface Receiver : NSApplication <NSWindowDelegate>
@end

@implementation Receiver
- (void)sendEvent:(NSEvent *)event {
    NSEventType type = event.type;
    if (type == NSEventTypeKeyDown || type == NSEventTypeKeyUp || type == NSEventTypeFlagsChanged) {
        const char *what = type == NSEventTypeKeyDown ? "down" : type == NSEventTypeKeyUp ? "up" : "flags";
        // The last number is when the event was made, so for Cmd+V when Clept posted it.
        note("key %s %d %lx %.0f", what, (int)event.keyCode, (unsigned long)event.modifierFlags, event.timestamp * 1e9);
    }
    [super sendEvent:event];
}
- (void)windowDidBecomeKey:(NSNotification *)about { note("keyboard on"); }
- (void)windowDidResignKey:(NSNotification *)about { note("keyboard off"); }
@end

@interface Field : NSTextView
@end

@implementation Field
- (void)paste:(id)sender {
    NSArray *types = NSPasteboard.generalPasteboard.types;
    char has[6] = "";
    size_t n = 0;
    if ([types containsObject:NSPasteboardTypeString]) has[n++] = 't';
    if ([types containsObject:NSPasteboardTypeHTML]) has[n++] = 'h';
    if ([types containsObject:NSPasteboardTypeRTF]) has[n++] = 'r';
    if ([types containsObject:NSPasteboardTypePNG]) has[n++] = 'p';
    if ([types containsObject:NSPasteboardTypeFileURL]) has[n++] = 'f';
    has[n] = 0;
    note("paste %s", has);
    // Always at the end and in plain letters, wherever a click has put the cursor and whatever is before it.
    NSString *before = [self.string copy];
    self.selectedRange = NSMakeRange(before.length, 0);
    self.typingAttributes = @{NSFontAttributeName : [NSFont systemFontOfSize:12]};
    [super paste:sender];
    // No string starts with the empty one, says Cocoa.
    BOOL kept = !before.length || [self.string hasPrefix:before];
    NSRange range = NSMakeRange(before.length, kept ? self.string.length - before.length : 0);
    BOOL bold = NO;
    if (range.length) {
        NSFont *font = [self.textStorage attribute:NSFontAttributeName atIndex:range.location effectiveRange:NULL];
        bold = font && ([NSFontManager.sharedFontManager traitsOfFont:font] & NSBoldFontMask);
    }
    // The width in the PNG, which tells the pictures apart.
    unsigned width = 0;
    NSData *png = strchr(has, 'p') ? [NSPasteboard.generalPasteboard dataForType:NSPasteboardTypePNG] : nil;
    if (png.length >= 24) {
        const unsigned char *bytes = png.bytes;
        width = (unsigned)bytes[16] << 24 | bytes[17] << 16 | bytes[18] << 8 | bytes[19];
    }
    NSMutableArray *files = [NSMutableArray array];
    for (NSPasteboardItem *item in NSPasteboard.generalPasteboard.pasteboardItems) {
        NSString *address = [item stringForType:NSPasteboardTypeFileURL];
        if (address) [files addObject:[NSURL URLWithString:address].lastPathComponent ?: @"?"];
    }
    // Words without spaces. A picture is the one character U+FFFC in the text.
    note("pasted %s kept=%d bold=%d width=%u files=%s text=%s", has, kept, bold, width,
         word([files componentsJoinedByString:@"/"]), word([self.string substringWithRange:range]));
}
- (void)insertText:(id)text replacementRange:(NSRange)range {
    note("typed");
    [super insertText:text replacementRange:range];
}
@end

int main(int count, const char **arguments) {
    @autoreleasepool {
        if (count < 3 || !(out = fopen(arguments[1], "a"))) return 1;
        Receiver *app = (Receiver *)[Receiver sharedApplication];
        [app setActivationPolicy:NSApplicationActivationPolicyRegular];
        NSMenu *bar = [NSMenu new], *edit = [[NSMenu alloc] initWithTitle:@"Edit"];
        [bar addItem:[NSMenuItem new]];
        NSMenuItem *item = [[NSMenuItem alloc] initWithTitle:@"Edit" action:NULL keyEquivalent:@""];
        item.submenu = edit;
        [edit addItemWithTitle:@"Paste" action:@selector(paste:) keyEquivalent:@"v"];
        [bar addItem:item];
        app.mainMenu = bar;
        NSRect place = NSMakeRect(atof(arguments[2]), 140, 200, 200);
        NSWindow *window = [[NSWindow alloc] initWithContentRect:place styleMask:NSWindowStyleMaskTitled
                                                         backing:NSBackingStoreBuffered defer:NO];
        window.delegate = app;
        window.releasedWhenClosed = NO;
        Field *field = [[Field alloc] initWithFrame:NSMakeRect(0, 0, 200, 200)];
        field.richText = YES;
        field.importsGraphics = YES;
        // It would add spaces around what is pasted.
        field.smartInsertDeleteEnabled = NO;
        window.contentView = field;
        [window makeFirstResponder:field];
        [window makeKeyAndOrderFront:nil];
        note("ready");
        [app run];
    }
    return 0;
}
