// A recording laid over the screen it was made of, before it's given: played, slower or faster, and marked with what marks a screenshot
// (mark.m), each mark there for as long as its bar is in the lanes at the foot. Given, the marks are in the picture itself; what's
// written goes with it as words too, and when each is there is kept in the file (its description), for whoever takes frames of it.
#pragma clang diagnostic ignored "-Wdeprecated-declarations"
#import "mark.h"
#import <AVFoundation/AVFoundation.h>
#import <CoreImage/CoreImage.h>

#define LANE 24.0
#define RULER 20.0
#define SIDE 16.0
#define EDGE 7.0
// (how long a mark is there to begin with, and at the least)
#define USUAL 3.0
#define LEAST_S 0.1

static const double SPEEDS[] = { 0.25, 0.5, 0.75, 1, 1.25, 1.5, 2, 3, 4 };
#define SPEEDS_N (int)(sizeof SPEEDS / sizeof *SPEEDS)

NSString *reel_time(double t) {
    long tenths = lround(MAX(t, 0) * 10);
    return [NSString stringWithFormat:@"%ld:%02ld.%ld", tenths / 600, tenths / 10 % 60, tenths % 10];
}

@class Lanes;
@interface Reel : Marking
@property(strong) AVPlayer *player;
@property(strong) AVAsset *asset;
@property(strong) id watch, ended;
@property double time, length, step;
@property int speed;
@property bool plays, goesOn;                           // (`goesOn`: it played as a mark was begun, and goes on after)
@property(strong) Lanes *lanes;
@property(strong) NSButton *turn, *pace;
@property(strong) NSTextField *clock;
@end

@interface Lanes : NSView
@property(weak) Reel *on;
@property(strong) Stroke *held;
@property int pulls;                                    // (1 its beginning, 2 its end, 3 all of it, 4 the time)
@property bool dragged;
@property double at, from, to;
@end

@implementation Reel

// ---- which marks are there now

- (bool)there:(Stroke *)s { return s == self.editing || (s.from <= self.time + 0.001 && (self.time < s.to - 0.001 || s.to >= self.length - 0.001)); }
- (int)freeLane:(Stroke *)s {
    for (int n = 0;; n++) {
        bool free = true;
        for (Stroke *x in self.strokes) if (x != s && x.lane == n && x.from < s.to - 0.001 && s.from < x.to - 0.001) free = false;
        if (free) return n;
    }
}
- (void)began:(Stroke *)s {
    s.from = MAX(0, MIN(self.time, self.length - MIN(0.5, self.length)));
    s.to = MIN(self.length, s.from + USUAL);
    s.lane = [self freeLane:s];
    [self changed];
}
- (void)changed { self.needsDisplay = YES; self.lanes.needsDisplay = YES; }
- (void)undo { [super undo]; [self changed]; }
- (void)redo { [super redo]; [self changed]; }
- (void)textDidChange:(NSNotification *)n { [super textDidChange:n]; [self changed]; }
- (void)drawRect:(NSRect)dirty { (void)dirty; [self drawMarks]; }

// ---- it plays

- (void)goes:(bool)on {
    if (on && self.time >= self.length - 0.03) [self seek:0];
    self.plays = on;
    self.player.rate = on ? (float)SPEEDS[self.speed] : 0;
    [self told];
}
- (void)seek:(double)t {
    self.time = MAX(0, MIN(t, self.length));
    [self.player seekToTime:CMTimeMakeWithSeconds(self.time, 6000) toleranceBefore:kCMTimeZero toleranceAfter:kCMTimeZero];
    [self told];
}
- (void)paced:(int)to {
    self.speed = MAX(0, MIN(to, SPEEDS_N - 1));
    if (self.plays) self.player.rate = (float)SPEEDS[self.speed];
    [self told];
}
- (void)told {
    self.turn.image = [[NSImage imageWithSystemSymbolName:self.plays ? @"pause.fill" : @"play.fill" accessibilityDescription:nil] imageWithSymbolConfiguration:[NSImageSymbolConfiguration configurationWithPointSize:16 weight:NSFontWeightMedium]];
    self.turn.toolTip = self.turn.accessibilityLabel = self.plays ? @"Pause (Space)" : @"Play (Space)";
    self.clock.stringValue = [NSString stringWithFormat:@"%@ / %@", reel_time(self.time), reel_time(self.length)];
    self.pace.attributedTitle = [[NSAttributedString alloc] initWithString:[NSString stringWithFormat:@"%g×", SPEEDS[self.speed]] attributes:@{ NSFontAttributeName: [NSFont monospacedDigitSystemFontOfSize:13 weight:NSFontWeightMedium], NSForegroundColorAttributeName: NSColor.whiteColor }];
    [self changed];
}
- (void)turned { [self goes:!self.plays]; }
- (void)half { [self paced:SPEEDS[self.speed] == 0.5 ? 3 : 1]; }

// (it stands still while something's drawn or written on it, and goes on after)
- (void)mouseDown:(NSEvent *)e {
    bool on = self.plays;
    if (on) [self goes:false];
    [super mouseDown:e];
    if (on) self.goesOn = true;
}
- (void)mouseUp:(NSEvent *)e {
    [super mouseUp:e];
    if (self.goesOn && !self.editing) { self.goesOn = false; [self goes:true]; }
    [self changed];
}
- (void)leave {
    bool had = self.editing != nil;
    [super leave];
    if (had && self.goesOn) { self.goesOn = false; [self goes:true]; }
    [self changed];
}

- (void)keyDown:(NSEvent *)e {
    NSString *k = e.charactersIgnoringModifiers.lowercaseString;
    if (!(e.modifierFlags & NSEventModifierFlagCommand)) {
        bool far = e.modifierFlags & NSEventModifierFlagShift;
        if ([k isEqual:@" "]) return [self turned];
        if ([k isEqual:@"["]) return [self paced:self.speed - 1];
        if ([k isEqual:@"]"]) return [self paced:self.speed + 1];
        if (e.keyCode == 123 || e.keyCode == 124) { [self goes:false]; return [self seek:self.time + (e.keyCode == 123 ? -1 : 1) * (far ? 1 : self.step)]; }
        // (there's no part of it to choose: it was chosen as it was recorded)
        if ([k isEqual:@"c"] || [k isEqual:@"f"]) return;
    }
    [super keyDown:e];
    [self changed];
}

// ---- what's written, and when

- (bool)with:(Stroke *)a at:(Stroke *)b { return a.from < b.to && b.from < a.to; }
- (NSDictionary *)noted:(Stroke *)s as:(NSDictionary *)d { NSMutableDictionary *o = [d mutableCopy]; o[@"from"] = @(s.from); o[@"to"] = @(s.to); return o; }

// The marks there at `t`, over nothing, `size` large.
- (CIImage *)over:(NSArray<Stroke *> *)some size:(CGSize)size {
    CGColorSpaceRef rgb = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
    CGContextRef c = CGBitmapContextCreate(NULL, (size_t)size.width, (size_t)size.height, 8, 0, rgb, (CGBitmapInfo)kCGImageAlphaPremultipliedLast);
    CGColorSpaceRelease(rgb);
    if (!c) return nil;
    CGContextTranslateCTM(c, 0, size.height);
    CGContextScaleCTM(c, size.width / NSWidth(self.bounds), -size.height / NSHeight(self.bounds));
    [NSGraphicsContext saveGraphicsState];
    NSGraphicsContext.currentContext = [NSGraphicsContext graphicsContextWithCGContext:c flipped:YES];
    for (Stroke *s in some) [s draw];
    [NSGraphicsContext restoreGraphicsState];
    CGImageRef i = CGBitmapContextCreateImage(c);
    CGContextRelease(c);
    CIImage *out = [CIImage imageWithCGImage:i];
    CGImageRelease(i);
    return out;
}

// It with its marks, in a file of its own. The marks are drawn first, here; the frames are put together away from the main thread.
- (void)writes:(NSString *)to then:(void (^)(bool ok))then {
    AVAssetTrack *track = [self.asset tracksWithMediaType:AVMediaTypeVideo].firstObject;
    CGSize size = track.naturalSize;
    // (between one mark's coming or going and the next, the same ones are there)
    NSMutableSet *turns = [NSMutableSet setWithObject:@0.0];
    for (Stroke *s in self.strokes) { [turns addObject:@(s.from)]; [turns addObject:@(s.to)]; }
    NSArray<NSNumber *> *from = [turns.allObjects sortedArrayUsingSelector:@selector(compare:)];
    NSMutableArray *over = [NSMutableArray array];
    for (NSNumber *t in from) {
        NSMutableArray *some = [NSMutableArray array];
        for (Stroke *s in self.strokes) if (s.from <= t.doubleValue && (t.doubleValue < s.to || s.to >= self.length - 0.001)) [some addObject:s];
        [over addObject:some.count ? [self over:some size:size] ?: NSNull.null : NSNull.null];
    }
    AVVideoComposition *with = [AVVideoComposition videoCompositionWithAsset:self.asset applyingCIFiltersWithHandler:^(AVAsynchronousCIImageFilteringRequest *r) {
        double t = CMTimeGetSeconds(r.compositionTime) + 0.0005;
        NSUInteger n = 0;
        while (n + 1 < from.count && from[n + 1].doubleValue <= t) n++;
        id o = over[n];
        [r finishWithImage:[o isKindOfClass:CIImage.class] ? [(CIImage *)o imageByCompositingOverImage:r.sourceImage] : r.sourceImage context:nil];
    }];
    AVAssetExportSession *x = [AVAssetExportSession exportSessionWithAsset:self.asset presetName:AVAssetExportPresetHighestQuality];
    x.outputURL = [NSURL fileURLWithPath:to];
    x.outputFileType = AVFileTypeMPEG4;
    x.videoComposition = with;
    x.shouldOptimizeForNetworkUse = YES;
    // (the middle of each, for whoever can only look at some of its frames: daemon/chats/films.blood)
    NSMutableArray *when = [NSMutableArray array];
    for (Stroke *s in self.strokes) [when addObject:[NSString stringWithFormat:@"%.2f", (s.from + s.to) / 2]];
    AVMutableMetadataItem *said = [AVMutableMetadataItem metadataItem];
    said.identifier = AVMetadataIdentifieriTunesMetadataUserComment;
    said.value = [@"baude-marks " stringByAppendingString:[when componentsJoinedByString:@" "]];
    said.extendedLanguageTag = @"und";
    x.metadata = @[said];
    [x exportAsynchronouslyWithCompletionHandler:^{ bool ok = x.status == AVAssetExportSessionStatusCompleted; on_main(^{ then(ok); }); }];
}

- (void)ends {
    [self.player pause];
    if (self.watch) [self.player removeTimeObserver:self.watch];
    if (self.ended) [NSNotificationCenter.defaultCenter removeObserver:self.ended];
    self.watch = self.ended = nil;
    self.player = nil;
}
@end

// ---- the lanes

@implementation Lanes
- (BOOL)isFlipped { return YES; }
- (BOOL)acceptsFirstMouse:(NSEvent *)e { (void)e; return YES; }
- (double)x:(double)t { return SIDE + t / MAX(self.on.length, 0.01) * (NSWidth(self.bounds) - SIDE * 2); }
- (double)t:(double)x { return MAX(0, MIN((x - SIDE) / (NSWidth(self.bounds) - SIDE * 2), 1)) * self.on.length; }
- (int)count { int n = 3; for (Stroke *s in self.on.strokes) n = MAX(n, s.lane + 1); return n; }
- (double)high { return MIN(LANE, (NSHeight(self.bounds) - RULER - 6) / self.count); }
- (NSRect)bar:(Stroke *)s { return NSMakeRect([self x:s.from], RULER + s.lane * self.high + 2, MAX([self x:s.to] - [self x:s.from], 4), self.high - 4); }

static NSString *sign_of(Tool t) { return t == PEN ? @"pencil" : t == ARROW ? @"arrow.up.right" : t == BOX ? @"rectangle" : t == TEXT ? @"textformat" : @"a.circle"; }
static NSString *name_of_mark(Stroke *s) {
    if (s.tool == TEXT || s.tool == LETTER) return [s.text stringByReplacingOccurrencesOfString:@"\n" withString:@" "] ?: @"";
    return s.tool == PEN ? @"Drawing" : s.tool == ARROW ? @"Arrow" : @"Box";
}

- (void)drawRect:(NSRect)dirty {
    (void)dirty;
    Reel *r = self.on;
    [[NSColor colorWithWhite:0.13 alpha:0.96] setFill];
    [[NSBezierPath bezierPathWithRoundedRect:self.bounds xRadius:12 yRadius:12] fill];
    // (a time every so often, as many as there's room for)
    double wide = NSWidth(self.bounds) - SIDE * 2, every = 0.1;
    for (NSNumber *n in @[ @0.1, @0.2, @0.5, @1, @2, @5, @10, @15, @30, @60, @120, @300, @600, @1800 ]) { every = n.doubleValue; if (every / MAX(r.length, 0.01) * wide >= 56) break; }
    NSDictionary *small = @{ NSFontAttributeName: [NSFont monospacedDigitSystemFontOfSize:10 weight:NSFontWeightRegular], NSForegroundColorAttributeName: [NSColor colorWithWhite:1 alpha:0.55] };
    for (int i = 0; i * every <= r.length + 0.001; i++) {
        double x = [self x:i * every];
        [[NSColor colorWithWhite:1 alpha:0.25] setFill];
        NSRectFill(NSMakeRect(x, RULER - 5, 1, 5));
        NSString *t = reel_time(i * every);
        if (every >= 1) t = [t substringToIndex:t.length - 2];
        if (x + [t sizeWithAttributes:small].width + 3 < NSWidth(self.bounds)) [t drawAtPoint:NSMakePoint(x + 3, 3) withAttributes:small];
    }
    for (int n = 0; n < self.count; n++) {
        [[NSColor colorWithWhite:1 alpha:0.05] setFill];
        [[NSBezierPath bezierPathWithRoundedRect:NSMakeRect(SIDE, RULER + n * self.high + 2, wide, self.high - 4) xRadius:4 yRadius:4] fill];
    }
    for (Stroke *s in r.strokes) {
        NSRect b = [self bar:s];
        bool held = s == r.chosen || s == r.editing;
        NSBezierPath *p = [NSBezierPath bezierPathWithRoundedRect:NSInsetRect(b, 0.5, 0.5) xRadius:4 yRadius:4];
        [[NSColor colorWithSRGBRed:1 green:0.23 blue:0.19 alpha:held ? 0.75 : 0.45] setFill];
        [p fill];
        if (held) { [NSColor.whiteColor setStroke]; p.lineWidth = 1.5; [p stroke]; }
        [NSGraphicsContext saveGraphicsState];
        [p addClip];
        [[NSColor colorWithWhite:1 alpha:0.6] setFill];
        if (NSWidth(b) > 20) for (int i = 0; i < 2; i++) NSRectFill(NSMakeRect(i ? NSMaxX(b) - 4 : NSMinX(b) + 3, NSMidY(b) - 4, 1, 8));
        double x = NSMinX(b) + 9;
        if (self.high >= 16) {
            NSImage *i = [[NSImage imageWithSystemSymbolName:sign_of(s.tool) accessibilityDescription:nil] imageWithSymbolConfiguration:[NSImageSymbolConfiguration configurationWithHierarchicalColor:NSColor.whiteColor]];
            if (NSWidth(b) > 26) [i drawInRect:NSMakeRect(x, NSMidY(b) - 5, 11, 10) fromRect:NSZeroRect operation:NSCompositingOperationSourceOver fraction:1 respectFlipped:YES hints:nil];
            if (NSWidth(b) > 46) {
                NSMutableParagraphStyle *cut = [NSMutableParagraphStyle new];
                cut.lineBreakMode = NSLineBreakByTruncatingTail;
                [name_of_mark(s) drawInRect:NSMakeRect(x + 16, NSMidY(b) - 7, NSWidth(b) - 34, 14) withAttributes:@{ NSFontAttributeName: [NSFont systemFontOfSize:11 weight:NSFontWeightMedium], NSForegroundColorAttributeName: NSColor.whiteColor, NSParagraphStyleAttributeName: cut }];
            }
        }
        [NSGraphicsContext restoreGraphicsState];
    }
    double now = [self x:r.time];
    [NSColor.whiteColor setFill];
    NSRectFill(NSMakeRect(now - 0.75, 6, 1.5, NSHeight(self.bounds) - 10));
    [[NSBezierPath bezierPathWithOvalInRect:NSMakeRect(now - 5, 4, 10, 10)] fill];
}

- (Stroke *)markAt:(NSPoint)p { for (Stroke *s in self.on.strokes.reverseObjectEnumerator) if (NSPointInRect(p, NSInsetRect([self bar:s], -3, 0))) return s; return nil; }
- (int)edge:(Stroke *)s at:(NSPoint)p {
    NSRect b = [self bar:s];
    double e = MIN(EDGE, MAX(NSWidth(b) / 3, 3));
    return p.x < NSMinX(b) + e ? 1 : p.x > NSMaxX(b) - e ? 2 : 3;
}
- (void)updateTrackingAreas {
    for (NSTrackingArea *a in self.trackingAreas) [self removeTrackingArea:a];
    [self addTrackingArea:[[NSTrackingArea alloc] initWithRect:NSZeroRect options:NSTrackingMouseMoved | NSTrackingActiveAlways | NSTrackingInVisibleRect owner:self userInfo:nil]];
    [super updateTrackingAreas];
}
- (void)mouseMoved:(NSEvent *)e {
    NSPoint p = [self convertPoint:e.locationInWindow fromView:nil];
    Stroke *s = [self markAt:p];
    [(!s ? NSCursor.arrowCursor : [self edge:s at:p] == 3 ? NSCursor.openHandCursor : NSCursor.resizeLeftRightCursor) set];
}
- (void)mouseDown:(NSEvent *)e {
    Reel *r = self.on;
    NSPoint p = [self convertPoint:e.locationInWindow fromView:nil];
    Stroke *s = [self markAt:p];
    // (a double press on a text writes in it)
    if (s && e.clickCount == 2 && s.tool == TEXT) { [r goes:false]; if (![r there:s]) [r seek:s.from]; return [r edit:s]; }
    [r leave];
    r.goesOn = false;
    self.dragged = false;
    self.held = r.chosen = s;
    self.pulls = s ? [self edge:s at:p] : 4;
    self.at = [self t:p.x];
    if (s) { self.from = s.from; self.to = s.to; }
    else { [r goes:false]; [r seek:self.at]; }
    [r changed];
    [self.window makeFirstResponder:r];
}
// (near the time that's shown, or an end of it, it goes there)
- (double)snapped:(double)t {
    for (NSNumber *n in @[ @(self.on.time), @0, @(self.on.length) ]) if (fabs([self x:t] - [self x:n.doubleValue]) < 6) return n.doubleValue;
    return t;
}
- (void)mouseDragged:(NSEvent *)e {
    Reel *r = self.on;
    NSPoint p = [self convertPoint:e.locationInWindow fromView:nil];
    if (self.pulls == 4) return [r seek:[self t:p.x]];
    Stroke *s = self.held;
    if (!s) return;
    if (!self.dragged) { [r remember]; self.dragged = true; }
    double by = [self t:p.x] - self.at, long_ = self.to - self.from;
    if (self.pulls == 1) s.from = MAX(0, MIN([self snapped:self.from + by], s.to - LEAST_S));
    else if (self.pulls == 2) s.to = MIN(r.length, MAX([self snapped:self.to + by], s.from + LEAST_S));
    else {
        double a = [self snapped:self.from + by];
        if (a == self.from + by) a = [self snapped:self.to + by] - long_;
        s.from = MAX(0, MIN(a, r.length - long_));
        s.to = s.from + long_;
        s.lane = MAX(0, MIN((int)((p.y - RULER) / self.high), self.count - 1));
    }
    [r changed];
}
- (void)mouseUp:(NSEvent *)e {
    (void)e;
    Reel *r = self.on;
    Stroke *s = self.held;
    self.held = nil;
    if (s) {
        if (!self.dragged) { if (![r there:s]) [r seek:s.from]; }
        // (over another in its lane: it goes to one that's free there)
        else for (Stroke *x in r.strokes) if (x != s && x.lane == s.lane && x.from < s.to - 0.001 && s.from < x.to - 0.001) { s.lane = [r freeLane:s]; break; }
    }
    [r changed];
}
- (BOOL)isAccessibilityElement { return YES; }
- (NSAccessibilityRole)accessibilityRole { return NSAccessibilityGroupRole; }
- (NSString *)accessibilityLabel { return @"Annotations by time"; }
@end

// ---- laid over the screen

// `given` has the file with what's marked on it, or the same one with nothing marked, or nil when it's left.
void reel_up(NSString *path, NSScreen *on, bool seen, void (^keys)(bool on), void (^given)(NSString *path, NSArray *notes)) {
    AVURLAsset *a = [AVURLAsset URLAssetWithURL:[NSURL fileURLWithPath:path] options:@{ AVURLAssetPreferPreciseDurationAndTimingKey: @YES }];
    AVAssetTrack *track = [a tracksWithMediaType:AVMediaTypeVideo].firstObject;
    double long_ = CMTimeGetSeconds(a.duration);
    // (one that can't be shown is given as it is)
    if (marking() || !on || !track || !(long_ > 0)) return given(path, @[]);
    NSSize room = on.frame.size, z = track.naturalSize;
    double foot = 48 + 12 + RULER + LANE * 5 + 6 + 90, by = MIN(MIN((room.width - 80) / z.width, (room.height - foot - 60) / z.height), 2);
    NSRect stage = NSMakeRect(round((room.width - z.width * by) / 2), round(40 + (room.height - foot - 40 - z.height * by) / 2), round(z.width * by), round(z.height * by));
    MarkPanel *p = mark_panel(on);
    MarkGround *all = [[MarkGround alloc] initWithFrame:NSMakeRect(0, 0, room.width, room.height)];
    all.wantsLayer = YES;
    all.layer.backgroundColor = [NSColor colorWithWhite:0 alpha:0.72].CGColor;
    NSView *under = [[NSView alloc] initWithFrame:stage];
    under.wantsLayer = YES;
    under.layer.backgroundColor = NSColor.blackColor.CGColor;
    Reel *m = [[Reel alloc] initWithFrame:stage];
    [m readied:keys];
    m.asset = a;
    m.length = long_;
    m.speed = 3;
    m.step = track.nominalFrameRate > 0 ? 1 / track.nominalFrameRate : 1 / 30.0;
    m.player = [AVPlayer playerWithPlayerItem:[AVPlayerItem playerItemWithAsset:a]];
    m.player.actionAtItemEnd = AVPlayerActionAtItemEndPause;
    AVPlayerLayer *shows = [AVPlayerLayer playerLayerWithPlayer:m.player];
    shows.frame = under.bounds;
    [under.layer addSublayer:shows];

    // the tools, then how it plays, then the lanes
    [m tooled];
    NSView *bar = m.bar;
    [bar removeFromSuperview];
    m.turn = [m button:@"play.fill" tip:@"Play (Space)" tag:0];
    m.turn.target = m; m.turn.action = @selector(turned);
    m.pace = [m button:@"play" tip:@"Speed ([ and ])" tag:0];
    m.pace.image = nil; m.pace.imagePosition = NSNoImage;
    m.pace.target = m; m.pace.action = @selector(half);
    m.clock = [NSTextField labelWithString:@""];
    m.clock.font = [NSFont monospacedDigitSystemFontOfSize:13 weight:NSFontWeightRegular];
    m.clock.textColor = [NSColor colorWithWhite:1 alpha:0.75];
    // (no part of it to choose, nor all of it)
    NSView *crop = m.tools.firstObject, *draws = m.tools[1];
    double less = NSMinX(draws.frame) - NSMinX(crop.frame), had = NSWidth(bar.frame) - less, more = 230;
    [crop removeFromSuperview];
    [m.whole removeFromSuperview];
    for (NSView *b in bar.subviews) b.frame = NSOffsetRect(b.frame, more - less, 0);
    m.turn.frame = NSMakeRect(8, 8, 36, 32);
    m.clock.frame = NSMakeRect(50, 15, 118, 18);
    m.pace.frame = NSMakeRect(170, 8, 48, 32);
    for (NSView *b in @[m.turn, m.clock, m.pace]) [bar addSubview:b];
    Lanes *l = m.lanes = [[Lanes alloc] initWithFrame:NSMakeRect(0, 0, MIN(room.width - 80, MAX(NSWidth(stage), 900)), RULER + LANE * 5 + 6)];
    l.on = m;
    double top = NSMaxY(stage) + 16;
    bar.frame = NSMakeRect(round((room.width - had - more) / 2), top, had + more, 48);
    l.frame = NSMakeRect(round((room.width - NSWidth(l.frame)) / 2), top + 60, NSWidth(l.frame), NSHeight(l.frame));
    for (NSView *v in @[under, bar, l, m]) [all addSubview:v];
    p.contentView = all;
    [m takes:ARROW];

    __weak Reel *weak = m;
    m.watch = [m.player addPeriodicTimeObserverForInterval:CMTimeMake(1, 30) queue:nil usingBlock:^(CMTime t) {
        Reel *x = weak;
        if (!x.plays) return;
        x.time = MAX(0, MIN(CMTimeGetSeconds(t), x.length));
        [x told];
    }];
    m.ended = [NSNotificationCenter.defaultCenter addObserverForName:AVPlayerItemDidPlayToEndTimeNotification object:m.player.currentItem queue:NSOperationQueue.mainQueue usingBlock:^(NSNotification *n) {
        (void)n;
        Reel *x = weak;
        x.plays = false;
        x.time = x.length;
        [x told];
    }];
    m.done = ^(bool give) {
        Reel *x = weak;
        if (!marking() || !x) return;
        [x leave];
        [x ends];
        NSArray *notes = give ? [x notes] : @[];
        mark_gone();
        if (!give) return given(nil, @[]);
        if (!x.strokes.count) return given(path, @[]);
        // (its own name stays: only its folder is another, till it takes the first one's place)
        NSString *to = [path stringByAppendingString:@".marked.mp4"];
        [x writes:to then:^(bool ok) {
            (void)x;
            NSFileManager *f = NSFileManager.defaultManager;
            if (ok) ok = [f removeItemAtPath:path error:nil] && [f moveItemAtPath:to toPath:path error:nil];
            // (its marks couldn't be drawn in: it's given all the same, and what's written on it is said)
            if (!ok) [f removeItemAtPath:to error:nil];
            given(path, notes);
        }];
    };
    [m told];
    mark_shown(p, m, on, seen);
}
