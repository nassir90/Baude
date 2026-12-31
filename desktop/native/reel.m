// A recording laid over the screen it was made of, before it's given: played, slower or faster, and marked with what marks a screenshot
// (mark.m), each mark there for as long as its bar at the foot says. One that's put about while it plays moves so. Given, the marks are in the picture itself; what's
// written goes with it as words too, and when each is there is kept in the file (its description), for whoever takes frames of it.
#pragma clang diagnostic ignored "-Wdeprecated-declarations"
#import "mark.h"
#import <AVFoundation/AVFoundation.h>
#import <CoreImage/CoreImage.h>

#define LANE 24.0
#define RULER 20.0
#define SIDE 16.0
#define EDGE 7.0
#define AMONG 20.0
// (how long a mark is there to begin with, and at the least)
#define USUAL 3.0
#define LEAST_S 0.1

static const double SPEEDS[] = { 0.25, 0.5, 0.75, 1, 1.25, 1.5, 2, 3, 4 };
#define SPEEDS_N (int)(sizeof SPEEDS / sizeof *SPEEDS)

NSString *reel_time(double t) {
    long tenths = lround(MAX(t, 0) * 10);
    return [NSString stringWithFormat:@"%ld:%02ld.%ld", tenths / 600, tenths / 10 % 60, tenths % 10];
}

@class Lanes, Among;
@interface Reel : Marking
@property(strong) AVPlayer *player;
@property(strong) AVAsset *asset;
@property(strong) id watch, ended;
@property double time, length, step;
@property int speed;
@property bool plays, goesOn;                           // (`goesOn`: it played as a text was begun, and goes on after)
@property(strong) Lanes *lanes;
@property(strong) NSButton *turn, *pace;
@property(strong) NSTextField *clock;
// A mark in hand: which of its points (1 the first, 2 the last, 3 all of it), as it was, and since when.
@property(strong) Stroke *grab, *grabWas;
@property int points;
@property NSPoint grabAt, last;
@property double since;
@property bool live, fresh, moved;                      // (`live`: it plays, and where it's put is kept with when; `fresh`: made by this)
@property(strong) NSMutableArray<Spot *> *headed, *tailed;
@property(strong) NSView *asks;
@property(copy) void (^agreed)(void), (^refused)(void);
@end

@interface Lanes : NSView
@property(weak) Reel *on;
@property(strong) Stroke *held, *was;
@property int pulls;                                    // (1 its beginning, 2 its end, 3 all of it, 4 the time)
@property bool dragged;
@property double at, over;                              // (`over`: the time the pointer's at, or less than none)
@property NSPoint pressed;
@property(strong) Among *among;
- (void)fit;
@end

// Which marks are there at the time the pointer's over, under the lanes.
@interface Among : NSView
@property(copy) NSArray<Stroke *> *marks;
@property(weak) Stroke *chosen;
@end

// ---- where a mark's points are at a time

static NSPoint spot_at(NSArray<Spot *> *s, double t) {
    if (t <= s.firstObject.t) return s.firstObject.p;
    if (t >= s.lastObject.t) return s.lastObject.p;
    NSUInteger a = 0, b = s.count - 1;
    while (b - a > 1) { NSUInteger m = (a + b) / 2; if (s[m].t <= t) a = m; else b = m; }
    double by = (t - s[a].t) / MAX(s[b].t - s[a].t, 1e-9);
    return NSMakePoint(s[a].p.x + (s[b].p.x - s[a].p.x) * by, s[a].p.y + (s[b].p.y - s[a].p.y) * by);
}
static void put(Stroke *s, int points, NSPoint head, NSPoint tail) {
    if (points & 1) {
        NSPoint was = s.at.firstObject.pointValue;
        // (a drawing's moved whole)
        if (s.tool == PEN) for (NSUInteger i = 0; i < s.at.count; i++) { NSPoint p = s.at[i].pointValue; s.at[i] = [NSValue valueWithPoint:NSMakePoint(p.x + head.x - was.x, p.y + head.y - was.y)]; }
        else s.at[0] = [NSValue valueWithPoint:head];
    }
    if ((points & 2) && s.at.count > 1 && s.tool != PEN) s.at[s.at.count - 1] = [NSValue valueWithPoint:tail];
}
static void placed(Stroke *s, double t) {
    if (s.head.count) put(s, 1, spot_at(s.head, t), NSZeroPoint);
    if (s.tail.count) put(s, 2, NSZeroPoint, spot_at(s.tail, t));
}
static bool moves(Stroke *s) { return s.head.count || s.tail.count; }
static NSArray<Spot *> *later(NSArray<Spot *> *s, double by) {
    if (!s.count || !by) return s;
    NSMutableArray *out = [NSMutableArray arrayWithCapacity:s.count];
    for (Spot *x in s) [out addObject:[Spot at:x.t + by is:x.p]];
    return out;
}
// How it moved before, then as it's just been moved from `since` on, then what was still to come of it, where that had it.
static NSArray<Spot *> *joined(NSArray<Spot *> *was, NSArray<Spot *> *now, double since) {
    if (!now.count) return was;
    NSMutableArray *out = [NSMutableArray array];
    for (Spot *x in was) if (x.t < since) [out addObject:x];
    [out addObjectsFromArray:now];
    double end = now.lastObject.t;
    if (was.lastObject.t > end + 0.002) {
        [out addObject:[Spot at:end + 0.001 is:spot_at(was, end + 0.001)]];
        for (Spot *x in was) if (x.t > end + 0.001) [out addObject:x];
    }
    return out;
}
static void heard_at(NSMutableArray<Spot *> *a, double t, NSPoint p) {
    // (two at once: the later one, but where it was as it was taken up stays)
    if (a.count == 1) t = MAX(t, a.lastObject.t + 0.001);
    else if (a.count && t <= a.lastObject.t + 1e-4) { t = a.lastObject.t; [a removeLastObject]; }
    // (held still: only for how long)
    NSUInteger n = a.count;
    if (n > 1 && NSEqualPoints(a[n - 1].p, p) && NSEqualPoints(a[n - 2].p, p)) [a removeLastObject];
    [a addObject:[Spot at:t is:p]];
}

@implementation Reel

// ---- which marks are there now

- (bool)there:(Stroke *)s { return s == self.editing || s == self.grab || [self there:s at:self.time]; }
- (bool)there:(Stroke *)s at:(double)t { return s.from <= t + 0.001 && (t < s.to - 0.001 || s.to >= self.length - 0.001); }
- (void)began:(Stroke *)s {
    s.from = MAX(0, MIN(self.time, self.length - MIN(0.5, self.length)));
    s.to = MIN(self.length, s.from + USUAL);
    [self changed];
}
- (void)changed { self.needsDisplay = YES; [self.lanes fit]; }
- (void)undo { [self letGo]; [super undo]; [self told]; }
- (void)redo { [self letGo]; [super redo]; [self told]; }
- (void)textDidChange:(NSNotification *)n { [super textDidChange:n]; [self changed]; }
// (what can be taken hold of, on the one that's chosen)
- (void)drawRect:(NSRect)dirty {
    (void)dirty;
    [self drawMarks];
    Stroke *s = self.grab ?: self.chosen;
    if (!s || ![self there:s] || s.tool == TEXT || s.tool == PEN) return;
    for (int i = s.tool == LETTER ? 1 : 0; i < 2 && (NSUInteger)i < s.at.count; i++) {
        NSPoint p = (i ? s.at.lastObject : s.at.firstObject).pointValue;
        NSBezierPath *g = [NSBezierPath bezierPathWithOvalInRect:NSMakeRect(p.x - 5, p.y - 5, 10, 10)];
        [NSColor.whiteColor setFill];
        [g fill];
        g.lineWidth = 2;
        [NSColor.systemRedColor setStroke];
        [g stroke];
    }
}

// ---- it plays

- (void)goes:(bool)on {
    if (!on) [self letGo];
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
    if (self.live) [self follow];
    for (Stroke *s in self.strokes) if (s != self.grab) placed(s, self.time);
    self.turn.image = [[NSImage imageWithSystemSymbolName:self.plays ? @"pause.fill" : @"play.fill" accessibilityDescription:nil] imageWithSymbolConfiguration:[NSImageSymbolConfiguration configurationWithPointSize:16 weight:NSFontWeightMedium]];
    self.turn.toolTip = self.turn.accessibilityLabel = self.plays ? @"Pause (Space)" : @"Play (Space)";
    self.clock.stringValue = [NSString stringWithFormat:@"%@ / %@", reel_time(self.time), reel_time(self.length)];
    self.pace.attributedTitle = [[NSAttributedString alloc] initWithString:[NSString stringWithFormat:@"%g×", SPEEDS[self.speed]] attributes:@{ NSFontAttributeName: [NSFont monospacedDigitSystemFontOfSize:13 weight:NSFontWeightMedium], NSForegroundColorAttributeName: NSColor.whiteColor }];
    [self changed];
}
- (void)turned { [self goes:!self.plays]; }
// (the speeds, under their button)
- (NSMenu *)speeds {
    NSMenu *m = [NSMenu new];
    for (int i = 0; i < SPEEDS_N; i++) {
        NSMenuItem *x = [m addItemWithTitle:[NSString stringWithFormat:@"%g×", SPEEDS[i]] action:@selector(speeded:) keyEquivalent:@""];
        x.target = self;
        x.tag = i;
        x.state = i == self.speed ? NSControlStateValueOn : NSControlStateValueOff;
    }
    return m;
}
- (void)speeded:(NSMenuItem *)x { [self paced:(int)x.tag]; }
- (void)chooses {
    NSMenu *m = self.speeds;
    [m popUpMenuPositioningItem:[m itemAtIndex:self.speed] atLocation:NSMakePoint(0, NSHeight(self.pace.bounds)) inView:self.pace];
    [self.window makeFirstResponder:self];
}

// ---- a mark in hand. Standing still, it's put where it's put. Playing, it goes on playing, and where it's put is kept with when.

// Which mark's at `p`, and which of its points: an end before its middle, the chosen one before those over it.
- (Stroke *)grabbedAt:(NSPoint)p points:(int *)points {
    NSMutableArray *all = [[self.strokes.reverseObjectEnumerator allObjects] mutableCopy];
    if (self.chosen && [all containsObject:self.chosen]) { Stroke *c = self.chosen; [all removeObject:c]; [all insertObject:c atIndex:0]; }
    for (int ends = 1; ends >= 0; ends--) for (Stroke *s in all) {
        if (![self there:s]) continue;
        NSPoint a = s.at.firstObject.pointValue, b = s.at.lastObject.pointValue;
        bool two = s.at.count > 1 && s.tool != PEN;
        if (ends) {
            if (two && hypot(p.x - b.x, p.y - b.y) < 12) { *points = 2; return s; }
            if (two && s.tool != LETTER && hypot(p.x - a.x, p.y - a.y) < 12) { *points = 1; return s; }
            continue;
        }
        bool on = false;
        if (s.tool == TEXT || s.tool == LETTER) on = NSPointInRect(p, NSInsetRect([s box], -4, -4));
        else if (s.tool == BOX) { NSRect r = NSMakeRect(MIN(a.x, b.x), MIN(a.y, b.y), fabs(a.x - b.x), fabs(a.y - b.y)); on = NSPointInRect(p, NSInsetRect(r, -6, -6)) && !(NSWidth(r) > 12 && NSHeight(r) > 12 && NSPointInRect(p, NSInsetRect(r, 6, 6))); }
        else for (NSUInteger i = 1; i < s.at.count && !on; i++) {
            NSPoint c = s.at[i - 1].pointValue, d = s.at[i].pointValue;
            double l = hypot(d.x - c.x, d.y - c.y), k = l > 0 ? MAX(0, MIN(((p.x - c.x) * (d.x - c.x) + (p.y - c.y) * (d.y - c.y)) / (l * l), 1)) : 0;
            on = hypot(p.x - c.x - k * (d.x - c.x), p.y - c.y - k * (d.y - c.y)) < 7;
        }
        if (on) { *points = two ? 3 : 1; return s; }
    }
    return nil;
}
- (double)instant {
    if (!self.plays) return self.time;
    double t = CMTimeGetSeconds(self.player.currentTime);
    return isfinite(t) ? MAX(self.time, MIN(t, self.length)) : self.time;
}
- (void)take:(Stroke *)s points:(int)points at:(NSPoint)p fresh:(bool)fresh {
    self.time = [self instant];
    placed(s, self.time);
    self.grab = s;
    self.grabWas = [s copy];
    self.points = points;
    self.grabAt = self.last = p;
    self.since = self.time;
    self.live = self.plays;
    self.fresh = fresh;
    self.moved = false;
    self.headed = [NSMutableArray array];
    self.tailed = [NSMutableArray array];
    // (till it's moved it's where it was)
    if (!fresh) { [self.headed addObject:[Spot at:self.since is:s.at.firstObject.pointValue]]; [self.tailed addObject:[Spot at:self.since is:s.at.lastObject.pointValue]]; }
    self.chosen = fresh ? nil : s;
}
// Where it's put now, and when.
- (void)follow {
    Stroke *s = self.grab, *w = self.grabWas;
    if (!s || !self.moved) return;
    double dx = self.last.x - self.grabAt.x, dy = self.last.y - self.grabAt.y;
    NSPoint a = w.at.firstObject.pointValue, b = w.at.lastObject.pointValue;
    a = NSMakePoint(a.x + dx, a.y + dy);
    b = self.fresh ? self.last : NSMakePoint(b.x + dx, b.y + dy);
    put(s, self.points, a, b);
    if (!self.live) return;
    double t = self.time = [self instant];
    if (self.points & 1) { heard_at(self.headed, t, a); s.head = joined(w.head, self.headed, self.since); }
    if ((self.points & 2) && s.at.count > 1 && s.tool != PEN) { heard_at(self.tailed, t, b); s.tail = joined(w.tail, self.tailed, self.since); }
    s.to = MAX(s.to, MIN(t, self.length));
}
- (void)letGo {
    Stroke *s = self.grab;
    if (!s) return;
    if (self.live) [self follow];
    bool was_live = self.live, moved = self.moved;
    self.grab = nil;
    self.live = false;
    if (self.fresh) {
        if (!moved && s.tool != LETTER) { [self.strokes removeObject:s]; [self.past removeLastObject]; [self changed]; return; }
        s.to = MIN(self.length, self.time + USUAL);
        if (s.to - s.from < 0.5) s.from = MAX(0, s.to - 0.5);
        // (one that was drawn and not moved about has nothing to keep)
        if (s.tail.count && NSEqualPoints(s.tail.firstObject.p, s.tail.lastObject.p) && s.tail.count < 3) s.tail = nil;
    }
    self.chosen = s;
    Stroke *w = self.grabWas;
    if (moved && !was_live && (((self.points & 1) && w.head.count) || ((self.points & 2) && w.tail.count))) {
        // (it's shown where it was put meanwhile)
        if (self.points & 1) s.head = nil;
        if (self.points & 2) s.tail = nil;
        __weak Reel *me = self;
        NSString *what = s.tool == ARROW ? @"arrow" : s.tool == BOX ? @"box" : s.tool == TEXT ? @"text" : s.tool == LETTER ? @"letter" : @"drawing";
        [self asks:[NSString stringWithFormat:@"This %@ is animated. Moving it while the recording is paused makes it static.", what] yes:@"Make Static" then:nil no:^{ [me undo]; [me.ahead removeAllObjects]; }];
    }
    [self told];
}
// What's being done is given up: as it was before it.
- (void)drops {
    if (!self.grab) return;
    bool did = self.moved || self.fresh;
    self.grab = nil;
    self.live = false;
    if (did) { [super undo]; [self.ahead removeAllObjects]; }
    self.chosen = nil;
    [self told];
}

- (void)mouseDown:(NSEvent *)e {
    if (self.asks) return;
    NSPoint p = [self inside:e];
    if (!self.editing) {
        int points = 0;
        Stroke *s = [self grabbedAt:p points:&points];
        // (a text's right edge makes it wider: as on a screenshot)
        if (s && !(s.tool == TEXT && fabs(p.x - NSMaxX([s box])) < 9)) { [self take:s points:points at:p fresh:false]; return [self changed]; }
        if (!s && self.plays && (self.tool == ARROW || self.tool == BOX || self.tool == LETTER)) {
            // (it goes on playing: its end's where the pointer is, from now till it's let go of)
            Stroke *n = [Stroke new];
            n.tool = self.tool;
            if (n.tool == LETTER) n.text = [self nextName];
            n.at = [NSMutableArray arrayWithObject:[NSValue valueWithPoint:p]];
            self.time = [self instant];
            n.from = self.time;
            n.to = MIN(self.length, n.from + USUAL);
            [self remember];
            [self.strokes addObject:n];
            [self take:n points:2 at:p fresh:true];
            return [self changed];
        }
    }
    bool on = self.plays;
    if (on) [self goes:false];
    [super mouseDown:e];
    if (on) self.goesOn = true;
}
- (void)mouseDragged:(NSEvent *)e {
    if (self.asks) return;
    if (!self.grab) return [super mouseDragged:e];
    self.last = [self inside:e];
    if (!self.moved && hypot(self.last.x - self.grabAt.x, self.last.y - self.grabAt.y) < 3) return;
    if (!self.moved && !self.fresh) [self remember];
    if (!self.moved && self.fresh && self.grab.at.count == 1) { [self.grab.at addObject:[NSValue valueWithPoint:self.last]]; self.grabWas = [self.grab copy]; }
    self.moved = true;
    [self follow];
    [self changed];
}
- (void)mouseUp:(NSEvent *)e {
    if (self.asks) return;
    Stroke *s = self.grab;
    if (s) {
        bool pressed = !self.moved && !self.fresh;
        [self letGo];
        // (pressed, not moved: a text's typed in)
        if (pressed && s.tool == TEXT) { bool on = self.plays; [self goes:false]; [self edit:s]; self.goesOn = on; }
        return;
    }
    NSUInteger had = self.strokes.count;
    [super mouseUp:e];
    if (self.strokes.count > had && !self.editing) self.chosen = self.strokes.lastObject;
    if (self.goesOn && !self.editing) { self.goesOn = false; [self goes:true]; }
    [self changed];
}
- (void)leave {
    Stroke *had = self.editing;
    [super leave];
    if (had) self.chosen = [self.strokes containsObject:had] ? had : nil;
    if (had && self.goesOn) { self.goesOn = false; [self goes:true]; }
    [self changed];
}
// One moved, or another taken off, isn't shown as chosen any more once it's gone.
- (void)setStrokes:(NSMutableArray<Stroke *> *)s { [super setStrokes:s]; if (self.grab && ![s containsObject:self.grab]) { self.grab = nil; self.live = false; } }

// ---- asked over it

- (void)asks:(NSString *)what yes:(NSString *)yes then:(void (^)(void))then no:(void (^)(void))no {
    if (self.plays) [self goes:false];
    self.agreed = then;
    self.refused = no;
    NSView *all = self.superview, *over = [[MarkGround alloc] initWithFrame:all.bounds];
    over.wantsLayer = YES;
    over.layer.backgroundColor = [NSColor colorWithWhite:0 alpha:0.35].CGColor;
    NSTextField *t = [NSTextField wrappingLabelWithString:what];
    t.font = [NSFont systemFontOfSize:13 weight:NSFontWeightMedium];
    t.textColor = NSColor.whiteColor;
    t.selectable = NO;
    double wide = 300, high = ceil([t sizeThatFits:NSMakeSize(wide - 40, 1000)].height);
    NSView *box = [[MarkGround alloc] initWithFrame:NSMakeRect(round(NSMidX(self.frame) - wide / 2), round(NSMidY(self.frame) - (high + 84) / 2), wide, high + 84)];
    [Reel paper:box];
    t.frame = NSMakeRect(20, 18, wide - 40, high);
    [box addSubview:t];
    for (int i = 0; i < 2; i++) {
        NSButton *b = [NSButton buttonWithTitle:i ? yes : @"Cancel" target:self action:i ? @selector(agrees) : @selector(refuses)];
        b.bordered = NO;
        b.wantsLayer = YES;
        b.layer.cornerRadius = 7;
        b.layer.backgroundColor = i ? NSColor.controlAccentColor.CGColor : [NSColor colorWithWhite:1 alpha:0.14].CGColor;
        b.refusesFirstResponder = YES;
        b.attributedTitle = [[NSAttributedString alloc] initWithString:i ? yes : @"Cancel" attributes:@{ NSFontAttributeName: [NSFont systemFontOfSize:13 weight:NSFontWeightMedium], NSForegroundColorAttributeName: NSColor.whiteColor }];
        b.frame = NSMakeRect(20 + i * ((wide - 48) / 2 + 8), high + 36, (wide - 48) / 2, 30);
        [box addSubview:b];
    }
    [over addSubview:box];
    [all addSubview:self.asks = over];
}
- (void)answered:(bool)yes {
    void (^then)(void) = yes ? self.agreed : self.refused;
    [self.asks removeFromSuperview];
    self.asks = nil;
    self.agreed = self.refused = nil;
    if (then) then();
    if (self.player) [self told];
}
- (void)agrees { [self answered:true]; }
- (void)refuses { [self answered:false]; }
// (what the tools are on, and the lanes, and what's asked: the same)
+ (void)paper:(NSView *)v {
    v.wantsLayer = YES;
    v.layer.backgroundColor = [NSColor colorWithWhite:0.13 alpha:0.96].CGColor;
    v.layer.cornerRadius = 12;
    v.layer.borderWidth = 1;
    v.layer.borderColor = [NSColor colorWithWhite:1 alpha:0.15].CGColor;
}
// Left: asked first, when there's something on it to lose.
- (void)leaves {
    if (!self.strokes.count) return self.done(false);
    __weak Reel *me = self;
    [self asks:@"Discard this recording and its annotations?" yes:@"Discard" then:^{ me.done(false); } no:nil];
}
- (void)pressed:(NSButton *)b { if (b.tag == 11) { [self leave]; return [self leaves]; } [super pressed:b]; [self changed]; }

- (void)keyDown:(NSEvent *)e {
    NSString *k = e.charactersIgnoringModifiers.lowercaseString;
    if (self.asks) { if (e.keyCode == 53) [self refuses]; else if (e.keyCode == 36 || e.keyCode == 76) [self agrees]; return; }
    // (Esc gives up what's being done, then lets go of what's chosen, and only then leaves)
    if (e.keyCode == 53) {
        if (self.grab) return [self drops];
        if (self.now) { self.now = nil; if (self.goesOn) { self.goesOn = false; [self goes:true]; } return [self changed]; }
        if (self.chosen) { self.chosen = nil; return [self changed]; }
        return [self leaves];
    }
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
- (CIImage *)over:(NSArray<Stroke *> *)some size:(CGSize)size { return [Reel over:some size:size room:self.bounds.size]; }
+ (CIImage *)over:(NSArray<Stroke *> *)some size:(CGSize)size room:(CGSize)room {
    CGColorSpaceRef rgb = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
    CGContextRef c = CGBitmapContextCreate(NULL, (size_t)size.width, (size_t)size.height, 8, 0, rgb, (CGBitmapInfo)kCGImageAlphaPremultipliedLast);
    CGColorSpaceRelease(rgb);
    if (!c) return nil;
    CGContextTranslateCTM(c, 0, size.height);
    CGContextScaleCTM(c, size.width / room.width, -size.height / room.height);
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
    CGSize size = track.naturalSize, room = self.bounds.size;
    // (between one mark's coming or going and the next, the same ones are there)
    NSMutableSet *turns = [NSMutableSet setWithObject:@0.0];
    for (Stroke *s in self.strokes) { [turns addObject:@(s.from)]; [turns addObject:@(s.to)]; }
    NSArray<NSNumber *> *from = [turns.allObjects sortedArrayUsingSelector:@selector(compare:)];
    NSMutableArray *over = [NSMutableArray array], *now = [NSMutableArray array];
    for (NSNumber *t in from) {
        NSMutableArray *some = [NSMutableArray array];
        for (Stroke *s in self.strokes) if (s.from <= t.doubleValue && (t.doubleValue < s.to || s.to >= self.length - 0.001)) [some addObject:s];
        bool any = false;
        for (Stroke *s in some) any |= moves(s);
        // (with one among them that moves they're drawn for each frame, from copies of their own)
        [now addObject:any ? [[NSArray alloc] initWithArray:some copyItems:YES] : NSNull.null];
        [over addObject:some.count && !any ? [self over:some size:size] ?: NSNull.null : NSNull.null];
    }
    AVVideoComposition *with = [AVVideoComposition videoCompositionWithAsset:self.asset applyingCIFiltersWithHandler:^(AVAsynchronousCIImageFilteringRequest *r) {
        double t = CMTimeGetSeconds(r.compositionTime) + 0.0005;
        NSUInteger n = 0;
        while (n + 1 < from.count && from[n + 1].doubleValue <= t) n++;
        id o = over[n];
        NSArray *some = now[n];
        if ([some isKindOfClass:NSArray.class]) @synchronized (now) { for (Stroke *x in some) placed(x, t); o = [Reel over:some size:size room:room]; }
        [r finishWithImage:[o isKindOfClass:CIImage.class] ? [(CIImage *)o imageByCompositingOverImage:r.sourceImage] : r.sourceImage context:nil];
    }];
    AVAssetExportSession *x = [AVAssetExportSession exportSessionWithAsset:self.asset presetName:AVAssetExportPresetHighestQuality];
    x.outputURL = [NSURL fileURLWithPath:to];
    x.outputFileType = AVFileTypeMPEG4;
    x.videoComposition = with;
    x.shouldOptimizeForNetworkUse = YES;
    // (the middle of each, for whoever can only look at some of its frames: daemon/chats/films.blood)
    NSMutableArray *when = [NSMutableArray array];
    for (Stroke *s in self.strokes) {
        [when addObject:[NSString stringWithFormat:@"%.2f", (s.from + s.to) / 2]];
        // (one that moves: where it comes from, and where it comes to)
        for (NSArray<Spot *> *m in @[ s.head ?: @[], s.tail ?: @[] ]) if (m.count) for (Spot *x in @[ m.firstObject, m.lastObject ]) if (x.t > s.from && x.t < s.to) [when addObject:[NSString stringWithFormat:@"%.2f", x.t]];
    }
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

// ---- the lanes: all the marks in one, and under it the one that's chosen, to change

@implementation Lanes
- (BOOL)isFlipped { return YES; }
- (BOOL)acceptsFirstMouse:(NSEvent *)e { (void)e; return YES; }
- (double)x:(double)t { return SIDE + t / MAX(self.on.length, 0.01) * (NSWidth(self.bounds) - SIDE * 2); }
- (double)t:(double)x { return MAX(0, MIN((x - SIDE) / (NSWidth(self.bounds) - SIDE * 2), 1)) * self.on.length; }
- (Stroke *)own { return self.on.editing ?: self.on.grab ?: self.on.chosen; }
- (NSRect)bar:(Stroke *)s row:(int)row { return NSMakeRect([self x:s.from], RULER + row * LANE + 2, MAX([self x:s.to] - [self x:s.from], 4), LANE - 4); }
- (NSRect)bar:(Stroke *)s { return [self bar:s row:1]; }
- (NSArray<Stroke *> *)at:(double)t {
    NSMutableArray *out = [NSMutableArray array];
    for (Stroke *s in self.on.strokes) if ([self.on there:s at:t]) [out addObject:s];
    return out;
}
// As high as what's in it.
- (void)fit {
    NSSize z = NSMakeSize(NSWidth(self.frame), RULER + LANE * (self.own ? 2 : 1) + 8);
    if (!NSEqualSizes(z, self.frame.size)) { [self setFrameSize:z]; [self.window invalidateCursorRectsForView:self]; }
    self.needsDisplay = YES;
    [self tells];
}

static NSString *sign_of(Tool t) { return t == PEN ? @"pencil" : t == ARROW ? @"arrow.up.right" : t == BOX ? @"rectangle" : t == TEXT ? @"textformat" : @"a.circle"; }
static NSString *name_of_mark(Stroke *s) {
    if (s.tool == TEXT || s.tool == LETTER) return [s.text stringByReplacingOccurrencesOfString:@"\n" withString:@" "] ?: @"";
    return s.tool == PEN ? @"Drawing" : s.tool == ARROW ? @"Arrow" : @"Box";
}
// Its sign and its name, in as much room as there is.
static void labelled(Stroke *s, NSRect r) {
    if (NSWidth(r) < 14) return;
    NSImage *i = [[NSImage imageWithSystemSymbolName:sign_of(s.tool) accessibilityDescription:nil] imageWithSymbolConfiguration:[NSImageSymbolConfiguration configurationWithHierarchicalColor:NSColor.whiteColor]];
    [i drawInRect:NSMakeRect(NSMinX(r), NSMidY(r) - 5, 11, 10) fromRect:NSZeroRect operation:NSCompositingOperationSourceOver fraction:1 respectFlipped:YES hints:nil];
    if (NSWidth(r) < 34) return;
    NSMutableParagraphStyle *cut = [NSMutableParagraphStyle new];
    cut.lineBreakMode = NSLineBreakByTruncatingTail;
    [name_of_mark(s) drawInRect:NSMakeRect(NSMinX(r) + 16, NSMidY(r) - 7, NSWidth(r) - 16, 14) withAttributes:@{ NSFontAttributeName: [NSFont systemFontOfSize:11 weight:NSFontWeightMedium], NSForegroundColorAttributeName: NSColor.whiteColor, NSParagraphStyleAttributeName: cut }];
}
static NSColor *bar_red(double a) { return [NSColor colorWithSRGBRed:1 green:0.23 blue:0.19 alpha:a]; }

- (void)drawRect:(NSRect)dirty {
    (void)dirty;
    Reel *r = self.on;
    Stroke *own = self.own;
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
    for (int n = 0; n < (own ? 2 : 1); n++) {
        [[NSColor colorWithWhite:1 alpha:0.05] setFill];
        [[NSBezierPath bezierPathWithRoundedRect:NSMakeRect(SIDE, RULER + n * LANE + 2, wide, LANE - 4) xRadius:4 yRadius:4] fill];
    }
    // All of them: where two are there at once it's a deeper red, and each is named up to where the next begins.
    NSArray<Stroke *> *all = [r.strokes sortedArrayUsingComparator:^(Stroke *a, Stroke *b) { return a.from < b.from ? NSOrderedAscending : a.from > b.from ? NSOrderedDescending : NSOrderedSame; }];
    for (Stroke *s in all) { [bar_red(0.38) setFill]; [[NSBezierPath bezierPathWithRoundedRect:NSInsetRect([self bar:s row:0], 0.5, 0.5) xRadius:4 yRadius:4] fill]; }
    for (NSUInteger i = 0; i < all.count; i++) {
        NSRect b = [self bar:all[i] row:0];
        double to = NSMaxX(b), x = NSMinX(b);
        if (i + 1 < all.count) to = MIN(to, [self x:all[i + 1].from]);
        if (i > 0) { [[NSColor colorWithWhite:0.13 alpha:0.9] setFill]; NSRectFill(NSMakeRect(x - 0.5, NSMinY(b), 1, NSHeight(b))); }
        labelled(all[i], NSMakeRect(x + 7, NSMinY(b), to - x - 11, NSHeight(b)));
    }
    if (own) {
        NSRect b = [self bar:own];
        NSBezierPath *p = [NSBezierPath bezierPathWithRoundedRect:NSInsetRect(b, 0.5, 0.5) xRadius:4 yRadius:4];
        [bar_red(moves(own) ? 0.38 : 0.7) setFill];
        [p fill];
        [NSGraphicsContext saveGraphicsState];
        [p addClip];
        // (where it moves it's brighter: the rest of it, it stays)
        [bar_red(0.6) setFill];
        for (NSArray<Spot *> *m in @[ own.head ?: @[], own.tail ?: @[] ]) for (NSUInteger i = 1, a = 0; i <= m.count && m.count; i++) {
            if (i < m.count && !NSEqualPoints(m[i].p, m[i - 1].p)) continue;
            if (i - 1 > a) NSRectFillUsingOperation(NSMakeRect([self x:m[a].t], NSMinY(b), [self x:m[i - 1].t] - [self x:m[a].t], NSHeight(b)), NSCompositingOperationSourceOver);
            a = i;
        }
        [[NSColor colorWithWhite:1 alpha:0.6] setFill];
        if (NSWidth(b) > 20) for (int i = 0; i < 2; i++) NSRectFill(NSMakeRect(i ? NSMaxX(b) - 4 : NSMinX(b) + 3, NSMidY(b) - 4, 1, 8));
        labelled(own, NSMakeRect(NSMinX(b) + 9, NSMinY(b), NSWidth(b) - 18, NSHeight(b)));
        [NSGraphicsContext restoreGraphicsState];
        [NSColor.whiteColor setStroke];
        p.lineWidth = 1.5;
        [p stroke];
    }
    if (self.over >= 0) { [[NSColor colorWithWhite:1 alpha:0.4] setFill]; NSRectFill(NSMakeRect([self x:self.over] - 0.5, RULER, 1, NSHeight(self.bounds) - RULER - 4)); }
    double now = [self x:r.time];
    [NSColor.whiteColor setFill];
    NSRectFill(NSMakeRect(now - 0.75, 6, 1.5, NSHeight(self.bounds) - 10));
    [[NSBezierPath bezierPathWithOvalInRect:NSMakeRect(now - 5, 4, 10, 10)] fill];
}

// ---- what's there where the pointer is

- (void)tells {
    NSArray *some = self.over >= 0 && !self.held ? [self at:self.over] : @[];
    Among *a = self.among;
    a.hidden = !some.count;
    if (!some.count) return;
    a.marks = some;
    a.chosen = self.own;
    double w = 60;
    for (Stroke *s in some) w = MAX(w, MIN(260, [name_of_mark(s) sizeWithAttributes:@{ NSFontAttributeName: [NSFont systemFontOfSize:11 weight:NSFontWeightMedium] }].width + 46));
    double x = NSMinX(self.frame) + [self x:self.over] - w / 2;
    a.frame = NSMakeRect(round(MAX(NSMinX(self.frame), MIN(x, NSMaxX(self.frame) - w))), NSMaxY(self.frame) + 6, ceil(w), MIN(some.count, 5) * AMONG + 8);
    a.needsDisplay = YES;
}

- (int)edge:(Stroke *)s at:(NSPoint)p {
    NSRect b = [self bar:s];
    double e = MIN(EDGE, MAX(NSWidth(b) / 3, 3));
    return p.x < NSMinX(b) + e ? 1 : p.x > NSMaxX(b) - e ? 2 : 3;
}
- (Stroke *)ownAt:(NSPoint)p { Stroke *s = self.own; return s && NSPointInRect(p, NSInsetRect([self bar:s], -3, 0)) ? s : nil; }
- (void)updateTrackingAreas {
    for (NSTrackingArea *a in self.trackingAreas) [self removeTrackingArea:a];
    [self addTrackingArea:[[NSTrackingArea alloc] initWithRect:NSZeroRect options:NSTrackingMouseMoved | NSTrackingMouseEnteredAndExited | NSTrackingActiveAlways | NSTrackingInVisibleRect owner:self userInfo:nil]];
    [super updateTrackingAreas];
}
- (void)mouseMoved:(NSEvent *)e {
    NSPoint p = [self convertPoint:e.locationInWindow fromView:nil];
    Stroke *s = [self ownAt:p];
    [(!s ? NSCursor.arrowCursor : [self edge:s at:p] == 3 ? NSCursor.openHandCursor : NSCursor.resizeLeftRightCursor) set];
    self.over = p.y < RULER + LANE && p.x >= SIDE && p.x <= NSWidth(self.bounds) - SIDE ? [self t:p.x] : -1;
    self.needsDisplay = YES;
    [self tells];
}
- (void)mouseExited:(NSEvent *)e { (void)e; self.over = -1; self.needsDisplay = YES; [self tells]; }

// In the one for all of them a press goes there, and has what's there: pressed again, the next of those there at once.
- (void)mouseDown:(NSEvent *)e {
    Reel *r = self.on;
    if (r.asks) return;
    NSPoint p = [self convertPoint:e.locationInWindow fromView:nil];
    Stroke *s = [self ownAt:p];
    bool again = fabs(p.x - self.pressed.x) < 4 && p.y < RULER + LANE && self.pressed.y < RULER + LANE;
    self.pressed = p;
    self.dragged = false;
    self.at = [self t:p.x];
    if (s) {
        // (a double press on a text writes in it)
        if (e.clickCount == 2 && s.tool == TEXT) { [r goes:false]; if (![r there:s at:r.time]) [r seek:s.from]; return [r edit:s]; }
        r.goesOn = false;
        [r leave];
        // (left empty, it went)
        if (![r.strokes containsObject:s]) return [r changed];
        r.chosen = self.held = s;
        self.was = [s copy];
        self.pulls = [self edge:s at:p];
        return [r changed];
    }
    r.goesOn = false;
    [r leave];
    [r goes:false];
    [r seek:self.at];
    self.held = nil;
    self.pulls = 4;
    if (p.y >= RULER && p.y < RULER + LANE) {
        NSArray<Stroke *> *some = [self at:self.at];
        NSUInteger n = r.chosen ? [some indexOfObjectIdenticalTo:r.chosen] : NSNotFound;
        r.chosen = !some.count ? nil : n == NSNotFound ? some.lastObject : again ? some[(n + some.count - 1) % some.count] : r.chosen;
    }
    [r changed];
    [self.window makeFirstResponder:r];
}
// (near the time that's shown, an end of the recording, or where it stops moving, it goes there)
- (double)snapped:(double)t for:(Stroke *)s {
    NSMutableArray *to = [@[ @(self.on.time), @0, @(self.on.length) ] mutableCopy];
    for (NSArray<Spot *> *m in @[ s.head ?: @[], s.tail ?: @[] ]) if (m.count) [to addObjectsFromArray:@[ @(m.firstObject.t), @(m.lastObject.t) ]];
    for (NSNumber *n in to) if (fabs([self x:t] - [self x:n.doubleValue]) < 6) return n.doubleValue;
    return t;
}
- (void)mouseDragged:(NSEvent *)e {
    Reel *r = self.on;
    NSPoint p = [self convertPoint:e.locationInWindow fromView:nil];
    if (self.pulls == 4) { if (fabs(p.x - self.pressed.x) >= 2) self.pressed = NSMakePoint(-100, 0); return [r seek:[self t:p.x]]; }
    Stroke *s = self.held, *was = self.was;
    if (!s) return;
    if (!self.dragged) { [r remember]; self.dragged = true; }
    double by = [self t:p.x] - self.at, long_ = was.to - was.from;
    if (self.pulls == 1) s.from = MAX(0, MIN([self snapped:was.from + by for:was], s.to - LEAST_S));
    else if (self.pulls == 2) s.to = MIN(r.length, MAX([self snapped:was.to + by for:was], s.from + LEAST_S));
    else {
        Stroke *still = [Stroke new];
        double a = [self snapped:was.from + by for:still];
        if (a == was.from + by) a = [self snapped:was.to + by for:still] - long_;
        s.from = MAX(0, MIN(a, r.length - long_));
        s.to = s.from + long_;
        // (how it moves goes with it)
        s.head = later(was.head, s.from - was.from);
        s.tail = later(was.tail, s.from - was.from);
    }
    [r told];
}
- (void)mouseUp:(NSEvent *)e {
    (void)e;
    Reel *r = self.on;
    Stroke *s = self.held;
    self.held = self.was = nil;
    if (s && !self.dragged && ![r there:s at:r.time]) [r seek:s.from];
    [r changed];
}
- (BOOL)isAccessibilityElement { return YES; }
- (NSAccessibilityRole)accessibilityRole { return NSAccessibilityGroupRole; }
- (NSString *)accessibilityLabel { return @"Annotations by time"; }
@end

@implementation Among
- (BOOL)isFlipped { return YES; }
- (NSView *)hitTest:(NSPoint)p { (void)p; return nil; }
- (void)drawRect:(NSRect)dirty {
    (void)dirty;
    double y = 4;
    for (Stroke *s in self.marks) {
        if (y + AMONG > NSHeight(self.bounds)) break;
        if (s == self.chosen) { [[NSColor colorWithWhite:1 alpha:0.14] setFill]; [[NSBezierPath bezierPathWithRoundedRect:NSMakeRect(4, y, NSWidth(self.bounds) - 8, AMONG) xRadius:6 yRadius:6] fill]; }
        labelled(s, NSMakeRect(12, y, NSWidth(self.bounds) - 20, AMONG));
        y += AMONG;
    }
}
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
    double foot = 48 + 12 + RULER + LANE * 2 + 10 + AMONG * 5 + 24, by = MIN(MIN((room.width - 80) / z.width, (room.height - foot - 60) / z.height), 2);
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
    m.pace.image = [[NSImage imageWithSystemSymbolName:@"chevron.down" accessibilityDescription:nil] imageWithSymbolConfiguration:[NSImageSymbolConfiguration configurationWithPointSize:9 weight:NSFontWeightSemibold]];
    m.pace.imagePosition = NSImageTrailing;
    m.pace.target = m; m.pace.action = @selector(chooses);
    m.clock = [NSTextField labelWithString:@""];
    m.clock.font = [NSFont monospacedDigitSystemFontOfSize:13 weight:NSFontWeightRegular];
    m.clock.textColor = [NSColor colorWithWhite:1 alpha:0.75];
    // (no part of it to choose, nor all of it)
    NSView *crop = m.tools.firstObject, *draws = m.tools[1];
    double less = NSMinX(draws.frame) - NSMinX(crop.frame), had = NSWidth(bar.frame) - less, more = 246;
    [crop removeFromSuperview];
    [m.whole removeFromSuperview];
    for (NSView *b in bar.subviews) b.frame = NSOffsetRect(b.frame, more - less, 0);
    m.turn.frame = NSMakeRect(8, 8, 36, 32);
    m.clock.frame = NSMakeRect(50, 15, 118, 18);
    m.pace.frame = NSMakeRect(170, 8, 64, 32);
    for (NSView *b in @[m.turn, m.clock, m.pace]) [bar addSubview:b];
    Lanes *l = m.lanes = [[Lanes alloc] initWithFrame:NSMakeRect(0, 0, MIN(room.width - 80, MAX(NSWidth(stage), 900)), RULER + LANE + 8)];
    l.on = m;
    l.over = -1;
    l.clipsToBounds = YES;
    [Reel paper:l];
    [Reel paper:bar];
    Among *among = l.among = [[Among alloc] initWithFrame:NSZeroRect];
    among.hidden = YES;
    [Reel paper:among];
    double top = NSMaxY(stage) + 16;
    bar.frame = NSMakeRect(round((room.width - had - more) / 2), top, had + more, 48);
    l.frame = NSMakeRect(round((room.width - NSWidth(l.frame)) / 2), top + 60, NSWidth(l.frame), NSHeight(l.frame));
    for (NSView *v in @[under, bar, l, among, m]) [all addSubview:v];
    p.contentView = all;
    [m takes:ARROW];

    __weak Reel *weak = m;
    m.watch = [m.player addPeriodicTimeObserverForInterval:CMTimeMake(1, 30) queue:nil usingBlock:^(CMTime t) {
        Reel *x = weak;
        if (!x.plays) return;
        // (a mark that follows the pointer has had a later one)
        double now = MAX(0, MIN(CMTimeGetSeconds(t), x.length));
        x.time = x.live ? MAX(x.time, now) : now;
        [x told];
    }];
    m.ended = [NSNotificationCenter.defaultCenter addObserverForName:AVPlayerItemDidPlayToEndTimeNotification object:m.player.currentItem queue:NSOperationQueue.mainQueue usingBlock:^(NSNotification *n) {
        (void)n;
        Reel *x = weak;
        x.time = x.length;
        [x letGo];
        x.plays = false;
        [x told];
    }];
    m.done = ^(bool give) {
        Reel *x = weak;
        if (!marking() || !x) return;
        x.goesOn = false;
        [x letGo];
        if (x.asks) [x refuses];
        [x leave];
        [x ends];
        for (Stroke *s in x.strokes) placed(s, s.from);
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
