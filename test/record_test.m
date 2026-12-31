// A recording made of made-up frames, and where its line and button go. Nothing is shown, and no screen is looked at: test/card.py.
#define orderFrontRegardless description
#define makeKeyAndOrderFront isEqual
#import "../desktop/native/record.m"
#undef orderFrontRegardless
#undef makeKeyAndOrderFront
bool g_headless, g_quiet = true;
static NSDictionary *g_got;
static NSString *g_no;
void answer(uint32_t w, NSString *k, id json) { (void)w; (void)k; g_got = json; }
void refuse(uint32_t w, NSString *k, NSString *why) { (void)w; (void)k; g_no = why; }
void on_main(void (^what)(void)) { what(); }
void card_level(void) {}
bool marking(void) { return false; }
void mark_keys(bool on) { (void)on; }
void reel_up(NSString *path, NSScreen *on, bool seen, void (^keys)(bool), void (^given)(NSString *, NSArray *)) { (void)path; (void)on; (void)seen; (void)keys; (void)given; }
bool may_see_screen(uint32_t w, NSString *k) { (void)w; (void)k; return false; }

static int bad;
static void is(bool ok, NSString *what) { printf("%s %s\n", ok ? "ok  " : "FAIL", what.UTF8String); bad += !ok; }

static CVPixelBufferRef frame(size_t w, size_t h, uint8_t light) {
    CVPixelBufferRef f = NULL;
    CVPixelBufferCreate(NULL, w, h, kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange, (__bridge CFDictionaryRef)@{ (id)kCVPixelBufferIOSurfacePropertiesKey: @{} }, &f);
    CVPixelBufferLockBaseAddress(f, 0);
    memset(CVPixelBufferGetBaseAddressOfPlane(f, 0), light, CVPixelBufferGetBytesPerRowOfPlane(f, 0) * h);
    memset(CVPixelBufferGetBaseAddressOfPlane(f, 1), 128, CVPixelBufferGetBytesPerRowOfPlane(f, 1) * (h / 2));
    CVPixelBufferUnlockBaseAddress(f, 0);
    return f;
}
static bool ended(FilmFile *f, double at) {
    __block bool ok = false;
    dispatch_semaphore_t s = dispatch_semaphore_create(0);
    [f endAt:CMTimeMakeWithSeconds(at, 600) then:^(bool o) { ok = o; dispatch_semaphore_signal(s); }];
    return !dispatch_semaphore_wait(s, dispatch_time(DISPATCH_TIME_NOW, 20 * NSEC_PER_SEC)) && ok;
}
#pragma clang diagnostic ignored "-Wdeprecated-declarations"
static double grey(AVAsset *a, double at) {
    AVAssetImageGenerator *g = [AVAssetImageGenerator assetImageGeneratorWithAsset:a];
    g.requestedTimeToleranceBefore = g.requestedTimeToleranceAfter = kCMTimeZero;
    CGImageRef i = [g copyCGImageAtTime:CMTimeMakeWithSeconds(at, 600) actualTime:NULL error:nil];
    if (!i) return -1;
    double out = [[[NSBitmapImageRep alloc] initWithCGImage:i] colorAtX:20 y:20].redComponent;
    CGImageRelease(i);
    return out;
}
static bool same(NSRect a, NSRect b) { return NSEqualRects(a, b); }

int main(void) { @autoreleasepool {
    [NSApplication sharedApplication];
    NSString *dir = [NSTemporaryDirectory() stringByAppendingPathComponent:NSUUID.UUID.UUIDString];
    [NSFileManager.defaultManager createDirectoryAtPath:dir withIntermediateDirectories:NO attributes:nil error:nil];

    // half a second that changes, then two and a half in which nothing on the screen does: no frames come of those
    NSString *path = [dir stringByAppendingPathComponent:@"a.mp4"];
    FilmFile *f = [[FilmFile alloc] initAt:path wide:320 tall:200];
    for (int i = 0; i <= 15; i++) { CVPixelBufferRef x = frame(320, 200, i < 15 ? 40 : 200); [f frame:x at:CMTimeMakeWithSeconds(100 + i / 30.0, 600)]; CVPixelBufferRelease(x); usleep(20000); }
    is(f.firstAt == 100 && film_bytes(path) > 0, @"how much of it there is can be read as it's made");
    is(ended(f, 103), @"a film is made of the frames that came");
    AVURLAsset *a = [AVURLAsset assetWithURL:[NSURL fileURLWithPath:path]];
    double long_ = CMTimeGetSeconds(a.duration);
    is(fabs(long_ - 3) < 0.1, [NSString stringWithFormat:@"a screen that stays still is filmed till the end (%.2f s of 3)", long_]);
    NSSize z = [a tracksWithMediaType:AVMediaTypeVideo].firstObject.naturalSize;
    is(z.width == 320 && z.height == 200, @"it's the size asked for");
    double first = grey(a, 0.2), last = grey(a, 2.5);
    is(first >= 0 && first < 0.35 && last > 0.65, [NSString stringWithFormat:@"what was there first and last can be seen in it (%.2f, %.2f)", first, last]);

    is([film_size(0) isEqual:@"0 KB"] && [film_size(819200) isEqual:@"820 KB"] && [film_size(4210000) isEqual:@"4.2 MB"] && [film_size(123456789) isEqual:@"123 MB"], @"its size is said in kilobytes, then megabytes");
    is([film_so_far(7.9) isEqual:@"0:07"] && [film_so_far(754) isEqual:@"12:34"] && [film_so_far(3723) isEqual:@"1:02:03"], @"and its length");
    if (getenv("CARD_PICTURES")) {
        StopView *v = [[StopView alloc] initWithFrame:NSMakeRect(0, 0, 126, 28)];
        v.length = film_so_far(754); v.size = @"99.9 MB";
        NSBitmapImageRep *r = [[NSBitmapImageRep alloc] initWithBitmapDataPlanes:NULL pixelsWide:504 pixelsHigh:112 bitsPerSample:8 samplesPerPixel:4 hasAlpha:YES isPlanar:NO colorSpaceName:NSDeviceRGBColorSpace bytesPerRow:0 bitsPerPixel:0];
        r.size = v.bounds.size;
        [v cacheDisplayInRect:v.bounds toBitmapImageRep:r];
        [[r representationUsingType:NSBitmapImageFileTypePNG properties:@{}] writeToFile:[@(getenv("CARD_PICTURES")) stringByAppendingPathComponent:@"stop.png"] atomically:YES];
    }

    FilmFile *none = [[FilmFile alloc] initAt:[dir stringByAppendingPathComponent:@"b.mp4"] wide:320 tall:200];
    is(!ended(none, 5), @"one with no frame at all is no film");

    size_t w, h;
    NSRect r = film_part(NSMakeRect(10.4, 20.2, 101.3, 51.1), NSMakeSize(1440, 900), 2, &w, &h);
    is(w % 2 == 0 && h % 2 == 0 && fabs((double)w / h - r.size.width / r.size.height) < 0.02, @"its sides are even, and its shape's kept");
    r = film_part(NSMakeRect(-50, -50, 5000, 5000), NSMakeSize(1440, 900), 2, &w, &h);
    is(same(r, NSMakeRect(0, 0, 1440, 900)) && w == 1920 && h == 1200, @"never past the screen, nor larger than is any use");

    NSRect screen = NSMakeRect(0, 0, 1440, 900);
    NSRect parts[4] = { NSMakeRect(200, 200, 300, 200), NSMakeRect(200, 0, 300, 200), NSMakeRect(0, 0, 1440, 900), NSMakeRect(0, 100, 16, 16) };
    for (int i = 0; i < 4; i++) is(NSContainsRect(screen, stop_place(parts[i], screen)), [NSString stringWithFormat:@"its button is on the screen (%d)", i]);
    is(!NSIntersectsRect(stop_place(parts[0], screen), parts[0]), @"and outside what's filmed where there's room");

    // dragged from any corner, a press alone chooses nothing, Esc leaves
    PartView *v = [[PartView alloc] initWithFrame:screen];
    __block NSRect got = NSMakeRect(-1, -1, -1, -1);
    __block int times = 0;
    v.done = ^(NSRect x) { got = x; times++; };
    NSEvent *(^at)(NSEventType, double, double) = ^(NSEventType t, double x, double y) { return [NSEvent mouseEventWithType:t location:NSMakePoint(x, y) modifierFlags:0 timestamp:0 windowNumber:0 context:nil eventNumber:0 clickCount:1 pressure:1]; };
    [v mouseDown:at(NSEventTypeLeftMouseDown, 300, 300)]; [v mouseUp:at(NSEventTypeLeftMouseUp, 301, 301)];
    is(times == 0, @"a press alone chooses no part");
    [v mouseDown:at(NSEventTypeLeftMouseDown, 500, 300)]; [v mouseDragged:at(NSEventTypeLeftMouseDragged, 300, 400)]; [v mouseUp:at(NSEventTypeLeftMouseUp, 200, 500)];
    is(times == 1 && got.size.width == 300 && got.size.height == 200 && got.origin.x == 200, @"a part is dragged out from any of its corners");
    [v keyDown:[NSEvent keyEventWithType:NSEventTypeKeyDown location:NSZeroPoint modifierFlags:0 timestamp:0 windowNumber:0 context:nil characters:@"\x1b" charactersIgnoringModifiers:@"\x1b" isARepeat:NO keyCode:53]];
    is(times == 2 && NSIsEmptyRect(got), @"Esc leaves it");

    // a test's: given when it's ended, left without a file
    setenv("BAUDE_FILM_FILE", path.UTF8String, 1);
    screen_film(1, @"k", NSScreen.mainScreen);
    is(filming() == (NSScreen.mainScreen != nil), @"one's being taken");
    if (filming()) {
        film_end(true, false);
        is(!filming() && [g_got[@"path"] hasSuffix:@".mp4"] && [NSFileManager.defaultManager fileExistsAtPath:g_got[@"path"]], @"ended, its file is given");
        if (g_got[@"path"]) [NSFileManager.defaultManager removeItemAtPath:[g_got[@"path"] stringByDeletingLastPathComponent] error:nil];
        screen_film(1, @"k", NSScreen.mainScreen);
        film_end(false, false);
        is(!filming() && !g_got[@"path"], @"left, there's none");
    }
    [NSFileManager.defaultManager removeItemAtPath:dir error:nil];
    return bad ? 1 : 0;
} }
