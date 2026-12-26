// Pages of this app's that something else drives: a program beside it (`emission-blood-agent --pages`, apps/emission) answers for them where a host looks for a
// browser, and asks for what it needs here, a line at a time on its own input. The person's own window has one (Browser on another host shows it there), and
// each Bot whose browser is in Baude's panel (rust/frontend-gpui/src/emission/host.rs).
#import "native.h"
#include <sys/socket.h>

@interface Lent : NSObject
@property int no, line;
// "" : the person's own window.
@property NSString *bot;
@property Driven *by;
@property dispatch_queue_t out;
// Who waits for it to be there, with why it isn't.
@property NSMutableArray<void (^)(NSString *)> *waiting;
@property NSString *why;
@end
@implementation Lent
@end

static NSMutableDictionary<NSNumber *, Lent *> *g_lents;
// When one was let go of, or couldn't be had: not asked for again for a while.
static NSMutableDictionary<NSString *, NSNumber *> *g_cool;
static const double COOL = 15;
// The person's window as its drawing last said: its profile, its tabs and the one in front.
static NSString *g_mine;
static NSArray *g_row;
static uint32_t g_front, g_shown_in;

static Lent *lent_to(NSString *bot) {
    for (Lent *l in g_lents.allValues) if ([l.bot isEqual:bot]) return l;
    return nil;
}

// ---- The line between ----

static void sent(Lent *l, NSString *ticket, id json) {
    NSData *d = [NSJSONSerialization dataWithJSONObject:json ?: @{} options:0 error:NULL] ?: [@"{}" dataUsingEncoding:NSUTF8StringEncoding];
    int s = l.line;
    dispatch_async(l.out, ^{
        NSMutableData *line = [[[ticket stringByAppendingString:@" "] dataUsingEncoding:NSUTF8StringEncoding] mutableCopy];
        [line appendData:d];
        [line appendBytes:"\n" length:1];
        for (size_t i = 0; i < line.length;) { ssize_t n = write(s, (const char *)line.bytes + i, line.length - i); if (n < 0 && errno == EINTR) continue; if (n <= 0) return; i += (size_t)n; }
    });
}

// An answer to something asked by that line (`\x01<which>:<ticket>`): true, it isn't the drawing's.
bool lent_answer(NSString *key, id json) {
    if (![key hasPrefix:@"\x01"]) return false;
    driven_done(key);
    NSUInteger at = [key rangeOfString:@":"].location;
    int no = [key substringWithRange:NSMakeRange(1, at - 1)].intValue;
    Lent *l;
    @synchronized (Lent.class) { l = g_lents[@(no)]; }
    if (!l) return true;
    // (the network picked from elsewhere: the window's own bar says so too)
    if (!l.bot.length && json[@"exit_node"]) tell(EVERY, @"exit", @{ @"profile": g_mine ?: @"", @"offline": json[@"offline"] ?: @NO, @"exit_node": json[@"exit_node"] });
    sent(l, [key substringFromIndex:at + 1], json);
    return true;
}

static void person_starts(void);

static void waited(Lent *l, NSString *why) {
    NSArray *all = l.waiting;
    l.waiting = nil;
    for (void (^done)(NSString *) in all) done(why);
}

// It's gone, and what it answered for goes too: a Bot's is its host's again, in a program of its own when it's next asked for anything.
static void over(Lent *l) {
    @synchronized (Lent.class) { [g_lents removeObjectForKey:@(l.no)]; }
    if (l.by) driven_end(l.by);
    l.by = nil;
    int s = l.line;
    dispatch_async(l.out, ^{ close(s); });
    waited(l, l.why ?: @"the browser's program ended");
    if (l.bot.length) {
        if (!g_cool) g_cool = [NSMutableDictionary dictionary];
        g_cool[l.bot] = @(CFAbsoluteTimeGetCurrent());
        tell(EVERY, @"hosted", @{ @"bot": l.bot, @"slot": @0 });
    } else dispatch_after(dispatch_time(DISPATCH_TIME_NOW, 5 * NSEC_PER_SEC), dispatch_get_main_queue(), ^{ person_starts(); });
}

static void heard(Lent *l, NSString *ticket, NSDictionary *d) {
    if (!ticket) {
        // Its first line: the pages it wants, or why it won't be had.
        if (d[@"no"]) { l.why = d[@"no"]; return; }
        if (l.by) return;
        l.by = driven_new(d, !l.bot.length);
        if (l.bot.length) { NSString *bot = l.bot; driven_fronted(l.by, ^(uint32_t slot) { tell(EVERY, @"hosted", @{ @"bot": bot, @"slot": @(slot) }); }); }
        else driven_row(l.by, g_row, g_front);
        note([@"! hosts " stringByAppendingString:l.bot.length ? l.bot : @"the person's"]);
        waited(l, nil);
        return;
    }
    NSString *key = [NSString stringWithFormat:@"\x01%d:%@", l.no, ticket], *op = d[@"op"];
    if (!l.by) return refuse(0, key, @"its pages aren't there");
    if ([op isEqual:@"quit"]) { answer(0, key, nil); dispatch_after(dispatch_time(DISPATCH_TIME_NOW, 100 * NSEC_PER_MSEC), dispatch_get_main_queue(), ^{ app_quits(); }); return; }
    if ([op isEqual:@"show"]) {
        note(@"! shows its window");
        // (a test's never comes forward)
        if (!g_quiet) { [NSApp activateIgnoringOtherApps:YES]; [window_of(g_shown_in) makeKeyAndOrderFront:nil]; }
        return answer(0, key, nil);
    }
    driven_did(l.by, key, d);
}

static void hears(Lent *l) {
    int s = l.line;
    [NSThread detachNewThreadWithBlock:^{
        read_lines(s, ^(const char *at, const char *end) {
            NSString *ticket = nil;
            if (*at != '{') { char *on; ticket = [NSString stringWithFormat:@"%lld", strtoll(at, &on, 10)]; at = MIN(on, end); }
            id d = [NSJSONSerialization JSONObjectWithData:[NSData dataWithBytes:at length:(size_t)(end - at)] options:0 error:NULL];
            if ([d isKindOfClass:NSDictionary.class]) on_main(^{ heard(l, ticket, d); });
        });
        on_main(^{ over(l); });
    }];
}

// Its program started, with a line to it. False: there's none to start.
static bool starts(NSString *bot, NSArray *with, void (^done)(NSString *)) {
    NSTask *t = bot_task([@[@"--pages"] arrayByAddingObjectsFromArray:with]);
    int two[2], on = 1;
    if (!t || socketpair(AF_UNIX, SOCK_STREAM, 0, two)) return false;
    for (int i = 0; i < 2; i++) fcntl(two[i], F_SETFD, FD_CLOEXEC);
    setsockopt(two[0], SOL_SOCKET, SO_NOSIGPIPE, &on, sizeof on);
    NSFileHandle *theirs = [[NSFileHandle alloc] initWithFileDescriptor:two[1] closeOnDealloc:YES];
    t.standardInput = theirs;
    bool went = [t launchAndReturnError:NULL];
    [theirs closeFile];
    if (!went) { close(two[0]); return false; }
    static int made;
    Lent *l = [Lent new];
    l.no = ++made;
    l.line = two[0];
    l.bot = bot;
    l.out = dispatch_queue_create("baude.lent", dispatch_queue_attr_make_with_qos_class(NULL, QOS_CLASS_USER_INTERACTIVE, 0));
    l.waiting = [NSMutableArray arrayWithObject:done];
    @synchronized (Lent.class) { if (!g_lents) g_lents = [NSMutableDictionary dictionary]; g_lents[@(l.no)] = l; }
    hears(l);
    return true;
}

// ---- The person's own window ----

static void person_starts(void) {
    if (g_row.count && !lent_to(@"")) starts(@"", @[@"--own"], ^(NSString *why) { (void)why; });
}
// (their last window of that profile shut: whoever watched it is told as the program goes)
static void let_go(Lent *l) { shutdown(l.line, SHUT_RDWR); }

// ---- A Bot's, in Baude's panel ----

static void host(NSString *bot, NSString *name, bool force, int watched, void (^done)(NSString *)) {
    if (!bot.length) return done(@"home takes host {bot, name}");
    Lent *l = lent_to(bot);
    if (l.by) return done(nil);
    if (l) { [l.waiting addObject:done]; return; }
    if (!force && g_cool[bot] && CFAbsoluteTimeGetCurrent() - g_cool[bot].doubleValue < COOL) return done(@"the Bot's browser was let go of a moment ago");
    NSMutableArray *with = [@[@"--agent", @"--bot", bot, @"--watched", [NSString stringWithFormat:@"%d", watched]] mutableCopy];
    if (name.length) [with addObjectsFromArray:@[@"--name", name]];
    if (force) [with addObject:@"--force"];
    if (!starts(bot, with, done)) done(@"Emission isn't installed here");
}

// Baude's host asks here before it starts a Bot's browser of its own.
void native_home_listens(const uint8_t *run, size_t n) {
    @autoreleasepool {
        int s = home_listens([[NSString alloc] initWithBytes:run length:n encoding:NSUTF8StringEncoding]);
        if (s < 0) return;
        [NSThread detachNewThreadWithBlock:^{
            for (;;) @autoreleasepool {
                int c = accept(s, NULL, NULL), on = 1;
                if (c < 0) { if (errno == EINTR || errno == ECONNABORTED) continue; return; }
                struct timeval t = { .tv_sec = 3 };
                setsockopt(c, SOL_SOCKET, SO_NOSIGPIPE, &on, sizeof on);
                setsockopt(c, SOL_SOCKET, SO_RCVTIMEO, &t, sizeof t);
                char b[4096];
                size_t got = 0;
                for (ssize_t k; got < sizeof b && !memchr(b, '\n', got) && (k = read(c, b + got, sizeof b - got)) > 0;) got += (size_t)k;
                id d = got ? [NSJSONSerialization JSONObjectWithData:[NSData dataWithBytes:b length:got] options:0 error:nil] : nil;
                if (![d isKindOfClass:NSDictionary.class] || ![d[@"op"] isEqual:@"host"] || ![d[@"bot"] isKindOfClass:NSString.class]) { close(c); continue; }
                NSString *name = [d[@"name"] isKindOfClass:NSString.class] ? d[@"name"] : nil;
                on_main(^{
                    host(d[@"bot"], name, false, 0, ^(NSString *why) {
                        NSMutableData *line = [[NSJSONSerialization dataWithJSONObject:why ? @{ @"error": why } : @{ @"ok": @YES } options:0 error:NULL] mutableCopy];
                        [line appendBytes:"\n" length:1];
                        (void)!write(c, line.bytes, line.length);
                        close(c);
                    });
                });
            }
        }];
    }
}

// What the drawing asks of it. True: it's this one's.
bool lent_does(uint32_t window, NSString *key, NSDictionary *d) {
    if ([d[@"do"] isEqual:@"row"]) {
        g_mine = d[@"profile"];
        g_row = d[@"tabs"];
        g_shown_in = window;
        g_front = [d[@"front"] unsignedIntValue];
        Lent *l = lent_to(@"");
        if (!g_row.count) { if (l) let_go(l); }
        else if (l.by) driven_row(l.by, g_row, g_front);
        else person_starts();
        answer(window, key, nil);
        return true;
    }
    if ([d[@"do"] isEqual:@"host"]) {
        host(d[@"bot"], d[@"name"], [d[@"force"] boolValue], [d[@"watched"] intValue], ^(NSString *why) { if (why) refuse(window, key, why); else answer(window, key, nil); });
        return true;
    }
    return false;
}
