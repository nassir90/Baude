// A film on another host, played over a link of a set speed: how soon it moves, and how soon it does from where it's put. Never heard or seen: test/film.py.
#import "../desktop/native/film.m"
bool g_headless = true, g_quiet = true;
static NSData *g_all;
static double g_rate, g_delay, g_free, g_waited, g_last;
static long long g_got;
static bool g_waits, g_failed;
static dispatch_queue_t host(void) { static dispatch_queue_t q; static dispatch_once_t o; dispatch_once(&o, ^{ q = dispatch_queue_create("host", 0); }); return q; }
static void sends(NSString *which, long long at, void (^then)(NSData *)) {
    dispatch_async(host(), ^{
        NSData *p = [g_all subdataWithRange:NSMakeRange((NSUInteger)at, (NSUInteger)MIN(PIECE, (long long)g_all.length - at))];
        double now = CACurrentMediaTime();
        g_free = MAX(g_free, now + g_delay) + p.length / g_rate;
        dispatch_after(dispatch_time(DISPATCH_TIME_NOW, (int64_t)((g_free - now) * NSEC_PER_SEC)), dispatch_get_main_queue(), ^{ g_got += p.length; then(p); });
    });
    (void)which;
}
void tell(uint32_t w, NSString *op, id json) {
    if ([op isEqual:@"wants"]) return sends(json[@"id"], [json[@"at"] longLongValue], ^(NSData *p) {
        film(w, @"fed", @{ @"id": json[@"id"], @"piece": json[@"at"], @"data": [p base64EncodedStringWithOptions:0] });
    });
    if ([op isEqual:@"played"]) g_failed = true;
    bool waits = [json[@"waits"] boolValue];
    double now = CACurrentMediaTime();
    if (g_waits && g_last > 0) g_waited += now - g_last;
    g_waits = waits; g_last = now;
}
void say_bytes(uint32_t w, uint32_t what, NSString *k, const void *b, size_t n, const void *f) { (void)w; (void)what; (void)k; (void)b; (void)n; (void)f; }
void answer(uint32_t w, NSString *k, id j) { (void)w; (void)k; (void)j; }
void refuse(uint32_t w, NSString *k, NSString *why) { (void)w; (void)k; printf("refused: %s\n", why.UTF8String); g_failed = true; }
void on_main(void (^what)(void)) { if (NSThread.isMainThread) what(); else dispatch_async(dispatch_get_main_queue(), what); }
NSWindow *window_of(uint32_t n) { (void)n; return nil; }
NSString *own_file(NSString *n) { return [NSTemporaryDirectory() stringByAppendingPathComponent:n]; }

static void spin(double s) { [NSRunLoop.currentRunLoop runUntilDate:[NSDate dateWithTimeIntervalSinceNow:s]]; }
// Till it's gone a tenth of a second on from there; -1: it hasn't in so long.
static double moves_from(double at, double most) {
    double began = CACurrentMediaTime();
    while (CACurrentMediaTime() < began + most && !g_failed) {
        spin(0.005);
        Film *f = g_films[@"film"];
        double t = f ? CMTimeGetSeconds(f.player.currentTime) : -1;
        if (f && f.player.timeControlStatus == AVPlayerTimeControlStatusPlaying && t > at + 0.1 && t < at + most) return CACurrentMediaTime() - began;
    }
    return -1;
}
static double put(double at, double most) { film(1, @"at", @{ @"id": @"film", @"film": @7, @"at": @(at) }); spin(0.02); return moves_from(at, most) + 0.02; }

// FILE, how many MB a second, how many seconds there and back.
int main(int n, char **a) { @autoreleasepool {
    if (n < 4) return 2;
    g_all = [NSData dataWithContentsOfFile:@(a[1])];
    g_rate = atof(a[2]) * 1e6; g_delay = atof(a[3]);
    double began = CACurrentMediaTime();
    sends(@"film", 0, ^(NSData *p) { film(1, @"it", @{ @"id": @"film", @"film": @7, @"far": @"a.mp4", @"size": @(g_all.length), @"first": [p base64EncodedStringWithOptions:0], @"wide": @1920 }); });
    moves_from(0, 60);
    double plays = CACurrentMediaTime() - began, share = 100.0 * g_got / g_all.length;
    g_waited = 0;
    spin(12);
    double stood = g_waited;
    // (back to where it's been, on within what's here, then to what isn't)
    double back = put(2, 30); spin(1);
    double near = put(8, 30); spin(1);
    double far = put(CMTimeGetSeconds(g_films[@"film"].player.currentItem.duration) * 2 / 3, 60); spin(1);
    double again = put(5, 30);
    // (at its end, and put back)
    double length = CMTimeGetSeconds(g_films[@"film"].player.currentItem.duration);
    film(1, @"at", @{ @"id": @"film", @"film": @7, @"at": @(length - 0.5) });
    for (int i = 0; i < 4000 && !g_films[@"film"].over; i++) spin(0.005);
    double ended = put(3, 10);
    printf("{\"plays\": %.2f, \"share\": %.1f, \"stood\": %.2f, \"back\": %.2f, \"near\": %.2f, \"far\": %.2f, \"again\": %.2f, \"ended\": %.2f, \"failed\": %s}\n", plays, share, stood, back, near, far, again, ended, g_failed ? "true" : "false");
    return g_failed;
} }
