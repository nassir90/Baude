// A screenshot chosen a part of and drawn on, by made-up events. It's never shown, and of no screen: test/card.py.
#import "../desktop/native/mark.m"
void card_level(void) {}
static int bad;
static void is(bool ok, NSString *what) { printf("%s %s\n", ok ? "ok  " : "FAIL", what.UTF8String); bad += !ok; }
static Marking *view(void) { return g_marks.contentView.subviews.lastObject; }
static void at(NSEventType t, double x, double y) {
    NSEvent *e = [NSEvent mouseEventWithType:t location:NSMakePoint(x, NSHeight(view().bounds) - y) modifierFlags:0 timestamp:0 windowNumber:0 context:nil eventNumber:0 clickCount:1 pressure:1];
    if (t == NSEventTypeLeftMouseDown) [view() mouseDown:e]; else if (t == NSEventTypeLeftMouseUp) [view() mouseUp:e]; else [view() mouseDragged:e];
}
static void drag(double x, double y, double to, double down) { at(NSEventTypeLeftMouseDown, x, y); at(NSEventTypeLeftMouseDragged, (x + to) / 2, (y + down) / 2); at(NSEventTypeLeftMouseDragged, to, down); at(NSEventTypeLeftMouseUp, to, down); }
static void key(NSString *k, int code, NSEventModifierFlags mods) {
    NSEvent *e = [NSEvent keyEventWithType:NSEventTypeKeyDown location:NSZeroPoint modifierFlags:mods timestamp:0 windowNumber:0 context:nil characters:k charactersIgnoringModifiers:k isARepeat:NO keyCode:code];
    if (mods) [view() performKeyEquivalent:e]; else [view() keyDown:e];
}
static CGImageRef g_made;
static int g_given;
static NSArray *g_notes;
static NSMutableArray *g_keys;
static void begin(CGImageRef i) {
    g_keys = [NSMutableArray array];
    mark_up(i, NSScreen.mainScreen, false, ^(bool on) { [g_keys addObject:@(on)]; }, ^(CGImageRef m, NSArray *notes) { g_given++; CGImageRelease(g_made); g_made = m ? CGImageRetain(m) : NULL; g_notes = notes; });
}
static void click(double x, double y) { at(NSEventTypeLeftMouseDown, x, y); at(NSEventTypeLeftMouseUp, x, y); }
// (typed into what has the keys, as the Mac gives a key)
static void typed(NSString *t) { [view().field insertText:t replacementRange:view().field.selectedRange]; }
static void field_key(NSString *k, int code, NSEventModifierFlags mods) {
    NSEvent *e = [NSEvent keyEventWithType:NSEventTypeKeyDown location:NSZeroPoint modifierFlags:mods timestamp:0 windowNumber:0 context:nil characters:k charactersIgnoringModifiers:k isARepeat:NO keyCode:code];
    if (mods & NSEventModifierFlagCommand) [view() performKeyEquivalent:e]; else [view().field keyDown:e];
}
static NSArray *names(void) { NSMutableArray *o = [NSMutableArray array]; for (Stroke *s in view().strokes) if (s.tool == LETTER) [o addObject:s.text]; return o; }
static NSArray *texts(void) { NSMutableArray *o = [NSMutableArray array]; for (Stroke *s in view().strokes) if (s.tool == TEXT) [o addObject:s.text]; return o; }
static void given_picture(const char *name) {
    const char *dir = getenv("CARD_PICTURES");
    if (!dir || !g_made) return;
    [[[[NSBitmapImageRep alloc] initWithCGImage:g_made] representationUsingType:NSBitmapImageFileTypePNG properties:@{}] writeToFile:[NSString stringWithFormat:@"%s/%s.png", dir, name] atomically:YES];
}
static void picture(const char *name) {
    const char *dir = getenv("CARD_PICTURES");
    if (!dir) return;
    NSView *v = g_marks.contentView;
    NSBitmapImageRep *r = [v bitmapImageRepForCachingDisplayInRect:v.bounds];
    [v cacheDisplayInRect:v.bounds toBitmapImageRep:r];
    [[r representationUsingType:NSBitmapImageFileTypePNG properties:@{}] writeToFile:[NSString stringWithFormat:@"%s/%s.png", dir, name] atomically:YES];
}
static NSColor *pixel(double x, double y) { return [[[[NSBitmapImageRep alloc] initWithCGImage:g_made] colorAtX:(long)x y:(long)y] colorUsingColorSpace:NSColorSpace.sRGBColorSpace]; }
static bool red(NSColor *c) { return c.redComponent > 0.8 && c.greenComponent < 0.4; }

int main(void) { @autoreleasepool {
    [NSApplication sharedApplication];
    NSSize z = NSScreen.mainScreen.frame.size;
    // (twice as fine as the screen's points; blue above, green below)
    CGColorSpaceRef rgb = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
    CGContextRef c = CGBitmapContextCreate(NULL, z.width * 2, z.height * 2, 8, 0, rgb, (CGBitmapInfo)kCGImageAlphaNoneSkipLast);
    CGContextSetRGBFillColor(c, 0.15, 0.45, 0.3, 1); CGContextFillRect(c, CGRectMake(0, 0, z.width * 2, z.height));
    CGContextSetRGBFillColor(c, 0.15, 0.25, 0.5, 1); CGContextFillRect(c, CGRectMake(0, z.height, z.width * 2, z.height));
    CGImageRef i = CGBitmapContextCreateImage(c);

    begin(i);
    key(@"\r", 36, 0);
    is(g_given == 1 && g_made && CGImageGetWidth(g_made) == z.width * 2 && CGImageGetHeight(g_made) == z.height * 2 && !marking(), @"Enter at once gives all of it, at its own size");
    is(pixel(20, 20).blueComponent > 0.4 && pixel(20, z.height * 2 - 20).greenComponent > 0.4, @"the right way up");

    begin(i);
    drag(200, 150, 600, 450);
    is(NSEqualRects(view().part, NSMakeRect(200, 150, 400, 300)), @"a drag chooses a part");
    drag(600, 450, 700, 500);
    is(NSEqualRects(view().part, NSMakeRect(200, 150, 500, 350)), @"its corner makes it larger");
    drag(400, 300, 300, 200);
    is(NSEqualRects(view().part, NSMakeRect(100, 50, 500, 350)), @"it's moved by its middle");
    key(@"b", 11, 0); drag(150, 100, 350, 200);
    key(@"a", 0, 0); drag(550, 350, 370, 210);
    key(@"p", 35, 0); drag(120, 300, 300, 330);
    drag(120, 380, 500, 380);
    key(@"z", 6, NSEventModifierFlagCommand);
    is(view().strokes.count == 3, @"undo takes the last line away");
    if (getenv("CARD_PICTURE")) {
        NSView *v = g_marks.contentView;
        NSBitmapImageRep *r = [v bitmapImageRepForCachingDisplayInRect:v.bounds];
        [v cacheDisplayInRect:v.bounds toBitmapImageRep:r];
        [[r representationUsingType:NSBitmapImageFileTypePNG properties:@{}] writeToFile:@(getenv("CARD_PICTURE")) atomically:YES];
    }
    [view() pressed:({ NSButton *b = [NSButton new]; b.tag = 12; b; })];
    is(g_given == 2 && CGImageGetWidth(g_made) == 1000 && CGImageGetHeight(g_made) == 700, @"the part, at the picture's own size");
    is(red(pixel(100, 200)) && red(pixel(300, 100)), @"with what was drawn where it was drawn");
    is(!red(pixel(500, 660)) && !red(pixel(300, 200)), @"and nothing where it wasn't");

    begin(i);
    drag(200, 150, 204, 152);
    is(NSIsEmptyRect(view().part), @"a click chooses nothing");
    is(!view().whole.enabled, @"and there's nothing to go back from");
    NSRect some = NSMakeRect(200, 150, 400, 300);
    drag(200, 150, 600, 450);
    is(view().whole.enabled && NSEqualRects(view().part, some), @"a part's chosen");
    at(NSEventTypeLeftMouseDown, 300, 300); at(NSEventTypeLeftMouseUp, 300, 300);
    is(NSEqualRects(view().part, some), @"a click in it leaves it");
    at(NSEventTypeLeftMouseDown, 50, 50); at(NSEventTypeLeftMouseUp, 50, 50);
    is(NSIsEmptyRect(view().part) && !view().whole.enabled, @"a click beside it: the full screen again");
    drag(200, 150, 600, 450);
    [view().whole performClick:nil];
    is(NSIsEmptyRect(view().part), @"its button too");
    drag(200, 150, 600, 450);
    key(@"f", 3, 0);
    is(NSIsEmptyRect(view().part), @"and F");
    begin(i);
    is(g_given == 3 && !g_made && marking(), @"a second one waits for nobody: it's left");
    key(@"\x1b", 53, 0);
    is(g_given == 4 && !g_made && !marking(), @"Escape leaves it");

    // ---- texts
    begin(i);
    key(@"t", 17, 0);
    is(view().tool == TEXT, @"T is the text");
    click(300, 200);
    is(view().field && view().window.firstResponder == view().field && [g_keys isEqual:@[ @YES ]], @"a click opens a box there with the keys, and says so");
    is(fabs(NSMinX(view().field.frame) - 300) < 2, @"where it was clicked");
    typed(@"apb");
    is(view().tool == TEXT && [texts() isEqual:@[ @"apb" ]], @"its keys are its own: no tool's taken by them");
    [view() hear:@"the button" said:false];
    is([view().field.string isEqual:@"apb the button"], @"what's being said goes in after what's typed");
    [view() hear:@"the button is cut off" said:true];
    is([view().field.string isEqual:@"apb the button is cut off"], @"and stands for itself till it's whole");
    field_key(@"a", 0, NSEventModifierFlagCommand); typed(@"cut off");
    [NSPasteboard.generalPasteboard clearContents]; [NSPasteboard.generalPasteboard setString:@" here" forType:NSPasteboardTypeString];
    field_key(@"v", 9, NSEventModifierFlagCommand);
    is([texts() isEqual:@[ @"cut off here" ]], @"⌘A and ⌘V are the box's");
    field_key(@"\x1b", 53, 0);
    is(!view().field && view().window.firstResponder == view() && [g_keys isEqual:@[ @YES, @NO ]] && marking(), @"Escape leaves the text first, and says the keys are back");
    key(@"b", 11, 0); drag(100, 500, 200, 560);
    is(view().strokes.count == 2 && view().tool == BOX, @"the other tools go on as they did");
    key(@"t", 17, 0);
    click(305, 210);
    is(view().field && [view().field.string isEqual:@"cut off here"], @"a click on a text types in it again");
    field_key(@"\r", 36, NSEventModifierFlagShift); typed(@"and blurry");
    field_key(@"\r", 36, 0);
    is(!view().field && [texts() isEqual:@[ @"cut off here\nand blurry" ]], @"⇧↩ breaks its line, ↩ leaves it");
    Stroke *t = nil; for (Stroke *s in view().strokes) if (s.tool == TEXT) t = s;
    NSRect b = [t box];
    double high = NSHeight(b);
    is(NSWidth(b) < 200, @"it's as wide as its words");
    drag(NSMaxX(b) - 2, NSMidY(b), NSMinX(b) + 68, NSMidY(b));
    is(fabs(NSWidth([t box]) - 70) < 1 && NSHeight([t box]) > high, @"its right edge makes it narrower, and its words go onto more lines");
    b = [t box];
    drag(NSMaxX(b) - 2, NSMidY(b), NSMaxX(b) + 400, NSMidY(b));
    is(fabs(NSWidth([t box]) - 472) < 1 && NSHeight([t box]) == high, @"and wider, back onto their own lines");
    b = [t box];
    drag(NSMinX(b) + 20, NSMidY(b), NSMinX(b) + 120, NSMidY(b) + 80);
    is(NSEqualPoints([t box].origin, NSMakePoint(NSMinX(b) + 100, NSMinY(b) + 80)) && !view().field, @"dragged, it moves");
    key(@"z", 6, NSEventModifierFlagCommand);
    is(NSEqualPoints([texts() count] ? [view().strokes[0] box].origin : NSZeroPoint, b.origin), @"undone, it's back");
    key(@"z", 6, NSEventModifierFlagCommand | NSEventModifierFlagShift);
    is(NSEqualPoints([view().strokes[0] box].origin, NSMakePoint(NSMinX(b) + 100, NSMinY(b) + 80)), @"and redone");
    click(NSMinX(b) + 120, NSMinY(b) + 90);
    field_key(@"a", 0, NSEventModifierFlagCommand); typed(@" ");
    field_key(@"\x1b", 53, 0);
    is(texts().count == 0, @"emptied, it goes");
    key(@"z", 6, NSEventModifierFlagCommand);
    is([texts() isEqual:@[ @"cut off here\nand blurry" ]], @"and comes back undone");
    NSUInteger done = view().past.count;
    click(900, 120);
    field_key(@"\x1b", 53, 0);
    is(texts().count == 1 && view().past.count == done, @"one opened and left empty is nothing done");
    key(@"\x1b", 53, 0);
    is(!marking() && g_given == 5 && !g_made, @"then Escape leaves it all");

    // ---- letters
    begin(i);
    key(@"l", 37, 0);
    click(100, 100); drag(200, 100, 300, 200); click(400, 100);
    is([names() isEqual:@[ @"A", @"B", @"C" ]], @"each click puts the next letter");
    Stroke *bee = view().strokes[1];
    is(bee.at.count > 1, @"dragged, it points with an arrow");
    key(@"z", 6, NSEventModifierFlagCommand);
    click(500, 100);
    is([names() isEqual:@[ @"A", @"B", @"C" ]], @"one undone gives its letter back");
    click(200, 100);
    is(view().chosen == bee || [view().chosen.text isEqual:@"B"], @"a click on one chooses it");
    key(@"\x7f", 51, 0);
    is([names() isEqual:@[ @"A", @"C" ]], @"Delete takes it away, the others keep theirs");
    click(600, 100);
    is([names() isEqual:@[ @"A", @"C", @"B" ]], @"and its letter's the next");
    key(@"n", 45, 0);
    click(100, 300); click(200, 300);
    is([names() isEqual:@[ @"A", @"C", @"B", @"1", @"2" ]], @"N: numbers, on their own count");
    [view() pressed:view().letters];
    is(!view().numbers && view().tool == LETTER, @"the button again: letters");
    key(@"t", 17, 0);
    click(130, 92);
    typed(@"the button is cut off");
    click(700, 600);
    click(1100, 500);
    typed(@"nobody's near");
    field_key(@"\r", 36, 0);
    key(@"a", 0, 0); drag(800, 300, 900, 380);
    is(view().strokes.count == 8 && view().tool == ARROW, @"an arrow after a text's keys is drawn as ever");
    picture("letters");
    key(@"\r", 36, 0);
    is(g_given == 6 && g_notes.count == 2, @"given with what's written on it");
    given_picture("letters-given");
    is([g_notes[0][@"letter"] isEqual:@"A"] && [g_notes[0][@"text"] isEqual:@"the button is cut off"], @"a text beside a letter goes by it");
    is([g_notes[1][@"letter"] isEqual:@""] && [g_notes[1][@"x"] doubleValue] > 0.5, @"one by none, by where it is");
    bool ring = false; for (int x = 84; x < 100 && !ring; x++) ring |= red(pixel(x * 2, 100 * 2));
    is(ring, @"a letter's drawn in, edged in red");
    NSColor *veil = pixel(1097 * 2, 500 * 2);
    is(veil.blueComponent > 0.5 && veil.redComponent > 0.5 && veil.greenComponent > 0.6, @"and the text, on a whitish veil the picture shows through");

    // ---- a small part, a text in it and one beside it
    begin(i);
    drag(400, 300, 520, 360);
    key(@"t", 17, 0);
    click(420, 320); typed(@"in it");
    is(NSMaxX([view().editing box]) <= 520, @"a text begun in the part stays in it");
    click(800, 600); click(800, 600); typed(@"outside"); field_key(@"\x1b", 53, 0);
    picture("small");
    [view() pressed:({ NSButton *b = [NSButton new]; b.tag = 12; b; })];
    given_picture("small-given");
    is(g_notes.count == 1 && [g_notes[0][@"text"] isEqual:@"in it"] && CGImageGetWidth(g_made) == 240, @"only what's in the part is said, of the part");

    // ---- a long one, across light and dark
    begin(i);
    key(@"t", 17, 0);
    click(z.width / 2 - 150, z.height / 2 - 40);
    typed(@"This label runs past the edge of its card on narrow windows, and the button under it is cut off at the bottom; both of these show at 1.3 text size too.");
    double tall = NSHeight([view().editing box]);
    field_key(@"\x1b", 53, 0);
    is(tall > 90 && texts().count == 1, @"a long text goes onto several lines at its width");
    key(@"l", 37, 0); click(z.width / 2 - 180, z.height / 2 - 30);
    picture("long");
    key(@"\r", 36, 0);
    given_picture("long-given");
    is(g_notes.count == 1 && [g_notes[0][@"letter"] isEqual:@"A"], @"and is by the letter beside it");
    return bad;
} }
