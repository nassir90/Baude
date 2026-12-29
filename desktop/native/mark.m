// A picture of a screen, laid over that screen: a part of it is chosen, and drawn on, before it's given. The app in front stays in front.
#import "native.h"

typedef NS_ENUM(int, Tool) { CROP, PEN, ARROW, BOX };
#define GRIP 9.0
#define LEAST 12.0

@interface Stroke : NSObject
@property Tool tool;
@property(strong) NSMutableArray<NSValue *> *at;
@end
@implementation Stroke
- (void)draw {
    NSPoint a = self.at.firstObject.pointValue, b = self.at.lastObject.pointValue;
    NSBezierPath *p = [NSBezierPath bezierPath];
    p.lineWidth = 4;
    p.lineCapStyle = NSLineCapStyleRound;
    p.lineJoinStyle = NSLineJoinStyleRound;
    if (self.tool == BOX) [p appendBezierPathWithRoundedRect:NSMakeRect(MIN(a.x, b.x), MIN(a.y, b.y), fabs(a.x - b.x), fabs(a.y - b.y)) xRadius:3 yRadius:3];
    else {
        [p moveToPoint:a];
        if (self.tool == PEN) for (NSValue *v in self.at) [p lineToPoint:v.pointValue];
        else {
            [p lineToPoint:b];
            double way = atan2(b.y - a.y, b.x - a.x), head = MIN(18, hypot(b.x - a.x, b.y - a.y) * 0.6);
            for (int i = -1; i < 2; i += 2) { [p moveToPoint:b]; [p lineToPoint:NSMakePoint(b.x - head * cos(way + i * 0.5), b.y - head * sin(way + i * 0.5))]; }
        }
    }
    [[NSColor colorWithSRGBRed:1 green:0.23 blue:0.19 alpha:1] setStroke];
    [p stroke];
}
@end

@interface MarkPanel : NSPanel
@end
@implementation MarkPanel
- (BOOL)canBecomeKeyWindow { return YES; }
- (BOOL)canBecomeMainWindow { return NO; }
@end

@interface Marking : NSView
@property Tool tool;
@property NSRect part;                                  // (none yet: empty, and all of it goes)
@property(strong) NSMutableArray<Stroke *> *strokes;
@property(strong) Stroke *now;
@property NSPoint from;
@property NSRect was;
@property int pulls;                                    // (which edges a drag has hold of: 1 left, 2 right, 4 top, 8 bottom; 16 all of it; 0 a new one)
@property bool dragged;
@property(strong) NSArray<NSButton *> *tools;
@property(strong) NSButton *whole;
@property(strong) NSView *bar;
@property(copy) void (^done)(bool give);
@end

@implementation Marking
- (BOOL)isFlipped { return YES; }
- (BOOL)acceptsFirstResponder { return YES; }
- (BOOL)acceptsFirstMouse:(NSEvent *)e { (void)e; return YES; }
- (void)resetCursorRects { [self addCursorRect:self.bounds cursor:NSCursor.crosshairCursor]; }

- (void)drawRect:(NSRect)dirty {
    (void)dirty;
    for (Stroke *s in self.strokes) [s draw];
    [self.now draw];
    bool chosen = !NSIsEmptyRect(self.part);
    NSBezierPath *dim = [NSBezierPath bezierPathWithRect:self.bounds];
    if (chosen) { [dim appendBezierPathWithRect:self.part]; dim.windingRule = NSWindingRuleEvenOdd; }
    [[NSColor colorWithWhite:0 alpha:chosen ? 0.5 : 0.12] setFill];
    [dim fill];
    NSRect edge = chosen ? self.part : NSInsetRect(self.bounds, 1, 1);
    [NSColor.whiteColor set];
    NSFrameRectWithWidth(edge, chosen ? 1.5 : 2);
    if (chosen && self.tool == CROP) for (int i = 0; i < 9; i++) {
        if (i == 4) continue;
        [[NSBezierPath bezierPathWithOvalInRect:NSMakeRect(NSMinX(edge) + (i % 3) * NSWidth(edge) / 2 - 4, NSMinY(edge) + (i / 3) * NSHeight(edge) / 2 - 4, 8, 8)] fill];
    }
}

- (int)holds:(NSPoint)p {
    NSRect r = self.part;
    if (NSIsEmptyRect(r) || !NSPointInRect(p, NSInsetRect(r, -GRIP, -GRIP))) return 0;
    int on = (fabs(p.x - NSMinX(r)) < GRIP ? 1 : fabs(p.x - NSMaxX(r)) < GRIP ? 2 : 0) | (fabs(p.y - NSMinY(r)) < GRIP ? 4 : fabs(p.y - NSMaxY(r)) < GRIP ? 8 : 0);
    return on ?: 16;
}
- (NSPoint)inside:(NSEvent *)e {
    NSPoint p = [self convertPoint:e.locationInWindow fromView:nil];
    return NSMakePoint(MAX(0, MIN(p.x, NSWidth(self.bounds))), MAX(0, MIN(p.y, NSHeight(self.bounds))));
}
- (void)mouseDown:(NSEvent *)e {
    self.dragged = false;
    NSPoint p = self.from = [self inside:e];
    if (self.tool != CROP) {
        self.now = [Stroke new];
        self.now.tool = self.tool;
        self.now.at = [NSMutableArray arrayWithObject:[NSValue valueWithPoint:p]];
        return;
    }
    self.was = self.part;
    self.pulls = [self holds:p];
}
- (void)mouseDragged:(NSEvent *)e {
    self.dragged = true;
    NSPoint p = [self inside:e];
    if (self.now) {
        if (self.now.tool != PEN && self.now.at.count > 1) [self.now.at removeLastObject];
        [self.now.at addObject:[NSValue valueWithPoint:p]];
    } else if (self.pulls == 16) {
        self.part = NSOffsetRect(self.was, MAX(-NSMinX(self.was), MIN(p.x - self.from.x, NSWidth(self.bounds) - NSMaxX(self.was))), MAX(-NSMinY(self.was), MIN(p.y - self.from.y, NSHeight(self.bounds) - NSMaxY(self.was))));
    } else {
        double l = self.pulls ? NSMinX(self.was) : self.from.x, r = self.pulls ? NSMaxX(self.was) : p.x, t = self.pulls ? NSMinY(self.was) : self.from.y, b = self.pulls ? NSMaxY(self.was) : p.y;
        if (self.pulls & 1) l = p.x;
        if (self.pulls & 2) r = p.x;
        if (self.pulls & 4) t = p.y;
        if (self.pulls & 8) b = p.y;
        self.part = NSMakeRect(MIN(l, r), MIN(t, b), fabs(r - l), fabs(b - t));
    }
    self.needsDisplay = YES;
}
- (void)mouseUp:(NSEvent *)e {
    (void)e;
    if (self.now) { if (self.now.at.count > 1) [self.strokes addObject:self.now]; self.now = nil; }
    // (a click beside it, not a choice: all of it again)
    else if ((!self.pulls && !self.dragged) || NSWidth(self.part) < LEAST || NSHeight(self.part) < LEAST) self.part = NSZeroRect;
    [self chosen];
}

// All of the screen is a press away once a part is chosen.
- (void)chosen { self.whole.enabled = !NSIsEmptyRect(self.part); self.needsDisplay = YES; }
- (void)all { self.part = NSZeroRect; [self chosen]; }
- (void)undo { if (self.strokes.count) [self.strokes removeLastObject]; else self.part = NSZeroRect; [self chosen]; }
- (void)takes:(Tool)t {
    self.tool = t;
    for (NSButton *b in self.tools) { b.layer.backgroundColor = b.tag == (int)t ? [NSColor colorWithWhite:1 alpha:0.22].CGColor : nil; b.accessibilityValue = @(b.tag == (int)t); }
    self.needsDisplay = YES;
}
- (void)pressed:(NSButton *)b {
    if (b.tag <= BOX) [self takes:(Tool)b.tag];
    else if (b.tag == 10) [self undo];
    else if (b.tag == 13) [self all];
    else self.done(b.tag == 12);
    [self.window makeFirstResponder:self];
}
- (void)keyDown:(NSEvent *)e {
    NSString *k = e.charactersIgnoringModifiers.lowercaseString;
    if (e.keyCode == 53) return self.done(false);
    if (e.keyCode == 36 || e.keyCode == 76) return self.done(true);
    if (e.modifierFlags & NSEventModifierFlagCommand) return;
    if ([k isEqual:@"f"]) return [self all];
    NSUInteger n = [@"cpab" rangeOfString:k].location;
    if (k.length == 1 && n != NSNotFound) [self takes:(Tool)n];
}
- (BOOL)performKeyEquivalent:(NSEvent *)e {
    if ((e.modifierFlags & NSEventModifierFlagCommand) && [e.charactersIgnoringModifiers.lowercaseString isEqual:@"z"]) { [self undo]; return YES; }
    return [super performKeyEquivalent:e];
}

- (NSButton *)button:(NSString *)sign tip:(NSString *)tip tag:(int)tag {
    NSImage *i = [[NSImage imageWithSystemSymbolName:sign accessibilityDescription:tip] imageWithSymbolConfiguration:[NSImageSymbolConfiguration configurationWithPointSize:16 weight:NSFontWeightMedium]];
    NSButton *b = [NSButton buttonWithImage:i ?: [NSImage new] target:self action:@selector(pressed:)];
    b.bordered = NO;
    b.toolTip = b.accessibilityLabel = tip;
    b.tag = tag;
    b.contentTintColor = NSColor.whiteColor;
    b.wantsLayer = YES;
    b.layer.cornerRadius = 7;
    b.refusesFirstResponder = YES;
    return b;
}
// The tools, over the foot of the screen.
- (void)tooled {
    NSArray *all = @[
        [self button:@"crop" tip:@"Select an area (C)" tag:CROP], [self button:@"arrow.up.left.and.arrow.down.right" tip:@"Full Screen (F)" tag:13], [self button:@"pencil" tip:@"Draw (P)" tag:PEN], [self button:@"arrow.up.right" tip:@"Arrow (A)" tag:ARROW], [self button:@"rectangle" tip:@"Box (B)" tag:BOX],
        [self button:@"arrow.uturn.backward" tip:@"Undo (⌘Z)" tag:10], [self button:@"xmark" tip:@"Cancel (Esc)" tag:11], [self button:@"checkmark" tip:@"Add (Enter)" tag:12]
    ];
    self.tools = [all subarrayWithRange:NSMakeRange(0, 5)];
    self.whole = all[1];
    double x = 8;
    NSView *bar = [NSView new];
    for (NSButton *b in all) {
        if (b.tag == 10 || b.tag == 11) x += 12;
        b.frame = NSMakeRect(x, 8, 36, 32);
        x += 40;
        [bar addSubview:b];
    }
    ((NSButton *)all.lastObject).layer.backgroundColor = NSColor.controlAccentColor.CGColor;
    x += 4;
    bar.wantsLayer = YES;
    bar.layer.backgroundColor = [NSColor colorWithWhite:0.13 alpha:0.96].CGColor;
    bar.layer.cornerRadius = 12;
    bar.layer.borderWidth = 1;
    bar.layer.borderColor = [NSColor colorWithWhite:1 alpha:0.15].CGColor;
    bar.frame = NSMakeRect(round((NSWidth(self.bounds) - x) / 2), NSHeight(self.bounds) - 48 - 100, x, 48);
    [self addSubview:self.bar = bar];
    [self takes:CROP];
    [self chosen];
}

// What's chosen of `i`, with what's drawn on it, at the picture's own size.
- (CGImageRef)made:(CGImageRef)i CF_RETURNS_RETAINED {
    double by = CGImageGetWidth(i) / NSWidth(self.bounds);
    NSRect r = NSIsEmptyRect(self.part) ? self.bounds : self.part;
    CGRect cut = CGRectIntersection(CGRectIntegral(CGRectMake(NSMinX(r) * by, NSMinY(r) * by, NSWidth(r) * by, NSHeight(r) * by)), CGRectMake(0, 0, CGImageGetWidth(i), CGImageGetHeight(i)));
    CGImageRef some = CGImageCreateWithImageInRect(i, cut);
    if (!some) return NULL;
    CGColorSpaceRef rgb = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
    CGContextRef c = CGBitmapContextCreate(NULL, (size_t)cut.size.width, (size_t)cut.size.height, 8, 0, rgb, (CGBitmapInfo)kCGImageAlphaNoneSkipLast);
    CGColorSpaceRelease(rgb);
    if (!c) { CGImageRelease(some); return NULL; }
    CGContextDrawImage(c, CGRectMake(0, 0, cut.size.width, cut.size.height), some);
    CGImageRelease(some);
    CGContextTranslateCTM(c, 0, cut.size.height);
    CGContextScaleCTM(c, by, -by);
    CGContextTranslateCTM(c, -cut.origin.x / by, -cut.origin.y / by);
    [NSGraphicsContext saveGraphicsState];
    NSGraphicsContext.currentContext = [NSGraphicsContext graphicsContextWithCGContext:c flipped:YES];
    for (Stroke *s in self.strokes) [s draw];
    [NSGraphicsContext restoreGraphicsState];
    CGImageRef out = CGBitmapContextCreateImage(c);
    CGContextRelease(c);
    return out;
}
@end

static MarkPanel *g_marks;

bool marking(void) { return g_marks != nil; }
// Ended from the voice card: given as it is, or left.
void mark_end(bool give) { if (g_marks) ((Marking *)g_marks.contentView.subviews.lastObject).done(give); }

// `given` has what's chosen, or NULL when it's left.
void mark_up(CGImageRef picture, NSScreen *on, void (^given)(CGImageRef)) {
    if (g_marks || !on) return given(NULL);
    NSRect room = NSMakeRect(0, 0, on.frame.size.width, on.frame.size.height);
    MarkPanel *p = g_marks = [[MarkPanel alloc] initWithContentRect:on.frame styleMask:NSWindowStyleMaskBorderless | NSWindowStyleMaskNonactivatingPanel backing:NSBackingStoreBuffered defer:NO];
    p.releasedWhenClosed = NO;
    p.hidesOnDeactivate = NO;
    p.canHide = NO;
    p.level = NSPopUpMenuWindowLevel;
    p.collectionBehavior = NSWindowCollectionBehaviorCanJoinAllSpaces | NSWindowCollectionBehaviorFullScreenAuxiliary | NSWindowCollectionBehaviorIgnoresCycle;
    NSView *all = [[NSView alloc] initWithFrame:room], *under = [[NSView alloc] initWithFrame:room];
    under.wantsLayer = YES;
    under.layer.contentsGravity = kCAGravityResize;
    under.layer.contents = (__bridge id)picture;
    Marking *m = [[Marking alloc] initWithFrame:room];
    m.strokes = [NSMutableArray array];
    [m tooled];
    [all addSubview:under];
    [all addSubview:m];
    p.contentView = all;
    CGImageRetain(picture);
    __weak Marking *weak = m;
    m.done = ^(bool give) {
        Marking *x = weak;
        if (!g_marks || !x) return;
        CGImageRef made = give ? [x made:picture] : NULL;
        CGImageRelease(picture);
        MarkPanel *was = g_marks;
        g_marks = nil;
        [was orderOut:nil];
        given(made);
        if (made) CGImageRelease(made);
    };
    [p setFrame:on.frame display:YES];
    [p makeKeyAndOrderFront:nil];
    [p makeFirstResponder:m];
}
