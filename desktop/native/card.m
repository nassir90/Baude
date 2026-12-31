// The voice card: over whatever app is in front while Baude listens, and never in the way of its keys. All it shows is told to it
// (views/voice/card.blood), and what's pressed on it is told back, as `speech` {what: "card", press}.
#import "native.h"
#import <ImageIO/ImageIO.h>

#define WIDE 248.0
// (its edge is one of them)
#define PAD 11.0
#define FACE 44.0
#define BUTTON 28.0
// (the microphone's own: client/dictation.blood, views/voice/boxes.blood)
#define HOLD 0.19
#define GROWS 0.17
// (as far as its word needs, short of the button before it)
#define GROWN 42.0

@interface Card : NSView
@property(strong) NSDictionary *d;
@property(strong) NSImage *face;
@property(strong) NSString *over;
/// What a press began on, where it began, and where the card's top left was: nil when none's held.
@property(strong) NSString *held;
@property NSPoint from, was;
@property bool moves;
/// The screenshot's button, held: how far it's grown out into Record, 0 to 1. Let go of on it, that's what it does.
@property double grown;
@property(strong) NSTimer *grows;
@end

@interface CardPanel : NSPanel
@end
@implementation CardPanel
- (BOOL)canBecomeKeyWindow { return NO; }
- (BOOL)canBecomeMainWindow { return NO; }
@end

static CardPanel *g_card;
/// Its top left where it was last put by hand, while the app runs.
static NSPoint g_put;
static bool g_is_put;
static void fitted(CardPanel *p, NSRect r);

// A picture's file cut square and small, its corners round: made once.
static NSImage *small_square(NSString *path, double side) {
    static NSMutableDictionary<NSString *, NSImage *> *made;
    if (!made) made = [NSMutableDictionary dictionary];
    if (!path.length) return nil;
    NSString *key = [NSString stringWithFormat:@"%@ %.1f", path, side];
    if (made[key]) return made[key];
    CGImageSourceRef from = CGImageSourceCreateWithURL((__bridge CFURLRef)[NSURL fileURLWithPath:path], NULL);
    if (!from) return nil;
    NSDictionary *how = @{ (id)kCGImageSourceCreateThumbnailFromImageAlways: @YES, (id)kCGImageSourceCreateThumbnailWithTransform: @YES, (id)kCGImageSourceThumbnailMaxPixelSize: @256 };
    CGImageRef whole = CGImageSourceCreateThumbnailAtIndex(from, 0, (__bridge CFDictionaryRef)how);
    CFRelease(from);
    if (!whole) return nil;
    double w = CGImageGetWidth(whole), h = CGImageGetHeight(whole), s = MIN(w, h);
    CGImageRef cut = CGImageCreateWithImageInRect(whole, CGRectMake((w - s) / 2, (h - s) / 2, s, s));
    CGImageRelease(whole);
    if (!cut) return nil;
    id kept = CFBridgingRelease(cut);
    NSImage *i = [NSImage imageWithSize:NSMakeSize(side, side) flipped:NO drawingHandler:^BOOL(NSRect r) {
        [[NSBezierPath bezierPathWithRoundedRect:r xRadius:3 yRadius:3] addClip];
        CGContextSetInterpolationQuality(NSGraphicsContext.currentContext.CGContext, kCGInterpolationHigh);
        CGContextDrawImage(NSGraphicsContext.currentContext.CGContext, r, (__bridge CGImageRef)kept);
        return YES;
    }];
    if (made.count > 64) [made removeAllObjects];
    return made[key] = i;
}

@implementation Card
- (BOOL)isFlipped { return YES; }
- (BOOL)acceptsFirstMouse:(NSEvent *)e { (void)e; return YES; }

- (NSColor *)ink:(NSString *)name alpha:(double)a {
    NSArray *c = self.d[@"colours"][name];
    if (c.count < 3) return [NSColor colorWithWhite:0.5 alpha:a];
    return [NSColor colorWithSRGBRed:[c[0] doubleValue] / 255 green:[c[1] doubleValue] / 255 blue:[c[2] doubleValue] / 255 alpha:a];
}
- (double)size { return [self.d[@"size"] doubleValue] ?: 12; }
- (double)line { return ceil(self.size * 1.25); }
- (NSFont *)font:(NSFontWeight)w { return [NSFont systemFontOfSize:self.size weight:w]; }

- (NSDictionary *)words:(NSFontWeight)w ink:(NSColor *)c cut:(bool)cut {
    NSMutableParagraphStyle *p = [NSMutableParagraphStyle new];
    p.lineBreakMode = cut ? NSLineBreakByTruncatingTail : NSLineBreakByWordWrapping;
    p.minimumLineHeight = p.maximumLineHeight = self.line;
    return @{ NSFontAttributeName: [self font:w], NSForegroundColorAttributeName: c, NSParagraphStyleAttributeName: p };
}

// What's heard, each [Image 1] in it a small square of that picture.
- (NSAttributedString *)said:(NSColor *)ink {
    NSString *all = self.d[@"caption"] ?: @"";
    NSMutableAttributedString *out = [[NSMutableAttributedString alloc] initWithString:all attributes:[self words:NSFontWeightRegular ink:ink cut:false]];
    NSArray *of = self.d[@"images"];
    if (![of isKindOfClass:NSArray.class] || !of.count) return out;
    static NSRegularExpression *names;
    if (!names) names = [NSRegularExpression regularExpressionWithPattern:@"\\[Image (\\d{1,3})\\]" options:0 error:nil];
    for (NSTextCheckingResult *m in [names matchesInString:all options:0 range:NSMakeRange(0, all.length)].reverseObjectEnumerator) {
        NSInteger n = [all substringWithRange:[m rangeAtIndex:1]].integerValue;
        NSImage *i = n > 0 && n <= (NSInteger)of.count ? small_square((NSString *)of[n - 1], self.line) : nil;
        if (!i) continue;
        NSTextAttachment *a = [NSTextAttachment new];
        a.image = i;
        a.bounds = NSMakeRect(0, round([self font:NSFontWeightRegular].descender), self.line - 1, self.line - 1);
        NSMutableAttributedString *one = [[NSAttributedString attributedStringWithAttachment:a] mutableCopy];
        [one addAttributes:[self words:NSFontWeightRegular ink:ink cut:false] range:NSMakeRange(0, one.length)];
        [out replaceCharactersInRange:m.range withAttributedString:one];
    }
    return out;
}

// ---- where things are

- (double)captionHeight {
    if (![self.d[@"caption"] length]) return 0;
    return ceil([[self said:NSColor.blackColor] boundingRectWithSize:NSMakeSize(WIDE - PAD * 2, 100000) options:NSStringDrawingUsesLineFragmentOrigin context:nil].size.height);
}
- (double)tall {
    double said = MIN(self.captionHeight, self.line * 2);
    return PAD * 2 + MAX(FACE, self.line + 4 + BUTTON) + (said > 0 ? 7 + said : 0);
}
// (what stops it at the left, what adds to it or sends it at the right)
- (NSArray<NSDictionary *> *)buttons {
    double x = PAD + FACE + 10, y = PAD + self.line + 4;
    bool status = [self.d[@"status"] length] > 0;
    NSMutableArray *out = [NSMutableArray array];
    if (!status) { [out addObject:@{ @"do": @"pause", @"x": @(x), @"y": @(y), @"tip": [self.d[@"paused"] boolValue] ? @"Resume transcription" : @"Pause transcription" }]; x += BUTTON + 6; }
    [out addObject:@{ @"do": @"end", @"x": @(x), @"y": @(y), @"tip": status ? @"Dismiss" : @"Cancel transcription" }];
    if (!status && [self.d[@"shot"] boolValue]) [out addObject:@{ @"do": @"shot", @"x": @(WIDE - PAD - BUTTON - ([self.d[@"send"] boolValue] ? BUTTON + 6 : 0)), @"y": @(y), @"tip": filming() ? @"Stop recording" : @"Add a screenshot" }];
    if (!status && [self.d[@"send"] boolValue]) [out addObject:@{ @"do": @"send", @"x": @(WIDE - PAD - BUTTON), @"y": @(y), @"tip": @"Send" }];
    return out;
}
static NSRect box_of(NSDictionary *b) { return NSMakeRect([b[@"x"] doubleValue], [b[@"y"] doubleValue], BUTTON, BUTTON); }
// (it grows to the left: its right edge stays under the pointer)
- (NSRect)grownBox {
    NSRect r = NSZeroRect;
    for (NSDictionary *b in self.buttons) if ([b[@"do"] isEqual:@"shot"]) r = box_of(b);
    r.origin.x -= GROWN * self.grown;
    r.size.width += GROWN * self.grown;
    return r;
}
- (void)holds {
    [self.grows invalidate];
    self.grown = 0;
    if (filming() || marking() || ![self.held isEqual:@"shot"]) return;
    NSTimeInterval from = NSProcessInfo.processInfo.systemUptime;
    __weak Card *me = self;
    self.grows = [NSTimer timerWithTimeInterval:1 / 60.0 repeats:YES block:^(NSTimer *t) {
        double in = (NSProcessInfo.processInfo.systemUptime - from - HOLD) / GROWS;
        if (!me || in >= 1) [t invalidate];
        if (in <= 0) return;
        in = MIN(in, 1);
        me.grown = in * in * (3 - 2 * in);
        me.needsDisplay = YES;
    }];
    [NSRunLoop.mainRunLoop addTimer:self.grows forMode:NSRunLoopCommonModes];
}
- (void)shrinks { [self.grows invalidate]; self.grows = nil; self.grown = 0; self.needsDisplay = YES; }

- (NSString *)at:(NSPoint)p {
    if (self.grown > 0 && NSPointInRect(p, self.grownBox)) return @"shot";
    for (NSDictionary *b in self.buttons) if (NSPointInRect(p, box_of(b))) return b[@"do"];
    return NSPointInRect(p, NSMakeRect(PAD, PAD, FACE, FACE)) ? @"face" : @"";
}

// ---- drawn

- (void)glyph:(NSString *)g in:(NSRect)r ink:(NSColor *)c size:(double)size {
    static CTFontDescriptorRef icons;
    if (!icons) icons = (CTFontDescriptorRef)CFBridgingRetain([CFBridgingRelease(CTFontManagerCreateFontDescriptorsFromURL((__bridge CFURLRef)[NSURL fileURLWithPath:came_with(@"icons.ttf")])) firstObject]);
    NSFont *f = icons ? CFBridgingRelease(CTFontCreateWithFontDescriptor(icons, size, NULL)) : nil;
    if (!f || !g.length) return;
    NSAttributedString *s = [[NSAttributedString alloc] initWithString:g attributes:@{ NSFontAttributeName: f, NSForegroundColorAttributeName: c }];
    NSSize z = s.size;
    [s drawAtPoint:NSMakePoint(NSMidX(r) - z.width / 2, NSMidY(r) - z.height / 2)];
}

- (void)drawRect:(NSRect)dirty {
    (void)dirty;
    NSDictionary *d = self.d;
    double radius = [d[@"radius"] doubleValue];
    NSBezierPath *card = [NSBezierPath bezierPathWithRoundedRect:NSInsetRect(self.bounds, 0.5, 0.5) xRadius:radius yRadius:radius];
    [[self ink:@"ground" alpha:1] setFill];
    [card fill];
    [[self ink:@"rule" alpha:1] setStroke];
    [card stroke];

    NSRect round = NSMakeRect(PAD, PAD, FACE, FACE);
    NSBezierPath *circle = [NSBezierPath bezierPathWithOvalInRect:round];
    if (self.face) [self.face drawInRect:round fromRect:NSZeroRect operation:NSCompositingOperationSourceOver fraction:1 respectFlipped:YES hints:nil];
    else {
        [[[NSGradient alloc] initWithStartingColor:[self ink:@"top" alpha:1] endingColor:[self ink:@"bottom" alpha:1]] drawInBezierPath:circle angle:90];
        NSAttributedString *who = [[NSAttributedString alloc] initWithString:d[@"initials"] ?: @"" attributes:@{ NSFontAttributeName: [NSFont systemFontOfSize:FACE * 0.42 weight:NSFontWeightBold], NSForegroundColorAttributeName: [self ink:@"letters" alpha:1] }];
        [who drawAtPoint:NSMakePoint(NSMidX(round) - who.size.width / 2, NSMidY(round) - who.size.height / 2)];
    }

    NSColor *ink = [self ink:@"ink" alpha:1], *accent = [self ink:@"accent" alpha:1], *red = [self ink:@"red" alpha:1];
    double x = PAD + FACE + 10, wide = WIDE - PAD - x;
    [d[@"name"] ?: @"" drawInRect:NSMakeRect(x, PAD, wide, self.line) withAttributes:[self words:NSFontWeightSemibold ink:ink cut:true]];
    for (NSDictionary *b in self.buttons) {
        NSString *what = b[@"do"];
        NSRect r = box_of(b);
        bool lit = [self.over isEqual:what];
        [([what isEqual:@"send"] ? [self ink:@"accent_ground" alpha:lit ? 0.85 : 1] : [([what isEqual:@"end"] ? red : accent) colorWithAlphaComponent:lit ? 0.2 : 0.1]) setFill];
        [[NSBezierPath bezierPathWithRoundedRect:r xRadius:7 yRadius:7] fill];
        if ([what isEqual:@"end"]) [self glyph:d[@"close"] in:r ink:red size:16];
        else if ([what isEqual:@"send"]) [self glyph:d[@"return"] in:r ink:[self ink:@"accent_ink" alpha:1] size:16];
        else if ([what isEqual:@"shot"] && filming()) {
            [red setFill];
            [[NSBezierPath bezierPathWithRoundedRect:NSInsetRect(r, 8.5, 8.5) xRadius:2 yRadius:2] fill];
        }
        else if ([what isEqual:@"shot"]) {
            // (four corners, as full screen has)
            NSBezierPath *p = [NSBezierPath bezierPath];
            for (int i = 0; i < 4; i++) {
                double sx = i % 2 ? 1 : -1, sy = i / 2 ? 1 : -1, cx = NSMidX(r) + sx * 6, cy = NSMidY(r) + sy * 6;
                [p moveToPoint:NSMakePoint(cx - sx * 4, cy)];
                [p lineToPoint:NSMakePoint(cx, cy)];
                [p lineToPoint:NSMakePoint(cx, cy - sy * 4)];
            }
            p.lineWidth = 2;
            p.lineJoinStyle = NSLineJoinStyleRound;
            p.lineCapStyle = NSLineCapStyleRound;
            [accent setStroke];
            [p stroke];
        }
        else if ([d[@"paused"] boolValue]) [self glyph:d[@"play"] in:r ink:accent size:16];
        else {
            [accent setFill];
            for (int i = 0; i < 2; i++) [[NSBezierPath bezierPathWithRoundedRect:NSMakeRect(NSMidX(r) - 5 + i * 7, NSMidY(r) - 6.5, 3, 13) xRadius:1 yRadius:1] fill];
        }
    }
    if (self.grown > 0) {
        NSRect r = self.grownBox;
        NSBezierPath *p = [NSBezierPath bezierPathWithRoundedRect:r xRadius:7 yRadius:7];
        [[self ink:@"ground" alpha:1] setFill];
        [p fill];
        [[accent colorWithAlphaComponent:0.2] setFill];
        [p fill];
        [NSGraphicsContext saveGraphicsState];
        [p addClip];
        NSAttributedString *record = [[NSAttributedString alloc] initWithString:@"Record" attributes:[self words:NSFontWeightRegular ink:accent cut:false]];
        double all = 10 + 6 + record.size.width, at = NSMidX(r) - all / 2;
        if (self.grown <= 0.3) at = NSMidX(r) - 5;
        [red setFill];
        [[NSBezierPath bezierPathWithOvalInRect:NSMakeRect(at, NSMidY(r) - 5, 10, 10)] fill];
        if (self.grown > 0.3) [record drawAtPoint:NSMakePoint(at + 16, NSMidY(r) - record.size.height / 2)];
        [NSGraphicsContext restoreGraphicsState];
    }
    if ([d[@"status"] length]) {
        NSDictionary *how = [self words:NSFontWeightRegular ink:ink cut:false];
        double room = wide - BUTTON - 6, h = MIN(ceil([d[@"status"] boundingRectWithSize:NSMakeSize(room, 1000) options:NSStringDrawingUsesLineFragmentOrigin attributes:how].size.height), self.line * 2);
        [d[@"status"] drawInRect:NSMakeRect(x + BUTTON + 6, PAD + self.line + 4 + (BUTTON - h) / 2, room, h) withAttributes:how];
    }

    double all = self.captionHeight, most = MIN(all, self.line * 2);
    if (most > 0) {
        // (the last of it: what was said first goes out over the top)
        NSRect r = NSMakeRect(PAD, self.bounds.size.height - PAD - most, WIDE - PAD * 2, most);
        [NSGraphicsContext saveGraphicsState];
        NSRectClip(r);
        [[self said:ink] drawWithRect:NSMakeRect(PAD, NSMaxY(r) - all, WIDE - PAD * 2, all) options:NSStringDrawingUsesLineFragmentOrigin context:nil];
        [NSGraphicsContext restoreGraphicsState];
    }
}

// ---- pressed

- (void)updateTrackingAreas {
    for (NSTrackingArea *a in self.trackingAreas) [self removeTrackingArea:a];
    [self addTrackingArea:[[NSTrackingArea alloc] initWithRect:NSZeroRect options:NSTrackingMouseMoved | NSTrackingMouseEnteredAndExited | NSTrackingActiveAlways | NSTrackingInVisibleRect owner:self userInfo:nil]];
    [super updateTrackingAreas];
}
- (void)mouseMoved:(NSEvent *)e {
    NSString *now = [self at:[self convertPoint:e.locationInWindow fromView:nil]];
    if ([now isEqual:self.over]) return;
    self.over = now;
    self.toolTip = nil;
    for (NSDictionary *b in self.buttons) if ([b[@"do"] isEqual:now]) self.toolTip = b[@"tip"];
    self.needsDisplay = YES;
}
- (void)mouseExited:(NSEvent *)e { (void)e; self.over = @""; self.needsDisplay = YES; }
// (where the pointer is on the screen as it happened: a window that moves has its own places move with it)
static NSPoint on_screen(NSEvent *e) { return e.CGEvent ? NSPointFromCGPoint(CGEventGetUnflippedLocation(e.CGEvent)) : NSEvent.mouseLocation; }
- (void)mouseDown:(NSEvent *)e {
    self.held = e.clickCount > 1 ? nil : [self at:[self convertPoint:e.locationInWindow fromView:nil]];
    self.from = on_screen(e);
    self.was = NSMakePoint(NSMinX(self.window.frame), NSMaxY(self.window.frame));
    self.moves = false;
    [self holds];
}
// It's taken hold of anywhere, and moved by us: the system's own drag loses the place each time the words change its height.
- (void)mouseDragged:(NSEvent *)e {
    NSPoint p = on_screen(e);
    double dx = p.x - self.from.x, dy = p.y - self.from.y;
    // (a hand that slips a little on a button still presses it: the card's only taken hold of by it once the pointer's off it)
    if (!self.moves && self.held.length && ![self.held isEqual:@"face"] && [[self at:[self convertPoint:e.locationInWindow fromView:nil]] isEqual:self.held]) return;
    if (!self.moves && hypot(dx, dy) < 4) return;
    self.moves = true;
    [self shrinks];
    [self.window setFrameTopLeftPoint:NSMakePoint(self.was.x + dx, self.was.y + dy)];
}
- (void)mouseUp:(NSEvent *)e {
    NSString *on = self.held, *now = [self at:[self convertPoint:e.locationInWindow fromView:nil]];
    bool record = self.grown > 0;
    self.held = nil;
    [self shrinks];
    if (self.moves) {
        self.moves = false;
        fitted((CardPanel *)self.window, self.window.frame);
        g_put = NSMakePoint(NSMinX(self.window.frame), NSMaxY(self.window.frame));
        g_is_put = true;
        return;
    }
    if (!on || ![now isEqual:on]) return;
    if (record) on = @"record";
    // (anywhere but on a button is on whose it is: Baude comes forward there)
    bool button = on.length && ![on isEqual:@"face"];
    // (over a screenshot that's being marked: sent, it goes as it is; cancelled, it's left; and Baude would come forward under it)
    if (marking()) {
        if (!button) return;
        if ([on isEqual:@"send"] || [on isEqual:@"end"]) mark_end([on isEqual:@"send"]);
    }
    if (!button) [NSApp activateIgnoringOtherApps:YES];
    tell(0, @"speech", @{ @"what": @"card", @"press": button ? on : @"open" });
}

// ---- for a screen reader

- (BOOL)isAccessibilityElement { return NO; }
- (NSArray *)accessibilityChildren {
    NSMutableArray *out = [NSMutableArray array];
    for (NSDictionary *b in self.buttons) {
        NSAccessibilityElement *x = [NSAccessibilityElement accessibilityElementWithRole:NSAccessibilityButtonRole frame:NSZeroRect label:b[@"tip"] parent:self];
        NSRect r = box_of(b);
        r.origin.y = self.bounds.size.height - NSMaxY(r);
        x.accessibilityFrameInParentSpace = r;
        [out addObject:x];
    }
    return out;
}
@end

static void fitted(CardPanel *p, NSRect r) {
    NSScreen *on = p.screen ?: NSScreen.mainScreen;
    double most = 0;
    for (NSScreen *x in NSScreen.screens) {
        NSRect both = NSIntersectionRect(x.frame, r);
        if (both.size.width * both.size.height > most) { most = both.size.width * both.size.height; on = x; }
    }
    NSRect room = on.visibleFrame;
    r.origin.x = MAX(NSMinX(room), MIN(r.origin.x, NSMaxX(room) - r.size.width));
    r.origin.y = MAX(NSMinY(room), MIN(r.origin.y, NSMaxY(room) - r.size.height));
    [p setFrame:r display:YES];
}

// (over a screenshot that's being marked too: the words are still coming in)
void card_level(void) {
    g_card.level = marking() || filming() ? NSPopUpMenuWindowLevel + 1 : NSFloatingWindowLevel;
    // (its button says what it does now)
    g_card.contentView.needsDisplay = YES;
}

static void show(NSDictionary *d) {
    if (![d[@"on"] boolValue]) { [g_card orderOut:nil]; g_card = nil; return; }
    bool made = !g_card;
    if (made) {
        g_card = [[CardPanel alloc] initWithContentRect:NSMakeRect(0, 0, WIDE, 69) styleMask:NSWindowStyleMaskBorderless | NSWindowStyleMaskNonactivatingPanel backing:NSBackingStoreBuffered defer:NO];
        g_card.releasedWhenClosed = NO;
        g_card.opaque = NO;
        g_card.backgroundColor = NSColor.clearColor;
        g_card.hasShadow = YES;
        // (over every app, on every desktop, and there when Baude's hidden)
        card_level();
        g_card.hidesOnDeactivate = NO;
        g_card.canHide = NO;
        g_card.collectionBehavior = NSWindowCollectionBehaviorCanJoinAllSpaces | NSWindowCollectionBehaviorFullScreenAuxiliary | NSWindowCollectionBehaviorIgnoresCycle;
        g_card.contentView = [[Card alloc] initWithFrame:NSMakeRect(0, 0, WIDE, 69)];
    }
    Card *c = (Card *)g_card.contentView;
    if (![c.d[@"picture"] isEqual:d[@"picture"]] || made) {
        NSData *any = [d[@"picture"] length] ? [[NSData alloc] initWithBase64EncodedString:d[@"picture"] options:0] : nil;
        NSData *png = any ? picture_round(any) : nil;
        c.face = png ? [[NSImage alloc] initWithData:png] : nil;
    }
    c.d = d;
    NSRect r = g_card.frame;
    double h = c.tall, top = NSMaxY(r);
    r.size = NSMakeSize(WIDE, h);
    r.origin.y = top - h;
    if (made) {
        NSRect w = window_of(app_front()).frame;
        r.origin = g_is_put ? NSMakePoint(g_put.x, g_put.y - h) : NSMakePoint(NSMaxX(w) - WIDE - 28, NSMaxY(w) - 80 - h);
    }
    // (one that's being moved is put back on the screen once it's let go of)
    if (c.moves) { if (!NSEqualRects(r, g_card.frame)) [g_card setFrame:r display:YES]; }
    else if (made || !NSEqualRects(r, g_card.frame)) fitted(g_card, r);
    c.needsDisplay = YES;
    [g_card invalidateShadow];
    if (made) [g_card orderFrontRegardless];
}

uint32_t card_screen(void) { return [(g_card.screen ?: NSScreen.mainScreen).deviceDescription[@"NSScreenNumber"] unsignedIntValue]; }

void card(NSDictionary *d) {
    note([NSString stringWithFormat:@"! card %@", [d[@"on"] boolValue] ? [NSString stringWithFormat:@"%@ | %@ | %@%@%@", d[@"name"], [d[@"status"] length] ? d[@"status"] : d[@"caption"], [d[@"paused"] boolValue] ? @"paused " : @"", [d[@"send"] boolValue] ? [d[@"shot"] boolValue] ? @"shot send" : @"send" : [d[@"shot"] boolValue] ? @"shot" : @"", [d[@"picture"] length] ? @" picture" : @""] : @"off"]);
    // (a test's is only written down: nothing of ours is ever seen over the person's own apps)
    if (g_headless || g_quiet) return;
    on_main(^{ show(d); });
}
