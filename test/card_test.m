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

static int bad;
static void is(bool ok, NSString *what) { printf("%s %s\n", ok ? "ok  " : "FAIL", what.UTF8String); bad += !ok; }
static void at(NSEventType t, double x, double y) {
    NSEvent *e = [NSEvent mouseEventWithType:t location:NSMakePoint(x, y) modifierFlags:0 timestamp:0 windowNumber:0 context:nil eventNumber:0 clickCount:1 pressure:1];
    NSView *v = g_card.contentView;
    if (t == NSEventTypeLeftMouseDown) [v mouseDown:e]; else if (t == NSEventTypeLeftMouseUp) [v mouseUp:e]; else [v mouseDragged:e];
}
static NSDictionary *says(NSString *words) { return @{ @"on": @YES, @"name": @"Harbour", @"initials": @"H", @"caption": words, @"send": @YES, @"size": @12, @"radius": @12, @"colours": @{} }; }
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
    at(NSEventTypeLeftMouseDown, 120, h - 18);
    at(NSEventTypeLeftMouseDragged, 90000, h - 18);
    at(NSEventTypeLeftMouseUp, 90000, h - 18);
    bool in = false;
    for (NSScreen *s in NSScreen.screens) in |= NSContainsRect(NSInsetRect(s.frame, -1, -1), g_card.frame);
    is(in, @"let go of past the screen, it's back on it");
    return bad != 0;
} }
