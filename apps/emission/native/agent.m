// A browser out of sight for Claude's tools: one window nobody sees, a page a tab. The pages are the desktop shell's own (web.m, driven.m), and
// each thing asked of them has a ticket: ask() is answered on the main thread, took() looks whether it's been. Or the pages are in another program, the one that
// started this (`far`): what's asked goes to it on this one's input, a line each, and so do its answers come.
#include "../../../desktop/native/web.m"
#include "../../../desktop/native/route.m"

bool g_headless = false, g_quiet = false;
NSString *g_folder;

static Driven *g_own;
static NSMutableDictionary<NSNumber *, NSData *> *g_said;
static NSLock *g_lock;
static bool g_far, g_over;
static dispatch_semaphore_t g_ended;

// ---- What web.m asks of the shell it's in ----

// (passwords, and other browsers' sign-ins, are the person's own window's alone)
bool sign_ins(uint32_t window, NSString *key, NSDictionary *d, WKWebView *page, WKContentWorld *world, WKHTTPCookieStore *to) { (void)window; (void)key; (void)d; (void)page; (void)world; (void)to; return false; }
void passwords_forget(NSString *profile) { (void)profile; }
void bots(uint32_t window, NSString *key) { refuse(window, key, @"not this one's to do"); }
void cookies_to_bot(uint32_t window, NSString *key, NSDictionary *d, NSArray *cookies) { (void)d; (void)cookies; refuse(window, key, @"not this one's to do"); }

bool lent_does(uint32_t window, NSString *key, NSDictionary *d) { (void)window; (void)key; (void)d; return false; }
void on_main(void (^what)(void)) { dispatch_async(dispatch_get_main_queue(), what); }
void note(NSString *line) { (void)line; }
NSWindow *window_of(uint32_t n) { (void)n; return nil; }
NSView *drawing_of(NSWindow *w) { return w.contentView; }
double app_scale(NSWindow *w);
double app_scale(NSWindow *w) { (void)w; return 1; }
NSURL *address_of(NSString *text) {
    if ([text hasPrefix:@"/"]) return [NSURL fileURLWithPath:text];
    return [NSURL URLWithString:text] ?: [NSURL URLWithString:[text stringByAddingPercentEncodingWithAllowedCharacters:NSCharacterSet.URLFragmentAllowedCharacterSet]];
}
static void kept(NSNumber *ticket, NSData *d) {
    [g_lock lock];
    // (one nobody waits for any more isn't kept)
    if (g_said[ticket]) g_said[ticket] = d;
    [g_lock unlock];
}
void answer(uint32_t window, NSString *key, id json) {
    (void)window;
    if (!key.length) return;
    driven_done(key);
    kept(@(key.longLongValue), [NSJSONSerialization dataWithJSONObject:json ?: @{} options:0 error:NULL] ?: [@"{}" dataUsingEncoding:NSUTF8StringEncoding]);
}
void say_bytes(uint32_t window, uint32_t what, NSString *key, const void *bytes, size_t len, const void *from) { (void)window; (void)what; (void)key; (void)bytes; (void)len; (void)from; }
void refuse(uint32_t window, NSString *key, NSString *why) { answer(window, key, @{ @"error": why.length ? why : @"it didn't work" }); }

void tell(uint32_t window, NSString *op, id json) { (void)window; (void)op; (void)json; }

// ---- Pages in another program ----

static void sent(NSData *line) {
    @synchronized (NSFileHandle.class) {
        for (size_t i = 0; i < line.length;) { ssize_t n = write(0, (const char *)line.bytes + i, line.length - i); if (n < 0 && errno == EINTR) continue; if (n <= 0) return; i += (size_t)n; }
    }
}
// Its answers, `<ticket> <json>` a line, till it goes.
static void hears(void) {
    read_lines(0, ^(const char *at, const char *end) {
        char *on = NULL;
        long long ticket = strtoll(at, &on, 10);
        if (*on == ' ') kept(@(ticket), [NSData dataWithBytes:on + 1 length:(size_t)(end - on - 1)]);
    });
    [g_lock lock];
    g_over = true;
    for (NSNumber *t in g_said.allKeys) if (!g_said[t].length) g_said[t] = [@"{\"error\":\"its window was closed\"}" dataUsingEncoding:NSUTF8StringEncoding];
    [g_lock unlock];
}
// What this one's come to, for the program whose pages they are.
void emission_tells(const uint8_t *p, size_t n) {
    @autoreleasepool { NSMutableData *d = [NSMutableData dataWithBytes:p length:n]; [d appendBytes:"\n" length:1]; sent(d); }
}
bool emission_over(void) { [g_lock lock]; bool over = g_over; [g_lock unlock]; return over; }

// ---- Blood's side ----

// {profile, w, h, quiet, failure: a page that couldn't be opened, scripts, far: the pages are the program's that started this}
void emission_begin(const uint8_t *p, size_t n) {
    @autoreleasepool {
        NSDictionary *d = [NSJSONSerialization JSONObjectWithData:[NSData dataWithBytes:p length:n] options:0 error:NULL];
        g_quiet = [d[@"quiet"] boolValue];
        g_said = [NSMutableDictionary dictionary];
        g_lock = [NSLock new];
        g_ended = dispatch_semaphore_create(0);
        g_far = [d[@"far"] boolValue];
        if (g_far) {
            emission_tells(p, n);
            [NSThread detachNewThreadWithBlock:^{ hears(); }];
            return;
        }
        [NSApplication sharedApplication];
        [NSApp setActivationPolicy:NSApplicationActivationPolicyProhibited];
        g_own = driven_new(d, false);
    }
}
void emission_run(void) { if (g_far) dispatch_semaphore_wait(g_ended, DISPATCH_TIME_FOREVER); else [NSApp run]; }
void emission_stop(void) {
    if (g_far) { dispatch_semaphore_signal(g_ended); return; }
    on_main(^{
        driven_end(g_own);
        [NSApp stop:nil];
        // (stop's only looked at after an event)
        [NSApp postEvent:[NSEvent otherEventWithType:NSEventTypeApplicationDefined location:NSZeroPoint modifierFlags:0 timestamp:0 windowNumber:0 context:nil subtype:0 data1:0 data2:0] atStart:YES];
    });
}
uint64_t emission_ask(const uint8_t *p, size_t n) {
    static uint64_t last;
    @autoreleasepool {
        NSDictionary *d = [NSJSONSerialization JSONObjectWithData:[NSData dataWithBytes:p length:n] options:0 error:NULL];
        [g_lock lock];
        uint64_t ticket = ++last;
        g_said[@(ticket)] = NSData.data;
        [g_lock unlock];
        NSString *key = [NSString stringWithFormat:@"%llu", ticket];
        if (!d) refuse(1, key, @"bad request");
        else if (g_far && emission_over()) refuse(1, key, @"its window was closed");
        else if (g_far) {
            NSMutableData *line = [[[key stringByAppendingString:@" "] dataUsingEncoding:NSUTF8StringEncoding] mutableCopy];
            [line appendBytes:p length:n];
            [line appendBytes:"\n" length:1];
            sent(line);
        }
        else on_main(^{ driven_did(g_own, key, d); });
        return ticket;
    }
}
// How long its answer is, 0 while there's none.
uint64_t emission_took(uint64_t ticket) {
    @autoreleasepool { [g_lock lock]; uint64_t n = g_said[@(ticket)].length; [g_lock unlock]; return n; }
}
// Its answer, or with no room for it nothing: nobody waits for it any more.
void emission_take(uint64_t ticket, uint8_t *out, size_t room) {
    @autoreleasepool {
        [g_lock lock];
        NSData *d = g_said[@(ticket)];
        if (room && d.length <= room) memcpy(out, d.bytes, d.length);
        [g_said removeObjectForKey:@(ticket)];
        [g_lock unlock];
    }
}
