// Pages that are driven by what's asked of them, a line at a time: a Bot's for its tools, out of sight or in Baude's panel, and the person's own window for
// a panel on another computer. Part of web.m, whose pages they are. `now` says how they are, the rest does something on one.

#include <CommonCrypto/CommonDigest.h>

@interface Driven : NSObject
@property(copy) NSString *profile, *failure;
@property NSArray *scripts;
// Where its pages are while nothing draws them, seen by nobody. None: the person's own, always in their window.
@property NSWindow *unseen;
@property uint32_t front;
// Someone's watching it.
@property bool seen;
// (the person's own: {id: its slot, url, title}, as their window has them)
@property NSArray<NSDictionary *> *row;
@property NSMutableArray<NSMutableDictionary *> *prompts, *saved;
// What waits for the person's window to have done it: a ticket, and whether it's for a new tab.
@property NSMutableArray<NSArray *> *waits;
@property(copy) void (^fronted)(uint32_t slot);
@end
@implementation Driven
@end

static id g_awake;
// Scripts under way, each with its page: one that starts asking runs nothing till it's answered.
static NSMutableDictionary<NSString *, NSNumber *> *g_running;
static NSString *const WAITS = @"the page is waiting on its prompt, and runs nothing till it's answered (answer_prompt)";
static bool blocks(NSString *kind) { return [@[@"alert", @"confirm", @"prompt"] containsObject:kind]; }
void driven_done(NSString *key) { if (NSThread.isMainThread) [g_running removeObjectForKey:key]; }

// ---- Tabs ----

static NSString *name_of(uint32_t slot) { return [NSString stringWithFormat:@"tab%u-%04x", slot & 0x3fffffff, getpid() & 0xffff]; }
static NSArray<Holder *> *pages_of(Driven *b) {
    NSMutableArray *out = [NSMutableArray array];
    for (Holder *h in g_pages) if (h.by == b) [out addObject:h];
    return out;
}
static uint32_t slot_of(Driven *b, NSString *name) {
    for (NSDictionary *t in b.row) if ([name_of([t[@"id"] unsignedIntValue]) isEqual:name]) return [t[@"id"] unsignedIntValue];
    if (!b.row) for (Holder *h in pages_of(b)) if ([name_of(h.slot) isEqual:name]) return h.slot;
    return 0;
}
// Out of the drawing: drawn on where nobody sees it, as large as it was, so its tools and pictures go on.
static void driven_away(Holder *h) {
    NSView *in = h.by.unseen.contentView;
    NSWindow *had = h.window == h.by.unseen ? nil : h.window;
    if (had && [had.firstResponder isKindOfClass:NSView.class] && holder_of((NSView *)had.firstResponder) == h) [had makeFirstResponder:drawing_of(had)];
    if (had && h.slot == h.by.front) [h.by.unseen setContentSize:h.page.frame.size];
    h.n = 0;
    h.shown = false;
    h.layer.cornerRadius = 0;
    if (h.superview != in) [in addSubview:h];
    h.frame = in.bounds;
    h.page.frame = h.bounds;
    h.hidden = h.slot != h.by.front;
}
static void front(Driven *b, uint32_t slot) {
    b.front = slot;
    for (Holder *h in pages_of(b)) if (h.window == b.unseen || !h.superview) driven_away(h);
    if (b.fronted) b.fronted(slot);
}
static uint32_t open_tab(Driven *b, NSString *url) {
    // (numbers of their own: the drawing's own pages count from the bottom)
    static uint32_t made = 0x40000000;
    uint32_t slot = ++made;
    open_page(0, slot, @{ @"url": url ?: @"about:blank", @"profile": b.profile, @"scripts": b.scripts ?: @[] }, b);
    // (a page nobody can see goes on as if it were seen: WebKit's own setting, asked for only if it's there)
    WKWebView *p = held(slot).page;
    SEL set = NSSelectorFromString(@"_setWindowOcclusionDetectionEnabled:");
    if ([p respondsToSelector:set]) ((void (*)(id, SEL, BOOL))[p methodForSelector:set])(p, set, NO);
    front(b, slot);
    return slot;
}
static void close_tab(Holder *h) {
    Driven *b = h.by;
    NSUInteger at = [pages_of(b) indexOfObject:h];
    gone(h);
    NSArray<Holder *> *left = pages_of(b);
    if (h.slot == b.front && left.count) front(b, left[MIN(at, left.count - 1)].slot);
}

// What one of its pages says. True: it's nobody else's to hear.
static bool driven_told(Holder *h, NSString *what, NSDictionary *d) {
    Driven *b = h.by;
    uint32_t slot = h.slot;
    if ([what isEqual:@"ask"]) {
        NSMutableDictionary *p = [d mutableCopy];
        p[@"tab"] = name_of(slot);
        [b.prompts addObject:p];
        if (blocks(p[@"kind"])) for (NSString *k in g_running.allKeys) if ([g_running[k] unsignedIntValue] == slot) refuse(0, k, WAITS);
    } else if ([what isEqual:@"download"] && [d[@"done"] boolValue]) {
        NSString *why = d[@"error"];
        [b.saved addObject:[@{ @"name": d[@"name"] ?: @"", @"path": why.length ? NSNull.null : d[@"path"] ?: @"" } mutableCopy]];
        if (why.length) b.saved.lastObject[@"error"] = why;
        while (b.saved.count > 10) [b.saved removeObjectAtIndex:0];
    }
    if (!b.unseen) return false;
    if ([what isEqual:@"open"]) {
        NSString *url = d[@"url"];
        on_main(^{ open_tab(b, url); });
    } else if ([what isEqual:@"closed"]) {
        on_main(^{ if (held(slot) != h) return; if (pages_of(b).count == 1) open_tab(b, nil); close_tab(h); });
    } else if ([what isEqual:@"failed"]) {
        NSString *(^safe)(NSString *) = ^(NSString *s) { return (__bridge_transfer NSString *)CFXMLCreateStringByEscapingEntities(NULL, (__bridge CFStringRef)(s ?: @""), NULL); };
        NSString *html = [[b.failure stringByReplacingOccurrencesOfString:@"{why}" withString:safe(d[@"error"])] stringByReplacingOccurrencesOfString:@"{url}" withString:safe(d[@"url"])];
        go(h.page, @{ @"html": html ?: @"", @"url": d[@"url"] ?: @"" });
    }
    return true;
}

static NSArray *prompts(Driven *b) {
    NSMutableArray *out = [NSMutableArray array];
    [b.prompts filterUsingPredicate:[NSPredicate predicateWithBlock:^BOOL(NSDictionary *p, NSDictionary *x) { (void)x; return g_asks[p[@"ask"]] != nil; }]];
    for (NSDictionary *p in b.prompts) {
        NSString *kind = p[@"kind"];
        NSMutableDictionary *d = [@{ @"id": [NSString stringWithFormat:@"prompt%@", p[@"ask"]], @"tab": p[@"tab"], @"kind": kind } mutableCopy];
        if (p[@"message"]) d[@"message"] = p[@"message"];
        if (p[@"default"]) d[@"default"] = p[@"default"];
        if ([kind isEqual:@"sign_in"]) { d[@"host"] = p[@"host"]; d[@"realm"] = p[@"realm"]; d[@"failed_before"] = p[@"again"]; }
        if ([kind isEqual:@"files"]) { d[@"multiple"] = p[@"many"]; d[@"folders"] = p[@"folders"]; }
        [out addObject:d];
    }
    return out;
}

static NSDictionary *now(Driven *b) {
    NSMutableArray *tabs = [NSMutableArray array];
    // (of a tab with no page yet, or one of the browser's own lists: what its window says)
    void (^add)(uint32_t, Holder *, NSString *, NSString *) = ^(uint32_t slot, Holder *h, NSString *url, NSString *title) {
        WKWebView *p = h.page;
        [tabs addObject:@{ @"tab": name_of(slot), @"title": p.title.length ? p.title : title ?: @"", @"url": p.URL.absoluteString.length ? p.URL.absoluteString : url ?: @"", @"loading": @(p.isLoading),
                           @"back": @(p.canGoBack), @"forward": @(p.canGoForward), @"progress": @(p.estimatedProgress) }];
    };
    if (b.row) for (NSDictionary *t in b.row) add([t[@"id"] unsignedIntValue], held([t[@"id"] unsignedIntValue]), t[@"url"], t[@"title"]);
    else for (Holder *h in pages_of(b)) add(h.slot, h, nil, nil);
    NSSize s = held(b.front) ? held(b.front).page.bounds.size : b.unseen ? b.unseen.contentView.bounds.size : NSMakeSize(800, 600);
    return @{ @"tabs": tabs, @"selected": b.front ? name_of(b.front) : @"", @"prompts": prompts(b), @"downloads": b.saved, @"view": @[@((int)s.width), @((int)s.height)] };
}

// ---- A person's hands: AppKit's own events given to the page's view, so a site sees what a mouse and keys do ----

static NSEventModifierFlags flags_of(NSArray *mods) {
    NSEventModifierFlags f = 0;
    if ([mods containsObject:@"shift"]) f |= NSEventModifierFlagShift;
    if ([mods containsObject:@"ctrl"]) f |= NSEventModifierFlagControl;
    if ([mods containsObject:@"alt"]) f |= NSEventModifierFlagOption;
    if ([mods containsObject:@"cmd"]) f |= NSEventModifierFlagCommand;
    return f;
}
static NSEvent *mouse(NSView *v, NSEventType kind, double x, double y, NSInteger count, NSEventModifierFlags f) {
    NSPoint at = [v convertPoint:NSMakePoint(x, v.isFlipped ? y : v.bounds.size.height - y) toView:nil];
    return [NSEvent mouseEventWithType:kind location:at modifierFlags:f timestamp:NSProcessInfo.processInfo.systemUptime windowNumber:v.window.windowNumber context:nil
                           eventNumber:0 clickCount:count pressure:kind == NSEventTypeMouseMoved || kind == NSEventTypeLeftMouseDragged ? 0 : 1];
}
static void click(NSView *v, NSDictionary *d) {
    double x = [d[@"x"] doubleValue], y = [d[@"y"] doubleValue];
    NSEventModifierFlags f = flags_of(d[@"mods"]);
    bool middle = [d[@"button"] isEqual:@"middle"];
    void (^down)(NSInteger) = ^(NSInteger n) { if (middle) [v otherMouseDown:mouse(v, NSEventTypeOtherMouseDown, x, y, n, f)]; else [v mouseDown:mouse(v, NSEventTypeLeftMouseDown, x, y, n, f)]; };
    void (^up)(NSInteger) = ^(NSInteger n) { if (middle) [v otherMouseUp:mouse(v, NSEventTypeOtherMouseUp, x, y, n, f)]; else [v mouseUp:mouse(v, NSEventTypeLeftMouseUp, x, y, n, f)]; };
    [v mouseMoved:mouse(v, NSEventTypeMouseMoved, x, y, 0, 0)];
    NSInteger held_for = [d[@"press"] integerValue];
    if (held_for > 0) {
        down(1);
        dispatch_after(dispatch_time(DISPATCH_TIME_NOW, MIN(held_for, 5000) * NSEC_PER_MSEC), dispatch_get_main_queue(), ^{ up(1); });
        return;
    }
    for (NSInteger n = 1; n <= MAX(1, [d[@"count"] integerValue]); n++) { down(n); up(n); }
}
static void drag(NSView *v, NSArray *path) {
    NSArray *at = path.firstObject;
    [v mouseMoved:mouse(v, NSEventTypeMouseMoved, [at[0] doubleValue], [at[1] doubleValue], 0, 0)];
    [v mouseDown:mouse(v, NSEventTypeLeftMouseDown, [at[0] doubleValue], [at[1] doubleValue], 1, 0)];
    for (NSUInteger i = 1; i < path.count; i++) { at = path[i]; [v mouseDragged:mouse(v, NSEventTypeLeftMouseDragged, [at[0] doubleValue], [at[1] doubleValue], 1, 0)]; }
    [v mouseUp:mouse(v, NSEventTypeLeftMouseUp, [at[0] doubleValue], [at[1] doubleValue], 1, 0)];
}
static NSEvent *key_event(NSView *v, NSEventType kind, NSString *text, NSString *plain, unsigned short code, NSEventModifierFlags f) {
    return [NSEvent keyEventWithType:kind location:NSZeroPoint modifierFlags:f timestamp:NSProcessInfo.processInfo.systemUptime windowNumber:v.window.windowNumber context:nil
                          characters:text charactersIgnoringModifiers:plain isARepeat:NO keyCode:code];
}
static void pressed(NSView *v, NSString *text, NSString *plain, unsigned short code, NSEventModifierFlags f) {
    [v keyDown:key_event(v, NSEventTypeKeyDown, text, plain, code, f)];
    [v keyUp:key_event(v, NSEventTypeKeyUp, text, plain, code, f)];
}
// A US keyboard's code for a character.
static unsigned short code_of(unichar c) {
    if (c == '`') return 50;
    if (c == ' ') return 49;
    NSRange r = [@"asdfhgzxcv\x01" "bqweryt123465=97-80]ou[ip\x01lj'k;\\,/nm." rangeOfString:[NSString stringWithCharacters:&c length:1]];
    return r.location == NSNotFound ? 0 : (unsigned short)r.location;
}
// What an editing key does in a window that hasn't the keys: its events alone do nothing there.
static SEL editing(NSString *name, NSArray *mods) {
    NSString *k = [[[mods sortedArrayUsingSelector:@selector(compare:)] componentsJoinedByString:@"+"] stringByAppendingFormat:@" %@", name];
    static NSDictionary *all;
    if (!all) all = @{ @" Enter": @"insertNewline:", @"cmd a": @"selectAll:", @"cmd Left": @"moveToBeginningOfLine:", @"cmd Right": @"moveToEndOfLine:",
                       @"cmd Up": @"moveToBeginningOfDocument:", @"cmd Down": @"moveToEndOfDocument:" };
    return all[k] ? NSSelectorFromString(all[k]) : NULL;
}
static NSString *key(NSView *v, NSString *name, NSArray *mods) {
    static NSDictionary *named;
    if (!named) named = @{ @"Enter": @[@36, @"\r"], @"Tab": @[@48, @"\t"], @"Space": @[@49, @" "], @"Backspace": @[@51, @"\x7f"], @"Escape": @[@53, @"\x1b"],
                           @"Delete": @[@117, @"\uF728"], @"Left": @[@123, @"\uF702"], @"Right": @[@124, @"\uF703"], @"Down": @[@125, @"\uF701"], @"Up": @[@126, @"\uF700"],
                           @"Home": @[@115, @"\uF729"], @"End": @[@119, @"\uF72B"], @"PageUp": @[@116, @"\uF72C"], @"PageDown": @[@121, @"\uF72D"] };
    NSString *bare = [name hasPrefix:@"Arrow"] ? [name substringFromIndex:5] : name;
    NSArray *k = named[bare];
    if (!k && name.length != 1) return [NSString stringWithFormat:@"no key %@", name];
    NSString *plain = k ? k[1] : name;
    unsigned short code = k ? [k[0] unsignedShortValue] : code_of([name.lowercaseString characterAtIndex:0]);
    NSString *shown = [mods containsObject:@"shift"] && !k ? plain.uppercaseString : plain;
    NSEventModifierFlags f = flags_of(mods);
    SEL edits = editing(k ? bare : name, mods);
    if ([mods containsObject:@"cmd"]) {
        // (the person's own clipboard isn't touched: copy, cut and paste are the page's script's)
        if ([name isEqual:@"z"]) { NSUndoManager *u = v.undoManager; if ([mods containsObject:@"shift"]) { if (u.canRedo) [u redo]; } else if (u.canUndo) [u undo]; }
        else if (edits) [v doCommandBySelector:edits];
        return nil;
    }
    pressed(v, shown, plain, code, f);
    if (edits) [v doCommandBySelector:edits];
    return nil;
}
static NSString *type_one(NSView *v, NSString *c) {
    if ([c isEqual:@"\n"]) return key(v, @"Enter", @[]);
    NSRange r = c.length == 1 ? [@"!@#$%^&*()_+{}|:\"<>?~" rangeOfString:c] : NSMakeRange(NSNotFound, 0);
    NSString *base = r.location == NSNotFound ? c.lowercaseString : [@"1234567890-=[]\\;',./`" substringWithRange:r];
    bool up = r.location != NSNotFound || ![c isEqual:c.lowercaseString];
    pressed(v, c, base, code_of([base characterAtIndex:0]), up ? NSEventModifierFlagShift : 0);
    return nil;
}

// The keys lent to a page while it's typed on for somebody: whoever had them has them back a moment after, and what the person types meanwhile is theirs.
static Holder *g_lent;
static NSResponder *g_had;
void web_back(void) {
    Holder *h = g_lent;
    NSResponder *had = g_had;
    g_lent = nil;
    g_had = nil;
    if (h.window) [h.window makeFirstResponder:had];
}
static void lent(Holder *h) {
    static int turn;
    NSWindow *w = h.window;
    int mine = ++turn;
    if (g_lent && g_lent != h) web_back();
    if (!g_lent && [w.firstResponder isKindOfClass:NSView.class] && holder_of((NSView *)w.firstResponder) == h) return;
    if (!g_lent) { g_had = w.firstResponder; g_lent = h; [w makeFirstResponder:h.page]; }
    if (w == h.by.unseen) { g_lent = nil; g_had = nil; return; }
    dispatch_after(dispatch_time(DISPATCH_TIME_NOW, 600 * NSEC_PER_MSEC), dispatch_get_main_queue(), ^{
        if (mine == turn && g_lent == h) web_back();
    });
}

// ---- Pictures ----

// {within: [w, h]: no bigger, else as big as it is; part: [x, y, w, h] of the page, its points; size: [w, h]; quality; same: a picture's name}
static void shot(NSString *ticket, WKWebView *p, NSDictionary *d) {
    WKSnapshotConfiguration *c = [WKSnapshotConfiguration new];
    NSSize s = p.bounds.size;
    double dots = p.window.backingScaleFactor ?: 1;
    NSArray *within = d[@"within"], *part = d[@"part"], *size = d[@"size"];
    if (within) {
        double fit = MIN([within[0] doubleValue] / (s.width * dots), [within[1] doubleValue] / (s.height * dots));
        if (fit < 1) c.snapshotWidth = @(floor(s.width * fit));
    }
    NSString *same = d[@"same"];
    double quality = [d[@"quality"] doubleValue] / 100;
    [p takeSnapshotWithConfiguration:c completionHandler:^(NSImage *i, NSError *e) {
        CGImageRef from = [i CGImageForProposedRect:NULL context:nil hints:nil];
        if (!from) return refuse(0, ticket, e.localizedDescription ?: @"no picture");
        CGImageRetain(from);
        dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{ @autoreleasepool {
            CGImageRef cg = from;
            double k = CGImageGetWidth(from) / s.width;
            if (part) cg = CGImageCreateWithImageInRect(from, CGRectMake([part[0] doubleValue] * k, [part[1] doubleValue] * k, [part[2] doubleValue] * k, [part[3] doubleValue] * k));
            size_t w = size ? [size[0] unsignedLongValue] : CGImageGetWidth(cg), h = size ? [size[1] unsignedLongValue] : CGImageGetHeight(cg);
            CGColorSpaceRef space = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
            CGContextRef on = cg && w && h && w <= 8192 && h <= 8192 ? CGBitmapContextCreate(NULL, w, h, 8, w * 4, space, (CGBitmapInfo)kCGImageAlphaNoneSkipLast) : NULL;
            CGColorSpaceRelease(space);
            if (on) {
                CGContextSetRGBFillColor(on, 1, 1, 1, 1);
                CGContextFillRect(on, CGRectMake(0, 0, w, h));
                CGContextSetInterpolationQuality(on, kCGInterpolationHigh);
                CGContextDrawImage(on, CGRectMake(0, 0, w, h), cg);
                unsigned char sum[CC_SHA256_DIGEST_LENGTH];
                CC_SHA256(CGBitmapContextGetData(on), (CC_LONG)(w * h * 4), sum);
                NSString *is = [NSString stringWithFormat:@"%016llx", *(unsigned long long *)sum];
                if ([is isEqual:same]) answer(0, ticket, @{ @"same": @YES });
                else {
                    CGImageRef flat = CGBitmapContextCreateImage(on);
                    NSMutableData *jpeg = [NSMutableData data];
                    CGImageDestinationRef to = CGImageDestinationCreateWithData((__bridge CFMutableDataRef)jpeg, CFSTR("public.jpeg"), 1, NULL);
                    CGImageDestinationAddImage(to, flat, (__bridge CFDictionaryRef)@{ (__bridge id)kCGImageDestinationLossyCompressionQuality: @(quality) });
                    bool made = CGImageDestinationFinalize(to);
                    CFRelease(to);
                    CGImageRelease(flat);
                    if (made) answer(0, ticket, @{ @"image": [jpeg base64EncodedStringWithOptions:0], @"w": @(w), @"h": @(h), @"is": is });
                    else refuse(0, ticket, @"the picture couldn't be written");
                }
                CGContextRelease(on);
            } else refuse(0, ticket, @"the picture couldn't be read");
            if (cg && cg != from) CGImageRelease(cg);
            CGImageRelease(from);
        } });
    }];
}

// ---- Cookies ----

static void cookies(Driven *b, NSString *ticket, NSDictionary *d) {
    WKHTTPCookieStore *s = store_of(b.profile).httpCookieStore;
    NSArray *add = d[@"add"];
    if (!add) {
        [s getAllCookies:^(NSArray<NSHTTPCookie *> *all) {
            NSMutableArray *of = [NSMutableArray array];
            for (NSHTTPCookie *c in all) [of addObject:c.domain];
            answer(0, ticket, @{ @"domains": of });
        }];
        return;
    }
    __block int n = 0;
    n = cookies_put(s, add, ^{ answer(0, ticket, @{ @"added": @(n) }); });
}

// ---- The person's own window: its tabs are the drawing's, which does what's asked and says how they are then ----

static void in_window(Driven *b, NSString *ticket, NSString *what, uint32_t slot, NSDictionary *more, bool new) {
    NSMutableDictionary *d = [NSMutableDictionary dictionaryWithDictionary:more ?: @{}];
    d[@"id"] = @(slot);
    d[@"what"] = what;
    NSArray *one = @[ticket, @(new)];
    [b.waits addObject:one];
    tell(EVERY, @"web", d);
    // (nothing that shows came of it: it's done all the same)
    dispatch_after(dispatch_time(DISPATCH_TIME_NOW, (new ? 5 : 1) * NSEC_PER_SEC), dispatch_get_main_queue(), ^{
        if (![b.waits containsObject:one]) return;
        [b.waits removeObject:one];
        if (new) refuse(0, ticket, @"its window opened no tab"); else answer(0, ticket, nil);
    });
}
void driven_row(Driven *b, NSArray<NSDictionary *> *row, uint32_t slot) {
    NSMutableArray *new = [NSMutableArray array];
    for (NSDictionary *t in row) {
        bool had = false;
        for (NSDictionary *o in b.row) had |= [o[@"id"] isEqual:t[@"id"]];
        if (!had) [new addObject:t[@"id"]];
    }
    b.row = row;
    b.front = slot;
    for (NSArray *w in b.waits.copy) {
        if ([w[1] boolValue]) { if (!new.count) continue; answer(0, w[0], @{ @"tab": name_of([new[0] unsignedIntValue]) }); [new removeObjectAtIndex:0]; }
        else answer(0, w[0], nil);
        [b.waits removeObject:w];
    }
}

// ---- What's asked ----

// (with no window anyone sees, the Mac slows the app down: not while someone's watching)
static void watched(Driven *b, bool on) {
    static int many;
    if (b.seen == on) return;
    b.seen = on;
    many += on ? 1 : -1;
    if (many && !g_awake) g_awake = [NSProcessInfo.processInfo beginActivityWithOptions:NSActivityUserInitiatedAllowingIdleSystemSleep | NSActivityLatencyCritical reason:@"its browser is being watched"];
    else if (!many && g_awake) { [NSProcessInfo.processInfo endActivity:g_awake]; g_awake = nil; }
}

void driven_did(Driven *b, NSString *ticket, NSDictionary *d) {
    NSString *op = d[@"op"];
    bool person = !b.unseen;
    if (!g_running) g_running = [NSMutableDictionary dictionary];
    if ([op isEqual:@"now"]) return answer(0, ticket, now(b));
    if ([op isEqual:@"open"]) {
        if (person) return in_window(b, ticket, @"open", b.front, @{ @"url": d[@"url"] ?: @"about:blank", @"front": @YES }, true);
        return answer(0, ticket, @{ @"tab": name_of(open_tab(b, d[@"url"])) });
    }
    if ([op isEqual:@"size"]) {
        // (never a window of the person's: theirs, or the one of Baude's it's drawn in)
        if (!person && held(b.front).window == b.unseen) { [b.unseen setContentSize:NSMakeSize([d[@"w"] doubleValue], [d[@"h"] doubleValue])]; front(b, b.front); }
        return answer(0, ticket, nil);
    }
    if ([op isEqual:@"seen"]) {
        watched(b, [d[@"on"] boolValue]);
        return answer(0, ticket, nil);
    }
    if ([op isEqual:@"cookies"]) return cookies(b, ticket, d);
    if ([op isEqual:@"exit"]) {
        NSMutableDictionary *x = [d mutableCopy];
        x[@"profile"] = b.profile;
        return route(0, ticket, x, store_of(b.profile));
    }
    if ([op isEqual:@"reply"]) {
        NSString *which = d[@"id"];
        NSNumber *n = nil;
        NSArray *all = prompts(b);
        if (!which.length && all.count == 1) which = all[0][@"id"];
        for (NSDictionary *p in b.prompts) if ([[NSString stringWithFormat:@"prompt%@", p[@"ask"]] isEqual:which]) n = p[@"ask"];
        if (!n || !g_asks[n]) return refuse(0, ticket, @"no such prompt waiting: prompts lists them");
        uint32_t of = g_askers[n].slot;
        answered(n, d);
        if (person) tell(EVERY, @"web", @{ @"id": @(of), @"what": @"unasked", @"ask": n });
        return answer(0, ticket, nil);
    }
    uint32_t slot = slot_of(b, d[@"tab"]);
    if (!slot) return refuse(0, ticket, @"its tab's closed");
    if (person && [op isEqual:@"select"]) { if (slot == b.front) return answer(0, ticket, nil); return in_window(b, ticket, @"pick", slot, nil, false); }
    if (person && [op isEqual:@"close"]) return in_window(b, ticket, @"closed", slot, nil, false);
    if (person && [op isEqual:@"load"]) return in_window(b, ticket, @"go", slot, @{ @"url": d[@"url"] ?: @"" }, false);
    Holder *h = held(slot);
    // (the window's own drawing, not a page: the picture before it stands)
    if ([op isEqual:@"shot"] && (!h || (person && h.isHidden))) return answer(0, ticket, @{ @"same": @YES });
    if (!h) return refuse(0, ticket, @"there's no page in that tab");
    WKWebView *p = h.page;
    if ([op isEqual:@"select"]) { if (h.slot != b.front) front(b, h.slot); }
    else if ([op isEqual:@"close"]) close_tab(h);
    else if ([op isEqual:@"click"]) click(p, d);
    else if ([op isEqual:@"move"]) [p mouseMoved:mouse(p, NSEventTypeMouseMoved, [d[@"x"] doubleValue], [d[@"y"] doubleValue], 0, 0)];
    else if ([op isEqual:@"drag"]) drag(p, d[@"path"]);
    else if ([op isEqual:@"key"] || [op isEqual:@"char"]) {
        lent(h);
        NSString *why = [op isEqual:@"key"] ? key(p, d[@"name"], d[@"mods"]) : type_one(p, d[@"text"]);
        if (why) return refuse(0, ticket, why);
    }
    else if ([op isEqual:@"shot"]) return shot(ticket, p, d);
    else if ([op isEqual:@"pdf"]) {
        [p createPDFWithConfiguration:nil completionHandler:^(NSData *made, NSError *e) {
            if (!made.length) return refuse(0, ticket, e.localizedDescription ?: @"the PDF came out empty");
            if ([d[@"data"] boolValue]) return answer(0, ticket, @{ @"bytes": @(made.length), @"data": [made base64EncodedStringWithOptions:0] });
            NSError *why = nil;
            [NSFileManager.defaultManager createDirectoryAtPath:[d[@"path"] stringByDeletingLastPathComponent] withIntermediateDirectories:YES attributes:nil error:NULL];
            if (![made writeToFile:d[@"path"] options:NSDataWritingWithoutOverwriting error:&why]) return refuse(0, ticket, why.localizedDescription);
            answer(0, ticket, @{ @"bytes": @(made.length) });
        }];
        return;
    }
    else {
        if ([op isEqual:@"eval"]) {
            for (NSDictionary *q in prompts(b)) if (blocks(q[@"kind"]) && [q[@"tab"] isEqual:name_of(h.slot)]) return refuse(0, ticket, WAITS);
            g_running[ticket] = @(h.slot);
        }
        // (the shell's own: load, back, forward, reload, eval)
        NSMutableDictionary *w = [d mutableCopy];
        w[@"do"] = op;
        return page_does(0, ticket, w, h);
    }
    answer(0, ticket, nil);
}

// ---- Made, and gone ----

static Driven *g_person;
static Driven *driven_person(NSString *profile) { return profile.length && [g_person.profile isEqual:profile] ? g_person : nil; }
static bool driven_unseen(Holder *h) { return h.by.unseen != nil; }

// The lines two programs of ours say to each other. (Not by a FILE: leaving a program waits for whoever holds one's lock, and one that's read would hold it for good.)
void read_lines(int s, void (^each)(const char *at, const char *end)) {
    NSMutableData *had = [NSMutableData data];
    char *some = malloc(65536);
    for (size_t looked = 0;;) @autoreleasepool {
        ssize_t got = read(s, some, 65536);
        if (got < 0 && errno == EINTR) continue;
        if (got <= 0) break;
        [had appendBytes:some length:(size_t)got];
        const char *all = had.bytes, *at = all, *till = all + had.length;
        for (const char *from = all + looked, *end; from < till && (end = memchr(from, '\n', (size_t)(till - from))); from = at = end + 1) each(at, end);
        [had replaceBytesInRange:NSMakeRange(0, (size_t)(at - all)) withBytes:NULL length:0];
        looked = had.length;
    }
    free(some);
}

// {profile, w, h, failure: a page that couldn't be opened, scripts}; `person`: their own window's, whose tabs are told by driven_row.
Driven *driven_new(NSDictionary *d, bool person) {
    begin();
    Driven *b = [Driven new];
    b.profile = d[@"profile"] ?: @"";
    b.failure = d[@"failure"];
    b.scripts = d[@"scripts"];
    b.prompts = [NSMutableArray array];
    b.saved = [NSMutableArray array];
    b.waits = [NSMutableArray array];
    if (person) {
        b.row = @[];
        g_person = b;
        for (Holder *h in g_pages) if ([h.profile isEqual:b.profile]) h.by = b;
        return b;
    }
    NSWindow *w = [[NSWindow alloc] initWithContentRect:NSMakeRect(0, 0, [d[@"w"] doubleValue] ?: 1280, [d[@"h"] doubleValue] ?: 860) styleMask:NSWindowStyleMaskBorderless backing:NSBackingStoreBuffered defer:NO];
    w.releasedWhenClosed = NO;
    // In, where nobody sees it: WebKit draws a page in a window that's in, not one that never was.
    w.alphaValue = 0;
    w.ignoresMouseEvents = YES;
    w.hasShadow = NO;
    w.excludedFromWindowsMenu = YES;
    w.level = CGWindowLevelForKey(kCGDesktopWindowLevelKey);
    w.collectionBehavior = NSWindowCollectionBehaviorTransient | NSWindowCollectionBehaviorStationary | NSWindowCollectionBehaviorIgnoresCycle;
    [w orderWindow:NSWindowBelow relativeTo:0];
    b.unseen = w;
    return b;
}
void driven_end(Driven *b) {
    watched(b, false);
    if (b.unseen) for (Holder *h in pages_of(b)) gone(h);
    else for (Holder *h in g_pages) if (h.by == b) h.by = nil;
    if (g_person == b) g_person = nil;
    [b.unseen orderOut:nil];
    b.fronted = nil;
}
void driven_fronted(Driven *b, void (^said)(uint32_t slot)) { b.fronted = said; }
