// The app and its windows as the Mac knows them: what Blood's own shell doesn't pass on (the other mouse buttons, swipes, files dragged in, presses in
// the title's strip), the menu bar, the system's changes, where windows are, and a wait that's as long as nothing happens.
#import "native.h"
#import "side.h"
#import <Network/Network.h>
#import <objc/runtime.h>
#include <dlfcn.h>
#include <fcntl.h>
#include <signal.h>
#include <stdatomic.h>

#define HEADER 46.0
#define EV_MOVE 3
#define EV_DOWN 4
#define EV_UP 5
#define EV_KEY 7

static void lights(NSWindow *w);
@interface Seat : NSObject {
@public
    uint32_t n;
    uint64_t shell;
    double scale;
    bool placed, seen, looked, dirty;
}
@property(strong) NSWindow *window;
@property(strong) NSCursor *cursor;
@property(strong) NSArray *watching;
@end
@implementation Seat
- (void)observeValueForKeyPath:(NSString *)k ofObject:(id)o change:(NSDictionary *)c context:(void *)x { (void)k; (void)c; (void)x; lights(o); }
@end

static NSMutableArray<Seat *> *g_seats;
static NSDictionary<NSString *, id> *g_menu_words;
// When the loop next has something to do though nothing happens (ms from now), and whether it may sleep till then: nothing's moving.
static uint64_t g_sleep_ms;
static bool g_still;
static _Atomic uint64_t g_turns;
// For the tests: the longest this thread has gone without looking for what a person does since they last asked, on the clock and of its own work (µs).
static uint64_t g_back_wall, g_back_cpu, g_long_wall, g_long_cpu;
static _Atomic bool g_quitting;
// The press in the title's strip: where, whose, and whether anything there was pressable (-1: not known yet).
static NSEvent *g_strip;
static Seat *g_strip_seat;
static int g_strip_free = -1;
static bool g_strip_asked;
// A press of another button (or of the left with ⌃) that's down.
static int g_button;

static Seat *seat_of(NSWindow *w) {
    if (w) for (Seat *s in g_seats) if (s.window == w) return s;
    return nil;
}
static Seat *seat(uint32_t n) {
    for (Seat *s in g_seats) if (s->n == n) return s;
    return nil;
}
uint32_t app_front(void) {
    Seat *s = seat_of(NSApp.keyWindow) ?: seat_of(NSApp.mainWindow);
    if (!s) for (NSWindow *w in NSApp.orderedWindows) if ((s = seat_of(w))) break;
    s = s ?: g_seats.firstObject;
    return s ? s->n : 0;
}
NSWindow *window_of(uint32_t n) { return seat(n).window; }
uint32_t number_of(NSWindow *w) { Seat *s = seat_of(w); return s ? s->n : 0; }
uint64_t shell_of(uint32_t n) { Seat *s = seat(n); return s ? s->shell : 0; }

double app_scale(NSWindow *w);
double app_scale(NSWindow *w) { Seat *s = seat_of(w); return s ? s->scale : 1; }

NSView *drawing_of(NSWindow *w) {
    for (NSView *v in w.contentView.subviews) if ([v isKindOfClass:NSClassFromString(@"UiMetalView")]) return v;
    return w.contentView;
}

static uint32_t mods_of(NSEventModifierFlags f) {
    return (f & NSEventModifierFlagCommand ? 1u : 0) | (f & NSEventModifierFlagShift ? 2u : 0) | (f & NSEventModifierFlagOption ? 4u : 0) | (f & NSEventModifierFlagControl ? 8u : 0);
}

// Where in the drawing, in its own points.
static NSPoint spot(Seat *s, NSPoint in_window) {
    NSPoint p = [drawing_of(s.window) convertPoint:in_window fromView:nil];
    return NSMakePoint(p.x / s->scale, p.y / s->scale);
}

static void pointer(Seat *s, uint32_t kind, uint32_t mods, NSPoint in_window) {
    NSPoint p = spot(s, in_window);
    blood_ui_post_event(s->shell, kind, mods, llround(p.x * 16), llround(p.y * 16));
}

static NSView *hit(NSWindow *w, NSPoint p) {
    NSView *root = w.contentView.superview ?: w.contentView;
    return [root hitTest:root.superview ? [root.superview convertPoint:p fromView:nil] : p];
}

static void went(Seat *s, NSEvent *e, NSString *way, NSString *by) {
    NSPoint p = spot(s, e.locationInWindow);
    tell(s->n, @"go", @{ @"way": way, @"by": by, @"x": @(p.x), @"y": @(p.y) });
}

// Two fingers sideways, told once they've gone far enough with nothing under them to scroll: Blood's side says whether there was.
static void sideways(Seat *s, NSEvent *e) {
    static double dx, dy;
    static bool said;
    if (e.phase == NSEventPhaseBegan) { dx = dy = 0; said = false; }
    if (e.phase != NSEventPhaseChanged || said || !NSEvent.isSwipeTrackingFromScrollEventsEnabled) return;
    dx += e.scrollingDeltaX;
    dy += e.scrollingDeltaY;
    if (fabs(dx) > 90 && fabs(dx) > 4 * fabs(dy)) { said = true; went(s, e, dx > 0 ? @"back" : @"forward", @"swipe"); }
}

static void title_pressed_twice(NSWindow *w) {
    note(@"! title pressed twice");
    if (g_quiet) return;
    NSString *what = [NSUserDefaults.standardUserDefaults stringForKey:@"AppleActionOnDoubleClick"] ?: @"Maximize";
    if ([what isEqualToString:@"Minimize"]) [w performMiniaturize:nil];
    else if (![what isEqualToString:@"None"]) [w performZoom:nil];
}

static bool in_strip(Seat *s, NSEvent *e) {
    NSWindow *w = s.window;
    if (w.styleMask & NSWindowStyleMaskFullScreen) return false;
    double down = w.frame.size.height - e.locationInWindow.y, x = e.locationInWindow.x;
    if (down > HEADER * s->scale || down < 4 || x < 4 || x > w.frame.size.width - 4) return false;
    NSView *v = hit(w, e.locationInWindow);
    return !([v isKindOfClass:NSControl.class]) && !web_at(w, e.locationInWindow);
}

// True when it's been seen to and AppKit isn't to have it.
static void nested(bool on);
static bool taken(NSEvent *e) {
    NSEventType t = e.type;
    // (by its own time, which is since the Mac started: it may have waited long to be looked at)
    if (t == NSEventTypeLeftMouseDown || t == NSEventTypeRightMouseDown || t == NSEventTypeOtherMouseDown)
        native_pressed((uint64_t)((NSDate.date.timeIntervalSince1970 - (NSProcessInfo.processInfo.systemUptime - e.timestamp)) * 1000));
    if (t == NSEventTypeApplicationDefined || t == NSEventTypePeriodic) return false;
    if (t == NSEventTypeLeftMouseDown || t == NSEventTypeRightMouseDown || t == NSEventTypeOtherMouseDown || t == NSEventTypeKeyDown || t == NSEventTypeScrollWheel) native_used((uint64_t)(NSDate.date.timeIntervalSince1970 * 1000));
    Seat *s = seat_of(e.window);
    if (s && ime_takes(s.window, e)) return true;
    // (Shift+Insert is Paste: the key a Mac calls Help)
    if ((t == NSEventTypeKeyDown || t == NSEventTypeKeyUp) && e.keyCode == 114 && (e.modifierFlags & (NSEventModifierFlagShift | NSEventModifierFlagCommand | NSEventModifierFlagOption | NSEventModifierFlagControl)) == NSEventModifierFlagShift) {
        [NSApp postEvent:[NSEvent keyEventWithType:t location:e.locationInWindow modifierFlags:NSEventModifierFlagCommand timestamp:e.timestamp windowNumber:e.windowNumber context:nil characters:@"v" charactersIgnoringModifiers:@"v" isARepeat:NO keyCode:9] atStart:YES];
        return true;
    }
    if (t == NSEventTypeKeyDown && s) {
        web_back();
        // A page has the keys: its own editing is its, the rest of the ⌘ chords are the window's.
        WKWebView *page = web_focused(s.window);
        if (!page || !(e.modifierFlags & NSEventModifierFlagCommand) || web_keeps(page, e)) return false;
        NSString *c = [e charactersByApplyingModifiers:0].lowercaseString;
        for (NSMenuItem *top in NSApp.mainMenu.itemArray) if (top.submenu != nil && [top.submenu performKeyEquivalent:e]) return true;
        if (c.length) blood_ui_post_event(s->shell, EV_KEY, mods_of(e.modifierFlags) | (e.isARepeat ? 16u : 0), [c characterAtIndex:0], e.keyCode);
        return true;
    }
    if (!s) return false;
    switch (t) {
        case NSEventTypeRightMouseDown:
        case NSEventTypeOtherMouseDown: {
            if (web_at(s.window, e.locationInWindow)) return false;
            if (t == NSEventTypeOtherMouseDown && e.buttonNumber >= 3) {
                // (the window's own chords for Back and Forward)
                note(e.buttonNumber == 3 ? @"! button back" : @"! button forward");
                pointer(s, EV_MOVE, 0, e.locationInWindow);
                blood_ui_post_event(s->shell, EV_KEY, 1u | 4u, e.buttonNumber == 3 ? NSLeftArrowFunctionKey : NSRightArrowFunctionKey, 0);
                return true;
            }
            if (!s.window.isKeyWindow && !g_quiet) [s.window makeKeyAndOrderFront:nil];
            g_button = t == NSEventTypeRightMouseDown ? 1 : 2;
            pointer(s, EV_MOVE, mods_of(e.modifierFlags), e.locationInWindow);
            pointer(s, EV_DOWN, mods_of(e.modifierFlags) | (uint32_t)g_button << 16, e.locationInWindow);
            return true;
        }
        case NSEventTypeRightMouseUp:
        case NSEventTypeOtherMouseUp:
            if (!g_button) return t == NSEventTypeOtherMouseUp && !web_at(s.window, e.locationInWindow);
            pointer(s, EV_UP, mods_of(e.modifierFlags) | (uint32_t)g_button << 16, e.locationInWindow);
            g_button = 0;
            return true;
        case NSEventTypeRightMouseDragged:
        case NSEventTypeOtherMouseDragged:
            if (!g_button) return false;
            pointer(s, EV_MOVE, mods_of(e.modifierFlags), e.locationInWindow);
            return true;
        case NSEventTypeLeftMouseDown: {
            g_strip = nil;
            if (web_at(s.window, e.locationInWindow)) return false;
            if (e.modifierFlags & NSEventModifierFlagControl) {
                g_button = 1;
                pointer(s, EV_MOVE, 0, e.locationInWindow);
                pointer(s, EV_DOWN, 1u << 16, e.locationInWindow);
                return true;
            }
            if (!in_strip(s, e)) return false;
            if (e.clickCount == 2 && g_strip_free == 1 && g_strip_seat == s) { title_pressed_twice(s.window); return true; }
            if ((!NSApp.isActive || !s.window.isKeyWindow) && !g_quiet) { [NSApp activateIgnoringOtherApps:YES]; [s.window makeKeyAndOrderFront:nil]; }
            g_strip = e;
            g_strip_seat = s;
            g_strip_free = -1;
            g_strip_asked = false;
            pointer(s, EV_MOVE, mods_of(e.modifierFlags), e.locationInWindow);
            pointer(s, EV_DOWN, mods_of(e.modifierFlags), e.locationInWindow);
            return true;
        }
        case NSEventTypeLeftMouseDragged:
            if (g_button == 1) { pointer(s, EV_MOVE, 0, e.locationInWindow); return true; }
            if (g_strip && g_strip_seat == s && g_strip_free == 1) {
                NSPoint a = g_strip.locationInWindow, b = e.locationInWindow;
                if (hypot(a.x - b.x, a.y - b.y) < 2) return true;
                NSEvent *down = g_strip;
                g_strip = nil;
                pointer(s, EV_UP, 0, a);
                note(@"! window dragged");
                if (g_quiet) return true;
                nested(true);
                [s.window performWindowDragWithEvent:down];
                return true;
            }
            return false;
        case NSEventTypeLeftMouseUp:
            g_strip = nil;
            if (g_button == 1) { g_button = 0; pointer(s, EV_UP, 1u << 16, e.locationInWindow); return true; }
            return false;
        case NSEventTypeSwipe:
            if (web_at(s.window, e.locationInWindow)) return false;
            if (e.deltaX != 0) went(s, e, e.deltaX > 0 ? @"back" : @"forward", @"swipe");
            return true;
        case NSEventTypeScrollWheel:
            if (!web_at(s.window, e.locationInWindow)) sideways(s, e);
            return false;
        default: return false;
    }
}

// ---- AppKit's own loops ----

// Our loop has been round since AppKit's last stopped for it; when it wants to be round again though nothing happens.
static bool g_round;
static double g_due;
static NSEvent *g_event;
static double seconds(void) { return clock_gettime_nsec_np(CLOCK_UPTIME_RAW) / 1e9; }

// While a loop of AppKit's may be going: ours has its turn for what moves, what's come in and what's due.
static CFRunLoopTimerRef g_pulse;
static bool g_nested, g_waits;
static double g_sized;
static void nested(bool on) {
    if (g_headless || (!on && !g_nested)) return;
    g_nested = on;
    if (on) g_sized = seconds();
    if (!g_pulse) {
        g_pulse = CFRunLoopTimerCreateWithHandler(NULL, 1e12, 0.004, 0, 0, ^(CFRunLoopTimerRef t) {
            (void)t;
            if (!side_there()) return;
            // (one that began while an event was waited for, and is over: only that it's quiet says so, and the wait is ended)
            if (g_waits && seconds() - g_sized > 0.3 && [NSRunLoop.currentRunLoop.currentMode isEqualToString:NSDefaultRunLoopMode]) {
                nested(false);
                [NSApp postEvent:[NSEvent otherEventWithType:NSEventTypeApplicationDefined location:NSZeroPoint modifierFlags:0 timestamp:0 windowNumber:0 context:nil subtype:0 data1:0 data2:0] atStart:NO];
                return;
            }
            if (!g_still || waking() || seconds() >= g_due) side_yield();
        });
        CFRunLoopAddTimer(CFRunLoopGetMain(), g_pulse, kCFRunLoopCommonModes);
    }
    CFRunLoopTimerSetNextFireDate(g_pulse, on ? CFAbsoluteTimeGetCurrent() + 0.008 : 1e12);
}
// A window has a new size: the frame for it, now.
static uint32_t g_drawn_w, g_drawn_h, g_drawn_window;
static uint64_t g_sizes, g_late, g_size_long, g_size_all, g_size_best = ~0ull;
static void sized(Seat *s) {
    if (!side_there()) return;
    uint64_t from = clock_gettime_nsec_np(CLOCK_THREAD_CPUTIME_ID);
    NSSize now = drawing_of(s.window).bounds.size;
    uint32_t w = lround(now.width / s->scale * 16), h = lround(now.height / s->scale * 16);
    nested(true);
    g_drawn_window = 0;
    bool drawn = false;
    // (a turn that was under way when it changed doesn't know of it yet)
    for (int n = 0; n < 4 && !drawn; n++) {
        side_yield();
        drawn = g_drawn_window == s->n && abs((int)(g_drawn_w - w)) <= 16 && abs((int)(g_drawn_h - h)) <= 16;
    }
    uint64_t took = (clock_gettime_nsec_np(CLOCK_THREAD_CPUTIME_ID) - from) / 1000;
    g_sizes++;
    g_late += !drawn;
    g_size_all += took;
    g_size_long = MAX(g_size_long, took);
    g_size_best = MIN(g_size_best, took);
}
// A frame of this size, in sixteenths of a point, was drawn.
void native_drawn(uint32_t window, uint32_t w, uint32_t h) { g_drawn_window = window; g_drawn_w = w; g_drawn_h = h; }
// Since last asked: sizes a window went through inside a loop of AppKit's, those with no frame of their own, µs of this thread's work for all, for the longest and the shortest.
uint64_t native_sizes(uint32_t which) {
    uint64_t *all[] = { &g_sizes, &g_late, &g_size_all, &g_size_long, &g_size_best }, was = *all[which % 5];
    *all[which % 5] = which == 4 ? ~0ull : 0;
    return was;
}
// Something that may run a loop of its own, from where nothing waits for it.
static void later(void (^what)(void)) {
    CFRunLoopPerformBlock(CFRunLoopGetMain(), kCFRunLoopCommonModes, ^{ nested(true); what(); });
    CFRunLoopWakeUp(CFRunLoopGetMain());
}

@interface BaudeApp : NSApplication
@end
@implementation BaudeApp
- (NSEvent *)nextEventMatchingMask:(NSEventMask)mask untilDate:(NSDate *)until inMode:(NSRunLoopMode)mode dequeue:(BOOL)dequeue {
    // (AppKit's own loops, while a menu's open or a window's resized, ask here too: theirs are left alone)
    if (side_there() || mask != NSEventMaskAny || !dequeue || mode != NSDefaultRunLoopMode) return [super nextEventMatchingMask:mask untilDate:until inMode:mode dequeue:dequeue];
    if (side_busy()) {
        // In the middle of a loop of AppKit's: it goes on once our own has been round.
        if (!g_round) return nil;
        if (until.timeIntervalSinceNow > 0) atomic_fetch_add(&g_turns, 1);
        g_due = seconds() + (g_still ? g_sleep_ms / 1000.0 : 0);
        g_round = false;
        if (!side_resume()) return nil;
        nested(false);
        NSEvent *late = g_event;
        g_event = nil;
        return late;
    }
    NSTimeInterval wait = until.timeIntervalSinceNow;
    // Blood wakes 60 times a second with two windows open. When nothing's moving, it's news or a person that wakes it.
    if (wait > 0 && g_still && g_sleep_ms / 1000.0 > wait) until = [NSDate dateWithTimeIntervalSinceNow:g_sleep_ms / 1000.0];
    if (wait > 0) atomic_fetch_add(&g_turns, 1);
    if (g_back_wall) {
        g_long_wall = MAX(g_long_wall, clock_gettime_nsec_np(CLOCK_UPTIME_RAW) - g_back_wall);
        g_long_cpu = MAX(g_long_cpu, clock_gettime_nsec_np(CLOCK_THREAD_CPUTIME_ID) - g_back_cpu);
    }
    for (Seat *s in g_seats) if (s.cursor && s.window.isKeyWindow && NSPointInRect(NSEvent.mouseLocation, s.window.frame)) [s.cursor set];
    g_round = false;
    g_due = seconds() + MAX(0, MIN(until.timeIntervalSinceNow, 3600));
    g_waits = true;
    bool over = side_run(^{
        NSEvent *e = [super nextEventMatchingMask:mask untilDate:until inMode:mode dequeue:YES];
        while (e && taken(e)) e = [super nextEventMatchingMask:mask untilDate:NSDate.distantPast inMode:mode dequeue:YES];
        g_event = e;
    });
    g_back_wall = clock_gettime_nsec_np(CLOCK_UPTIME_RAW);
    g_back_cpu = clock_gettime_nsec_np(CLOCK_THREAD_CPUTIME_ID);
    if (!over) return nil;
    nested(false);
    NSEvent *e = g_event;
    g_event = nil;
    return e;
}
- (void)sendEvent:(NSEvent *)e {
    if (side_there() || side_busy()) return [super sendEvent:e];
    g_due = seconds() + (g_still ? g_sleep_ms / 1000.0 : 0);
    g_round = false;
    g_waits = false;
    nested(true);
    if (side_run(^{ [super sendEvent:e]; })) nested(false);
}
- (void)updateWindows { if (side_there()) [super updateWindows]; else if (!side_busy()) side_run(^{ [super updateWindows]; }); }
// (Blood has a bar of its own; and with none as it starts, AppKit leaves loading what it adds to Edit, a fifth of a second, till there is one)
- (void)setMainMenu:(NSMenu *)menu { if ([menu isKindOfClass:NSClassFromString(@"BaudeMenu")]) [super setMainMenu:menu]; }
// (never AppKit's own: that ends the program where it stands, with what's typed not written down)
- (void)terminate:(id)sender { (void)sender; app_quits(); }
- (void)activateIgnoringOtherApps:(BOOL)flag { if (!g_quiet) [super activateIgnoringOtherApps:flag]; }
- (BOOL)setActivationPolicy:(NSApplicationActivationPolicy)policy { return [super setActivationPolicy:g_quiet ? NSApplicationActivationPolicyProhibited : policy]; }
- (void)quit:(id)sender { (void)sender; app_quits(); }
- (void)cmdQuit:(id)sender { (void)sender; }
- (void)chosen:(NSMenuItem *)item {
    Seat *s = seat_of(self.keyWindow) ?: g_seats.firstObject;
    if (!s) return;
    if (item.keyEquivalent.length) {
        // As if its keys had been pressed: one way for both.
        blood_ui_post_event(s->shell, EV_KEY, mods_of(item.keyEquivalentModifierMask), [item.keyEquivalent.lowercaseString characterAtIndex:0], 0);
        [NSApp postEvent:[NSEvent otherEventWithType:NSEventTypeApplicationDefined location:NSZeroPoint modifierFlags:0 timestamp:0 windowNumber:0 context:nil subtype:0 data1:0 data2:0] atStart:NO];
    } else tell(s->n, @"menu", @{ @"id": item.representedObject ?: @"" });
}
@end

// ---- The menu bar ----

// The keys in it are shown, and are the window's to answer; only the Mac's own (Quit, Hide, Minimise, full screen) are answered here.
@interface BaudeMenu : NSMenu
@end
@implementation BaudeMenu
- (BOOL)performKeyEquivalent:(NSEvent *)e {
    NSString *c = [e charactersByApplyingModifiers:0].lowercaseString;
    NSEventModifierFlags all = NSEventModifierFlagCommand | NSEventModifierFlagShift | NSEventModifierFlagOption | NSEventModifierFlagControl;
    // (the window the key came to: a page that left it alone gives it back with that)
    WKWebView *page = web_focused(e.window ?: NSApp.keyWindow);
    // A page may handle the chord itself. WebKit sends it back through the bar if it did not.
    if (page && self == NSApp.mainMenu && web_keeps(page, e) && [page performKeyEquivalent:e]) return YES;
    for (NSMenuItem *i in self.itemArray) {
        if (page && [i.submenu isKindOfClass:BaudeMenu.class] && [i.submenu performKeyEquivalent:e]) return YES;
        if (!i.keyEquivalent.length || !i.action || i.action == @selector(chosen:)) continue;
        if (![c isEqualToString:i.keyEquivalent.lowercaseString] || (e.modifierFlags & all) != i.keyEquivalentModifierMask) continue;
        // (undo, copy, paste: Blood's fields answer those themselves; a page is answered through the menu)
        if (i.tag == 2 && !page) continue;
        if (i.tag == 2) [NSApp sendAction:i.action to:page from:i];
        else if (side_there()) [NSApp sendAction:i.action to:i.target from:i]; else later(^{ [NSApp sendAction:i.action to:i.target from:i]; });
        return YES;
    }
    return NO;
}
@end

static NSEventModifierFlags flags_of(NSString *chord, NSString **key) {
    NSEventModifierFlags f = 0;
    NSArray *parts = [chord componentsSeparatedByString:@"+"];
    for (NSString *p in parts) {
        if ([p isEqualToString:@"cmd"]) f |= NSEventModifierFlagCommand;
        else if ([p isEqualToString:@"shift"]) f |= NSEventModifierFlagShift;
        else if ([p isEqualToString:@"opt"]) f |= NSEventModifierFlagOption;
        else if ([p isEqualToString:@"ctrl"]) f |= NSEventModifierFlagControl;
        else if ([p isEqualToString:@"plus"]) *key = @"+";
        else if ([p isEqualToString:@"enter"]) *key = @"\r";
        else if (p.length) *key = p;
    }
    return f;
}

// The bar, once there's a window under it.
static NSMenu *g_bar;
static void show_bar(void) {
    dispatch_after(dispatch_time(DISPATCH_TIME_NOW, 100 * NSEC_PER_MSEC), dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{
        // (what takes the time is Writing Tools: loaded here, off the drawing's thread)
        if (@available(macOS 15.2, *)) (void)NSWritingToolsCoordinator.isWritingToolsAvailable;
        dispatch_async(dispatch_get_main_queue(), ^{
            NSApp.mainMenu = g_bar;
            for (NSMenuItem *m in g_bar.itemArray) {
                NSMutableArray *names = [NSMutableArray array];
                for (NSMenuItem *i in m.submenu.itemArray) if (i.title.length) [names addObject:[NSString stringWithFormat:@"%@%@%@", i.title, i.hidden ? @" (hidden)" : @"", i.alternate ? @" (other)" : @""]];
                note([NSString stringWithFormat:@"! menu %@: %@", m.submenu.title, [names componentsJoinedByString:@", "]]);
            }
        });
        wake();
    });
}

// [{title, items: [{title, id?, key?, act?: one of the Mac's own, tag?}]}]; {} is a line.
void native_menus(const uint8_t *p, size_t n) {
    if (g_headless) return;
    @autoreleasepool {
        NSArray *all = [NSJSONSerialization JSONObjectWithData:[NSData dataWithBytes:p length:n] options:0 error:nil];
        NSDictionary *own = @{ @"about": @"orderFrontStandardAboutPanel:", @"hide": @"hide:", @"others": @"hideOtherApplications:", @"unhide": @"unhideAllApplications:", @"quit": @"quit:",
                               @"undo": @"undo:", @"redo": @"redo:", @"cut": @"cut:", @"copy": @"copy:", @"paste": @"paste:", @"all": @"selectAll:", @"full": @"toggleFullScreen:",
                               @"small": @"performMiniaturize:", @"zoom": @"performZoom:", @"front": @"arrangeInFront:" };
        NSSet *editing = [NSSet setWithArray:@[@"undo", @"redo", @"cut", @"copy", @"paste", @"all"]];
        BaudeMenu *bar = [BaudeMenu new];
        for (NSDictionary *m in all) {
            BaudeMenu *menu = [[BaudeMenu alloc] initWithTitle:m[@"title"] ?: @""];
            menu.autoenablesItems = NO;
            for (NSDictionary *i in m[@"items"]) {
                if (!i.count) { [menu addItem:NSMenuItem.separatorItem]; continue; }
                NSString *key = @"", *act = i[@"act"];
                NSEventModifierFlags f = flags_of(i[@"key"] ?: @"", &key);
                NSMenuItem *item = [[NSMenuItem alloc] initWithTitle:i[@"title"] ?: @"" action:act ? NSSelectorFromString(own[act]) : @selector(chosen:) keyEquivalent:key];
                item.keyEquivalentModifierMask = f;
                item.representedObject = i[@"id"];
                if ([act isEqualToString:@"services"]) { item.action = nil; item.submenu = [NSMenu new]; NSApp.servicesMenu = item.submenu; }
                if ([act isEqualToString:@"quit"] || [act isEqualToString:@"about"] || !act) item.target = NSApp;
                if ([editing containsObject:act ?: @""]) {
                    item.tag = 2;
                    // Pressed in the menu with no page in front of it: the window's own keys do it.
                    if (!act) item.target = NSApp;
                }
                [menu addItem:item];
            }
            NSMenuItem *top = [NSMenuItem new];
            top.submenu = menu;
            [bar addItem:top];
            if ([m[@"id"] isEqualToString:@"window"]) NSApp.windowsMenu = menu;
            if ([m[@"id"] isEqualToString:@"help"]) NSApp.helpMenu = menu;
        }
        g_bar = bar;
        if (g_seats.count) show_bar();
    }
}

// Undo, Copy and the rest chosen in the menu while the drawing has the keys: its own, by their chord.
static void edits(id self, SEL which, id sender) {
    (void)sender;
    Seat *s = seat_of([(NSView *)self window]);
    if (!s) return;
    NSString *n = NSStringFromSelector(which);
    NSDictionary *keys = @{ @"undo:": @"z", @"redo:": @"z", @"cut:": @"x", @"copy:": @"c", @"paste:": @"v", @"selectAll:": @"a" };
    blood_ui_post_event(s->shell, EV_KEY, 1u | ([n isEqualToString:@"redo:"] ? 2u : 0), [keys[n] characterAtIndex:0], 0);
}

// ---- Files dragged in ----

static NSArray *dragged(id<NSDraggingInfo> info) {
    NSMutableArray *out = [NSMutableArray array];
    for (NSURL *u in [info.draggingPasteboard readObjectsForClasses:@[NSURL.class] options:@{ NSPasteboardURLReadingFileURLsOnlyKey: @YES }]) if (u.path) [out addObject:about_file(u.path)];
    return out;
}
static void told_files(NSView *v, id<NSDraggingInfo> info, NSString *what, NSArray *files) {
    Seat *s = seat_of(v.window);
    if (!s) return;
    NSPoint p = info ? spot(s, info.draggingLocation) : NSZeroPoint;
    tell(s->n, @"files", @{ @"window": @(s->n), @"do": what, @"x": @(p.x), @"y": @(p.y), @"files": files ?: @[] });
}
static NSDragOperation drag_in(NSView *self, SEL _c, id<NSDraggingInfo> info) {
    (void)_c;
    NSArray *f = dragged(info);
    objc_setAssociatedObject(self, "files", f, OBJC_ASSOCIATION_RETAIN);
    if (f.count) told_files(self, info, @"over", f);
    return f.count ? NSDragOperationCopy : NSDragOperationNone;
}
static NSDragOperation drag_on(NSView *self, SEL _c, id<NSDraggingInfo> info) {
    (void)_c;
    static NSPoint last;
    NSArray *f = objc_getAssociatedObject(self, "files");
    if (!f.count) return NSDragOperationNone;
    if (!NSEqualPoints(last, info.draggingLocation)) { last = info.draggingLocation; told_files(self, info, @"over", f); }
    return NSDragOperationCopy;
}
static void drag_out(NSView *self, SEL _c, id info) { (void)_c; (void)info; told_files(self, nil, @"leave", nil); }
static BOOL drag_done(NSView *self, SEL _c, id<NSDraggingInfo> info) {
    (void)_c;
    NSArray *f = dragged(info);
    told_files(self, info, @"drop", f);
    if (f.count && !g_quiet) { [NSApp activateIgnoringOtherApps:YES]; [self.window makeKeyAndOrderFront:nil]; }
    return f.count > 0;
}

// ---- Windows ----

// The three buttons where Baude's header has them: 19 in, 16 down, in a strip as tall as it.
static void lights(NSWindow *w) {
    if (w.styleMask & NSWindowStyleMaskFullScreen) return;
    NSButton *c = [w standardWindowButton:NSWindowCloseButton], *m = [w standardWindowButton:NSWindowMiniaturizeButton], *z = [w standardWindowButton:NSWindowZoomButton];
    NSView *strip = c.superview.superview;
    if (!strip || !m || !z) return;
    // (a new title has AppKit put them back where it likes them the next time it lays its strip out: that first, then ours)
    [strip layoutSubtreeIfNeeded];
    NSRect r = NSMakeRect(0, w.frame.size.height - HEADER, w.frame.size.width, HEADER);
    if (!NSEqualRects(strip.frame, r)) strip.frame = r;
    double step = m.frame.origin.x - c.frame.origin.x;
    if (step < 8) step = 20;
    double y = c.superview.frame.size.height - 16 - c.frame.size.height;
    NSButton *all[3] = { c, m, z };
    for (int i = 0; i < 3; i++) {
        NSPoint p = NSMakePoint(19 + i * step, y);
        if (!NSEqualPoints(all[i].frame.origin, p)) [all[i] setFrameOrigin:p];
    }
}

static NSDictionary *frame_of(NSWindow *w) {
    NSRect r = w.frame;
    bool full = (w.styleMask & NSWindowStyleMaskFullScreen) != 0;
    return @{ @"x": @(llround(r.origin.x)), @"y": @(llround(r.origin.y)), @"w": @(llround(r.size.width)), @"h": @(llround(r.size.height)), @"full": @(full), @"zoomed": @((bool)(!full && w.isZoomed)) };
}

// Which window is being looked at: the one with the keys, of the app in front. A test's are always.
static void looked(void) {
    if (g_quiet) return;
    for (Seat *s in g_seats) {
        bool on = NSApp.isActive && s.window.isKeyWindow;
        if (on != s->looked) { s->looked = on; tell(s->n, @"looked", @{ @"on": on ? @YES : @NO }); }
    }
}

static void moved(Seat *s) {
    if (s->dirty || !s->placed) return;
    s->dirty = true;
    // (once it's settled: a drag says a hundred of them)
    dispatch_after(dispatch_time(DISPATCH_TIME_NOW, 400 * NSEC_PER_MSEC), dispatch_get_main_queue(), ^{
        s->dirty = false;
        if (s.window && [g_seats containsObject:s] && !s.window.isMiniaturized) tell(s->n, @"frame", frame_of(s.window));
    });
}

// Core Animation keeps up to three pictures the size of the window for each layer Metal draws in, 21 MB each on a full screen, for as
// long as it's open. One out of sight for a while keeps the one last shown, for Mission Control and its return; the first frames
// after it's seen again make the others. (Rust's gpui-kit/src/spare_surfaces.rs)
#define HIDDEN_FOR (5 * NSEC_PER_SEC)
static void drop_spares(CALayer *l) {
    if ([l isKindOfClass:CAMetalLayer.class]) {
        CAMetalLayer *m = (CAMetalLayer *)l;
        CGSize size = m.drawableSize;
        if (size.width <= 1 || size.height <= 1) return;
        // It lets go of pictures of another size only as it hands one out: one of a point is taken, and never shown.
        m.drawableSize = CGSizeMake(1, 1);
        @autoreleasepool { (void)[m nextDrawable]; }
        m.drawableSize = size;
        return;
    }
    for (CALayer *k in l.sublayers.copy) drop_spares(k);
}

void app_window(uint64_t shell, uint32_t n) {
    if (g_headless) return;
    NSWindow *w = (__bridge NSWindow *)blood_mac_nswindow(shell);
    if (!w || seat(n)) return;
    Seat *s = [Seat new];
    s->n = n;
    s->shell = shell;
    s->scale = 1;
    s->looked = true;
    s.window = w;
    [g_seats addObject:s];
    w.tabbingMode = NSWindowTabbingModeDisallowed;
    w.animationBehavior = NSWindowAnimationBehaviorDocumentWindow;
    NSView *v = drawing_of(w);
    static dispatch_once_t once;
    dispatch_once(&once, ^{
        Class c = v.class;
        class_addMethod(c, @selector(draggingEntered:), (IMP)drag_in, "Q@:@");
        class_addMethod(c, @selector(draggingUpdated:), (IMP)drag_on, "Q@:@");
        class_addMethod(c, @selector(draggingExited:), (IMP)drag_out, "v@:@");
        class_addMethod(c, @selector(performDragOperation:), (IMP)drag_done, "c@:@");
        for (NSString *e in @[@"undo:", @"redo:", @"cut:", @"copy:", @"paste:", @"selectAll:"]) class_addMethod(c, NSSelectorFromString(e), (IMP)edits, "v@:@");
    });
    [v registerForDraggedTypes:@[NSPasteboardTypeFileURL]];
    lights(w);
    if (g_seats.count == 1 && !NSApp.mainMenu) show_bar();
    NSNotificationCenter *c = NSNotificationCenter.defaultCenter;
    __weak Seat *weak = s;
    NSMutableArray *watching = [NSMutableArray array];
    void (^on)(NSNotificationName, void (^)(Seat *)) = ^(NSNotificationName name, void (^f)(Seat *)) {
        [watching addObject:[c addObserverForName:name object:w queue:nil usingBlock:^(NSNotification *x) { (void)x; Seat *me = weak; if (me) f(me); }]];
    };
    on(NSWindowDidResizeNotification, ^(Seat *me) { lights(me.window); moved(me); sized(me); });
    on(NSWindowDidMoveNotification, ^(Seat *me) { moved(me); });
    on(NSWindowDidExitFullScreenNotification, ^(Seat *me) { lights(me.window); moved(me); });
    on(NSWindowDidEnterFullScreenNotification, ^(Seat *me) { moved(me); });
    on(NSWindowDidBecomeKeyNotification, ^(Seat *me) { lights(me.window); looked(); });
    on(NSWindowDidResignKeyNotification, ^(Seat *me) { (void)me; looked(); });
    on(NSWindowDidChangeOcclusionStateNotification, ^(Seat *me) {
        bool seen = (me.window.occlusionState & NSWindowOcclusionStateVisible) != 0;
        if (seen != me->seen) { me->seen = seen; tell(me->n, @"seen", @{ @"on": @(seen) }); }
        if (!seen) dispatch_after(dispatch_time(DISPATCH_TIME_NOW, HIDDEN_FOR), dispatch_get_main_queue(), ^{
            if (weak && !(weak.window.occlusionState & NSWindowOcclusionStateVisible)) drop_spares(weak.window.contentView.layer);
        });
    });
    s.watching = watching;
    [w addObserver:s forKeyPath:@"title" options:0 context:NULL];
}

void app_forget(uint32_t n) {
    Seat *s = seat(n);
    if (!s) return;
    for (id x in s.watching) [NSNotificationCenter.defaultCenter removeObserver:x];
    s.watching = nil;
    [s.window removeObserver:s forKeyPath:@"title"];
    if (g_strip_seat == s) { g_strip = nil; g_strip_seat = nil; }
    [g_seats removeObject:s];
}

// Where it was left, if a screen's still there; else in the middle, and never over another of ours exactly.
void native_place(uint32_t n, int32_t x, int32_t y, int32_t width, int32_t height, uint32_t how) {
    // (1: it filled the screen, 2: it was zoomed)
    bool full = how & 1, zoomed = how & 2;
    Seat *s = seat(n);
    if (!s) return;
    @autoreleasepool {
        NSWindow *w = s.window;
        if (width > 0 && height > 0) {
            NSRect r = NSMakeRect(x, y, width, height);
            NSScreen *on = nil;
            double most = 0;
            for (NSScreen *c in NSScreen.screens) {
                NSRect both = NSIntersectionRect(c.visibleFrame, r);
                if (both.size.width * both.size.height > most) { most = both.size.width * both.size.height; on = c; }
            }
            NSRect room = (on ?: NSScreen.mainScreen).visibleFrame;
            r.size.width = MIN(r.size.width, room.size.width);
            r.size.height = MIN(r.size.height, room.size.height);
            // (a corner of it left on a screen isn't enough to take hold of: brought back in)
            if (most < 0.25 * r.size.width * r.size.height) {
                r.origin.x = MIN(MAX(r.origin.x, room.origin.x), NSMaxX(room) - r.size.width);
                r.origin.y = MIN(MAX(r.origin.y, room.origin.y), NSMaxY(room) - r.size.height);
            }
            [w setFrame:r display:NO];
            // (from there: a second press of the green button has it that size again)
            if (zoomed && !w.isZoomed) [w zoom:nil];
        } else {
            for (Seat *o in g_seats) if (o != s && NSEqualPoints(o.window.frame.origin, w.frame.origin)) [w setFrameOrigin:NSMakePoint(w.frame.origin.x + 28, w.frame.origin.y - 28)];
        }
        lights(w);
        s->placed = true;
        moved(s);
        dispatch_async(dispatch_get_main_queue(), ^{ looked(); });
        if (g_quiet) {
            // There, so it draws as any other, and nobody can tell.
            w.alphaValue = 0;
            w.ignoresMouseEvents = YES;
            w.level = kCGDesktopWindowLevel - 1;
            w.collectionBehavior = NSWindowCollectionBehaviorTransient | NSWindowCollectionBehaviorIgnoresCycle;
            [w orderFrontRegardless];
        } else if (full) later(^{ if (!(w.styleMask & NSWindowStyleMaskFullScreen)) [w toggleFullScreen:nil]; });
    }
}

static NSCursor *cursor_named(NSString *n) {
    NSDictionary *all = @{ @"grab": NSCursor.openHandCursor, @"grabbing": NSCursor.closedHandCursor, @"move": NSCursor.openHandCursor, @"crosshair": NSCursor.crosshairCursor, @"pointer": NSCursor.pointingHandCursor,
                           @"text": NSCursor.IBeamCursor, @"not-allowed": NSCursor.operationNotAllowedCursor, @"copy": NSCursor.dragCopyCursor, @"alias": NSCursor.dragLinkCursor,
                           @"ew-resize": NSCursor.resizeLeftRightCursor, @"col-resize": NSCursor.resizeLeftRightCursor, @"ns-resize": NSCursor.resizeUpDownCursor, @"row-resize": NSCursor.resizeUpDownCursor,
                           @"vertical-text": NSCursor.IBeamCursorForVerticalLayout, @"default": NSCursor.arrowCursor };
    if (@available(macOS 15.0, *)) {
        if ([n isEqualToString:@"nwse-resize"]) return [NSCursor frameResizeCursorFromPosition:NSCursorFrameResizePositionTopLeft inDirections:NSCursorFrameResizeDirectionsAll];
        if ([n isEqualToString:@"nesw-resize"]) return [NSCursor frameResizeCursorFromPosition:NSCursorFrameResizePositionTopRight inDirections:NSCursorFrameResizeDirectionsAll];
        if ([n isEqualToString:@"zoom-in"]) return NSCursor.zoomInCursor;
        if ([n isEqualToString:@"zoom-out"]) return NSCursor.zoomOutCursor;
    }
    return all[n];
}

void app_look(uint32_t window, NSString *key, NSDictionary *d) {
    if ([d[@"front"] boolValue]) note([NSString stringWithFormat:@"! front %u", window]);
    Seat *s = seat(window);
    NSWindow *w = s.window;
    if (w) {
        if (d[@"title"]) w.title = d[@"title"];
        if (d[@"scale"]) s->scale = MAX(0.25, [d[@"scale"] doubleValue]);
        if (d[@"cursor"]) {
            s.cursor = cursor_named(d[@"cursor"]);
            if (!s.cursor) [NSCursor.arrowCursor set];
        }
        bool full = (w.styleMask & NSWindowStyleMaskFullScreen) != 0;
        if (d[@"full"] && [d[@"full"] boolValue] != full && !g_quiet) later(^{ [w toggleFullScreen:nil]; });
        if (d[@"zoomed"] && [d[@"zoomed"] boolValue] != w.isZoomed) later(^{ [w zoom:nil]; });
        if (d[@"small"]) { if ([d[@"small"] boolValue]) [w miniaturize:nil]; else [w deminiaturize:nil]; }
        if ([d[@"front"] boolValue] && !g_quiet) {
            if (w.isMiniaturized) [w deminiaturize:nil];
            [NSApp activateIgnoringOtherApps:YES];
            [w makeKeyAndOrderFront:nil];
        }
    }
    answer(window, key, nil);
}

@interface Carried : NSObject
@property(strong) NSPasteboard *draggingPasteboard;
@property NSPoint draggingLocation;
@end
@implementation Carried
@end

// For the tests: what the window server would send, to this app's own queue only: no pointer moves and nobody else hears.
// {kind: loop (AppKit's own, for so many ms), light (the red, yellow or green one at x, y), screen (its scale's another), minimised (said to be), zoom (the green one's), showing (which windows are, noted), down, up, drag, move, key, scroll, files (paths carried in, over and let go); x, y in the drawing; button, clicks, mods; chars, code; dx, dy, phase}
void app_pretend(uint32_t window, NSDictionary *d) {
    Seat *s = seat(window);
    if (g_headless || !s) return;
    NSWindow *w = s.window;
    NSView *v = drawing_of(w);
    NSPoint p = [v convertPoint:NSMakePoint([d[@"x"] doubleValue] * s->scale, [d[@"y"] doubleValue] * s->scale) toView:nil];
    NSString *kind = d[@"kind"];
    if ([kind isEqualToString:@"showing"]) {
        NSMutableArray *all = [NSMutableArray array];
        for (Seat *s in g_seats) [all addObject:[NSString stringWithFormat:@"%u %@", s->n, s.window.isVisible ? @"yes" : @"no"]];
        return note([@"! showing " stringByAppendingString:[all componentsJoinedByString:@", "]]);
    }
    if ([kind isEqualToString:@"over"]) {
        // (what lies over what in the window, the topmost last: a web page is a view of the Mac's, and what the app draws over one is another)
        NSMutableArray *all = [NSMutableArray array];
        for (NSView *x in w.contentView.subviews) if (!x.isHidden) [all addObject:x.className];
        return note([@"! over " stringByAppendingString:[all componentsJoinedByString:@" "]]);
    }
    if ([kind isEqualToString:@"screen"]) {
        // (as carried to a screen of another scale: there's only the one here)
        CGFloat scale = [d[@"scale"] doubleValue];
        method_setImplementation(class_getInstanceMethod(NSWindow.class, @selector(backingScaleFactor)), imp_implementationWithBlock(^CGFloat(NSWindow *me) { (void)me; return scale; }));
        return [v viewDidChangeBackingProperties];
    }
    if ([kind isEqualToString:@"zoom"]) return [w zoom:nil];
    if ([kind isEqualToString:@"move"]) return [w setFrameOrigin:NSMakePoint(w.frame.origin.x + [d[@"dx"] doubleValue], w.frame.origin.y + [d[@"dy"] doubleValue])];
    if ([kind isEqualToString:@"minimised"]) {
        // (only said to be: one that was would stand in the person's Dock)
        __block bool small = true;
        method_setImplementation(class_getInstanceMethod(NSWindow.class, @selector(isMiniaturized)), imp_implementationWithBlock(^BOOL(NSWindow *me) { (void)me; return small; }));
        method_setImplementation(class_getInstanceMethod(NSWindow.class, @selector(isVisible)), imp_implementationWithBlock(^BOOL(NSWindow *me) { (void)me; return !small; }));
        method_setImplementation(class_getInstanceMethod(NSWindow.class, @selector(deminiaturize:)), imp_implementationWithBlock(^(NSWindow *me, id from) { (void)me; (void)from; small = false; note(@"! back from the Dock"); }));
        return;
    }
    if ([kind isEqualToString:@"loop"]) {
        // (as a menu held open: a loop of its own, in the mode menus are followed in)
        NSTimeInterval end = NSProcessInfo.processInfo.systemUptime + [d[@"ms"] doubleValue] / 1000;
        return later(^{
            while (NSProcessInfo.processInfo.systemUptime < end)
                [NSApp nextEventMatchingMask:NSEventMaskLeftMouseUp untilDate:[NSDate dateWithTimeIntervalSinceNow:0.05] inMode:NSEventTrackingRunLoopMode dequeue:YES];
            note(@"! loop over");
        });
    }
    uint32_t m = [d[@"mods"] unsignedIntValue];
    NSEventModifierFlags f = (m & 1 ? NSEventModifierFlagCommand : 0) | (m & 2 ? NSEventModifierFlagShift : 0) | (m & 4 ? NSEventModifierFlagOption : 0) | (m & 8 ? NSEventModifierFlagControl : 0);
    NSTimeInterval now = NSProcessInfo.processInfo.systemUptime;
    if ([kind isEqualToString:@"light"]) {
        // (the window's own button there, by its own click: a window that's clear and takes no presses doesn't follow one)
        NSView *b = hit(w, p);
        if (![b isKindOfClass:NSButton.class] || ![(NSButton *)b isEnabled]) return note([NSString stringWithFormat:@"! no button there but %@", b.className]);
        return later(^{ [(NSButton *)b performClick:nil]; });
    }
    if ([kind isEqualToString:@"files"]) {
        Carried *c = [Carried new];
        c.draggingPasteboard = [NSPasteboard pasteboardWithUniqueName];
        c.draggingLocation = p;
        NSMutableArray *urls = [NSMutableArray array];
        for (NSString *f in d[@"paths"]) [urls addObject:[NSURL fileURLWithPath:f]];
        [c.draggingPasteboard writeObjects:urls];
        id<NSDraggingInfo> info = (id)c;
        if ([v draggingEntered:info] == NSDragOperationNone) note(@"! not taken");
        [v draggingUpdated:info];
        [v performDragOperation:info];
        [c.draggingPasteboard releaseGlobally];
        return;
    }
    if ([kind isEqualToString:@"key"]) {
        NSString *c = d[@"chars"] ?: @"";
        for (NSNumber *t in @[@(NSEventTypeKeyDown), @(NSEventTypeKeyUp)])
            [NSApp postEvent:[NSEvent keyEventWithType:t.unsignedIntegerValue location:NSZeroPoint modifierFlags:f timestamp:now windowNumber:w.windowNumber context:nil
                                          characters:c charactersIgnoringModifiers:c isARepeat:NO keyCode:[d[@"code"] unsignedShortValue]] atStart:NO];
        return;
    }
    NSPoint at = [w convertPointToScreen:p];
    CGPoint flipped = CGPointMake(at.x, NSScreen.screens.firstObject.frame.size.height - at.y);
    int button = [d[@"button"] intValue], which = [kind isEqualToString:@"down"] ? 0 : [kind isEqualToString:@"up"] ? 1 : [kind isEqualToString:@"drag"] ? 2 : 3;
    CGEventRef e;
    if ([kind isEqualToString:@"scroll"]) {
        e = CGEventCreateScrollWheelEvent(NULL, kCGScrollEventUnitPixel, 2, [d[@"dy"] intValue], [d[@"dx"] intValue]);
        CGEventSetLocation(e, flipped);
        CGEventSetIntegerValueField(e, kCGScrollWheelEventIsContinuous, 1);
        CGEventSetIntegerValueField(e, kCGScrollWheelEventScrollPhase, [d[@"phase"] intValue]);
        CGEventSetIntegerValueField(e, kCGScrollWheelEventMomentumPhase, [d[@"momentum"] intValue]);
    } else if ([kind isEqualToString:@"pinch"]) {
        // (two fingers apart or together, as a trackpad says it: a gesture's kind, its phase, and how much larger by now)
        e = CGEventCreate(NULL);
        CGEventSetType(e, (CGEventType)NSEventTypeGesture);
        CGEventSetLocation(e, flipped);
        CGEventSetIntegerValueField(e, (CGEventField)110, 8);
        CGEventSetIntegerValueField(e, (CGEventField)132, [d[@"phase"] intValue]);
        CGEventSetDoubleValueField(e, (CGEventField)113, [d[@"by"] doubleValue]);
    } else {
        CGEventType types[3][4] = { { kCGEventLeftMouseDown, kCGEventLeftMouseUp, kCGEventLeftMouseDragged, kCGEventMouseMoved }, { kCGEventRightMouseDown, kCGEventRightMouseUp, kCGEventRightMouseDragged, kCGEventMouseMoved },
                                    { kCGEventOtherMouseDown, kCGEventOtherMouseUp, kCGEventOtherMouseDragged, kCGEventMouseMoved } };
        e = CGEventCreateMouseEvent(NULL, types[button > 2 ? 2 : button][which], flipped, (CGMouseButton)button);
        CGEventSetIntegerValueField(e, kCGMouseEventClickState, MAX(1, [d[@"clicks"] intValue]));
    }
    // (which window it's in, as the window server says it)
    CGEventSetIntegerValueField(e, kCGMouseEventWindowUnderMousePointer, w.windowNumber);
    CGEventSetIntegerValueField(e, kCGMouseEventWindowUnderMousePointerThatCanHandleThisEvent, w.windowNumber);
    CGEventSetIntegerValueField(e, (CGEventField)51, w.windowNumber);
    CGEventSetFlags(e, (CGEventFlags)f);
    void (*place)(CGEventRef, CGPoint) = dlsym(RTLD_DEFAULT, "CGEventSetWindowLocation");
    if (place) place(e, CGPointMake(p.x, w.frame.size.height - p.y));
    NSEvent *made = [NSEvent eventWithCGEvent:e];
    CFRelease(e);
    if (made.window != w) note([NSString stringWithFormat:@"! event of no window: %@", made]);
    // (the Mac hands on a gesture only from a trackpad that's touched: given to what's there)
    if ([kind isEqualToString:@"pinch"]) return later(^{ [hit(w, p) magnifyWithEvent:made]; });
    [NSApp postEvent:made atStart:NO];
}

// For the tests: an item of the menu bar, chosen.
void app_choose(NSString *title) {
    for (NSMenuItem *m in NSApp.mainMenu.itemArray) for (NSMenuItem *i in m.submenu.itemArray) if ([i.title isEqualToString:title]) return [m.submenu performActionForItemAtIndex:[m.submenu indexOfItem:i]];
    note([NSString stringWithFormat:@"! no such item: %@", title]);
}

// ---- What the system says ----

static bool dark(void) { return [[NSApp.effectiveAppearance bestMatchFromAppearancesWithNames:@[NSAppearanceNameAqua, NSAppearanceNameDarkAqua]] isEqualToString:NSAppearanceNameDarkAqua]; }

static void looks(void) {
    static NSDictionary *last;
    NSWorkspace *w = NSWorkspace.sharedWorkspace;
    NSDictionary *now = @{ @"dark": @(dark()), @"still": @(w.accessibilityDisplayShouldReduceMotion), @"contrast": @(w.accessibilityDisplayShouldIncreaseContrast),
                           @"clear": @(!w.accessibilityDisplayShouldReduceTransparency) };
    if ([now isEqual:last]) return;
    last = now;
    tell(EVERY, @"looks", now);
}

@interface Watcher : NSObject
@end
@implementation Watcher
- (void)observeValueForKeyPath:(NSString *)k ofObject:(id)o change:(NSDictionary *)c context:(void *)x { (void)k; (void)o; (void)c; (void)x; looks(); }
- (void)address:(NSAppleEventDescriptor *)e with:(NSAppleEventDescriptor *)r {
    (void)r;
    NSString *u = [e paramDescriptorForKeyword:keyDirectObject].stringValue;
    if (u) tell(0, @"opened", @{ @"url": u });
}
// Files given to Emission to open.
- (void)files:(NSAppleEventDescriptor *)e with:(NSAppleEventDescriptor *)r {
    (void)r;
    NSAppleEventDescriptor *all = [[e paramDescriptorForKeyword:keyDirectObject] coerceToDescriptorType:typeAEList];
    for (NSInteger i = 1; i <= all.numberOfItems; i++) {
        NSString *u = [all descriptorAtIndex:i].fileURLValue.absoluteString;
        if (u) tell(0, @"opened", @{ @"url": u });
    }
}
// The Dock's Quit, and the Mac's own as somebody logs out or it shuts down: answered at once, so neither waits. (AppKit's own answer to it asks Blood's
// delegate, which refuses and takes it for the window's red button.)
- (void)quits:(NSAppleEventDescriptor *)e with:(NSAppleEventDescriptor *)r { (void)e; (void)r; app_quits(); }
// Pressed in the Dock with no window up.
- (void)again:(NSAppleEventDescriptor *)e with:(NSAppleEventDescriptor *)r {
    (void)e; (void)r;
    // (with none in sight, one that was minimised comes back, as AppKit's own answer to this does)
    NSWindow *small = nil;
    bool any = false;
    for (Seat *s in g_seats) { any = any || s.window.isVisible; if (s.window.isMiniaturized) small = s.window; }
    if (!any && small) return later(^{ [small deminiaturize:nil]; });
    tell(0, @"reopen", nil);
}
@end
static Watcher *g_watcher;
static void hear_signals(void);

void app_begin(void) {
    (void)[BaudeApp sharedApplication];
    g_seats = [NSMutableArray array];
    // (never put to nap: news has to come in, and notify, while its windows are hidden. The Mac may still sleep.)
    static id<NSObject> awake;
    awake = [NSProcessInfo.processInfo beginActivityWithOptions:NSActivityUserInitiatedAllowingIdleSystemSleep reason:@"Hears what chats say"];
    g_watcher = [Watcher new];
    [NSApp addObserver:g_watcher forKeyPath:@"effectiveAppearance" options:0 context:NULL];
    [NSAppleEventManager.sharedAppleEventManager setEventHandler:g_watcher andSelector:@selector(address:with:) forEventClass:kInternetEventClass andEventID:kAEGetURL];
    // (AppKit puts its own in as it finishes starting)
    for (NSNotificationName began in @[NSMenuDidBeginTrackingNotification, NSWindowWillMoveNotification, NSWindowWillEnterFullScreenNotification, NSWindowWillExitFullScreenNotification])
        [NSNotificationCenter.defaultCenter addObserverForName:began object:nil queue:nil usingBlock:^(NSNotification *n) { if (side_there()) nested(true); }];
    [NSNotificationCenter.defaultCenter addObserverForName:NSApplicationDidFinishLaunchingNotification object:nil queue:nil usingBlock:^(NSNotification *n) {
        (void)n;
        [NSAppleEventManager.sharedAppleEventManager setEventHandler:g_watcher andSelector:@selector(again:with:) forEventClass:kCoreEventClass andEventID:kAEReopenApplication];
        [NSAppleEventManager.sharedAppleEventManager setEventHandler:g_watcher andSelector:@selector(quits:with:) forEventClass:kCoreEventClass andEventID:kAEQuitApplication];
    }];
    if (native_is_emission()) [NSAppleEventManager.sharedAppleEventManager setEventHandler:g_watcher andSelector:@selector(files:with:) forEventClass:kCoreEventClass andEventID:kAEOpenDocuments];
    NSNotificationCenter *w = NSWorkspace.sharedWorkspace.notificationCenter, *c = NSNotificationCenter.defaultCenter;
    [w addObserverForName:NSWorkspaceAccessibilityDisplayOptionsDidChangeNotification object:nil queue:nil usingBlock:^(NSNotification *n) { (void)n; looks(); }];
    for (NSNotificationName n in @[NSWorkspaceDidWakeNotification, NSWorkspaceScreensDidWakeNotification, NSWorkspaceSessionDidBecomeActiveNotification])
        [w addObserverForName:n object:nil queue:nil usingBlock:^(NSNotification *x) {
            (void)x;
            // (one waking is said two or three ways)
            static double last;
            double now = CFAbsoluteTimeGetCurrent();
            if (now - last > 3) { last = now; tell(EVERY, @"woke", nil); }
        }];
    [c addObserverForName:NSApplicationDidBecomeActiveNotification object:nil queue:nil usingBlock:^(NSNotification *n) { (void)n; looked(); tell(EVERY, @"front", @{ @"on": @YES }); }];
    [c addObserverForName:NSApplicationDidResignActiveNotification object:nil queue:nil usingBlock:^(NSNotification *n) { (void)n; looked(); tell(EVERY, @"front", @{ @"on": @NO }); }];
    static nw_path_monitor_t net;
    net = nw_path_monitor_create();
    nw_path_monitor_set_queue(net, dispatch_queue_create("baude.net", DISPATCH_QUEUE_SERIAL));
    __block NSString *was = nil;
    nw_path_monitor_set_update_handler(net, ^(nw_path_t path) {
        bool up = nw_path_get_status(path) == nw_path_status_satisfied;
        // (which way out it goes: another network is news, though it was up before and after)
        NSMutableString *way = [NSMutableString stringWithFormat:@"%d", up];
        nw_path_enumerate_interfaces(path, ^bool(nw_interface_t i) { [way appendFormat:@" %s", nw_interface_get_name(i)]; return true; });
        nw_path_enumerate_gateways(path, ^bool(nw_endpoint_t g) { char *a = nw_endpoint_copy_address_string(g); if (a) { [way appendFormat:@" %s", a]; free(a); } return true; });
        if (was && ![was isEqualToString:way]) tell(EVERY, @"net", @{ @"up": @(up) });
        was = [way copy];
    });
    nw_path_monitor_start(net);
    hear_signals();
    notify_begin();
    looks();
}

// ---- What Blood calls ----

// Offscreen ButterBench has no display link. Use a monotonic deadline
// rather than a coalesced millisecond sleep between test frames.
void native_bench_wait(uint64_t ns) {
    static dispatch_source_t timer;
    static dispatch_semaphore_t ready;
    if (!timer) {
        ready = dispatch_semaphore_create(0);
        timer = dispatch_source_create(DISPATCH_SOURCE_TYPE_TIMER, 0, DISPATCH_TIMER_STRICT,
                                       dispatch_get_global_queue(QOS_CLASS_USER_INTERACTIVE, 0));
        dispatch_source_set_event_handler(timer, ^{ dispatch_semaphore_signal(ready); });
        dispatch_resume(timer);
    }
    dispatch_source_set_timer(timer, dispatch_time(DISPATCH_TIME_NOW, ns), DISPATCH_TIME_FOREVER, 0);
    dispatch_semaphore_wait(ready, DISPATCH_TIME_FOREVER);
}

// Before the loop waits: how long it may, and whether nothing's moving, so it can really be that long.
void native_sleep(uint64_t ms, uint32_t still) {
    g_sleep_ms = ms;
    g_still = still != 0;
    g_round = true;
    // (with no window server there's no loop of AppKit's to run what's been left for this thread)
    if (g_headless) @autoreleasepool { while (CFRunLoopRunInMode(kCFRunLoopDefaultMode, 0, true) == kCFRunLoopRunHandledSource) {} }
}
uint64_t native_turns(void) { return atomic_load(&g_turns); }
uint64_t native_longest(uint32_t work) {
    uint64_t *at = work ? &g_long_cpu : &g_long_wall, n = *at / 1000;
    *at = 0;
    return n;
}
// When a button last went down, in milliseconds since 1970: `set` where that's not 0 (a test's hand says it itself).
uint64_t native_pressed(uint64_t set) {
    static _Atomic uint64_t at;
    if (set) atomic_store(&at, set);
    return atomic_load(&at);
}
// When a window was last pressed, typed in or scrolled, in milliseconds since 1970; 0: not yet.
uint64_t native_used(uint64_t set) {
    static _Atomic uint64_t at;
    if (set) atomic_store(&at, set);
    return atomic_load(&at);
}
uint32_t native_quitting(void) { return g_quitting; }
// Told to the loop, which may be asleep: it writes down what's to be, then ends. Should it not come to that, it's ended all the same.
void app_quits(void) {
    if (g_quitting) return;
    g_quitting = true;
    note(@"! quits");
    wake();
    dispatch_after(dispatch_time(DISPATCH_TIME_NOW, 5 * NSEC_PER_SEC), dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{ note(@"! ended where it stood"); _exit(1); });
}

// A signal to end is a Quit too. (Caught, not ignored: what this app starts would be born ignoring it.)
static int g_signals[2];
static void signalled(int which) { char c = (char)which; (void)!write(g_signals[1], &c, 1); }
static void hear_signals(void) {
    if (pipe(g_signals)) return;
    for (int i = 0; i < 2; i++) { fcntl(g_signals[i], F_SETFD, FD_CLOEXEC); fcntl(g_signals[i], F_SETFL, O_NONBLOCK); }
    static dispatch_source_t from;
    from = dispatch_source_create(DISPATCH_SOURCE_TYPE_READ, (uintptr_t)g_signals[0], 0, dispatch_get_main_queue());
    dispatch_source_set_event_handler(from, ^{ char c; if (read(g_signals[0], &c, 1) == 1) app_quits(); });
    dispatch_resume(from);
    struct sigaction a = { .sa_handler = signalled, .sa_flags = SA_RESTART };
    for (int s = 0; s < 3; s++) sigaction((int[]){ SIGTERM, SIGINT, SIGHUP }[s], &a, NULL);
}

// A press in the title's strip that hasn't been asked about: is anything there pressable? {window, x, y} in sixteenths of a point.
uint32_t native_strip(int32_t *out, size_t n) {
    if (!g_strip || g_strip_asked || n < 3) return 0;
    NSPoint p = spot(g_strip_seat, g_strip.locationInWindow);
    out[0] = (int32_t)g_strip_seat->n;
    out[1] = (int32_t)llround(p.x * 16);
    out[2] = (int32_t)llround(p.y * 16);
    g_strip_asked = true;
    return 1;
}
void native_strip_free(uint32_t yes) { g_strip_free = yes != 0; }

void native_places(uint32_t window, const int32_t *n, size_t count) { if (!g_headless) @autoreleasepool { web_place(window, n, count); } }
