// A screenshot chosen a part of and drawn on, by made-up events. It's never shown, and of no screen: test/card.py.
#define makeKeyAndOrderFront isEqual
#import "../desktop/native/mark.m"
#undef makeKeyAndOrderFront
static int bad;
static void is(bool ok, NSString *what) { printf("%s %s\n", ok ? "ok  " : "FAIL", what.UTF8String); bad += !ok; }
static Marking *view(void) { return g_marks.contentView.subviews.lastObject; }
static void at(NSEventType t, double x, double y) {
    NSEvent *e = [NSEvent mouseEventWithType:t location:NSMakePoint(x, NSHeight(view().bounds) - y) modifierFlags:0 timestamp:0 windowNumber:0 context:nil eventNumber:0 clickCount:1 pressure:1];
    if (t == NSEventTypeLeftMouseDown) [view() mouseDown:e]; else if (t == NSEventTypeLeftMouseUp) [view() mouseUp:e]; else [view() mouseDragged:e];
}
static void drag(double x, double y, double to, double down) { at(NSEventTypeLeftMouseDown, x, y); at(NSEventTypeLeftMouseDragged, (x + to) / 2, (y + down) / 2); at(NSEventTypeLeftMouseDragged, to, down); at(NSEventTypeLeftMouseUp, to, down); }
static void key(NSString *k, int code, NSEventModifierFlags mods) {
    NSEvent *e = [NSEvent keyEventWithType:NSEventTypeKeyDown location:NSZeroPoint modifierFlags:mods timestamp:0 windowNumber:0 context:nil characters:k charactersIgnoringModifiers:k isARepeat:NO keyCode:code];
    if (mods) [view() performKeyEquivalent:e]; else [view() keyDown:e];
}
static CGImageRef g_made;
static int g_given;
static void begin(CGImageRef i) { mark_up(i, NSScreen.mainScreen, ^(CGImageRef m) { g_given++; CGImageRelease(g_made); g_made = m ? CGImageRetain(m) : NULL; }); }
static NSColor *pixel(double x, double y) { return [[[[NSBitmapImageRep alloc] initWithCGImage:g_made] colorAtX:(long)x y:(long)y] colorUsingColorSpace:NSColorSpace.sRGBColorSpace]; }
static bool red(NSColor *c) { return c.redComponent > 0.8 && c.greenComponent < 0.4; }

int main(void) { @autoreleasepool {
    [NSApplication sharedApplication];
    NSSize z = NSScreen.mainScreen.frame.size;
    // (twice as fine as the screen's points; blue above, green below)
    CGColorSpaceRef rgb = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
    CGContextRef c = CGBitmapContextCreate(NULL, z.width * 2, z.height * 2, 8, 0, rgb, (CGBitmapInfo)kCGImageAlphaNoneSkipLast);
    CGContextSetRGBFillColor(c, 0.15, 0.45, 0.3, 1); CGContextFillRect(c, CGRectMake(0, 0, z.width * 2, z.height));
    CGContextSetRGBFillColor(c, 0.15, 0.25, 0.5, 1); CGContextFillRect(c, CGRectMake(0, z.height, z.width * 2, z.height));
    CGImageRef i = CGBitmapContextCreateImage(c);

    begin(i);
    key(@"\r", 36, 0);
    is(g_given == 1 && g_made && CGImageGetWidth(g_made) == z.width * 2 && CGImageGetHeight(g_made) == z.height * 2 && !marking(), @"Enter at once gives all of it, at its own size");
    is(pixel(20, 20).blueComponent > 0.4 && pixel(20, z.height * 2 - 20).greenComponent > 0.4, @"the right way up");

    begin(i);
    drag(200, 150, 600, 450);
    is(NSEqualRects(view().part, NSMakeRect(200, 150, 400, 300)), @"a drag chooses a part");
    drag(600, 450, 700, 500);
    is(NSEqualRects(view().part, NSMakeRect(200, 150, 500, 350)), @"its corner makes it larger");
    drag(400, 300, 300, 200);
    is(NSEqualRects(view().part, NSMakeRect(100, 50, 500, 350)), @"it's moved by its middle");
    key(@"b", 11, 0); drag(150, 100, 350, 200);
    key(@"a", 0, 0); drag(550, 350, 370, 210);
    key(@"p", 35, 0); drag(120, 300, 300, 330);
    drag(120, 380, 500, 380);
    key(@"z", 6, NSEventModifierFlagCommand);
    is(view().strokes.count == 3, @"undo takes the last line away");
    if (getenv("CARD_PICTURE")) {
        NSView *v = g_marks.contentView;
        NSBitmapImageRep *r = [v bitmapImageRepForCachingDisplayInRect:v.bounds];
        [v cacheDisplayInRect:v.bounds toBitmapImageRep:r];
        [[r representationUsingType:NSBitmapImageFileTypePNG properties:@{}] writeToFile:@(getenv("CARD_PICTURE")) atomically:YES];
    }
    [view() pressed:({ NSButton *b = [NSButton new]; b.tag = 12; b; })];
    is(g_given == 2 && CGImageGetWidth(g_made) == 1000 && CGImageGetHeight(g_made) == 700, @"the part, at the picture's own size");
    is(red(pixel(100, 200)) && red(pixel(300, 100)), @"with what was drawn where it was drawn");
    is(!red(pixel(500, 660)) && !red(pixel(300, 200)), @"and nothing where it wasn't");

    begin(i);
    drag(200, 150, 204, 152);
    is(NSIsEmptyRect(view().part), @"a click chooses nothing");
    is(!view().whole.enabled, @"and there's nothing to go back from");
    NSRect some = NSMakeRect(200, 150, 400, 300);
    drag(200, 150, 600, 450);
    is(view().whole.enabled && NSEqualRects(view().part, some), @"a part's chosen");
    at(NSEventTypeLeftMouseDown, 300, 300); at(NSEventTypeLeftMouseUp, 300, 300);
    is(NSEqualRects(view().part, some), @"a click in it leaves it");
    at(NSEventTypeLeftMouseDown, 50, 50); at(NSEventTypeLeftMouseUp, 50, 50);
    is(NSIsEmptyRect(view().part) && !view().whole.enabled, @"a click beside it: the full screen again");
    drag(200, 150, 600, 450);
    [view().whole performClick:nil];
    is(NSIsEmptyRect(view().part), @"its button too");
    drag(200, 150, 600, 450);
    key(@"f", 3, 0);
    is(NSIsEmptyRect(view().part), @"and F");
    begin(i);
    is(g_given == 3 && !g_made && marking(), @"a second one waits for nobody: it's left");
    key(@"\x1b", 53, 0);
    is(g_given == 4 && !g_made && !marking(), @"Escape leaves it");
    return bad;
} }
