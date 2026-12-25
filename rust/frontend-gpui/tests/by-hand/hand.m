// A person's hand on a Mac window, for tests of what only real input shows (BaudeInternal#763): loaded into an app under
// test (DYLD_INSERT_LIBRARIES), it gives the app AppKit's own events the way the window server does (NSApp sendEvent:, so
// key equivalents, the menu and the first responder all have their say), and pictures of its window with its native views.
//
// Nothing of whoever's working at the Mac is touched: the app's windows are under the desktop's picture (off every screen
// they'd not be drawn) and it's never brought to the front, though it believes it is there; its clipboard is one of its own; and nothing's opened outside it (links,
// files shown in Finder: said, not done).
//
//   HAND=SOCKET: a line in, a line of JSON out: key cmd+c | text WORDS | click X Y | clip | clip WORDS | views | sheet |
//   press BUTTON | under X Y | shot PATH | opened | windows | js CODE. (X, Y from the front window's top left.)
#import <AppKit/AppKit.h>
#import <Metal/Metal.h>
#import <QuartzCore/QuartzCore.h>
#import <WebKit/WebKit.h>
#import <objc/runtime.h>
#import <sys/socket.h>
#import <sys/un.h>

static NSPasteboard *mine;
static NSMutableArray<NSString *> *opened;
static __weak NSWindow *front;

static void put(Class of, SEL name, id block) {
    Method m = class_getInstanceMethod(of, name);
    if (!m) return;
    IMP imp = imp_implementationWithBlock(block);
    if (!class_addMethod(of, name, imp, method_getTypeEncoding(m))) method_setImplementation(class_getInstanceMethod(of, name), imp);
}
static void put_class(Class of, SEL name, id block) { put(object_getClass(of), name, block); }

// A view's display link that ticks by a timer: a Mac whose display sleeps has none, and an app would never draw.
@interface HandTicks : NSObject
@property(getter=isPaused) BOOL paused;
@property(weak) id target;
@property SEL selector;
@property NSTimer *timer;
@end
@implementation HandTicks
- (void)addToRunLoop:(NSRunLoop *)loop forMode:(NSRunLoopMode)mode {
    __weak HandTicks *me = self;
    self.timer = [NSTimer timerWithTimeInterval:1 / 60.0 repeats:YES block:^(NSTimer *t) {
        HandTicks *it = me;
        id target = it.target;
        if (!it) [t invalidate];
        else if (target && !it.paused) ((void (*)(id, SEL, id))[target methodForSelector:it.selector])(target, it.selector, it);
    }];
    [loop addTimer:self.timer forMode:mode];
}
- (void)invalidate { [self.timer invalidate]; }
@end

static BOOL real(NSWindow *w) { return w.canBecomeKeyWindow && !w.sheetParent; }

// w in front, as far as the app knows: said as AppKit says it (a page is told it has the keys by this).
static void came_front(NSWindow *w) {
    if (front == w) return;
    front = w;
    [NSNotificationCenter.defaultCenter postNotificationName:NSWindowDidBecomeKeyNotification object:w];
}

static void stay_away(void) {
    Class window = NSWindow.class, app = NSApplication.class;
    IMP order = class_getMethodImplementation(window, @selector(orderWindow:relativeTo:));
    void (^in)(NSWindow *) = ^(NSWindow *w) {
        w.level = CGWindowLevelForKey(kCGDesktopWindowLevelKey) - 1;
        w.collectionBehavior = NSWindowCollectionBehaviorTransient | NSWindowCollectionBehaviorStationary | NSWindowCollectionBehaviorIgnoresCycle;
        ((void (*)(id, SEL, NSWindowOrderingMode, NSInteger))order)(w, @selector(orderWindow:relativeTo:), NSWindowBelow, 0);
        if (real(w)) came_front(w);
    };
    put(window, @selector(orderWindow:relativeTo:), ^(NSWindow *w, NSWindowOrderingMode how, NSInteger other) {
        if (how == NSWindowOut) ((void (*)(id, SEL, NSWindowOrderingMode, NSInteger))order)(w, @selector(orderWindow:relativeTo:), how, other);
        else in(w);
    });
    for (NSString *name in @[@"makeKeyAndOrderFront:", @"orderFront:", @"orderBack:"]) put(window, NSSelectorFromString(name), ^(NSWindow *w, id s) { in(w); });
    put(window, @selector(orderFrontRegardless), ^(NSWindow *w) { in(w); });
    put(window, @selector(makeKeyWindow), ^(NSWindow *w) { if (real(w)) came_front(w); });
    put(window, @selector(isKeyWindow), ^BOOL(NSWindow *w) { return w == front; });
    put(window, @selector(isMainWindow), ^BOOL(NSWindow *w) { return w == front; });
    put(window, @selector(occlusionState), ^NSWindowOcclusionState(NSWindow *w) { return NSWindowOcclusionStateVisible; });
    put(NSView.class, @selector(displayLinkWithTarget:selector:), ^id(NSView *v, id target, SEL selector) {
        HandTicks *ticks = [HandTicks new];
        ticks.target = target;
        ticks.selector = selector;
        return ticks;
    });
    // (a click in a window that isn't in front only brings it there, unless its view takes the first: this one's never truly in front)
    put(NSView.class, @selector(acceptsFirstMouse:), ^BOOL(NSView *v, NSEvent *e) { return YES; });
    put(WKWebView.class, @selector(acceptsFirstMouse:), ^BOOL(NSView *v, NSEvent *e) { return YES; });
    put(app, @selector(keyWindow), ^NSWindow *(id a) { return front; });
    put(app, @selector(mainWindow), ^NSWindow *(id a) { return front; });
    put(app, @selector(isActive), ^BOOL(id a) { return YES; });
    put(app, @selector(activateIgnoringOtherApps:), ^(id a, BOOL b) {});
    put(app, NSSelectorFromString(@"activate"), ^(id a) {});
    IMP policy = class_getMethodImplementation(app, @selector(setActivationPolicy:));
    put(app, @selector(setActivationPolicy:), ^BOOL(id a, NSApplicationActivationPolicy p) {
        return ((BOOL (*)(id, SEL, NSInteger))policy)(a, @selector(setActivationPolicy:), NSApplicationActivationPolicyProhibited);
    });
    put(app, @selector(requestUserAttention:), ^NSInteger(id a, NSInteger t) { return 0; });
}

static void own_clipboard(void) {
    mine = [NSPasteboard pasteboardWithUniqueName];
    Class board = NSPasteboard.class;
    IMP named = method_getImplementation(class_getClassMethod(board, @selector(pasteboardWithName:)));
    // (WebKit lets a page paste by the clipboard's name)
    IMP name = method_getImplementation(class_getInstanceMethod(board, @selector(name)));
    put(board, @selector(name), ^NSString *(NSPasteboard *b) { return b == mine ? NSPasteboardNameGeneral : ((id (*)(id, SEL))name)(b, @selector(name)); });
    put_class(board, @selector(generalPasteboard), ^NSPasteboard *(id c) { return mine; });
    put_class(board, @selector(pasteboardWithName:), ^NSPasteboard *(id c, NSString *name) {
        if ([name isEqualToString:NSPasteboardNameGeneral] || [name isEqualToString:@"Apple CFPasteboard general"]) return mine;
        return ((id (*)(id, SEL, id))named)(c, @selector(pasteboardWithName:), name);
    });
}

static void open_nothing(void) {
    opened = [NSMutableArray new];
    Class space = NSWorkspace.class;
    put(space, @selector(openURL:), ^BOOL(id s, NSURL *u) { [opened addObject:u.absoluteString]; return YES; });
    put(space, @selector(openURL:configuration:completionHandler:), ^(id s, NSURL *u, id c, id done) { [opened addObject:u.absoluteString]; });
    put(space, @selector(openURLs:withApplicationAtURL:configuration:completionHandler:), ^(id s, NSArray<NSURL *> *us, id a, id c, id done) { for (NSURL *u in us) [opened addObject:u.absoluteString]; });
    put(space, @selector(activateFileViewerSelectingURLs:), ^(id s, NSArray<NSURL *> *us) { for (NSURL *u in us) [opened addObject:u.path]; });
    put(space, @selector(selectFile:inFileViewerRootedAtPath:), ^BOOL(id s, NSString *f, NSString *r) { [opened addObject:f ?: r]; return YES; });
}

// NSApp gives an app that isn't in front no keys (nor back those a page left alone, which WebKit sends it again): what it
// does with one that is. A shortcut's the window's views' first, then the menu's; what neither takes is typed.
static void keys_as_in_front(void) {
    IMP was = class_getMethodImplementation(NSApplication.class, @selector(sendEvent:));
    put(NSApplication.class, @selector(sendEvent:), ^(NSApplication *a, NSEvent *e) {
        if (e.type != NSEventTypeKeyDown && e.type != NSEventTypeKeyUp) return ((void (*)(id, SEL, id))was)(a, @selector(sendEvent:), e);
        NSWindow *w = front.attachedSheet ?: front;
        BOOL shortcut = e.type == NSEventTypeKeyDown && e.modifierFlags & (NSEventModifierFlagCommand | NSEventModifierFlagControl);
        if (shortcut && ([w performKeyEquivalent:e] || [a.mainMenu performKeyEquivalent:e])) return;
        [w sendEvent:e];
    });
}

static void key(NSString *chars, NSString *plain, unsigned short code, NSEventModifierFlags flags) {
    NSWindow *w = front.attachedSheet ?: front;
    for (NSNumber *kind in @[@(NSEventTypeKeyDown), @(NSEventTypeKeyUp)]) {
        NSEvent *event = [NSEvent keyEventWithType:kind.integerValue location:NSZeroPoint modifierFlags:flags timestamp:NSProcessInfo.processInfo.systemUptime
            windowNumber:w.windowNumber context:nil characters:chars charactersIgnoringModifiers:plain isARepeat:NO keyCode:code];
        [NSApp sendEvent:event];
    }
    // (an undo's one step till the app takes its next event off its queue, which these never were on)
    [NSApp postEvent:[NSEvent otherEventWithType:NSEventTypeApplicationDefined location:NSZeroPoint modifierFlags:0 timestamp:0
        windowNumber:0 context:nil subtype:0 data1:0 data2:0] atStart:NO];
}

static unsigned short code_of(unichar c) {
    NSString *keys = @"asdfhgzxcv\x01""bqweryt123465=97-80]ou[ip\x01""lj'k;\\,/nm.";
    NSUInteger at = [keys rangeOfString:[NSString stringWithCharacters:&c length:1]].location;
    return at == NSNotFound ? (c == ' ' ? 49 : 0) : at;
}

static void typed(NSString *said) {
    NSMutableArray<NSString *> *parts = [[said componentsSeparatedByString:@"+"] mutableCopy];
    NSString *name = parts.lastObject;
    [parts removeLastObject];
    NSEventModifierFlags flags = 0;
    for (NSString *m in parts)
        flags |= [m isEqual:@"cmd"] ? NSEventModifierFlagCommand : [m isEqual:@"shift"] ? NSEventModifierFlagShift : [m isEqual:@"ctrl"] ? NSEventModifierFlagControl : NSEventModifierFlagOption;
    NSDictionary *named = @{@"enter": @[@36, @"\r"], @"tab": @[@48, @"\t"], @"escape": @[@53, @"\x1b"], @"backspace": @[@51, @"\x7f"],
        @"right": @[@124, [NSString stringWithFormat:@"%C", (unichar)NSRightArrowFunctionKey]], @"end": @[@119, [NSString stringWithFormat:@"%C", (unichar)NSEndFunctionKey]]};
    NSArray *known = named[name];
    if (known) return key(known[1], known[1], [known[0] unsignedShortValue], flags);
    key(flags & NSEventModifierFlagShift ? name.uppercaseString : name, name, code_of([name characterAtIndex:0]), flags);
}

static void click(double x, double y) {
    NSWindow *w = front;
    // (a view with a say of its own on that first click: taken all the same)
    NSView *under = [w.contentView.superview hitTest:NSMakePoint(x, w.contentView.frame.size.height - y)];
    if (under) put(under.class, @selector(acceptsFirstMouse:), ^BOOL(NSView *v, NSEvent *e) { return YES; });
    NSPoint at = NSMakePoint(x, w.contentView.frame.size.height - y);
    static NSInteger n = 0;
    n++;
    for (NSNumber *kind in @[@(NSEventTypeMouseMoved), @(NSEventTypeLeftMouseDown), @(NSEventTypeLeftMouseUp)])
        [NSApp sendEvent:[NSEvent mouseEventWithType:kind.integerValue location:at modifierFlags:0 timestamp:NSProcessInfo.processInfo.systemUptime
            windowNumber:w.windowNumber context:nil eventNumber:n clickCount:kind.integerValue == NSEventTypeMouseMoved ? 0 : 1 pressure:1]];
}

static void walk(NSView *v, void (^each)(NSView *)) {
    each(v);
    for (NSView *s in v.subviews.copy) walk(s, each);
}

// The frame the app drew last, kept so it can be read: with the display asleep nothing puts the window together, and
// there's no picture of it to be had from the window server.
static id<CAMetalDrawable> drawn;
static void keep_frames(void) {
    Class layer = CAMetalLayer.class;
    IMP next = class_getMethodImplementation(layer, @selector(nextDrawable)), only = class_getMethodImplementation(layer, @selector(setFramebufferOnly:));
    put(layer, @selector(setFramebufferOnly:), ^(CAMetalLayer *l, BOOL b) { ((void (*)(id, SEL, BOOL))only)(l, @selector(setFramebufferOnly:), NO); });
    put(layer, @selector(nextDrawable), ^id(CAMetalLayer *l) {
        ((void (*)(id, SEL, BOOL))only)(l, @selector(setFramebufferOnly:), NO);
        id<CAMetalDrawable> d = ((id (*)(id, SEL))next)(l, @selector(nextDrawable));
        if (l == front.contentView.layer || [front.contentView.layer.sublayers containsObject:l] || !front) @synchronized (layer) { drawn = d; }
        return d;
    });
}

static CGImageRef frame(void) {
    id<MTLTexture> from;
    @synchronized (CAMetalLayer.class) { from = drawn.texture; }
    if (!from) return NULL;
    id<MTLDevice> gpu = from.device;
    NSUInteger w = from.width, h = from.height, row = w * 4;
    id<MTLBuffer> to = [gpu newBufferWithLength:row * h options:MTLResourceStorageModeShared];
    id<MTLCommandBuffer> work = [[gpu newCommandQueue] commandBuffer];
    id<MTLBlitCommandEncoder> copy = [work blitCommandEncoder];
    [copy copyFromTexture:from sourceSlice:0 sourceLevel:0 sourceOrigin:MTLOriginMake(0, 0, 0) sourceSize:MTLSizeMake(w, h, 1) toBuffer:to destinationOffset:0 destinationBytesPerRow:row destinationBytesPerImage:row * h];
    [copy endEncoding];
    [work commit];
    [work waitUntilCompleted];
    CGColorSpaceRef space = CGColorSpaceCreateDeviceRGB();
    CGContextRef c = CGBitmapContextCreate(to.contents, w, h, 8, row, space, kCGBitmapByteOrder32Little | kCGImageAlphaNoneSkipFirst);
    CGImageRef image = CGBitmapContextCreateImage(c);
    CGContextRelease(c);
    CGColorSpaceRelease(space);
    return image;
}

// The window as it's seen: the app's own frame, and each page shown over it where it is. (Off the main thread: a page
// gives its picture on it.)
static id shot(NSString *path) {
    __block CGImageRef under = NULL;
    __block NSSize size;
    __block NSArray<WKWebView *> *pages;
    dispatch_sync(dispatch_get_main_queue(), ^{
        under = frame();
        size = front.contentView.frame.size;
        NSMutableArray *found = [NSMutableArray new];
        walk(front.contentView, ^(NSView *v) { if ([v isKindOfClass:WKWebView.class] && !v.hiddenOrHasHiddenAncestor) [found addObject:v]; });
        pages = found;
    });
    if (!under) return @"nothing drawn yet";
    NSMutableArray *over = [NSMutableArray new];
    for (WKWebView *page in pages) {
        dispatch_semaphore_t came = dispatch_semaphore_create(0);
        dispatch_async(dispatch_get_main_queue(), ^{
            NSRect at = [page convertRect:page.bounds toView:nil];
            [page takeSnapshotWithConfiguration:nil completionHandler:^(NSImage *image, NSError *failed) {
                if (image) [over addObject:@[image, [NSValue valueWithRect:at]]];
                dispatch_semaphore_signal(came);
            }];
        });
        dispatch_semaphore_wait(came, dispatch_time(DISPATCH_TIME_NOW, 15 * NSEC_PER_SEC));
    }
    size_t wide = CGImageGetWidth(under), high = CGImageGetHeight(under);
    NSBitmapImageRep *rep = [[NSBitmapImageRep alloc] initWithBitmapDataPlanes:NULL pixelsWide:wide pixelsHigh:high bitsPerSample:8 samplesPerPixel:4 hasAlpha:YES isPlanar:NO colorSpaceName:NSDeviceRGBColorSpace bytesPerRow:0 bitsPerPixel:0];
    rep.size = size;
    [NSGraphicsContext saveGraphicsState];
    NSGraphicsContext.currentContext = [NSGraphicsContext graphicsContextWithBitmapImageRep:rep];
    [[[NSImage alloc] initWithCGImage:under size:size] drawInRect:NSMakeRect(0, 0, size.width, size.height)];
    for (NSArray *one in over) [(NSImage *)one[0] drawInRect:[one[1] rectValue]];
    [NSGraphicsContext restoreGraphicsState];
    CGImageRelease(under);
    [[rep representationUsingType:NSBitmapImageFileTypePNG properties:@{}] writeToFile:path atomically:YES];
    return @[@(wide), @(high), @(over.count)];
}

// A page's own answer (the front window's first page shown): it comes to the main thread later, so it's waited for here.
static id asked(NSString *code) {
    __block id said = @"no page";
    dispatch_semaphore_t over = dispatch_semaphore_create(0);
    dispatch_async(dispatch_get_main_queue(), ^{
        __block WKWebView *page = nil;
        walk(front.contentView, ^(NSView *v) { if (!page && [v isKindOfClass:WKWebView.class]) page = (WKWebView *)v; });
        if (!page) return (void)dispatch_semaphore_signal(over);
        [page evaluateJavaScript:code completionHandler:^(id got, NSError *failed) {
            said = failed ? failed.localizedDescription : got ?: NSNull.null;
            dispatch_semaphore_signal(over);
        }];
    });
    dispatch_semaphore_wait(over, dispatch_time(DISPATCH_TIME_NOW, 15 * NSEC_PER_SEC));
    return said;
}

static id done(NSString *line) {
    NSRange gap = [line rangeOfString:@" "];
    NSString *op = gap.length ? [line substringToIndex:gap.location] : line, *rest = gap.length ? [line substringFromIndex:gap.location + 1] : @"";
    if (!front) return @"no window yet";
    if ([op isEqual:@"key"]) typed(rest);
    else if ([op isEqual:@"text"]) for (NSUInteger i = 0; i < rest.length; i++) { NSString *c = [rest substringWithRange:NSMakeRange(i, 1)]; key(c, c, code_of([c.lowercaseString characterAtIndex:0]), 0); }
    else if ([op isEqual:@"click"]) { NSArray<NSString *> *at = [rest componentsSeparatedByString:@" "]; click(at[0].doubleValue, at[1].doubleValue); }
    else if ([op isEqual:@"clip"]) {
        if (rest.length) { [mine clearContents]; [mine setString:rest forType:NSPasteboardTypeString]; }
        return [mine stringForType:NSPasteboardTypeString] ?: NSNull.null;
    } else if ([op isEqual:@"opened"]) return opened;
    else if ([op isEqual:@"views"]) {
        NSMutableArray *pages = [NSMutableArray new];
        double high = front.contentView.frame.size.height;
        walk(front.contentView, ^(NSView *v) {
            if (![v isKindOfClass:WKWebView.class]) return;
            NSRect r = [v convertRect:v.bounds toView:nil];
            [pages addObject:@{@"url": ((WKWebView *)v).URL.absoluteString ?: @"", @"hidden": @(v.hiddenOrHasHiddenAncestor), @"at": @[@(r.origin.x), @(high - r.origin.y - r.size.height), @(r.size.width), @(r.size.height)]}];
        });
        return @{@"pages": pages, @"keys": NSStringFromClass(front.firstResponder.class), @"menu": @(NSApp.mainMenu.numberOfItems)};
    } else if ([op isEqual:@"under"]) {
        NSArray<NSString *> *at = [rest componentsSeparatedByString:@" "];
        NSPoint in = NSMakePoint(at[0].doubleValue, front.contentView.frame.size.height - at[1].doubleValue);
        NSMutableArray *chain = [NSMutableArray new];
        for (NSView *v = [front.contentView.superview hitTest:in]; v; v = v.superview) [chain addObject:NSStringFromClass(v.class)];
        return chain;
    } else if ([op isEqual:@"sheet"] || [op isEqual:@"press"]) {
        NSWindow *sheet = front.attachedSheet ?: NSApp.modalWindow;
        if (!sheet) return NSNull.null;
        NSMutableArray *said = [NSMutableArray new];
        __block NSButton *button = nil;
        walk(sheet.contentView, ^(NSView *v) {
            if ([v isKindOfClass:NSButton.class]) { [said addObject:[@"button: " stringByAppendingString:((NSButton *)v).title]]; if ([((NSButton *)v).title isEqual:rest]) button = (NSButton *)v; }
            else if ([v isKindOfClass:NSTextField.class] && ((NSTextField *)v).stringValue.length) [said addObject:((NSTextField *)v).stringValue];
        });
        [button performClick:nil];
        return said;
    } else if ([op isEqual:@"windows"]) {
        NSMutableArray *all = [NSMutableArray new];
        for (NSWindow *w in NSApp.windows) [all addObject:@{@"title": w.title, @"at": NSStringFromRect(w.frame), @"in": @(w.visible)}];
        return all;
    } else return @"what?";
    return @"done";
}

static void serve(const char *path) {
    int listener = socket(AF_UNIX, SOCK_STREAM, 0);
    struct sockaddr_un at = {.sun_family = AF_UNIX};
    strlcpy(at.sun_path, path, sizeof at.sun_path);
    if (bind(listener, (struct sockaddr *)&at, sizeof at) || listen(listener, 4)) return perror("hand");
    [NSThread detachNewThreadWithBlock:^{
        for (;;) {
            int fd = accept(listener, NULL, NULL);
            if (fd < 0) return;
            FILE *io = fdopen(fd, "r+");
            char line[4096];
            while (fgets(line, sizeof line, io)) {
                NSString *said = [@(line) stringByTrimmingCharactersInSet:NSCharacterSet.newlineCharacterSet];
                __block NSData *json;
                BOOL js = [said hasPrefix:@"js "];
                if (js || [said hasPrefix:@"shot "]) {
                    json = [NSJSONSerialization dataWithJSONObject:@[js ? asked([said substringFromIndex:3]) : shot([said substringFromIndex:5])] options:0 error:nil];
                    fwrite(json.bytes, 1, json.length, io);
                    fputc('\n', io);
                    fflush(io);
                    continue;
                }
                // (in the run loop, not a block dispatched to the main queue: an event's handling may run its own)
                dispatch_semaphore_t over = dispatch_semaphore_create(0);
                CFRunLoopPerformBlock(CFRunLoopGetMain(), kCFRunLoopCommonModes, ^{
                    json = [NSJSONSerialization dataWithJSONObject:@[done(said)] options:0 error:nil];
                    dispatch_semaphore_signal(over);
                });
                CFRunLoopWakeUp(CFRunLoopGetMain());
                dispatch_semaphore_wait(over, DISPATCH_TIME_FOREVER);
                fwrite(json.bytes, 1, json.length, io);
                fputc('\n', io);
                fflush(io);
            }
            fclose(io);
        }
    }];
}

__attribute__((constructor)) static void begin(void) {
    const char *path = getenv("HAND");
    if (!path) return;
    // (the app under test only, not what it starts: its own agents, a Bot's browser)
    unsetenv("DYLD_INSERT_LIBRARIES");
    unsetenv("HAND");
    @autoreleasepool {
        stay_away();
        keys_as_in_front();
        own_clipboard();
        open_nothing();
        keep_frames();
        serve(path);
    }
}
