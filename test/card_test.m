// The voice card, moved and pressed by made-up events. It's never shown: test/card.py.
#define orderFrontRegardless description
#import "../desktop/native/card.m"
#undef orderFrontRegardless
bool g_headless, g_quiet;
static NSString *g_told = @"";
void tell(uint32_t w, NSString *op, id json) { (void)w; (void)op; g_told = json[@"press"]; }
void on_main(void (^what)(void)) { what(); }
void note(NSString *line) { (void)line; }
NSData *picture_round(NSData *any) { return any; }
NSWindow *window_of(uint32_t n) { (void)n; return nil; }
NSString *came_with(NSString *name) { return name; }
uint32_t app_front(void) { return 0; }
static bool g_marking, g_given, g_left, g_filming;
bool filming(void) { return g_filming; }
bool marking(void) { return g_marking; }
void mark_end(bool give) { g_marking = false; if (give) g_given = true; else g_left = true; }

static int bad;
static void is(bool ok, NSString *what) { printf("%s %s\n", ok ? "ok  " : "FAIL", what.UTF8String); bad += !ok; }
static void at(NSEventType t, double x, double y) {
    NSEvent *e = [NSEvent mouseEventWithType:t location:NSMakePoint(x, y) modifierFlags:0 timestamp:0 windowNumber:0 context:nil eventNumber:0 clickCount:1 pressure:1];
    NSView *v = g_card.contentView;
    if (t == NSEventTypeLeftMouseDown) [v mouseDown:e]; else if (t == NSEventTypeLeftMouseUp) [v mouseUp:e]; else [v mouseDragged:e];
}
static NSDictionary *says(NSString *words) { return @{ @"on": @YES, @"name": @"Harbour", @"initials": @"H", @"caption": words, @"send": @YES, @"shot": @YES, @"size": @12, @"radius": @12, @"colours": @{} }; }
static NSPoint top(void) { return NSMakePoint(NSMinX(g_card.frame), NSMaxY(g_card.frame)); }
static bool by(NSPoint a, NSPoint b, double x, double y) { return fabs(b.x - a.x - x) < 1 && fabs(b.y - a.y - y) < 1; }

int main(void) { @autoreleasepool {
    [NSApplication sharedApplication];
    card(says(@""));
    double h = g_card.frame.size.height;
    // (its name, the edge, its picture, between its buttons, a button: x and how far down)
    double holds[5][2] = { { 120, 18 }, { 4, 4 }, { 30, 30 }, { 160, 45 }, { 75, 45 } };
    for (int i = 0; i < 5; i++) {
        [g_card setFrameOrigin:NSZeroPoint];
        NSPoint was = top();
        double x = holds[i][0], y = h - holds[i][1];
        at(NSEventTypeLeftMouseDown, x, y);
        at(NSEventTypeLeftMouseDragged, x + 150, y + 90);
        card(says(@"count the boats in the harbour before the tide turns and write them all down"));
        is(by(was, top(), 150, 90), [NSString stringWithFormat:@"moved by hold %d, and new words leave it there", i]);
        at(NSEventTypeLeftMouseDragged, x + 300, y + 200);
        card(says(@""));
        at(NSEventTypeLeftMouseUp, x + 300, y + 200);
        is(by(was, top(), 300, 200) && !g_told.length, [NSString stringWithFormat:@"let go of where it is, nothing pressed (%d)", i]);
    }
    NSPoint put = top();
    card(@{ @"on": @NO });
    card(says(@""));
    is(by(put, top(), 0, 0), @"it comes back where it was put");
    [g_card setFrameOrigin:NSZeroPoint];
    at(NSEventTypeLeftMouseDown, 75, h - 45);
    at(NSEventTypeLeftMouseDragged, 77, h - 45);
    at(NSEventTypeLeftMouseUp, 77, h - 45);
    is([g_told isEqual:@"pause"], @"a press that trembles is a press");
    [g_card setFrameOrigin:NSZeroPoint];
    at(NSEventTypeLeftMouseDown, 189, h - 45);
    at(NSEventTypeLeftMouseUp, 189, h - 45);
    is([g_told isEqual:@"shot"], @"the screenshot's button, just before the one that sends");
    Card *c = (Card *)g_card.contentView;
    void (^wait)(double) = ^(double s) { [NSRunLoop.currentRunLoop runUntilDate:[NSDate dateWithTimeIntervalSinceNow:s]]; };
    g_told = @"";
    at(NSEventTypeLeftMouseDown, 189, h - 45);
    wait(0.1);
    is(c.grown == 0, @"held a moment, it's as it was");
    wait(0.5);
    is(c.grown == 1 && c.grownBox.size.width == 70, @"held on, it grows into Record");
    at(NSEventTypeLeftMouseUp, 189, h - 45);
    is([g_told isEqual:@"record"] && c.grown == 0, @"let go of, it records, and is small again");
    g_told = @"";
    at(NSEventTypeLeftMouseDown, 189, h - 45);
    wait(0.6);
    at(NSEventTypeLeftMouseUp, 189, h + 60);
    is(!g_told.length && c.grown == 0, @"let go of off it, nothing's recorded");
    g_filming = true;
    at(NSEventTypeLeftMouseDown, 189, h - 45);
    wait(0.6);
    is(c.grown == 0, @"while it records it doesn't grow");
    at(NSEventTypeLeftMouseUp, 189, h - 45);
    is([g_told isEqual:@"shot"], @"and a press ends it");
    g_filming = false;
    is(g_card.level == NSFloatingWindowLevel, @"over the apps");
    g_marking = true; card_level();
    is(g_card.level > NSPopUpMenuWindowLevel, @"over a screenshot that's being marked too");
    g_told = @"";
    at(NSEventTypeLeftMouseDown, 120, h - 18); at(NSEventTypeLeftMouseUp, 120, h - 18);
    is(g_marking && !g_told.length, @"pressed anywhere but on a button then, Baude stays where it is");
    at(NSEventTypeLeftMouseDown, 75, h - 45); at(NSEventTypeLeftMouseUp, 75, h - 45);
    is(g_marking && [g_told isEqual:@"pause"], @"paused, it's still being marked");
    at(NSEventTypeLeftMouseDown, 220, h - 45); at(NSEventTypeLeftMouseUp, 220, h - 45);
    is(g_given && !g_left && [g_told isEqual:@"send"], @"sent, the screenshot goes as it is");
    g_marking = true;
    at(NSEventTypeLeftMouseDown, 110, h - 45); at(NSEventTypeLeftMouseUp, 110, h - 45);
    is(g_left && [g_told isEqual:@"end"], @"cancelled, it's left");
    card_level();
    if (getenv("CARD_PICTURE")) {
        NSMutableDictionary *d = [says(@"why is this button [Image 1] not lit") mutableCopy];
        d[@"colours"] = @{ @"ground": @[@54, @54, @58], @"rule": @[@80, @80, @84], @"ink": @[@255, @255, @255], @"accent": @[@120, @174, @237], @"accent_ground": @[@53, @132, @228], @"accent_ink": @[@255, @255, @255], @"red": @[@255, @123, @99], @"top": @[@200, @120, @60], @"bottom": @[@150, @80, @30], @"letters": @[@255, @255, @255] };
        card(d);
        NSView *v = g_card.contentView;
        NSBitmapImageRep *r = [[NSBitmapImageRep alloc] initWithBitmapDataPlanes:NULL pixelsWide:v.bounds.size.width * 3 pixelsHigh:v.bounds.size.height * 3 bitsPerSample:8 samplesPerPixel:4 hasAlpha:YES isPlanar:NO colorSpaceName:NSDeviceRGBColorSpace bytesPerRow:0 bitsPerPixel:0];
        r.size = v.bounds.size;
        [v cacheDisplayInRect:v.bounds toBitmapImageRep:r];
        [[r representationUsingType:NSBitmapImageFileTypePNG properties:@{}] writeToFile:@(getenv("CARD_PICTURE")) atomically:YES];
        card(says(@""));
    }
    [g_card setFrameOrigin:NSZeroPoint];
    at(NSEventTypeLeftMouseDown, 120, h - 18);
    at(NSEventTypeLeftMouseDragged, 90000, h - 18);
    at(NSEventTypeLeftMouseUp, 90000, h - 18);
    bool in = false;
    for (NSScreen *s in NSScreen.screens) in |= NSContainsRect(NSInsetRect(s.frame, -1, -1), g_card.frame);
    is(in, @"let go of past the screen, it's back on it");
    return bad != 0;
} }
