// A picture of a screen, laid over that screen: a part of it is chosen, and drawn on, before it's given. The app in front stays in front.
// Texts written on it are real boxes (typed, pasted and spoken into: the app gives what's heard to `mark_hear`), and go with it as words
// too; letters put on it go A, B, C (or 1, 2, 3), each keeping its name.
#import "native.h"

typedef NS_ENUM(int, Tool) { CROP, PEN, ARROW, BOX, TEXT, LETTER };
#define GRIP 9.0
#define LEAST 12.0
// (a text's box: its room around the words, how wide it begins, and how narrow it goes)
#define PAD_X 8.0
#define PAD_Y 5.0
#define NOTE_WIDE 260.0
#define NOTE_LEAST 60.0
// (a letter's round, and how far from it a text is the letter's)
#define DISC 13.0
#define NEAR 48.0

static NSColor *mark_red(void) { return [NSColor colorWithSRGBRed:1 green:0.23 blue:0.19 alpha:1]; }
static NSFont *note_font(void) { return [NSFont systemFontOfSize:17 weight:NSFontWeightSemibold]; }
static NSDictionary *note_look(void) { return @{ NSFontAttributeName: note_font(), NSForegroundColorAttributeName: mark_red() }; }

// Words laid out at a width as a text's box lays them, the same for what's drawn and what's typed in.
static NSLayoutManager *laid_in(NSTextStorage *s, double inner) {
    NSLayoutManager *m = [NSLayoutManager new];
    NSTextContainer *c = [[NSTextContainer alloc] initWithSize:NSMakeSize(inner, 1e6)];
    c.lineFragmentPadding = 0;
    [m addTextContainer:c];
    [s addLayoutManager:m];
    [m ensureLayoutForTextContainer:c];
    return m;
}
// (the words hold their layout: it only points back at them)
static NSTextStorage *laid(NSString *t, double inner) {
    NSTextStorage *s = [[NSTextStorage alloc] initWithString:t attributes:note_look()];
    laid_in(s, inner);
    return s;
}
static NSLayoutManager *layout(NSTextStorage *s) { return s.layoutManagers.firstObject; }
static double words_high(NSLayoutManager *m) {
    NSTextContainer *c = m.textContainers.firstObject;
    return ceil(MAX([m usedRectForTextContainer:c].size.height, [m defaultLineHeightForFont:note_font()]));
}

@interface Stroke : NSObject <NSCopying>
@property Tool tool;
@property(strong) NSMutableArray<NSValue *> *at;
@property(copy) NSString *text;                         // (a text's words; a letter's name)
@property double wide;                                  // (a text's box: as wide as it may be, or as it was made by its edge)
@property bool sized;
@end
@implementation Stroke
- (id)copyWithZone:(NSZone *)z {
    Stroke *s = [[Stroke allocWithZone:z] init];
    s.tool = self.tool;
    s.at = [self.at mutableCopy];
    s.text = self.text;
    s.wide = self.wide;
    s.sized = self.sized;
    return s;
}
// A text's box: where it is, as wide as it was made and as high as its words.
- (NSRect)box {
    NSPoint a = self.at.firstObject.pointValue;
    if (self.tool == LETTER) return NSMakeRect(a.x - DISC, a.y - DISC, DISC * 2, DISC * 2);
    NSTextStorage *words __attribute__((objc_precise_lifetime)) = laid(self.text ?: @"", self.wide - PAD_X * 2);
    NSLayoutManager *m = layout(words);
    // (till its edge is pulled it's as wide as its words, and as high)
    double w = self.sized ? self.wide : MIN(self.wide, MAX(NOTE_LEAST, ceil([m usedRectForTextContainer:m.textContainers.firstObject].size.width) + PAD_X * 2 + 3));
    return NSMakeRect(a.x, a.y, w, words_high(m) + PAD_Y * 2);
}
- (void)line:(NSPoint)a to:(NSPoint)b {
    NSBezierPath *p = [NSBezierPath bezierPath];
    p.lineWidth = 4;
    p.lineCapStyle = NSLineCapStyleRound;
    p.lineJoinStyle = NSLineJoinStyleRound;
    [p moveToPoint:a];
    [p lineToPoint:b];
    double way = atan2(b.y - a.y, b.x - a.x), head = MIN(18, hypot(b.x - a.x, b.y - a.y) * 0.6);
    for (int i = -1; i < 2; i += 2) { [p moveToPoint:b]; [p lineToPoint:NSMakePoint(b.x - head * cos(way + i * 0.5), b.y - head * sin(way + i * 0.5))]; }
    [mark_red() setStroke];
    [p stroke];
}
// (`words`: a text being typed in draws its own)
- (void)draw:(bool)words {
    NSPoint a = self.at.firstObject.pointValue, b = self.at.lastObject.pointValue;
    if (self.tool == TEXT) {
        // (a whitish veil under red words, edged in red: read on any picture, which shows through)
        NSRect r = [self box];
        NSBezierPath *p = [NSBezierPath bezierPathWithRoundedRect:NSInsetRect(r, 1, 1) xRadius:6 yRadius:6];
        [[NSColor colorWithWhite:1 alpha:0.6] setFill];
        [p fill];
        p.lineWidth = 2;
        [mark_red() setStroke];
        [p stroke];
        if (!words) return;
        NSTextStorage *w __attribute__((objc_precise_lifetime)) = laid(self.text ?: @"", self.wide - PAD_X * 2);
        NSLayoutManager *m = layout(w);
        [m drawGlyphsForGlyphRange:[m glyphRangeForTextContainer:m.textContainers.firstObject] atPoint:NSMakePoint(NSMinX(r) + PAD_X, NSMinY(r) + PAD_Y)];
        return;
    }
    if (self.tool == LETTER) {
        if (self.at.count > 1 && hypot(b.x - a.x, b.y - a.y) > DISC + 6) {
            double way = atan2(b.y - a.y, b.x - a.x);
            [self line:NSMakePoint(a.x + cos(way) * (DISC + 2), a.y + sin(way) * (DISC + 2)) to:b];
        }
        // (as a text is: the veil, a red edge, a red name)
        NSBezierPath *o = [NSBezierPath bezierPathWithOvalInRect:NSInsetRect([self box], 1, 1)];
        [[NSColor colorWithWhite:1 alpha:0.6] setFill];
        [o fill];
        o.lineWidth = 2;
        [mark_red() setStroke];
        [o stroke];
        NSDictionary *look = @{ NSFontAttributeName: [NSFont systemFontOfSize:self.text.length > 1 ? 11 : 15 weight:NSFontWeightBold], NSForegroundColorAttributeName: mark_red() };
        NSSize z = [self.text sizeWithAttributes:look];
        [self.text drawAtPoint:NSMakePoint(a.x - z.width / 2, a.y - z.height / 2) withAttributes:look];
        return;
    }
    if (self.tool == ARROW) return [self line:a to:b];
    NSBezierPath *p = [NSBezierPath bezierPath];
    p.lineWidth = 4;
    p.lineCapStyle = NSLineCapStyleRound;
    p.lineJoinStyle = NSLineJoinStyleRound;
    if (self.tool == BOX) [p appendBezierPathWithRoundedRect:NSMakeRect(MIN(a.x, b.x), MIN(a.y, b.y), fabs(a.x - b.x), fabs(a.y - b.y)) xRadius:3 yRadius:3];
    else {
        [p moveToPoint:a];
        for (NSValue *v in self.at) [p lineToPoint:v.pointValue];
    }
    [mark_red() setStroke];
    [p stroke];
}
- (void)draw { [self draw:true]; }
@end

@interface MarkPanel : NSPanel
@end
@implementation MarkPanel
- (BOOL)canBecomeKeyWindow { return YES; }
- (BOOL)canBecomeMainWindow { return NO; }
@end

@class Marking;
// The box a text's typed in: Esc and ↩ leave it, ⇧↩ breaks the line.
@interface NoteField : NSTextView
@property(weak) Marking *on;
@end

@interface Marking : NSView <NSTextViewDelegate>
@property Tool tool;
@property bool numbers;                                 // (the letters tool puts 1, 2, 3)
@property NSRect part;                                  // (none yet: empty, and all of it goes)
@property(strong) NSMutableArray<Stroke *> *strokes;
@property(strong) NSMutableArray<NSArray<Stroke *> *> *past, *ahead;
@property(strong) Stroke *now;
@property NSPoint from;
@property NSRect was;
@property int pulls;                                    // (which edges a drag has hold of: 1 left, 2 right, 4 top, 8 bottom; 16 all of it; 0 a new one)
@property bool dragged, cropping;
@property(strong) Stroke *held;                         // (a text or letter that's pressed: moved, or a text made wider)
@property bool widening;
@property NSPoint heldAt;
@property double heldWide;
@property(strong) Stroke *chosen;                       // (a letter pressed: Delete takes it away)
@property(strong) Stroke *editing;                      // (the text that has the keys, its words as they were, and the field they're typed in)
@property(copy) NSString *before;
@property NSPoint beforeAt;
@property double beforeWide;
@property(strong) NoteField *field;
@property NSRange heard;                                // (what's being said into it, not yet whole)
@property(strong) NSArray<NSButton *> *tools;
@property(strong) NSButton *whole, *letters;
@property(strong) NSView *bar;
@property(copy) void (^done)(bool give);
@property(copy) void (^keys)(bool on);                  // (a text has the keys, or let them go: what's said goes there, or back)
- (void)leave;
- (void)hear:(NSString *)t said:(bool)said;
@end

@implementation NoteField
- (void)keyDown:(NSEvent *)e {
    if (e.keyCode == 53) return [self.on leave];
    bool shift = e.modifierFlags & NSEventModifierFlagShift;
    if ((e.keyCode == 36 || e.keyCode == 76) && !shift && !self.hasMarkedText) return [self.on leave];
    if ((e.keyCode == 36 || e.keyCode == 76) && shift) return [self insertNewlineIgnoringFieldEditor:nil];
    [super keyDown:e];
}
@end

@implementation Marking
- (BOOL)isFlipped { return YES; }
- (BOOL)acceptsFirstResponder { return YES; }
- (BOOL)acceptsFirstMouse:(NSEvent *)e { (void)e; return YES; }
- (void)resetCursorRects { [self addCursorRect:self.bounds cursor:self.tool == TEXT ? NSCursor.IBeamCursor : NSCursor.crosshairCursor]; }

- (void)drawRect:(NSRect)dirty {
    (void)dirty;
    for (Stroke *s in self.strokes) [s draw:s != self.editing];
    [self.now draw];
    for (Stroke *s in @[ self.editing ?: NSNull.null, self.chosen ?: NSNull.null ]) {
        if (![s isKindOfClass:Stroke.class]) continue;
        // (which is in hand; a text's right edge makes it wider or narrower)
        NSRect r = NSInsetRect([s box], -3, -3);
        NSBezierPath *e = s.tool == LETTER ? [NSBezierPath bezierPathWithOvalInRect:r] : [NSBezierPath bezierPathWithRoundedRect:r xRadius:8 yRadius:8];
        CGFloat dash[] = { 4, 3 };
        [e setLineDash:dash count:2 phase:0];
        e.lineWidth = 1.5;
        [NSColor.whiteColor setStroke];
        [e stroke];
        if (s.tool == TEXT) {
            NSBezierPath *g = [NSBezierPath bezierPathWithOvalInRect:NSMakeRect(NSMaxX([s box]) - 5, NSMidY([s box]) - 5, 10, 10)];
            [NSColor.whiteColor setFill];
            [g fill];
            g.lineWidth = 2;
            [mark_red() setStroke];
            [g stroke];
        }
    }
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

// ---- what's been done, undone and done again

- (void)remember { [self.past addObject:[[NSArray alloc] initWithArray:self.strokes copyItems:YES]]; [self.ahead removeAllObjects]; }
- (void)forget { [self.past removeLastObject]; }
- (void)undo {
    [self leave];
    self.chosen = nil;
    if (self.past.count) {
        [self.ahead addObject:[[NSArray alloc] initWithArray:self.strokes copyItems:YES]];
        self.strokes = [self.past.lastObject mutableCopy];
        [self.past removeLastObject];
    } else self.part = NSZeroRect;
    [self chosenPart];
}
- (void)redo {
    [self leave];
    self.chosen = nil;
    if (!self.ahead.count) return;
    [self.past addObject:[[NSArray alloc] initWithArray:self.strokes copyItems:YES]];
    self.strokes = [self.ahead.lastObject mutableCopy];
    [self.ahead removeLastObject];
    [self chosenPart];
}

// ---- texts and letters

// The text or letter at `p`, the one on top first.
- (Stroke *)markAt:(NSPoint)p {
    for (Stroke *s in self.strokes.reverseObjectEnumerator) {
        if (s.tool == TEXT && NSPointInRect(p, NSInsetRect([s box], -4, -4))) return s;
        if (s.tool == LETTER && hypot(p.x - [s box].origin.x - DISC, p.y - [s box].origin.y - DISC) < DISC + 4) return s;
    }
    return nil;
}
// The first name that isn't taken: one undone or taken away is given again, and none is ever renamed.
- (NSString *)nextName {
    NSMutableSet *taken = [NSMutableSet set];
    for (Stroke *s in self.strokes) if (s.tool == LETTER) [taken addObject:s.text];
    for (int i = 0;; i++) {
        NSString *n = self.numbers ? [NSString stringWithFormat:@"%d", i + 1] : i < 26 ? [NSString stringWithFormat:@"%c", 'A' + i] : [NSString stringWithFormat:@"%c%d", 'A' + i % 26, i / 26 + 1];
        if (![taken containsObject:n]) return n;
    }
}
// The text gets the keys: typed, pasted and spoken into.
- (void)edit:(Stroke *)s {
    [self leave];
    self.chosen = nil;
    [self remember];
    self.editing = s;
    self.before = s.text ?: @"";
    self.beforeAt = s.at.firstObject.pointValue;
    self.beforeWide = s.wide;
    NoteField *f = self.field = [[NoteField alloc] initWithFrame:[self fieldRect]];
    f.on = self;
    f.drawsBackground = NO;
    f.richText = NO;
    f.allowsUndo = YES;
    f.textContainerInset = NSZeroSize;
    f.textContainer.lineFragmentPadding = 0;
    f.textContainer.widthTracksTextView = YES;
    f.font = note_font();
    f.textColor = mark_red();
    f.insertionPointColor = mark_red();
    f.typingAttributes = note_look();
    f.automaticQuoteSubstitutionEnabled = f.automaticDashSubstitutionEnabled = f.automaticTextReplacementEnabled = NO;
    f.string = s.text ?: @"";
    f.delegate = self;
    f.accessibilityLabel = @"Text";
    self.heard = NSMakeRange(NSNotFound, 0);
    [self addSubview:f];
    [self.window makeFirstResponder:f];
    f.selectedRange = NSMakeRange(f.string.length, 0);
    self.needsDisplay = YES;
    if (self.keys) self.keys(true);
}
- (NSRect)fieldRect { NSRect r = [self.editing box]; return NSMakeRect(NSMinX(r) + PAD_X, NSMinY(r) + PAD_Y, NSWidth(r) - PAD_X * 2, NSHeight(r) - PAD_Y * 2); }
- (void)textDidChange:(NSNotification *)n {
    (void)n;
    self.editing.text = self.field.string;
    self.field.frame = [self fieldRect];
    self.needsDisplay = YES;
}
// The keys go back: a text left empty goes, and one left as it was isn't something done.
- (void)leave {
    Stroke *s = self.editing;
    if (!s) return;
    self.editing = nil;
    s.text = self.field.string;
    [self.field removeFromSuperview];
    self.field = nil;
    if (![s.text stringByTrimmingCharactersInSet:NSCharacterSet.whitespaceAndNewlineCharacterSet].length) {
        bool was = self.before.length > 0;
        [self.strokes removeObject:s];
        if (!was) [self forget];
    } else if ([s.text isEqual:self.before] && NSEqualPoints(s.at.firstObject.pointValue, self.beforeAt) && s.wide == self.beforeWide) [self forget];
    [self.window makeFirstResponder:self];
    self.needsDisplay = YES;
    if (self.keys) self.keys(false);
}
// Words heard while the text has the keys: what's still being said stands in for itself until it's whole.
- (void)hear:(NSString *)t said:(bool)said {
    NoteField *f = self.field;
    if (!f) return;
    NSString *has = f.string;
    NSRange at = self.heard.location != NSNotFound ? self.heard : f.selectedRange;
    if (at.location == NSNotFound || NSMaxRange(at) > has.length) at = NSMakeRange(has.length, 0);
    NSString *put = t;
    if (put.length && at.location > 0 && ![NSCharacterSet.whitespaceAndNewlineCharacterSet characterIsMember:[has characterAtIndex:at.location - 1]]) put = [@" " stringByAppendingString:put];
    if ([f shouldChangeTextInRange:at replacementString:put]) {
        [f.textStorage replaceCharactersInRange:at withAttributedString:[[NSAttributedString alloc] initWithString:put attributes:note_look()]];
        [f didChangeText];
    }
    self.heard = said ? NSMakeRange(NSNotFound, 0) : NSMakeRange(at.location, put.length);
    f.selectedRange = NSMakeRange(at.location + put.length, 0);
}

// What's written on it, for the words: each text's, by a letter beside it or where it is on what's given (0 to 1 across and down).
- (NSArray *)notes {
    NSRect r = NSIsEmptyRect(self.part) ? self.bounds : self.part;
    NSMutableArray *out = [NSMutableArray array];
    for (Stroke *s in self.strokes) {
        NSString *t = [s.text stringByTrimmingCharactersInSet:NSCharacterSet.whitespaceAndNewlineCharacterSet];
        if (s.tool != TEXT || !t.length) continue;
        // (where its words begin is where it's of)
        NSRect b = [s box];
        NSPoint mid = NSMakePoint(NSMinX(b) + PAD_X, NSMinY(b) + PAD_Y + 10);
        if (!NSPointInRect(mid, r)) continue;
        NSString *by = @"";
        double best = NEAR;
        for (Stroke *l in self.strokes) {
            if (l.tool != LETTER) continue;
            NSPoint c = l.at.firstObject.pointValue;
            double d = hypot(MAX(0, MAX(NSMinX(b) - c.x, c.x - NSMaxX(b))), MAX(0, MAX(NSMinY(b) - c.y, c.y - NSMaxY(b)))) - DISC;
            if (d < best) { best = d; by = l.text; }
        }
        [out addObject:@{ @"text": t, @"letter": by, @"x": @((mid.x - NSMinX(r)) / NSWidth(r)), @"y": @((mid.y - NSMinY(r)) / NSHeight(r)) }];
    }
    return out;
}

// ---- the pointer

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
    self.dragged = self.cropping = false;
    NSPoint p = self.from = [self inside:e];
    Stroke *hit = [self markAt:p];
    // (pressed beside the text being typed in: it's left, and that's all the press does)
    if (self.editing && hit != self.editing) { [self leave]; if (!hit) return; }
    self.chosen = nil;
    if (hit) {
        self.held = hit;
        self.heldAt = hit.at.firstObject.pointValue;
        self.heldWide = NSWidth([hit box]);
        self.widening = hit.tool == TEXT && fabs(p.x - NSMaxX([hit box])) < GRIP;
        return;
    }
    if (self.tool == TEXT) {
        Stroke *s = [Stroke new];
        s.tool = TEXT;
        s.text = @"";
        // (its words begin where it's pressed, inside the screen)
        // (and inside the part that's chosen, when it's in it)
        double edge = !NSIsEmptyRect(self.part) && NSPointInRect(p, self.part) ? NSMaxX(self.part) : NSWidth(self.bounds);
        s.wide = MIN(NOTE_WIDE, MAX(NOTE_LEAST, edge - p.x + PAD_X));
        double line = [[NSLayoutManager new] defaultLineHeightForFont:note_font()];
        s.at = [NSMutableArray arrayWithObject:[NSValue valueWithPoint:NSMakePoint(MAX(0, MIN(p.x - PAD_X, NSWidth(self.bounds) - s.wide)), MAX(0, p.y - PAD_Y - line / 2))]];
        [self.strokes addObject:s];
        [self edit:s];
        // (as it was before it was made: undone, it's gone)
        [self.past replaceObjectAtIndex:self.past.count - 1 withObject:[self.past.lastObject subarrayWithRange:NSMakeRange(0, [self.past.lastObject count] - 1)]];
        return;
    }
    if (self.tool != CROP) {
        self.now = [Stroke new];
        self.now.tool = self.tool;
        self.now.at = [NSMutableArray arrayWithObject:[NSValue valueWithPoint:p]];
        if (self.tool == LETTER) self.now.text = [self nextName];
        self.needsDisplay = YES;
        return;
    }
    self.was = self.part;
    self.pulls = [self holds:p];
    self.cropping = true;
}
- (void)mouseDragged:(NSEvent *)e {
    NSPoint p = [self inside:e];
    if (self.held) {
        Stroke *h = self.held;
        // (one being typed in is moved as part of what's typed)
        if (!self.dragged && h != self.editing) [self remember];
        self.dragged = true;
        if (self.widening) h.sized = true;
        if (self.widening) h.wide = MAX(NOTE_LEAST, MIN(self.heldWide + p.x - self.from.x, NSWidth(self.bounds) - self.heldAt.x));
        else {
            NSPoint to = NSMakePoint(self.heldAt.x + p.x - self.from.x, self.heldAt.y + p.y - self.from.y);
            [h.at replaceObjectAtIndex:0 withObject:[NSValue valueWithPoint:to]];
        }
        if (h == self.editing) self.field.frame = [self fieldRect];
        self.needsDisplay = YES;
        return;
    }
    self.dragged = true;
    if (!self.now && !self.cropping) return;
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
    if (self.held) {
        Stroke *h = self.held;
        self.held = nil;
        // (pressed, not moved: a text's typed in, a letter's chosen)
        if (h == self.editing) [self.window makeFirstResponder:self.field];
        else if (!self.dragged) { if (h.tool == TEXT) [self edit:h]; else self.chosen = h; }
        self.needsDisplay = YES;
        return;
    }
    if (self.now) {
        if (self.now.at.count > 1 || self.now.tool == LETTER) { [self remember]; [self.strokes addObject:self.now]; }
        self.now = nil;
    }
    // (a click beside it, not a choice: all of it again)
    else if (self.cropping && ((!self.pulls && !self.dragged) || NSWidth(self.part) < LEAST || NSHeight(self.part) < LEAST)) self.part = NSZeroRect;
    [self chosenPart];
}

// All of the screen is a press away once a part is chosen.
- (void)chosenPart { self.whole.enabled = !NSIsEmptyRect(self.part); self.needsDisplay = YES; }
- (void)all { self.part = NSZeroRect; [self chosenPart]; }
- (void)takes:(Tool)t {
    [self leave];
    self.chosen = nil;
    self.tool = t;
    for (NSButton *b in self.tools) { b.layer.backgroundColor = b.tag == (int)t ? [NSColor colorWithWhite:1 alpha:0.22].CGColor : nil; b.accessibilityValue = @(b.tag == (int)t); }
    self.letters.image = [[NSImage imageWithSystemSymbolName:self.numbers ? @"1.circle" : @"a.circle" accessibilityDescription:nil] imageWithSymbolConfiguration:[NSImageSymbolConfiguration configurationWithPointSize:16 weight:NSFontWeightMedium]];
    [self.window invalidateCursorRectsForView:self];
    self.needsDisplay = YES;
}
- (void)pressed:(NSButton *)b {
    // (the letters' button pressed again: numbers, and back)
    if (b.tag == LETTER && self.tool == LETTER) self.numbers = !self.numbers;
    if (b.tag <= LETTER) [self takes:(Tool)b.tag];
    else if (b.tag == 10) [self undo];
    else if (b.tag == 14) [self redo];
    else if (b.tag == 13) [self all];
    else { [self leave]; return self.done(b.tag == 12); }
    if (!self.editing) [self.window makeFirstResponder:self];
}
- (void)keyDown:(NSEvent *)e {
    NSString *k = e.charactersIgnoringModifiers.lowercaseString;
    if (e.keyCode == 53) return self.done(false);
    if (e.keyCode == 36 || e.keyCode == 76) return self.done(true);
    if (e.modifierFlags & NSEventModifierFlagCommand) return;
    if ((e.keyCode == 51 || e.keyCode == 117) && self.chosen) {
        [self remember];
        [self.strokes removeObject:self.chosen];
        self.chosen = nil;
        self.needsDisplay = YES;
        return;
    }
    if ([k isEqual:@"f"]) return [self all];
    if ([k isEqual:@"l"] || [k isEqual:@"n"]) { self.numbers = [k isEqual:@"n"]; return [self takes:LETTER]; }
    NSUInteger n = [@"cpabt" rangeOfString:k].location;
    if (k.length == 1 && n != NSNotFound) [self takes:(Tool)n];
}
- (BOOL)performKeyEquivalent:(NSEvent *)e {
    if (!(e.modifierFlags & NSEventModifierFlagCommand)) return [super performKeyEquivalent:e];
    NSString *k = e.charactersIgnoringModifiers.lowercaseString;
    bool shift = e.modifierFlags & NSEventModifierFlagShift;
    NoteField *f = self.field;
    // (in a text the keys are its own, as in any box: its menu isn't there over another app)
    if (f && self.window.firstResponder == f) {
        if ([k isEqual:@"z"]) { if (shift) [f.undoManager redo]; else if (f.undoManager.canUndo) [f.undoManager undo]; else [self undo]; return YES; }
        SEL does = [k isEqual:@"v"] ? @selector(paste:) : [k isEqual:@"c"] ? @selector(copy:) : [k isEqual:@"x"] ? @selector(cut:) : [k isEqual:@"a"] ? @selector(selectAll:) : NULL;
        if (does) { [NSApp sendAction:does to:f from:self]; return YES; }
        return [super performKeyEquivalent:e];
    }
    if ([k isEqual:@"z"]) { if (shift) [self redo]; else [self undo]; return YES; }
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
        [self button:@"textformat" tip:@"Text (T)" tag:TEXT], [self button:@"a.circle" tip:@"Letters (L) · Numbers (N)" tag:LETTER],
        [self button:@"arrow.uturn.backward" tip:@"Undo (⌘Z)" tag:10], [self button:@"arrow.uturn.forward" tip:@"Redo (⇧⌘Z)" tag:14], [self button:@"xmark" tip:@"Cancel (Esc)" tag:11], [self button:@"checkmark" tip:@"Add (Enter)" tag:12]
    ];
    self.tools = @[ all[0], all[2], all[3], all[4], all[5], all[6] ];
    self.whole = all[1];
    self.letters = all[6];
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
    [self chosenPart];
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
static Marking *marks_view(void) { return g_marks.contentView.subviews.lastObject; }

bool marking(void) { return g_marks != nil; }
// Ended from the voice card: given as it is, or left.
void mark_end(bool give) { if (g_marks) marks_view().done(give); }
// What's heard while a text has the keys; `said`: the phrase is whole.
void mark_hear(NSString *text, bool said) { if (g_marks) [marks_view() hear:text said:said]; }

// What's on it, for a test to wait for: its letters, its texts, and whether one has the keys.
NSString *mark_state(void) {
    Marking *m = marks_view();
    if (!m) return @"off";
    NSMutableArray *names = [NSMutableArray array], *texts = [NSMutableArray array];
    for (Stroke *s in m.strokes) { if (s.tool == LETTER) [names addObject:s.text]; if (s.tool == TEXT) [texts addObject:[s.text stringByReplacingOccurrencesOfString:@"\n" withString:@" "]]; }
    return [NSString stringWithFormat:@"%@ | %@ | %@", [names componentsJoinedByString:@" "], [texts componentsJoinedByString:@" / "], m.field ? @"typing" : @"-"];
}

// A test's hand on it, in the app as it's built (never shown there): pressed, dragged, typed and keyed as a person would.
void mark_drive(NSDictionary *d) {
    Marking *m = marks_view();
    if (!m) return;
    NSEvent *(^mouse)(NSEventType, double, double) = ^(NSEventType t, double x, double y) {
        return [NSEvent mouseEventWithType:t location:[m convertPoint:NSMakePoint(x, y) toView:nil] modifierFlags:0 timestamp:0 windowNumber:0 context:nil eventNumber:0 clickCount:1 pressure:1];
    };
    if ([d[@"tool"] length]) {
        NSString *k = d[@"tool"];
        [m keyDown:[NSEvent keyEventWithType:NSEventTypeKeyDown location:NSZeroPoint modifierFlags:0 timestamp:0 windowNumber:0 context:nil characters:k charactersIgnoringModifiers:k isARepeat:NO keyCode:0]];
    }
    NSArray *g = d[@"drag"] ?: d[@"click"];
    if (g.count >= 2) {
        double x = [g[0] doubleValue], y = [g[1] doubleValue], to = g.count >= 4 ? [g[2] doubleValue] : x, down = g.count >= 4 ? [g[3] doubleValue] : y;
        [m mouseDown:mouse(NSEventTypeLeftMouseDown, x, y)];
        if (to != x || down != y) { [m mouseDragged:mouse(NSEventTypeLeftMouseDragged, (x + to) / 2, (y + down) / 2)]; [m mouseDragged:mouse(NSEventTypeLeftMouseDragged, to, down)]; }
        [m mouseUp:mouse(NSEventTypeLeftMouseUp, to, down)];
    }
    if ([d[@"type"] length] && m.field) [m.field insertText:d[@"type"] replacementRange:m.field.selectedRange];
    NSString *key = d[@"key"];
    if (key.length) {
        NSDictionary *codes = @{ @"esc": @53, @"enter": @36, @"shift+enter": @36, @"delete": @51, @"cmd+z": @6, @"cmd+shift+z": @6 };
        unsigned short code = [codes[key] unsignedShortValue];
        NSEventModifierFlags mods = ([key containsString:@"cmd"] ? NSEventModifierFlagCommand : 0) | ([key containsString:@"shift"] ? NSEventModifierFlagShift : 0);
        NSString *ch = code == 6 ? @"z" : code == 53 ? @"\x1b" : code == 36 ? @"\r" : @"\x7f";
        NSEvent *e = [NSEvent keyEventWithType:NSEventTypeKeyDown location:NSZeroPoint modifierFlags:mods timestamp:0 windowNumber:0 context:nil characters:ch charactersIgnoringModifiers:ch isARepeat:NO keyCode:code];
        if (mods & NSEventModifierFlagCommand) [m performKeyEquivalent:e];
        else if (m.field && m.window.firstResponder == m.field) [m.field keyDown:e];
        else [m keyDown:e];
    }
    if ([d[@"picture"] length]) {
        NSView *v = g_marks.contentView;
        NSBitmapImageRep *r = [v bitmapImageRepForCachingDisplayInRect:v.bounds];
        [v cacheDisplayInRect:v.bounds toBitmapImageRep:r];
        [[r representationUsingType:NSBitmapImageFileTypePNG properties:@{}] writeToFile:d[@"picture"] atomically:YES];
    }
}

// `given` has what's chosen, with what's written on it, or NULL when it's left. `keys`: a text has them, or let them go. Unseen, it's a
// test's, never on the screen.
void mark_up(CGImageRef picture, NSScreen *on, bool seen, void (^keys)(bool on), void (^given)(CGImageRef, NSArray *notes)) {
    if (g_marks || !on) return given(NULL, @[]);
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
    m.past = [NSMutableArray array];
    m.ahead = [NSMutableArray array];
    m.keys = keys;
    [m tooled];
    [all addSubview:under];
    [all addSubview:m];
    p.contentView = all;
    CGImageRetain(picture);
    __weak Marking *weak = m;
    m.done = ^(bool give) {
        Marking *x = weak;
        if (!g_marks || !x) return;
        [x leave];
        CGImageRef made = give ? [x made:picture] : NULL;
        NSArray *notes = give ? [x notes] : @[];
        CGImageRelease(picture);
        MarkPanel *was = g_marks;
        g_marks = nil;
        [was orderOut:nil];
        given(made, notes);
        if (made) CGImageRelease(made);
    };
    [p setFrame:on.frame display:YES];
    if (seen) [p makeKeyAndOrderFront:nil];
    [p makeFirstResponder:m];
}
