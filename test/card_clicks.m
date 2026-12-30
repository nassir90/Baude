// The voice card's clicks, off screen, with nothing of the app: clang -fobjc-arc -w -framework AppKit -framework CoreText -o /tmp/card_clicks test/card_clicks.m && /tmp/card_clicks
#import "../desktop/native/card.m"
bool g_headless, g_quiet;
void note(NSString *s) {}
static NSMutableArray *g_got;
void tell(uint32_t w, NSString *op, NSDictionary *d) { [g_got addObject:d[@"press"] ?: @"?"]; }
bool marking(void) { return false; } void mark_end(bool g) {}
NSData *picture_round(NSData *d) { return nil; } NSString *came_with(NSString *n) { return n; }
NSWindow *window_of(uint32_t n) { return nil; } uint32_t app_front(void) { return 1; }
void on_main(void (^b)(void)) { b(); }
static NSEvent *ev(NSEventType t, NSPoint at, int clicks) { return [NSEvent mouseEventWithType:t location:at modifierFlags:0 timestamp:NSProcessInfo.processInfo.systemUptime windowNumber:g_card.windowNumber context:nil eventNumber:0 clickCount:clicks pressure:1]; }
static void click(NSString *name, NSString *what, int clicks, double jog, NSDictionary *mid) {
    [g_got removeAllObjects];
    Card *c = (Card *)g_card.contentView; NSRect r = NSZeroRect;
    for (NSDictionary *b in c.buttons) if ([b[@"do"] isEqual:what]) r = box_of(b);
    NSPoint p = [c convertPoint:NSMakePoint(NSMidX(r), NSMidY(r)) toView:nil];
    [c mouseDown:ev(NSEventTypeLeftMouseDown, p, clicks)];
    if (mid) show(mid);
    if (jog) { p.x += jog; [c mouseDragged:ev(NSEventTypeLeftMouseDragged, p, clicks)]; }
    if (mid) p = [c convertPoint:NSMakePoint(NSMidX(r), NSMidY(r)) toView:nil];
    [c mouseUp:ev(NSEventTypeLeftMouseUp, p, clicks)];
    printf("%-34s -> %s\n", name.UTF8String, [[g_got componentsJoinedByString:@","] UTF8String]);
}
int main(void) { @autoreleasepool {
    [NSApplication sharedApplication]; [NSApp setActivationPolicy:NSApplicationActivationPolicyProhibited];
    g_got = [NSMutableArray array];
    NSMutableDictionary *d = [@{ @"on": @YES, @"name": @"Garden", @"caption": @"one two", @"send": @YES, @"shot": @YES, @"size": @12 } mutableCopy];
    g_is_put = true; g_put = NSMakePoint(-9000, -9000);
    show(d); [g_card orderOut:nil];
    NSMutableDictionary *more = [d mutableCopy]; more[@"caption"] = @"one two three four five six seven eight nine ten eleven twelve thirteen fourteen fifteen";
    click(@"pause, one click", @"pause", 1, 0, nil);
    click(@"send, one click", @"send", 1, 0, nil);
    click(@"pause, second click of two", @"pause", 2, 0, nil);
    click(@"pause, moved 3", @"pause", 1, 3, nil);
    click(@"pause, moved 6", @"pause", 1, 6, nil);
    click(@"pause, words came meanwhile", @"pause", 1, 0, more);
} }
