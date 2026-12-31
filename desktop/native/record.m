// A part of the screen filmed while the person speaks: the voice card's screenshot button, held, asks for it, and nothing else. The part
// is dragged out over the screen; the button, or the one beside that part, ends it. It's an MP4 in a file of its own, without sound: what's
// said is in the words. Ended, it can be played and marked (reel.m). Left, it's answered with no file.
#import "native.h"
#import <AVFoundation/AVFoundation.h>
#import <ScreenCaptureKit/ScreenCaptureKit.h>
#import "record.h"

#define LEAST 16.0
#define EDGE 2.0
#define STOP_SIDE 28.0
// (beside its square: how long it is so far, and how large)
#define STOP_WIDE 126.0
// (its longer side at most: read by people and models, and it has to be sent)
#define SIDE_MOST 1920.0

// ---- frames to a file

@implementation FilmFile {
    AVAssetWriter *_to;
    AVAssetWriterInput *_in;
    AVAssetWriterInputPixelBufferAdaptor *_frames;
    CVPixelBufferRef _last;
    CMTime _began, _at;
    bool _any;
}
- (instancetype)initAt:(NSString *)path wide:(size_t)w tall:(size_t)h {
    if (!(self = [super init])) return nil;
    NSError *no = nil;
    _to = [AVAssetWriter assetWriterWithURL:[NSURL fileURLWithPath:path] fileType:AVFileTypeMPEG4 error:&no];
    if (!_to) return nil;
    _to.shouldOptimizeForNetworkUse = YES;
    // (text stays sharp at this; a still screen takes next to nothing)
    double rate = MAX(1.5e6, MIN(12e6, (double)w * (double)h * 4));
    _in = [AVAssetWriterInput assetWriterInputWithMediaType:AVMediaTypeVideo outputSettings:@{
        AVVideoCodecKey: AVVideoCodecTypeH264, AVVideoWidthKey: @(w), AVVideoHeightKey: @(h),
        AVVideoCompressionPropertiesKey: @{ AVVideoAverageBitRateKey: @(rate), AVVideoMaxKeyFrameIntervalDurationKey: @2 }
    }];
    _in.expectsMediaDataInRealTime = YES;
    _frames = [AVAssetWriterInputPixelBufferAdaptor assetWriterInputPixelBufferAdaptorWithAssetWriterInput:_in sourcePixelBufferAttributes:nil];
    if (![_to canAddInput:_in]) return nil;
    [_to addInput:_in];
    if (![_to startWriting]) return nil;
    return self;
}
- (void)dealloc { if (_last) CVPixelBufferRelease(_last); }
- (void)frame:(CVPixelBufferRef)f at:(CMTime)t {
    if (_to.status != AVAssetWriterStatusWriting) return;
    if (!_any) { _any = true; _began = t; self.firstAt = CMTimeGetSeconds(t); [_to startSessionAtSourceTime:t]; }
    else if (CMTimeCompare(t, _at) <= 0) return;
    // (one it has no room for is passed over; the last there was is kept, for the end)
    if (_in.readyForMoreMediaData && [_frames appendPixelBuffer:f withPresentationTime:t]) _at = t;
    CVPixelBufferRetain(f);
    if (_last) CVPixelBufferRelease(_last);
    _last = f;
}
// The screen says nothing while nothing on it changes: what was there last is there till the end.
- (void)endAt:(CMTime)t then:(void (^)(bool))then {
    if (!_any || _to.status != AVAssetWriterStatusWriting) { [_to cancelWriting]; return then(false); }
    if (CMTimeCompare(t, _at) > 0 && _last && _in.readyForMoreMediaData && [_frames appendPixelBuffer:_last withPresentationTime:t]) _at = t;
    [_in markAsFinished];
    [_to endSessionAtSourceTime:_at];
    AVAssetWriter *to = _to;
    [to finishWritingWithCompletionHandler:^{ then(to.status == AVAssetWriterStatusCompleted); }];
}
@end

// ---- the part of the screen

NSRect film_part(NSRect r, NSSize room, double scale, size_t *w, size_t *h) {
    r = NSIntersectionRect(NSIntegralRect(r), NSMakeRect(0, 0, room.width, room.height));
    double by = MIN(scale, SIDE_MOST / MAX(MAX(r.size.width, r.size.height), 1));
    // (its sides are even: the film's kind has no others)
    *w = MAX((size_t)round(r.size.width * by / 2) * 2, 2);
    *h = MAX((size_t)round(r.size.height * by / 2) * 2, 2);
    return r;
}

@interface PartView : NSView
@property(copy) void (^done)(NSRect r);
@property NSPoint from;
@property NSRect part;
@property bool pulls;
@end
@implementation PartView
- (BOOL)isFlipped { return YES; }
- (BOOL)acceptsFirstResponder { return YES; }
- (BOOL)acceptsFirstMouse:(NSEvent *)e { (void)e; return YES; }
- (void)resetCursorRects { [self addCursorRect:self.bounds cursor:NSCursor.crosshairCursor]; }
- (void)drawRect:(NSRect)dirty {
    (void)dirty;
    [[NSColor colorWithWhite:0 alpha:0.3] setFill];
    NSRectFill(self.bounds);
    if (!self.pulls) return;
    [NSColor.clearColor setFill];
    NSRectFillUsingOperation(self.part, NSCompositingOperationCopy);
    [NSColor.systemRedColor setStroke];
    NSBezierPath *p = [NSBezierPath bezierPathWithRect:NSInsetRect(self.part, -EDGE / 2, -EDGE / 2)];
    p.lineWidth = EDGE;
    [p stroke];
}
- (void)to:(NSEvent *)e {
    NSPoint p = [self convertPoint:e.locationInWindow fromView:nil];
    self.part = NSMakeRect(MIN(p.x, self.from.x), MIN(p.y, self.from.y), fabs(p.x - self.from.x), fabs(p.y - self.from.y));
    self.needsDisplay = YES;
}
- (void)mouseDown:(NSEvent *)e { self.from = [self convertPoint:e.locationInWindow fromView:nil]; self.pulls = true; [self to:e]; }
- (void)mouseDragged:(NSEvent *)e { if (self.pulls) [self to:e]; }
- (void)mouseUp:(NSEvent *)e {
    if (!self.pulls) return;
    [self to:e];
    self.pulls = false;
    self.needsDisplay = YES;
    // (a press without a pull chooses nothing yet)
    if (self.part.size.width >= LEAST && self.part.size.height >= LEAST) self.done(self.part);
}
- (void)rightMouseDown:(NSEvent *)e { (void)e; self.done(NSZeroRect); }
- (void)keyDown:(NSEvent *)e { if (e.keyCode == 53) self.done(NSZeroRect); }
@end

@interface PartPanel : NSPanel
@end
@implementation PartPanel
// (Esc is for the part that's being chosen; the line and its button never take the keys)
- (BOOL)canBecomeKeyWindow { return [self.contentView isKindOfClass:PartView.class]; }
- (BOOL)canBecomeMainWindow { return NO; }
@end

/// The line round what's filmed: never in the way of a press.
@interface EdgeView : NSView
@end
@implementation EdgeView
- (void)drawRect:(NSRect)dirty {
    (void)dirty;
    [NSColor.systemRedColor setStroke];
    NSBezierPath *p = [NSBezierPath bezierPathWithRect:NSInsetRect(self.bounds, EDGE / 2, EDGE / 2)];
    p.lineWidth = EDGE;
    [p stroke];
}
@end

// "820 KB", "4.2 MB".
NSString *film_size(unsigned long long n) { return n < 1000000 ? [NSString stringWithFormat:@"%llu KB", (n + 999) / 1000] : [NSString stringWithFormat:n < 100000000 ? @"%.1f MB" : @"%.0f MB", n / 1e6]; }
// "0:07", "1:02:03".
NSString *film_so_far(double t) { long s = (long)MAX(t, 0); return s < 3600 ? [NSString stringWithFormat:@"%ld:%02ld", s / 60, s % 60] : [NSString stringWithFormat:@"%ld:%02ld:%02ld", s / 3600, s / 60 % 60, s % 60]; }
// What there is of it on the disk: what's being written is beside the file it will be.
unsigned long long film_bytes(NSString *path) {
    NSString *dir = path.stringByDeletingLastPathComponent;
    unsigned long long n = 0;
    NSFileManager *f = NSFileManager.defaultManager;
    for (NSString *x in dir.length ? [f contentsOfDirectoryAtPath:dir error:nil] : @[]) n += [f attributesOfItemAtPath:[dir stringByAppendingPathComponent:x] error:nil].fileSize;
    return n;
}

@interface StopView : NSView
@property(copy) NSString *length, *size;
@end
@implementation StopView
- (BOOL)acceptsFirstMouse:(NSEvent *)e { (void)e; return YES; }
- (void)drawRect:(NSRect)dirty {
    (void)dirty;
    [[NSColor colorWithWhite:0.12 alpha:1] setFill];
    [[NSBezierPath bezierPathWithRoundedRect:self.bounds xRadius:7 yRadius:7] fill];
    [NSColor.systemRedColor setFill];
    [[NSBezierPath bezierPathWithRoundedRect:NSMakeRect(8.5, 8.5, STOP_SIDE - 17, STOP_SIDE - 17) xRadius:2 yRadius:2] fill];
    NSDictionary *look = @{ NSFontAttributeName: [NSFont monospacedDigitSystemFontOfSize:12 weight:NSFontWeightMedium], NSForegroundColorAttributeName: NSColor.whiteColor };
    NSDictionary *pale = @{ NSFontAttributeName: look[NSFontAttributeName], NSForegroundColorAttributeName: [NSColor colorWithWhite:1 alpha:0.65] };
    NSSize a = [self.length ?: @"" sizeWithAttributes:look], b = [self.size ?: @"" sizeWithAttributes:pale];
    [self.length drawAtPoint:NSMakePoint(STOP_SIDE, NSMidY(self.bounds) - a.height / 2) withAttributes:look];
    [self.size drawAtPoint:NSMakePoint(NSMaxX(self.bounds) - 9 - b.width, NSMidY(self.bounds) - b.height / 2) withAttributes:pale];
}
- (void)mouseUp:(NSEvent *)e { if (NSPointInRect([self convertPoint:e.locationInWindow fromView:nil], self.bounds)) film_end(true, false); }
- (BOOL)isAccessibilityElement { return YES; }
- (NSAccessibilityRole)accessibilityRole { return NSAccessibilityButtonRole; }
- (NSString *)accessibilityLabel { return @"Stop recording"; }
- (BOOL)accessibilityPerformPress { film_end(true, false); return YES; }
@end

// Under the part's right end; inside it where the screen ends there.
NSRect stop_place(NSRect part, NSRect screen) {
    NSRect r = NSMakeRect(NSMaxX(part) - STOP_WIDE, NSMinY(part) - STOP_SIDE - 6, STOP_WIDE, STOP_SIDE);
    if (NSMinY(r) < NSMinY(screen)) r.origin.y = NSMaxY(part) + 6;
    if (NSMaxY(r) > NSMaxY(screen)) r.origin.y = NSMinY(part) + 6;
    r.origin.x = MAX(NSMinX(screen), MIN(r.origin.x, NSMaxX(screen) - STOP_WIDE));
    return r;
}

static NSPanel *panel_over(NSRect r, NSView *v, NSInteger level) {
    NSPanel *p = [[PartPanel alloc] initWithContentRect:r styleMask:NSWindowStyleMaskBorderless | NSWindowStyleMaskNonactivatingPanel backing:NSBackingStoreBuffered defer:NO];
    p.releasedWhenClosed = NO;
    p.opaque = NO;
    p.backgroundColor = NSColor.clearColor;
    p.hidesOnDeactivate = NO;
    p.canHide = NO;
    p.level = level;
    p.collectionBehavior = NSWindowCollectionBehaviorCanJoinAllSpaces | NSWindowCollectionBehaviorFullScreenAuxiliary | NSWindowCollectionBehaviorIgnoresCycle;
    v.frame = NSMakeRect(0, 0, r.size.width, r.size.height);
    p.contentView = v;
    return p;
}

// ---- one being taken: all of it on the main thread, but for its frames

@interface Filming : NSObject <SCStreamOutput, SCStreamDelegate>
@property uint32_t window;
@property(strong) NSString *key, *path;
@property(strong) SCStream *from;
@property(strong) FilmFile *to;
@property(strong) dispatch_queue_t frames;
@property(strong) NSArray<NSPanel *> *panels;
@property bool ends, sent;
@property(strong) NSScreen *there;
@property(strong) NSTimer *tells;
@end

static Filming *g_film;
bool filming(void) { return g_film != nil; }

static void put_away(void) {
    [g_film.tells invalidate];
    g_film.tells = nil;
    for (NSPanel *p in g_film.panels) [p orderOut:nil];
    g_film.panels = nil;
}
static void over_with(Filming *x, NSString *path, NSString *why) {
    if (g_film == x) { put_away(); g_film = nil; card_level(); }
    if (!path) { NSString *dir = x.path.stringByDeletingLastPathComponent; if (dir.length) [NSFileManager.defaultManager removeItemAtPath:dir error:nil]; }
    if (why) return refuse(x.window, x.key, why);
    if (!path) return answer(x.window, x.key, @{});
    bool tests = g_headless || g_quiet;
    if (x.sent || (tests && !getenv("BAUDE_SHOT_MARK"))) return answer(x.window, x.key, @{ @"path": path });
    reel_up(path, x.there, !tests, ^(bool on) { mark_keys(on); }, ^(NSString *made, NSArray *notes) {
        if (made) return answer(x.window, x.key, @{ @"path": made, @"notes": notes });
        [NSFileManager.defaultManager removeItemAtPath:path.stringByDeletingLastPathComponent error:nil];
        answer(x.window, x.key, @{});
    });
}

// (a folder of its own, as a screenshot's: nobody else's to read)
NSString *film_path(void) {
    NSString *dir = [NSTemporaryDirectory() stringByAppendingPathComponent:NSUUID.UUID.UUIDString];
    if (![NSFileManager.defaultManager createDirectoryAtPath:dir withIntermediateDirectories:NO attributes:@{ NSFilePosixPermissions: @0700 } error:nil]) return nil;
    NSDateFormatter *f = [NSDateFormatter new];
    f.locale = [NSLocale localeWithLocaleIdentifier:@"en_US_POSIX"];
    f.dateFormat = @"yyyy-MM-dd 'at' HH.mm.ss";
    return [dir stringByAppendingPathComponent:[NSString stringWithFormat:@"Recording %@.mp4", [f stringFromDate:NSDate.date]]];
}

@implementation Filming
- (void)stream:(SCStream *)s didOutputSampleBuffer:(CMSampleBufferRef)b ofType:(SCStreamOutputType)type {
    (void)s;
    if (type != SCStreamOutputTypeScreen || !CMSampleBufferIsValid(b)) return;
    NSDictionary *about = [(__bridge NSArray *)CMSampleBufferGetSampleAttachmentsArray(b, false) firstObject];
    if ([about[SCStreamFrameInfoStatus] integerValue] != SCFrameStatusComplete) return;
    CVPixelBufferRef f = CMSampleBufferGetImageBuffer(b);
    if (f) [self.to frame:f at:CMSampleBufferGetPresentationTimeStamp(b)];
}
// (ended from macOS's own menu, or the screen's gone: what there is of it is given)
- (void)stream:(SCStream *)s didStopWithError:(NSError *)no { (void)s; (void)no; on_main(^{ if (g_film == self) { self.from = nil; film_end(true, false); } }); }

- (void)finish:(bool)give {
    if (self.ends) return;
    self.ends = true;
    put_away();
    CMTime at = CMClockGetTime(CMClockGetHostTimeClock());
    FilmFile *to = self.to;
    void (^then)(void) = ^{
        if (!to) return on_main(^{ over_with(self, nil, nil); });
        dispatch_async(self.frames, ^{ [to endAt:at then:^(bool ok) { on_main(^{ over_with(self, give && ok ? self.path : nil, give && !ok ? @"The recording couldn't be kept" : nil); }); }]; });
    };
    if (self.from) [self.from stopCaptureWithCompletionHandler:^(NSError *no) { (void)no; then(); }]; else then();
}

- (void)take:(NSRect)part on:(NSScreen *)there {
    NSRect all = there.frame;
    double scale = there.backingScaleFactor;
    size_t w, h;
    part = film_part(part, all.size, scale, &w, &h);
    // (as the screen has it: from its foot)
    NSRect here = NSMakeRect(NSMinX(all) + NSMinX(part), NSMaxY(all) - NSMaxY(part), part.size.width, part.size.height);
    NSPanel *edge = panel_over(NSInsetRect(here, -EDGE, -EDGE), [EdgeView new], NSPopUpMenuWindowLevel);
    edge.ignoresMouseEvents = YES;
    StopView *v = [StopView new];
    v.length = film_so_far(0);
    v.size = film_size(0);
    NSPanel *stop = panel_over(stop_place(here, there.visibleFrame), v, NSPopUpMenuWindowLevel + 1);
    __weak Filming *me = self;
    self.tells = [NSTimer timerWithTimeInterval:0.25 repeats:YES block:^(NSTimer *t) {
        (void)t;
        if (!me.to.firstAt) return;
        v.length = film_so_far(CMTimeGetSeconds(CMClockGetTime(CMClockGetHostTimeClock())) - me.to.firstAt);
        v.size = film_size(film_bytes(me.path));
        v.needsDisplay = YES;
    }];
    [NSRunLoop.mainRunLoop addTimer:self.tells forMode:NSRunLoopCommonModes];
    self.panels = @[edge, stop];
    for (NSPanel *p in self.panels) [p orderFrontRegardless];
    card_level();
    uint32_t on = [there.deviceDescription[@"NSScreenNumber"] unsignedIntValue];
    [SCShareableContent getShareableContentExcludingDesktopWindows:NO onScreenWindowsOnly:YES completionHandler:^(SCShareableContent *seen, NSError *no) { on_main(^{
        if (g_film != self || self.ends) return;
        SCDisplay *at = nil;
        for (SCDisplay *x in seen.displays) if (x.displayID == on) at = x;
        SCRunningApplication *us = nil;
        for (SCRunningApplication *x in seen.applications) if (x.processID == getpid()) us = x;
        if (!at) return over_with(self, nil, no.localizedDescription ?: @"No screen to record");
        // (nothing small of ours is in it, the card that comes and goes neither; our real windows are)
        NSMutableArray *real = [NSMutableArray array];
        for (SCWindow *x in seen.windows) if (x.owningApplication.processID == getpid() && x.windowLayer == 0) [real addObject:x];
        SCContentFilter *f = [[SCContentFilter alloc] initWithDisplay:at excludingApplications:us ? @[us] : @[] exceptingWindows:us ? real : @[]];
        SCStreamConfiguration *how = [SCStreamConfiguration new];
        how.sourceRect = part;
        how.width = w;
        how.height = h;
        how.minimumFrameInterval = CMTimeMake(1, 30);
        how.pixelFormat = kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange;
        how.showsCursor = YES;
        how.queueDepth = 6;
        self.path = film_path();
        self.to = self.path ? [[FilmFile alloc] initAt:self.path wide:w tall:h] : nil;
        if (!self.to) return over_with(self, nil, @"The recording couldn't be kept");
        self.frames = dispatch_queue_create("film", DISPATCH_QUEUE_SERIAL);
        SCStream *s = [[SCStream alloc] initWithFilter:f configuration:how delegate:self];
        NSError *why = nil;
        if (![s addStreamOutput:self type:SCStreamOutputTypeScreen sampleHandlerQueue:self.frames error:&why]) return over_with(self, nil, why.localizedDescription ?: @"The recording couldn't be started");
        self.from = s;
        [s startCaptureWithCompletionHandler:^(NSError *bad) { if (bad) on_main(^{ if (g_film == self && !self.ends) { self.ends = true; over_with(self, nil, bad.localizedDescription ?: @"The recording couldn't be started"); } }); }];
    }); }];
}
@end

// Ended: given, or left. While its part's still being chosen there's nothing to give.
void film_end(bool give, bool sent) {
    Filming *x = g_film;
    if (!x) return;
    x.sent |= sent;
    if (g_headless || g_quiet) {
        // (a test's: a file of its own, never the person's screen)
        const char *made = getenv("BAUDE_FILM_FILE");
        NSString *to = give && made ? film_path() : nil;
        if (to) [NSFileManager.defaultManager copyItemAtPath:@(made) toPath:to error:nil];
        return over_with(x, to, nil);
    }
    [x finish:give];
}

void screen_film(uint32_t window, NSString *key, NSScreen *there) {
    if (g_film || marking() || !there) return answer(window, key, @{});
    if (g_headless || g_quiet) { if (getenv("BAUDE_NO_SCREEN")) return refuse(window, key, @"Allow Baude to record the screen in System Settings, then open it again"); }
    else if (!may_see_screen(window, key)) return;
    Filming *x = g_film = [Filming new];
    x.window = window;
    x.key = key;
    x.there = there;
    if (g_headless || g_quiet) return;
    PartView *v = [PartView new];
    NSPanel *p = panel_over(there.frame, v, NSPopUpMenuWindowLevel);
    x.panels = @[p];
    v.done = ^(NSRect r) {
        if (g_film != x || x.ends) return;
        put_away();
        if (NSIsEmptyRect(r)) film_end(false, false); else [x take:r on:there];
    };
    [p setFrame:there.frame display:YES];
    [p makeKeyAndOrderFront:nil];
    [p makeFirstResponder:v];
    card_level();
}
