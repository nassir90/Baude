// Films in the large view. What's drawn there is the app's own, so each frame is handed over as a web page's is, at the size it's drawn.
#import <AVFoundation/AVFoundation.h>
#import <CoreMedia/CoreMedia.h>
#import <CommonCrypto/CommonDigest.h>
#import <CoreVideo/CoreVideo.h>
#import <ImageIO/ImageIO.h>
#import <sys/stat.h>
#import "native.h"

@interface Film : NSObject
@property(strong) NSString *which;
@property uint32_t window, slot;
@property(strong) AVPlayer *player;
@property(strong) AVPlayerItemVideoOutput *out;
@property(strong) dispatch_source_t clock;
@property(strong) id ends;
@property double length, told;
// How fast it plays.
@property float speed;
@property bool on, over;
// It's another host's, read as it's played.
@property bool far;
// It moves once so many seconds from where it is are here: few as it begins or is put somewhere, more each time it runs out. `ran`: it has moved since.
@property double need, tried;
@property bool ran;
// One that goes round, quietly, for as long as it's in sight: nothing's said of where it is. `cut`: only so much of its middle is drawn.
@property bool loops;
@property CGSize cut;
@property(atomic) bool hidden;
// What it was given as, where it wasn't a file: gone with it.
@property(strong) NSString *lent;
// A GIF, the picture it's on, and when its next is due.
@property(strong) id gif;
@property size_t nth;
@property double due;
// A frame's been handed over and the app hasn't turned since: the next waits, so none pile up behind a busy one.
@property(atomic) bool busy;
@end
@implementation Film
@end
// (the main thread's)
static NSMutableDictionary<NSString *, Film *> *g_films;

static dispatch_queue_t reel(void) {
    static dispatch_queue_t q;
    static dispatch_once_t once;
    dispatch_once(&once, ^{ q = dispatch_queue_create("baude.films", dispatch_queue_attr_make_with_qos_class(NULL, QOS_CLASS_USER_INITIATED, 0)); });
    return q;
}

static double now_at(Film *f) {
    double t = f.over ? f.length : CMTimeGetSeconds(f.player.currentTime);
    return isfinite(t) && t > 0 ? MIN(t, f.length) : 0;
}

// A film on another host: read a piece at a time as it's played, by way of the app, which asks the host (`wants`, answered by `piece`).
// (small: nothing of one is of use till all of it has come)
#define PIECE (128 * 1024)
#define NEAR_BY (2LL << 20)
// Seconds that are enough to begin on, to go on once it has run out, and that at most.
#define SOON_S 0.5
#define AGAIN_S 2.0
#define AGAIN_MOST_S 8.0
#define AHEAD_S 30.0
// An ask's film that's read as it plays goes round its first seconds.
#define ROUND_S 20.0
#define HELD_MOST 1024
// A look at one, for its picture, reads 24 MB at most.
#define FACE_PIECES 192
@interface Far : NSObject <AVAssetResourceLoaderDelegate>
@property(strong) NSString *which, *type;
@property uint32_t window;
@property long long size;
@property bool gone;
// How many pieces may be read in all, where it's looked at and not played; 0: as many as it takes.
@property int most;
// Where it's played, and how far on it may be read: set as it goes.
@property long long upto;
// Where what says where everything is begins, if it's after the rest, as cameras write it: nothing plays without it, so it's asked for before anything else. 0: it isn't.
@property long long tail;
// How many pieces are asked for at once: as many as come soon, so that what's asked for where it's put doesn't wait behind many others.
@property NSUInteger wide;
@property(strong) NSMutableArray<AVAssetResourceLoadingRequest *> *asks;
@property(strong) NSMutableDictionary<NSNumber *, NSData *> *had;
@property(strong) NSMutableDictionary<NSNumber *, NSNumber *> *asked;
@end
static NSMutableDictionary<NSString *, Far *> *g_fars;

// (all of a Far's is this one's)
static dispatch_queue_t pieces(void) {
    static dispatch_queue_t q;
    static dispatch_once_t once;
    dispatch_once(&once, ^{ q = dispatch_queue_create("baude.films.far", dispatch_queue_attr_make_with_qos_class(NULL, QOS_CLASS_USER_INITIATED, 0)); });
    return q;
}

@implementation Far
- (instancetype)init {
    if ((self = [super init])) { _asks = [NSMutableArray array]; _had = [NSMutableDictionary dictionary]; _asked = [NSMutableDictionary dictionary]; _wide = 4; }
    return self;
}
- (void)want:(long long)n {
    if (self.had[@(n)] || self.asked[@(n)]) return;
    self.asked[@(n)] = @(CACurrentMediaTime());
    tell(self.window, @"wants", @{ @"id": self.which, @"at": @(n * PIECE), @"most": @(PIECE) });
}
// What it begins with, in whole pieces, and where its index is.
- (void)begins:(NSData *)all {
    for (long long at = 0; at < (long long)all.length; at += PIECE) {
        long long n = MIN(PIECE, (long long)all.length - at);
        if (n == PIECE || at + n == self.size) self.had[@(at / PIECE)] = [all subdataWithRange:NSMakeRange((NSUInteger)at, (NSUInteger)n)];
    }
    const uint8_t *b = all.bytes;
    unsigned long long at = 0;
    while (at + 16 <= all.length) {
        unsigned long long n = CFSwapInt32BigToHost(*(const uint32_t *)(const void *)(b + at));
        if (!memcmp(b + at + 4, "moov", 4)) return;
        if (n == 1) { uint64_t big; memcpy(&big, b + at + 8, 8); n = CFSwapInt64BigToHost(big); }
        if (n < 8 || n >= (unsigned long long)self.size - at) return;
        at += n;
    }
    if (at >= all.length) self.tail = (long long)at;
}
// What's asked for is given as far as it's here, and what isn't is asked for: first the little that's asked for exactly, which is what the player waits
// for, with the few after it, as it goes on to those one by one; then what's read ahead, the newest first: that's where it was sent to.
- (void)feed {
    if (self.tail) {
        bool all = true;
        for (long long n = self.tail / PIECE; n * PIECE < self.size; n++) {
            if (self.had[@(n)]) continue;
            all = false;
            if (self.asked.count < 8) [self want:n];
        }
        if (all) self.tail = 0;
    }
    bool newest = true;
    NSArray *all = self.asks.reverseObjectEnumerator.allObjects;
    NSPredicate *ahead = [NSPredicate predicateWithBlock:^BOOL(AVAssetResourceLoadingRequest *r, NSDictionary *_) { (void)_; return r.dataRequest.requestsAllDataToEndOfResource; }];
    all = [[all filteredArrayUsingPredicate:[NSCompoundPredicate notPredicateWithSubpredicate:ahead]] arrayByAddingObjectsFromArray:[all filteredArrayUsingPredicate:ahead]];
    for (AVAssetResourceLoadingRequest *r in all) {
        if (r.finished || r.cancelled) { [self.asks removeObject:r]; continue; }
        AVAssetResourceLoadingDataRequest *d = r.dataRequest;
        long long at = d.currentOffset ?: d.requestedOffset, end = d.requestsAllDataToEndOfResource ? self.size : MIN(self.size, d.requestedOffset + (long long)d.requestedLength);
        NSData *p;
        while (at < end && (p = self.had[@(at / PIECE)])) {
            long long in = at % PIECE;
            if (in >= (long long)p.length) break;
            NSData *part = [p subdataWithRange:NSMakeRange((NSUInteger)in, (NSUInteger)MIN((long long)p.length - in, end - at))];
            [d respondWithData:part];
            at += (long long)part.length;
        }
        if (at >= end) { [r finishLoading]; [self.asks removeObject:r]; continue; }
        long long nth = at / PIECE;
        if (at >= MAX(d.requestedOffset + NEAR_BY, self.upto) || self.tail) continue;
        if (!d.requestsAllDataToEndOfResource) { for (long long n = nth; n < nth + 4 && n * PIECE < self.size; n++) [self want:n]; continue; }
        // (the first of where it was sent to waits for none of the others)
        if (newest) [self want:nth];
        newest = false;
        for (long long n = nth; n < nth + (long long)self.wide && n * PIECE < end && self.asked.count < self.wide; n++) [self want:n];
    }
}
- (void)took:(NSData *)all at:(long long)at {
    NSNumber *n = @(at / PIECE);
    double took = CACurrentMediaTime() - self.asked[n].doubleValue;
    self.wide = took < 0.4 ? MIN(16, self.wide + 1) : took > 1 ? MAX(2, self.wide - 1) : self.wide;
    [self.asked removeObjectForKey:n];
    if (all.length) self.had[n] = all;
    if (self.most && --self.most == 0) return [self end];
    // (a long one isn't held whole: what's furthest from here goes)
    while (self.had.count > HELD_MOST) {
        NSNumber *far = nil;
        for (NSNumber *x in self.had) if (x.longLongValue && (!far || llabs(x.longLongValue - n.longLongValue) > llabs(far.longLongValue - n.longLongValue))) far = x;
        [self.had removeObjectForKey:far];
    }
    [self feed];
}
- (void)end {
    self.gone = true;
    for (AVAssetResourceLoadingRequest *r in self.asks) if (!r.finished) [r finishLoadingWithError:[NSError errorWithDomain:NSURLErrorDomain code:NSURLErrorNetworkConnectionLost userInfo:nil]];
    [self.asks removeAllObjects];
    [self.had removeAllObjects];
}
- (BOOL)resourceLoader:(AVAssetResourceLoader *)l shouldWaitForLoadingOfRequestedResource:(AVAssetResourceLoadingRequest *)r {
    (void)l;
    if (self.gone) return NO;
    r.contentInformationRequest.contentType = self.type;
    r.contentInformationRequest.contentLength = self.size;
    r.contentInformationRequest.byteRangeAccessSupported = YES;
    if (!r.dataRequest) { [r finishLoading]; return YES; }
    [self.asks addObject:r];
    [self feed];
    return YES;
}
- (void)resourceLoader:(AVAssetResourceLoader *)l didCancelLoadingRequest:(AVAssetResourceLoadingRequest *)r { (void)l; [self.asks removeObject:r]; }
@end

static AVURLAsset *far_film(uint32_t window, NSDictionary *d, NSString *which) {
    NSString *kind = [d[@"far"] pathExtension].lowercaseString;
    Far *f = [Far new];
    f.which = which;
    f.window = window;
    f.size = [d[@"size"] longLongValue];
    f.type = [kind isEqual:@"mov"] ? AVFileTypeQuickTimeMovie : [kind isEqual:@"m4v"] ? AVFileTypeAppleM4V : AVFileTypeMPEG4;
    f.most = [d[@"face"] doubleValue] > 0 ? FACE_PIECES : 0;
    NSData *first = [[NSData alloc] initWithBase64EncodedString:d[@"first"] ?: @"" options:NSDataBase64DecodingIgnoreUnknownCharacters];
    if (first.length) [f begins:first];
    dispatch_sync(pieces(), ^{ if (!g_fars) g_fars = [NSMutableDictionary dictionary]; [g_fars[which] end]; g_fars[which] = f; });
    AVURLAsset *a = [AVURLAsset assetWithURL:[NSURL URLWithString:[NSString stringWithFormat:@"baude-film://far/%@.%@", NSUUID.UUID.UUIDString, kind.length ? kind : @"mp4"]]];
    [a.resourceLoader setDelegate:f queue:pieces()];
    return a;
}

static void far_ends(NSString *which) { dispatch_async(pieces(), ^{ [g_fars[which] end]; [g_fars removeObjectForKey:which]; }); }

static void far_piece(NSString *which, NSDictionary *d) {
    dispatch_async(pieces(), ^{ @autoreleasepool {
        Far *f = g_fars[which];
        if ([d[@"failed"] boolValue]) return [f end];
        [f took:[[NSData alloc] initWithBase64EncodedString:d[@"data"] ?: @"" options:NSDataBase64DecodingIgnoreUnknownCharacters] at:[d[@"piece"] longLongValue]];
    } });
}

// So many seconds of it may be read, of so many.
static void far_upto(NSString *which, double to, double length) {
    dispatch_async(pieces(), ^{
        Far *f = g_fars[which];
        if (!f || length <= 0) return;
        f.upto = (long long)((double)f.size * MIN(1, to / length));
        [f feed];
    });
}

// How far on from here it's been read.
static double ready_to(Film *f) {
    double now = now_at(f), to = now;
    for (NSValue *v in f.player.currentItem.loadedTimeRanges) {
        CMTimeRange r = v.CMTimeRangeValue;
        double from = CMTimeGetSeconds(r.start), end = from + CMTimeGetSeconds(r.duration);
        if (from <= now + 0.1 && end > to) to = end;
    }
    return MIN(to, f.length);
}

// It doesn't wait to be sure of all of it, as a player does by itself: what's here is played.
static void soon(Film *f) {
    if (!f.far || !f.on) return;
    if (f.player.timeControlStatus == AVPlayerTimeControlStatusPlaying) { f.ran = true; return; }
    if (f.player.timeControlStatus != AVPlayerTimeControlStatusWaitingToPlayAtSpecifiedRate || CACurrentMediaTime() < f.tried + 0.25) return;
    if (f.ran) { f.ran = false; f.need = MIN(AGAIN_MOST_S, MAX(AGAIN_S, f.need * 2)); }
    double to = ready_to(f);
    if (to < now_at(f) + f.need && to < f.length - 0.1) return;
    f.tried = CACurrentMediaTime();
    [f.player playImmediatelyAtRate:f.speed];
}

static void where(Film *f) {
    f.told = CACurrentMediaTime();
    NSMutableDictionary *d = [@{ @"id": f.which, @"at": @(now_at(f)), @"length": @(f.length), @"on": @(f.on) } mutableCopy];
    if (f.far) {
        d[@"ready"] = @(ready_to(f));
        d[@"waits"] = @(f.on && f.player.timeControlStatus == AVPlayerTimeControlStatusWaitingToPlayAtSpecifiedRate);
        far_upto(f.which, now_at(f) + AHEAD_S * MAX(1, f.speed), f.length);
    }
    tell(f.window, @"playing", d);
}

static void let_go(Film *f) {
    if (!f) return;
    [g_films removeObjectForKey:f.which];
    dispatch_source_cancel(f.clock);
    if (f.ends) [NSNotificationCenter.defaultCenter removeObserver:f.ends];
    [f.player pause];
    [f.player replaceCurrentItemWithPlayerItem:nil];
    if (f.far) far_ends(f.which);
    if (f.lent) [NSFileManager.defaultManager removeItemAtPath:f.lent error:nil];
}

static void send_frame(Film *f, NSData *out) {
    f.busy = true;
    say_bytes(f.window, SAY_PIXELS, @"", out.bytes, out.length, NULL);
    on_main(^{ f.busy = false; });
}

static NSMutableData *frame_of(Film *f, size_t w, size_t h) {
    NSMutableData *out = [NSMutableData dataWithLength:12 + w * h * 4];
    uint32_t *head = out.mutableBytes;
    head[0] = f.slot; head[1] = (uint32_t)w; head[2] = (uint32_t)h;
    return out;
}

// How much smaller than it is it's handed over, and how much of its middle.
static double fitted(NSDictionary *d, double w, double h, CGSize *cut) {
    double cw = [d[@"w"] doubleValue], ch = [d[@"h"] doubleValue];
    if (![d[@"cut"] boolValue] || cw < 1 || ch < 1) {
        double most = cw >= 1 ? MAX(cw, ch) : [d[@"wide"] doubleValue] ?: 1920, k = MIN(1, most / MAX(w, h));
        *cut = CGSizeMake(MAX(2, round(w * k)), MAX(2, round(h * k)));
        return k;
    }
    double part_w = MIN(w, h * cw / ch), k = MIN(1, cw / part_w);
    *cut = CGSizeMake(MAX(2, floor(part_w * k)), MAX(2, floor(part_w * ch / cw * k)));
    return k;
}

static double shown_for(CGImageSourceRef from, size_t n) {
    NSDictionary *all = CFBridgingRelease(CGImageSourceCopyPropertiesAtIndex(from, n, NULL)), *d = all[(id)kCGImagePropertyGIFDictionary];
    double t = [d[(id)kCGImagePropertyGIFUnclampedDelayTime] doubleValue] ?: [d[(id)kCGImagePropertyGIFDelayTime] doubleValue];
    // (as browsers have it)
    return t < 0.011 ? 0.1 : t;
}

static void next_of_gif(Film *f) {
    double now = CACurrentMediaTime();
    if (f.busy || f.hidden || now < f.due) return;
    CGImageSourceRef from = (__bridge CGImageSourceRef)f.gif;
    CGImageRef i = CGImageSourceCreateImageAtIndex(from, f.nth, NULL);
    f.due = MAX(f.due + shown_for(from, f.nth), now);
    f.nth = (f.nth + 1) % CGImageSourceGetCount(from);
    if (!i) return;
    size_t w = (size_t)f.cut.width, h = (size_t)f.cut.height;
    double k = MAX(w / (double)CGImageGetWidth(i), h / (double)CGImageGetHeight(i)), iw = CGImageGetWidth(i) * k, ih = CGImageGetHeight(i) * k;
    NSMutableData *out = frame_of(f, w, h);
    CGColorSpaceRef space = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
    CGContextRef c = CGBitmapContextCreate((uint8_t *)out.mutableBytes + 12, w, h, 8, w * 4, space, (CGBitmapInfo)kCGImageAlphaPremultipliedLast);
    CGColorSpaceRelease(space);
    if (c) { CGContextDrawImage(c, CGRectMake((w - iw) / 2, (h - ih) / 2, iw, ih), i); CGContextRelease(c); send_frame(f, out); }
    CGImageRelease(i);
}

static void hand_over(Film *f) {
    CMTime t = [f.out itemTimeForHostTime:CACurrentMediaTime()];
    if (f.busy || f.hidden || ![f.out hasNewPixelBufferForItemTime:t]) return;
    CVPixelBufferRef b = [f.out copyPixelBufferForItemTime:t itemTimeForDisplay:NULL];
    if (!b) return;
    if (CVPixelBufferLockBaseAddress(b, kCVPixelBufferLock_ReadOnly) == kCVReturnSuccess) {
        size_t bw = CVPixelBufferGetWidth(b), bh = CVPixelBufferGetHeight(b), row = CVPixelBufferGetBytesPerRow(b);
        size_t w = MIN(bw, (size_t)f.cut.width), h = MIN(bh, (size_t)f.cut.height), left = (bw - w) / 2, top = (bh - h) / 2;
        const uint8_t *from = CVPixelBufferGetBaseAddress(b);
        NSMutableData *out = frame_of(f, w, h);
        uint32_t *to = (uint32_t *)out.mutableBytes + 3;
        for (size_t y = 0; from && y < h; y++, to += w) {
            const uint32_t *line = (const uint32_t *)(const void *)(from + (top + y) * row) + left;
            for (size_t x = 0; x < w; x++) { uint32_t p = line[x]; to[x] = 0xff000000u | (p & 0xff00u) | (p >> 16 & 0xffu) | (p & 0xffu) << 16; }
        }
        CVPixelBufferUnlockBaseAddress(b, kCVPixelBufferLock_ReadOnly);
        send_frame(f, out);
    }
    CVPixelBufferRelease(b);
}

static void go_on(Film *f, NSDictionary *d) {
    if (d[@"mute"]) f.player.muted = [d[@"mute"] boolValue] || g_quiet || g_headless;
    if ([d[@"speed"] floatValue] > 0) f.speed = [d[@"speed"] floatValue];
    bool plays = d[@"pause"] ? ![d[@"pause"] boolValue] : f.on;
    double to = d[@"at"] ? MAX(0, MIN([d[@"at"] doubleValue], f.length)) : -1;
    // (come to its end, it's begun again)
    if (to < 0 && f.over && plays) to = 0;
    // (put somewhere once it has come to its end, it goes on from there)
    if (to >= 0 && f.over) plays = true;
    f.on = plays;
    if (to >= 0) {
        f.over = f.ran = false;
        f.need = SOON_S;
        f.tried = 0;
        [f.player seekToTime:CMTimeMakeWithSeconds(to, 600) toleranceBefore:kCMTimeZero toleranceAfter:kCMTimeZero];
    }
    if (plays) f.player.rate = f.speed; else [f.player pause];
}

// It goes from here: its clock, and its place among those there are. (On the main thread.)
static Film *started(uint32_t window, NSString *which, NSDictionary *d, void (^next)(Film *f)) {
    if (!g_films) g_films = [NSMutableDictionary dictionary];
    let_go(g_films[which]);
    Film *f = [Film new];
    f.which = which;
    f.window = window;
    f.slot = [d[@"film"] unsignedIntValue];
    f.loops = [d[@"loop"] boolValue];
    f.on = true;
    f.speed = 1;
    g_films[which] = f;
    __weak Film *weak = f;
    f.clock = dispatch_source_create(DISPATCH_SOURCE_TYPE_TIMER, 0, 0, reel());
    dispatch_source_set_timer(f.clock, DISPATCH_TIME_NOW, 33 * NSEC_PER_MSEC, 4 * NSEC_PER_MSEC);
    dispatch_source_set_event_handler(f.clock, ^{ @autoreleasepool {
        Film *me = weak;
        if (!me) return;
        next(me);
        if (me.far) on_main(^{ if (g_films[me.which] == me) soon(me); });
        if (CACurrentMediaTime() < me.told + 0.25) return;
        me.told = CACurrentMediaTime();
        on_main(^{
            if (g_films[me.which] != me) return;
            NSWindow *w = window_of(me.window);
            // (its window has closed, or it broke off)
            if (!g_headless && !w) return let_go(me);
            if (me.loops) me.hidden = !g_headless && !g_quiet && !(w.occlusionState & NSWindowOcclusionStateVisible);
            if (me.player.currentItem.status == AVPlayerItemStatusFailed) { tell(me.window, @"played", @{ @"id": me.which, @"failed": @YES }); return let_go(me); }
            if ((me.on || me.far) && !me.loops) where(me);
        });
    } });
    return f;
}

static void begin_gif(uint32_t window, NSString *key, NSDictionary *d, NSString *which, NSData *all) {
    id gif = CFBridgingRelease(CGImageSourceCreateWithData((__bridge CFDataRef)all, NULL));
    CGImageSourceRef from = (__bridge CGImageSourceRef)gif;
    if (!gif || CGImageSourceGetCount(from) < 2) return refuse(window, key, @"it doesn't move");
    NSDictionary *size = CFBridgingRelease(CGImageSourceCopyPropertiesAtIndex(from, 0, NULL));
    double w = [size[(id)kCGImagePropertyPixelWidth] doubleValue], h = [size[(id)kCGImagePropertyPixelHeight] doubleValue];
    if (w < 1 || h < 1) return refuse(window, key, @"can't be played");
    CGSize cut;
    fitted(d, w, h, &cut);
    on_main(^{
        Film *f = started(window, which, d, ^(Film *me) { next_of_gif(me); });
        f.gif = gif;
        f.cut = cut;
        dispatch_resume(f.clock);
        answer(window, key, @{ @"w": @(w), @"h": @(h) });
    });
}

static void begin(uint32_t window, NSString *key, NSDictionary *d, NSString *which) {
    NSString *path = [d[@"file"] stringByExpandingTildeInPath], *lent = nil;
    if (!path && !d[@"far"]) {
        NSData *all = [[NSData alloc] initWithBase64EncodedString:d[@"data"] options:NSDataBase64DecodingIgnoreUnknownCharacters];
        if (all.length > 6 && !memcmp(all.bytes, "GIF8", 4)) return begin_gif(window, key, d, which, all);
        // (what plays films reads files)
        path = lent = [NSTemporaryDirectory() stringByAppendingPathComponent:[NSString stringWithFormat:@"baude-%@.mp4", NSUUID.UUID.UUIDString]];
        if (!all.length || ![all writeToFile:path options:NSDataWritingAtomic error:nil]) return refuse(window, key, @"can't be played");
        chmod(path.fileSystemRepresentation, 0600);
    }
    void (^no)(void) = ^{ if (lent) [NSFileManager.defaultManager removeItemAtPath:lent error:nil]; if (d[@"far"]) far_ends(which); refuse(window, key, @"can't be played"); };
    AVURLAsset *a = d[@"far"] ? far_film(window, d, which) : [AVURLAsset assetWithURL:[NSURL fileURLWithPath:path]];
#pragma clang diagnostic push
#pragma clang diagnostic ignored "-Wdeprecated-declarations"
    AVAssetTrack *track = [a tracksWithMediaType:AVMediaTypeVideo].firstObject;
    if (!track || !a.playable) return no();
    CGAffineTransform turn = track.preferredTransform;
    CGRect whole = CGRectApplyAffineTransform((CGRect){ CGPointZero, track.naturalSize }, turn);
    AVPlayerItem *item = [AVPlayerItem playerItemWithAsset:a];
    // (one filmed with the phone on its side is turned as it's drawn)
    if (!CGAffineTransformIsIdentity(turn)) item.videoComposition = [AVVideoComposition videoCompositionWithPropertiesOfAsset:a];
    double length = CMTimeGetSeconds(a.duration);
#pragma clang diagnostic pop
    double w = fabs(whole.size.width), h = fabs(whole.size.height);
    if (w < 1 || h < 1 || !isfinite(length) || length <= 0) return no();
    CGSize cut;
    double k = fitted(d, w, h, &cut);
    AVPlayerItemVideoOutput *out = [[AVPlayerItemVideoOutput alloc] initWithPixelBufferAttributes:@{
        (id)kCVPixelBufferPixelFormatTypeKey: @(kCVPixelFormatType_32BGRA),
        (id)kCVPixelBufferWidthKey: @(MAX(2, lround(w * k))), (id)kCVPixelBufferHeightKey: @(MAX(2, lround(h * k))) }];
    if (d[@"far"]) item.preferredForwardBufferDuration = AHEAD_S / 2;
    bool round = d[@"far"] && [d[@"loop"] boolValue];
    if (round && length > ROUND_S) item.forwardPlaybackEndTime = CMTimeMakeWithSeconds(ROUND_S, 600);
    if (round) far_upto(which, ROUND_S, length);
    item.audioTimePitchAlgorithm = AVAudioTimePitchAlgorithmTimeDomain;
    [item addOutput:out];
    on_main(^{
        Film *f = started(window, which, d, ^(Film *me) { hand_over(me); });
        f.out = out;
        f.cut = cut;
        f.lent = lent;
        f.far = d[@"far"] != nil;
        f.need = SOON_S;
        f.length = length;
        f.player = [AVPlayer playerWithPlayerItem:item];
        f.player.actionAtItemEnd = AVPlayerActionAtItemEndPause;
        f.player.muted = g_quiet || g_headless;
        f.player.preventsDisplaySleepDuringVideoPlayback = !f.loops;
        __weak Film *weak = f;
        f.ends = [NSNotificationCenter.defaultCenter addObserverForName:AVPlayerItemDidPlayToEndTimeNotification object:item queue:nil usingBlock:^(NSNotification *n) {
            (void)n;
            on_main(^{
                Film *me = weak;
                if (!me || g_films[me.which] != me) return;
                if (me.loops) { [me.player seekToTime:kCMTimeZero toleranceBefore:kCMTimeZero toleranceAfter:kCMTimeZero]; return [me.player play]; }
                me.on = false; me.over = true;
                where(me);
            });
        }];
        dispatch_resume(f.clock);
        go_on(f, d);
        if (!f.loops) where(f);
        answer(window, key, @{ @"length": @(length), @"w": @(w), @"h": @(h) });
    });
}

double film_length(NSString *path) {
    if (![@[ @"mp4", @"m4v", @"mov" ] containsObject:path.pathExtension.lowercaseString]) return 0;
#pragma clang diagnostic push
#pragma clang diagnostic ignored "-Wdeprecated-declarations"
    double t = CMTimeGetSeconds([AVURLAsset assetWithURL:[NSURL fileURLWithPath:path]].duration);
#pragma clang diagnostic pop
    return isfinite(t) && t > 0 ? t : 0;
}

// ---- a far film's first picture, small: kept in the app's folder, so that it's read once

// All of them together, on the disk: past it those longest unused go.
#define FACES_MOST (64LL << 20)

static NSString *face_at(NSString *of) {
    uint8_t h[CC_SHA256_DIGEST_LENGTH];
    NSData *d = [of dataUsingEncoding:NSUTF8StringEncoding];
    CC_SHA256(d.bytes, (CC_LONG)d.length, h);
    NSMutableString *name = [NSMutableString stringWithString:@"faces/"];
    for (int i = 0; i < 16; i++) [name appendFormat:@"%02x", h[i]];
    return own_file(name);
}

static void keep_face(NSString *path, NSData *all) {
    NSFileManager *m = NSFileManager.defaultManager;
    NSString *folder = path.stringByDeletingLastPathComponent;
    [m createDirectoryAtPath:folder withIntermediateDirectories:YES attributes:@{ NSFilePosixPermissions: @0700 } error:nil];
    if (![all writeToFile:path options:NSDataWritingAtomic error:nil]) return;
    chmod(path.fileSystemRepresentation, 0600);
    NSMutableArray<NSURL *> *there = [[m contentsOfDirectoryAtURL:[NSURL fileURLWithPath:folder] includingPropertiesForKeys:@[ NSURLFileSizeKey, NSURLContentModificationDateKey ] options:0 error:nil] mutableCopy];
    long long whole = 0;
    for (NSURL *u in there) { NSNumber *n = nil; [u getResourceValue:&n forKey:NSURLFileSizeKey error:nil]; whole += n.longLongValue; }
    if (whole <= FACES_MOST) return;
    [there sortUsingComparator:^(NSURL *a, NSURL *b) {
        NSDate *x = nil, *y = nil;
        [a getResourceValue:&x forKey:NSURLContentModificationDateKey error:nil];
        [b getResourceValue:&y forKey:NSURLContentModificationDateKey error:nil];
        return [x ?: NSDate.distantPast compare:y ?: NSDate.distantPast];
    }];
    for (NSURL *u in there) {
        if (whole <= FACES_MOST) break;
        NSNumber *n = nil;
        [u getResourceValue:&n forKey:NSURLFileSizeKey error:nil];
        if ([m removeItemAtURL:u error:nil]) whole -= n.longLongValue;
    }
}

// Its length's before the picture in the file. `kept` is what it's kept by: the file, where, and how large.
static void face(uint32_t window, NSString *key, NSDictionary *d, NSString *which) {
    NSString *path = face_at([d[@"kept"] description] ?: which);
    NSData *was = path ? [NSData dataWithContentsOfFile:path] : nil;
    double length = 0;
    if (was.length > sizeof length) {
        memcpy(&length, was.bytes, sizeof length);
        [NSFileManager.defaultManager setAttributes:@{ NSFileModificationDate: NSDate.date } ofItemAtPath:path error:nil];
        return answer(window, key, @{ @"length": @(length), @"data": [[was subdataWithRange:NSMakeRange(sizeof length, was.length - sizeof length)] base64EncodedStringWithOptions:0] });
    }
    AVURLAsset *a = far_film(window, d, which);
    AVAssetImageGenerator *from = [AVAssetImageGenerator assetImageGeneratorWithAsset:a];
    double side = [d[@"face"] doubleValue];
    from.maximumSize = CGSizeMake(side, side);
    from.appliesPreferredTrackTransform = YES;
#pragma clang diagnostic push
#pragma clang diagnostic ignored "-Wdeprecated-declarations"
    CGImageRef i = [from copyCGImageAtTime:kCMTimeZero actualTime:NULL error:nil];
    length = i ? CMTimeGetSeconds(a.duration) : 0;
#pragma clang diagnostic pop
    far_ends(which);
    if (!i) return refuse(window, key, @"there's no picture of it");
    NSData *small = [[[NSBitmapImageRep alloc] initWithCGImage:i] representationUsingType:NSBitmapImageFileTypeJPEG properties:@{ NSImageCompressionFactor: @0.8 }];
    CGImageRelease(i);
    if (!small) return refuse(window, key, @"there's no picture of it");
    if (!isfinite(length) || length < 0) length = 0;
    NSMutableData *all = [NSMutableData dataWithBytes:&length length:sizeof length];
    [all appendData:small];
    if (path) keep_face(path, all);
    answer(window, key, @{ @"length": @(length), @"data": [small base64EncodedStringWithOptions:0] });
}

void film(uint32_t window, NSString *key, NSDictionary *d) {
    NSString *which = [d[@"id"] description] ?: @"";
    // (these don't wait in that line: one that's being opened there waits for them)
    if (d[@"piece"]) { far_piece(which, d); return answer(window, key, nil); }
    // (nor does a look at one: it waits on its host, and what's played doesn't wait for that)
    if ([d[@"face"] doubleValue] > 0) { dispatch_async(dispatch_get_global_queue(QOS_CLASS_UTILITY, 0), ^{ @autoreleasepool { face(window, key, d, which); } }); return; }
    if ([d[@"stop"] boolValue]) far_ends(which);
    // (one line for all of them: one that's told to stop as it's still being opened has been opened by then)
    dispatch_async(reel(), ^{ @autoreleasepool {
        if (d[@"file"] || d[@"data"] || d[@"far"]) return begin(window, key, d, which);
        on_main(^{
            Film *f = g_films[which];
            if (f && [d[@"stop"] boolValue]) let_go(f);
            else if (f) { go_on(f, d); where(f); }
            answer(window, key, nil);
        });
    } });
}
