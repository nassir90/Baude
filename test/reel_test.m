// A recording marked by made-up presses, played and written out. It's never shown: test/card.py.
#define makeKeyAndOrderFront isEqual
#import "../desktop/native/mark.m"
#undef SIDE
#undef LEAST
#import "../desktop/native/reel.m"
#undef makeKeyAndOrderFront
#pragma clang diagnostic ignored "-Wdeprecated-declarations"
bool g_headless, g_quiet = true;
void card_level(void) {}
void on_main(void (^what)(void)) { dispatch_async(dispatch_get_main_queue(), what); }

static int bad;
static void is(bool ok, NSString *what) { printf("%s %s\n", ok ? "ok  " : "FAIL", what.UTF8String); bad += !ok; }
static NSString *g_path;
static NSArray *g_notes;
static int g_given;
static Reel *reel(void) { return (Reel *)marks_view(); }
static void press(NSView *v, double x, double y, double x2, double y2) {
    NSEvent *(^at)(NSEventType, double, double) = ^(NSEventType t, double a, double b) { return [NSEvent mouseEventWithType:t location:[v convertPoint:NSMakePoint(a, b) toView:nil] modifierFlags:0 timestamp:0 windowNumber:0 context:nil eventNumber:0 clickCount:1 pressure:1]; };
    [v mouseDown:at(NSEventTypeLeftMouseDown, x, y)];
    if (x != x2 || y != y2) { [v mouseDragged:at(NSEventTypeLeftMouseDragged, (x + x2) / 2, (y + y2) / 2)]; [v mouseDragged:at(NSEventTypeLeftMouseDragged, x2, y2)]; }
    [v mouseUp:at(NSEventTypeLeftMouseUp, x2, y2)];
}
static void key(NSString *k, unsigned short code, NSEventModifierFlags mods) {
    NSEvent *e = [NSEvent keyEventWithType:NSEventTypeKeyDown location:NSZeroPoint modifierFlags:mods timestamp:0 windowNumber:0 context:nil characters:k charactersIgnoringModifiers:k isARepeat:NO keyCode:code];
    if (mods & NSEventModifierFlagCommand) [reel() performKeyEquivalent:e]; else if (reel().field) [reel().field keyDown:e]; else [reel() keyDown:e];
}
static void wait_for(bool (^done)(void), double most) { NSDate *till = [NSDate dateWithTimeIntervalSinceNow:most]; while (!done() && till.timeIntervalSinceNow > 0) [NSRunLoop.mainRunLoop runUntilDate:[NSDate dateWithTimeIntervalSinceNow:0.02]]; }
static CGImageRef frame_of(NSString *path, double t) CF_RETURNS_RETAINED {
    AVAssetImageGenerator *g = [AVAssetImageGenerator assetImageGeneratorWithAsset:[AVURLAsset assetWithURL:[NSURL fileURLWithPath:path]]];
    g.requestedTimeToleranceBefore = g.requestedTimeToleranceAfter = kCMTimeZero;
    return [g copyCGImageAtTime:CMTimeMakeWithSeconds(t, 6000) actualTime:NULL error:nil];
}
static bool red_at(NSString *path, double t, double x, double y) {
    CGImageRef i = frame_of(path, t);
    if (!i) return false;
    NSBitmapImageRep *r = [[NSBitmapImageRep alloc] initWithCGImage:i];
    bool out = false;
    for (int dx = -4; dx <= 4; dx++) for (int dy = -4; dy <= 4; dy++) { NSColor *c = [[r colorAtX:(long)(x * r.pixelsWide) + dx y:(long)(y * r.pixelsHigh) + dy] colorUsingColorSpace:NSColorSpace.sRGBColorSpace]; if (c.redComponent > 0.7 && c.greenComponent < 0.45 && c.blueComponent < 0.45) out = true; }
    CGImageRelease(i);
    return out;
}
static void picture(const char *name) {
    const char *dir = getenv("CARD_PICTURES");
    if (!dir) return;
    CGImageRef i = frame_of(g_path, reel().time);
    NSView *under = reel().superview.subviews.firstObject;
    CALayer *l = [CALayer layer]; l.frame = under.bounds; l.contents = (__bridge id)i;
    under.layer.sublayers = @[l];
    CGImageRelease(i);
    NSView *v = g_marks.contentView;
    NSBitmapImageRep *r = [v bitmapImageRepForCachingDisplayInRect:v.bounds];
    [v cacheDisplayInRect:v.bounds toBitmapImageRep:r];
    [[r representationUsingType:NSBitmapImageFileTypePNG properties:@{}] writeToFile:[NSString stringWithFormat:@"%s/%s.png", dir, name] atomically:YES];
}
static void begin(NSString *path) { g_path = path; reel_up(path, NSScreen.mainScreen, false, nil, ^(NSString *p, NSArray *n) { g_given++; g_path = p; g_notes = n; }); }

int main(int argc, char **argv) { @autoreleasepool {
    [NSApplication sharedApplication];
    // (a ten-second film: test/card.py gives it where ffmpeg is)
    if (argc < 2 || !NSScreen.mainScreen) { printf("ok   no film to mark here\n"); return 0; }
    NSString *dir = [NSTemporaryDirectory() stringByAppendingPathComponent:NSUUID.UUID.UUIDString];
    [NSFileManager.defaultManager createDirectoryAtPath:dir withIntermediateDirectories:NO attributes:nil error:nil];
    NSString *film = [dir stringByAppendingPathComponent:@"Recording.mp4"];
    [NSFileManager.defaultManager copyItemAtPath:@(argv[1]) toPath:film error:nil];
    NSData *before = [NSData dataWithContentsOfFile:film];

    begin(film);
    is(marking() && fabs(reel().length - 10) < 0.1, @"it's open, at its beginning");
    key(@"\r", 36, 0);
    is(g_given == 1 && [g_path isEqual:film] && [[NSData dataWithContentsOfFile:film] isEqual:before], @"Enter at once gives it as it was recorded");
    begin(film);
    key(@"\x1b", 53, 0);
    is(g_given == 2 && !g_path && !marking(), @"Esc leaves it");

    begin(film);
    key(@"[", 33, 0); key(@"[", 33, 0);
    is([reel().pace.attributedTitle.string hasPrefix:@"0.5×"], @"[ slows it: two of them, half as fast");
    key(@"]", 30, 0);
    is([reel().pace.attributedTitle.string hasPrefix:@"0.75×"], @"] speeds it up");
    key(@"[", 33, 0);
    key(@" ", 49, 0);
    is(reel().plays && reel().player.rate == 0.5f, @"Space plays it, that fast");
    // (this kind of layer is in no picture of a window: it says itself whether it has a frame to show)
    AVPlayerLayer *shows = (AVPlayerLayer *)reel().superview.subviews.firstObject.layer.sublayers.firstObject;
    NSDate *since = NSDate.date;
    wait_for(^bool { return shows.readyForDisplay && reel().time > 0.5; }, 15);
    is(shows.readyForDisplay && reel().time > 0.5 && -since.timeIntervalSinceNow > 0.8, @"its frames are there, and its time goes on, half as fast");
    key(@" ", 49, 0);
    is(!reel().plays && reel().player.rate == 0, @"and pauses it");
    [reel() seek:2];
    key(@"\uF703", 124, 0);
    is(fabs(reel().time - 2 - reel().step) < 0.001, @"an arrow key goes one frame on");
    [reel() seek:2];

    NSSize z = reel().bounds.size;
    press(reel(), z.width * 0.1, z.height * 0.5, z.width * 0.4, z.height * 0.5);
    Stroke *s = reel().strokes.firstObject;
    is(s.tool == ARROW && s.from == 2 && s.to == 5 && !s.tail && reel().chosen == s, @"an arrow is there from the time that's shown, for three seconds");
    [reel() seek:3];
    key(@"t", 17, 0);
    press(reel(), z.width * 0.5, z.height * 0.2, z.width * 0.5, z.height * 0.2);
    is(reel().field != nil, @"a text is typed");
    [reel().field insertText:@"This opens twice" replacementRange:NSMakeRange(0, 0)];
    key(@"\r", 36, 0);
    Stroke *t = reel().strokes.lastObject;
    is(t.tool == TEXT && t.from == 3 && reel().chosen == t && marking(), @"it's chosen once it's left, its bar in a lane of its own");
    picture("reel");

    Lanes *l = reel().lanes;
    NSRect b = [l bar:t];
    press(l, NSMaxX(b) - 2, NSMidY(b), [l x:8], NSMidY(b));
    is(fabs(t.to - 8) < 0.05 && t.from == 3, @"the end of its bar, pulled, is when it goes");
    b = [l bar:t];
    press(l, NSMinX(b) + 2, NSMidY(b), [l x:6], NSMidY(b));
    is(fabs(t.from - 6) < 0.05 && fabs(t.to - 8) < 0.05, @"its beginning, when it comes");
    NSRect all = [l bar:s row:0];
    is([l at:4].count == 1 && [l at:4.9].firstObject == s && NSHeight(l.frame) == 20 + 24 * 2 + 8, @"one lane for all of them, and one for the chosen one");
    press(l, [l x:4], NSMidY(all), [l x:4], NSMidY(all));
    is(reel().chosen == s && fabs(reel().time - 4) < 0.05, @"pressed in the one for all, it's there and it's chosen");
    b = [l bar:s];
    press(l, NSMidX(b), NSMidY(b), NSMidX(b) - ([l x:1] - [l x:0]), NSMidY(b));
    is(fabs(s.from - 1) < 0.05 && fabs(s.to - 4) < 0.05, @"moved by its middle it's as long as it was");
    key(@"z", 6, NSEventModifierFlagCommand);
    is(reel().strokes.firstObject.from == 2, @"⌘Z puts it back");
    key(@"z", 6, NSEventModifierFlagCommand | NSEventModifierFlagShift);
    s = reel().strokes.firstObject; t = reel().strokes.lastObject;
    is(fabs(s.from - 1) < 0.05, @"⇧⌘Z moves it again");
    press(l, [l x:9], 8, [l x:9], 8);
    is(fabs(reel().time - 9) < 0.05 && ![reel() there:t], @"a press on the times goes there");
    press(l, [l x:7], NSMidY(all), [l x:7], NSMidY(all));
    is(reel().chosen == t && [reel() there:t], @"a bar that's pressed shows its mark");
    picture("reel-chosen");
    key(@"b", 11, 0);
    [reel() seek:9.9];
    press(reel(), z.width * 0.6, z.height * 0.6, z.width * 0.8, z.height * 0.8);
    is(reel().strokes.lastObject.to - reel().strokes.lastObject.from > 0.4, @"one made at the very end is there for a moment all the same");
    is(reel().chosen == reel().strokes.lastObject, @"and it's chosen");
    key(@"\x7f", 51, 0);
    is(reel().strokes.count == 2, @"Delete takes the chosen one away");

    // ---- put about while it plays
    __block bool on_its_way = true;
    void (^down)(double, double) = ^(double x, double y) { [reel() mouseDown:[NSEvent mouseEventWithType:NSEventTypeLeftMouseDown location:[reel() convertPoint:NSMakePoint(x, y) toView:nil] modifierFlags:0 timestamp:0 windowNumber:0 context:nil eventNumber:0 clickCount:1 pressure:1]]; };
    void (^to)(double, double) = ^(double x, double y) { [reel() mouseDragged:[NSEvent mouseEventWithType:NSEventTypeLeftMouseDragged location:[reel() convertPoint:NSMakePoint(x, y) toView:nil] modifierFlags:0 timestamp:0 windowNumber:0 context:nil eventNumber:0 clickCount:1 pressure:1]]; };
    void (^up)(void) = ^{ [reel() mouseUp:[NSEvent mouseEventWithType:NSEventTypeLeftMouseUp location:NSZeroPoint modifierFlags:0 timestamp:0 windowNumber:0 context:nil eventNumber:0 clickCount:1 pressure:1]]; };
    void (^till)(double) = ^(double t) { wait_for(^bool { if (!reel().plays) on_its_way = false; return reel().time >= t; }, 20); };
    while (reel().speed < 6) key(@"]", 30, 0);
    [reel() seek:0.5];
    key(@"a", 0, 0);
    key(@" ", 49, 0);
    till(1);
    down(100, 300); to(200, 300); till(2); to(300, 100); till(3); to(400, 300); till(3.5);
    is(on_its_way && reel().plays && reel().strokes.count == 3, @"an arrow drawn while it plays: it goes on playing");
    up();
    __block Stroke *w = reel().strokes.lastObject;
    is(reel().plays && w.head == nil && w.tail.count >= 3 && fabs(w.from - 1) < 0.3 && w.to > 6 && reel().chosen == w, @"let go of, it stays there three seconds more");
    key(@" ", 49, 0);
    NSPoint (^tip)(double) = ^NSPoint(double t) { [reel() seek:t]; return w.at.lastObject.pointValue; };
    is(NSEqualPoints(w.at.firstObject.pointValue, NSMakePoint(100, 300)) && tip(1.7).y > 250 && fabs(tip(2.4).x - 300) < 110 && tip(3.4).x == 400 && tip(5).x == 400, @"its end is where it was put, when it was put there");
    [reel() seek:2.4];
    NSArray *before_it = w.tail;
    NSPoint end = w.at.lastObject.pointValue;
    picture("reel-moves");
    // moved while it stands still: asked first
    down(end.x, end.y); to(500, 350); up();
    is(reel().asks != nil && w.at.lastObject.pointValue.x == 500, @"its end moved while it's paused, it's asked first");
    picture("reel-asks");
    key(@"\x1b", 53, 0);
    w = reel().strokes.lastObject;
    is(!reel().asks && w.tail.count == before_it.count && marking(), @"Esc: it moves as it did");
    down(tip(2.4).x, tip(2.4).y); to(500, 350); up();
    key(@"\r", 36, 0);
    is(!w.tail && NSEqualPoints(tip(1.2), tip(4)) && hypot(tip(4).x - 500, tip(4).y - 350) < 1, @"agreed to, it stays where it was put");
    key(@"z", 6, NSEventModifierFlagCommand);
    w = reel().strokes.lastObject;
    is(w.tail.count == before_it.count, @"⌘Z: it moves again");
    // taken up in the middle of it
    NSPoint late = tip(3.2), early = tip(1.5);
    [reel() seek:1.8];
    key(@" ", 49, 0);
    down(w.at.lastObject.pointValue.x, w.at.lastObject.pointValue.y); to(500, 380); till(2.5); up();
    key(@" ", 49, 0);
    is(hypot(tip(2.4).x - 500, tip(2.4).y - 380) < 25, @"taken up as it plays, its end's where it's put from then on");
    is(hypot(tip(3.2).x - late.x, tip(3.2).y - late.y) < 2 && hypot(tip(1.5).x - early.x, tip(1.5).y - early.y) < 2, @"let go of, it's where it would have been, and before that where it was");
    // its bar, moved: how it moves goes with it
    double first = w.tail.firstObject.t, starts = w.from;
    b = [l bar:w];
    press(l, NSMidX(b), NSMidY(b), NSMidX(b) + [l x:2] - [l x:0], NSMidY(b));
    is(fabs(w.tail.firstObject.t - first - (w.from - starts)) < 0.001 && w.from > starts + 1, @"its bar moved, it moves later too");
    key(@"z", 6, NSEventModifierFlagCommand);
    w = reel().strokes.lastObject;
    // Esc gives up what's being done, then what's chosen, and only then leaves, asking
    [reel() seek:7];
    key(@" ", 49, 0);
    down(50, 60); to(90, 90); key(@"\x1b", 53, 0); up();
    is(reel().strokes.count == 3 && marking(), @"Esc while one's drawn: that one goes, and nothing else");
    key(@" ", 49, 0);
    if (reel().plays) key(@" ", 49, 0);
    [reel() setChosen:reel().strokes.lastObject];
    key(@"\x1b", 53, 0);
    is(!reel().chosen && marking() && !reel().asks, @"Esc lets go of the chosen one");
    int left = g_given;
    key(@"\x1b", 53, 0);
    is(reel().asks && marking(), @"and then asks before what's marked is lost");
    key(@"\x1b", 53, 0);
    is(!reel().asks && marking() && g_given == left && NSHeight(l.frame) == 20 + 24 + 8, @"Esc again stays; with none chosen there's one lane");
    is([reel() speeds].numberOfItems == 9 && [[reel() speeds] itemAtIndex:6].state == NSControlStateValueOn, @"its speeds are in a menu");
    l.over = 4; [l tells];
    is(!l.among.hidden && l.among.marks.count == 1, @"the pointer over a time says what's there");
    picture("reel-over");
    l.over = -1; [l tells];
    down(100, 300); up();
    w = reel().strokes.lastObject;
    NSPoint at_2 = tip(2.4), at_4 = tip(5);

    int had = g_given;
    key(@"\r", 36, 0);
    wait_for(^bool { return g_given > had; }, 60);
    is([g_path isEqual:film] && !marking(), @"given, it has the name it had");
    AVAsset *a = [AVURLAsset assetWithURL:[NSURL fileURLWithPath:film]];
    is(fabs(CMTimeGetSeconds(a.duration) - 10) < 0.15, @"and is as long");
    is(!red_at(film, 0.5, 0.25, 0.5) && red_at(film, 2.5, 0.25, 0.5) && !red_at(film, 4.5, 0.25, 0.5), @"the arrow's in the picture while its bar is there, and only then");
    is(red_at(film, 2.4, at_2.x / z.width, at_2.y / z.height) && !red_at(film, 5, at_2.x / z.width, at_2.y / z.height) && red_at(film, 5, at_4.x / z.width, at_4.y / z.height), @"the one that moves is in the picture where it was then");
    NSDictionary *n = g_notes.firstObject;
    is(g_notes.count == 1 && [(NSString *)n[@"text"] isEqualToString:@"This opens twice"] && fabs([n[@"from"] doubleValue] - 6) < 0.05 && fabs([n[@"to"] doubleValue] - 8) < 0.05, @"what's written is said, and from when to when");
    if (argc > 2) [NSFileManager.defaultManager copyItemAtPath:film toPath:@(argv[2]) error:nil];
    [NSFileManager.defaultManager removeItemAtPath:dir error:nil];
    return bad ? 1 : 0;
} }
