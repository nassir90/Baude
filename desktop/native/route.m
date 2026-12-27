// Which way a profile's pages go out: this computer's own, or one of the person's hosts by ssh, as a SOCKS proxy that's the profile's alone. The Mac's own
// settings aren't touched, and nothing's read on the way. An address of this computer's (a sign-in that comes back to localhost) goes by it too: WebKit takes
// no proxy for those, so the ports asked for are listened on here and carried over.
#import "native.h"
#include "relay.h"
#import <Network/Network.h>
#import <objc/runtime.h>
#import <netinet/in.h>
#import <sys/socket.h>

static NSString *const LOCAL = @"This device";

@interface Route : NSObject
@property NSString *profile, *node;
@property NSTask *ssh;
@property uint16_t port;
@property bool lost;
@property NSMutableDictionary<NSNumber *, NSArray *> *ports;
@end
@implementation Route
@end
static NSMutableDictionary<NSString *, Route *> *g_routes;

// [[id, name]], this device first: those of Baude's hosts it reaches by ssh itself.
static NSArray *nodes(void) {
    NSString *own = NSProcessInfo.processInfo.environment[@"BAUDE_HOSTS_HOME"];
    NSString *at = own.length ? own : g_quiet || g_headless ? @"/nowhere" : [NSHomeDirectory() stringByAppendingPathComponent:@".config/baude-blood"];
    NSData *file = [NSData dataWithContentsOfFile:[at stringByAppendingPathComponent:@"hosts.json"]];
    id all = file ? [NSJSONSerialization JSONObjectWithData:file options:0 error:nil] : nil;
    NSMutableArray *out = [NSMutableArray array];
    NSMutableSet *seen = [NSMutableSet set];
    if ([all isKindOfClass:NSDictionary.class]) for (NSDictionary *h in all[@"hosts"]) {
        NSDictionary *w = h[@"where"];
        NSString *dest = w[@"dest"];
        if (![w[@"via"] isEqual:@"ssh"] || [h[@"off"] boolValue] || !dest.length || [dest hasPrefix:@"-"] || [seen containsObject:dest]) continue;
        [seen addObject:dest];
        [out addObject:@[dest, [h[@"alias"] length] ? h[@"alias"] : [h[@"name"] length] ? h[@"name"] : dest]];
    }
    [out sortUsingComparator:^(NSArray *a, NSArray *b) { return [a[1] caseInsensitiveCompare:b[1]]; }];
    [out insertObject:@[LOCAL, LOCAL] atIndex:0];
    return out;
}

static void said(uint32_t window, NSString *key, NSString *profile) {
    Route *r = g_routes[profile];
    answer(window, key, @{ @"exit_nodes": nodes(), @"exit_node": r.node ?: LOCAL, @"offline": @(r.lost) });
}

static int bound(bool six, uint16_t port, uint16_t *got) {
    int s = socket(six ? AF_INET6 : AF_INET, SOCK_STREAM, 0), on = 1;
    if (s < 0) return -1;
    fcntl(s, F_SETFD, FD_CLOEXEC);
    struct sockaddr_in a = { .sin_len = sizeof a, .sin_family = AF_INET, .sin_port = htons(port), .sin_addr.s_addr = htonl(INADDR_LOOPBACK) };
    struct sockaddr_in6 b = { .sin6_len = sizeof b, .sin6_family = AF_INET6, .sin6_port = htons(port), .sin6_addr = IN6ADDR_LOOPBACK_INIT };
    // (one let go of a moment ago is still the system's for a while: taken again if nobody answers at it, never from under somebody)
    if (port) {
        int c = socket(six ? AF_INET6 : AF_INET, SOCK_STREAM, 0);
        bool there = c >= 0 && !connect(c, six ? (struct sockaddr *)&b : (struct sockaddr *)&a, six ? sizeof b : sizeof a);
        if (c >= 0) close(c);
        if (there) { close(s); return -1; }
        setsockopt(s, SOL_SOCKET, SO_REUSEADDR, &on, sizeof on);
    }
    if (six) setsockopt(s, IPPROTO_IPV6, IPV6_V6ONLY, &on, sizeof on);
    if (bind(s, six ? (struct sockaddr *)&b : (struct sockaddr *)&a, six ? sizeof b : sizeof a) || listen(s, 64)) { close(s); return -1; }
    if (got) { socklen_t n = sizeof a; if (!getsockname(s, (struct sockaddr *)&a, &n)) *got = ntohs(a.sin_port); }
    return s;
}

static bool all_of(int s, void *b, size_t n, bool out) {
    for (size_t i = 0; i < n;) { ssize_t k = out ? write(s, (char *)b + i, n - i) : read(s, (char *)b + i, n - i); if (k <= 0) { if (k < 0 && errno == EINTR) continue; return false; } i += (size_t)k; }
    return true;
}
static void pour(int from, int to) {
    char b[16384];
    for (ssize_t n; (n = read(from, b, sizeof b)) > 0 || (n < 0 && errno == EINTR);) if (n > 0 && !all_of(to, b, (size_t)n, true)) break;
    shutdown(to, SHUT_WR);
    shutdown(from, SHUT_RD);
}
// One connection to a port here, to the same port there by way of the proxy.
static void carried(int c, uint16_t proxy, uint16_t port) {
    int s = socket(AF_INET, SOCK_STREAM, 0), on = 1;
    struct sockaddr_in a = { .sin_len = sizeof a, .sin_family = AF_INET, .sin_port = htons(proxy), .sin_addr.s_addr = htonl(INADDR_LOOPBACK) };
    uint8_t hello[3] = { 5, 1, 0 }, ask[10] = { 5, 1, 0, 1, 127, 0, 0, 1, (uint8_t)(port >> 8), (uint8_t)port }, got[10];
    for (int f = 0; f < 2; f++) { int x = f ? s : c; setsockopt(x, SOL_SOCKET, SO_NOSIGPIPE, &on, sizeof on); fcntl(x, F_SETFD, FD_CLOEXEC); }
    if (s >= 0 && !connect(s, (struct sockaddr *)&a, sizeof a) && all_of(s, hello, 3, true) && all_of(s, got, 2, false) && !got[1] && all_of(s, ask, 10, true) && all_of(s, got, 10, false) && !got[1]) {
        dispatch_group_t g = dispatch_group_create();
        dispatch_group_async(g, dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{ pour(c, s); });
        pour(s, c);
        dispatch_group_wait(g, DISPATCH_TIME_FOREVER);
    }
    if (s >= 0) close(s);
    close(c);
}

// Why a port of this computer's can't be carried, or nil once it is.
static NSString *carry(Route *r, uint16_t port) {
    if (r.ports[@(port)]) return nil;
    if (r.ports.count >= 16 || !port || port == r.port) return @"Cannot forward this port. Reconnect to release previous ports.";
    int four = bound(false, port, NULL), six = four < 0 ? -1 : bound(true, port, NULL);
    if (four < 0 || six < 0) { if (four >= 0) close(four); return [NSString stringWithFormat:@"Local port %d is unavailable. Navigation blocked.", port]; }
    uint16_t proxy = r.port;
    NSMutableArray *held = [NSMutableArray array];
    for (NSNumber *n in @[@(four), @(six)]) {
        int s = n.intValue;
        fcntl(s, F_SETFL, O_NONBLOCK);
        dispatch_source_t from = dispatch_source_create(DISPATCH_SOURCE_TYPE_READ, (uintptr_t)s, 0, dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0));
        dispatch_source_set_event_handler(from, ^{
            for (int c; (c = accept(s, NULL, NULL)) >= 0;) { fcntl(c, F_SETFL, 0); [NSThread detachNewThreadWithBlock:^{ carried(c, proxy, port); }]; }
        });
        dispatch_source_set_cancel_handler(from, ^{ close(s); });
        dispatch_resume(from);
        [held addObject:from];
    }
    r.ports[@(port)] = held;
    return nil;
}

static void ended(Route *r) {
    r.ssh.terminationHandler = nil;
    if (r.ssh.isRunning) [r.ssh terminate];
    for (NSArray *held in r.ports.allValues) for (dispatch_source_t s in held) dispatch_source_cancel(s);
    [r.ports removeAllObjects];
}

static bool set(WKWebsiteDataStore *store, uint16_t port) {
    if (@available(macOS 14.0, *)) {
        if (!port) { store.proxyConfigurations = @[]; return true; }
        nw_proxy_config_t p = nw_proxy_config_create_socksv5(nw_endpoint_create_host("127.0.0.1", [NSString stringWithFormat:@"%d", port].UTF8String));
        // (what can't go by it doesn't go at all: never by this computer's own way instead)
        nw_proxy_config_set_failover_allowed(p, false);
        store.proxyConfigurations = @[p];
        return true;
    }
    return false;
}

// Nil when a page may go there. Only on the main thread, as all of this but what's carried.
NSString *route_goes(NSString *profile, NSURL *u) {
    Route *r = g_routes[profile ?: @""];
    if (!r) return nil;
    if (r.lost) return @"SSH route disconnected. Choose a network to reconnect.";
    NSMutableArray<NSURL *> *all = [NSMutableArray arrayWithObject:u];
    for (NSURLQueryItem *q in [NSURLComponents componentsWithURL:u resolvingAgainstBaseURL:NO].queryItems) if ([q.name isEqual:@"redirect_uri"]) { NSURL *to = [NSURL URLWithString:q.value ?: @""]; if (to) [all addObject:to]; }
    for (NSURL *x in all) {
        bool safe = [x.scheme.lowercaseString isEqual:@"https"];
        if ((!safe && ![x.scheme.lowercaseString isEqual:@"http"]) || ![@[@"localhost", @"127.0.0.1", @"::1", @"[::1]"] containsObject:x.host.lowercaseString ?: @""]) continue;
        NSString *why = carry(r, x.port ? x.port.unsignedShortValue : safe ? 443 : 80);
        if (why) return why;
    }
    return nil;
}

void routes_end(void) { for (Route *r in g_routes.allValues) ended(r); [g_routes removeAllObjects]; }

void route_forget(NSString *profile, WKWebsiteDataStore *store) {
    Route *r = g_routes[profile ?: @""];
    if (!r) return;
    ended(r);
    [g_routes removeObjectForKey:profile];
    set(store, 0);
}

// A way that was to be there again and isn't: its pages go nowhere, sooner than by this computer's own.
static bool held_back(NSDictionary *d, NSString *profile, NSString *to, WKWebsiteDataStore *store) {
    if (![d[@"hold"] boolValue] || g_routes[profile]) return false;
    Route *r = [Route new];
    r.profile = profile;
    r.node = to;
    r.lost = true;
    r.ports = [NSMutableDictionary dictionary];
    set(store, 1);
    g_routes[profile] = r;
    return true;
}

void route(uint32_t window, NSString *key, NSDictionary *d, WKWebsiteDataStore *store) {
    if (!g_routes) g_routes = [NSMutableDictionary dictionary];
    NSString *profile = d[@"profile"] ?: @"", *to = d[@"node"];
    if (!to) return said(window, key, profile);
    if ([to isEqual:LOCAL]) { route_forget(profile, store); return said(window, key, profile); }
    bool known = false;
    for (NSArray *n in nodes()) known |= [n[0] isEqual:to];
    if (!known) return held_back(d, profile, to, store) ? said(window, key, profile) : refuse(window, key, @"This SSH host is no longer active");
    Route *r = [Route new];
    r.profile = profile;
    r.node = to;
    r.ports = [NSMutableDictionary dictionary];
    uint16_t port = 0;
    int s = bound(false, 0, &port);
    if (s >= 0) close(s);
    if (!port) return refuse(window, key, @"no port to be had");
    r.port = port;
    const char *own = getenv("BAUDE_SSH");
    if (g_quiet && !(own && *own)) return refuse(window, key, @"a test reaches no host");
    NSTask *t = [NSTask new];
    t.executableURL = [NSURL fileURLWithPath:own && *own ? @(own) : @"/usr/bin/ssh"];
    // (a connection of its own: a shared one could keep the port after this ends)
    t.arguments = @[@"-T", @"-oBatchMode=yes", @"-oStrictHostKeyChecking=yes", @"-oExitOnForwardFailure=yes", @"-oConnectTimeout=10", @"-oServerAliveInterval=15", @"-oServerAliveCountMax=2",
                    @"-oControlMaster=no", @"-oControlPath=none", @"-D", [NSString stringWithFormat:@"127.0.0.1:%d", port], @"--", to, @"printf R; cat >/dev/null"];
    NSPipe *in = [NSPipe pipe], *out = [NSPipe pipe];
    // (its input's end is held by this app alone: gone, however it goes, the way goes too)
    fcntl(in.fileHandleForWriting.fileDescriptor, F_SETFD, FD_CLOEXEC);
    t.standardInput = in;
    t.standardOutput = out;
    t.standardError = NSFileHandle.fileHandleWithNullDevice;
    r.ssh = t;
    __block bool over = false;
    void (^done)(bool) = ^(bool ok) {
        if (over) return;
        over = true;
        out.fileHandleForReading.readabilityHandler = nil;
        if (!ok || !set(store, port)) { ended(r); if (held_back(d, profile, to, store)) return said(window, key, profile); return refuse(window, key, ok ? @"Browser routing requires macOS 14 or newer" : [@"Could not open the SSH route to " stringByAppendingString:to]); }
        Route *was = g_routes[profile];
        if (was) ended(was);
        g_routes[profile] = r;
        // (pages stay on the way that's gone, going nowhere, till another's chosen)
        t.terminationHandler = ^(NSTask *x) { (void)x; on_main(^{ if (g_routes[profile] != r) return; r.lost = true; tell(EVERY, @"exit", @{ @"profile": profile, @"node": to, @"offline": @YES }); }); };
        if (!t.isRunning) { r.lost = true; tell(EVERY, @"exit", @{ @"profile": profile, @"node": to, @"offline": @YES }); }
        said(window, key, profile);
    };
    out.fileHandleForReading.readabilityHandler = ^(NSFileHandle *h) { NSData *b = h.availableData; bool ok = b.length && *(const char *)b.bytes == 'R'; on_main(^{ done(ok); }); };
    objc_setAssociatedObject(r, "in", in, OBJC_ASSOCIATION_RETAIN);
    NSError *e = nil;
    if (![t launchAndReturnError:&e]) return refuse(window, key, e.localizedDescription);
    dispatch_after(dispatch_time(DISPATCH_TIME_NOW, 15 * NSEC_PER_SEC), dispatch_get_main_queue(), ^{ done(false); });
}

// ---- A sign-in's way back to this computer (relay.c)

void relay_asked(uint16_t port, uint64_t id, const char *path) {
    @autoreleasepool {
        NSString *at = @(path);
        if (!at) return relay_page(id, 404, "text/plain", "Not Found", 9, NULL);
        tell(EVERY, @"relay", @{ @"port": @(port), @"id": [NSString stringWithFormat:@"%llu", id], @"path": at });
    }
}
const char *relay_silent(void) { return "it didn't answer"; }
void relay(uint32_t window, NSString *key, NSDictionary *d) {
    if (d[@"id"]) {
        NSData *body = [[d[@"body"] description] ?: @"" dataUsingEncoding:NSUTF8StringEncoding];
        relay_page(strtoull([d[@"id"] description].UTF8String, NULL, 10), [d[@"status"] intValue], [[d[@"type"] description] UTF8String], body.bytes, body.length, [[d[@"location"] description] UTF8String]);
        return answer(window, key, nil);
    }
    int port = [d[@"port"] intValue];
    // (a test never takes the person's own sign-in's)
    if (g_quiet && port == 1455) return answer(window, key, @{ @"taken": @YES });
    if (port <= 0 || port > 65535) { relay_shut(); return answer(window, key, nil); }
    answer(window, key, @{ @"taken": (relay_open((uint16_t)port) ? @NO : @YES) });
}
