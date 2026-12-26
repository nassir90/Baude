// A picture a reply names on the web, fetched: from the web only. An address of this computer's or its network's isn't asked, whether it's written so, a name
// leads there, or a redirect does.
#import "native.h"
#include <arpa/inet.h>
#include <netdb.h>

static const NSUInteger MOST = 32 * 1024 * 1024;

static bool four_on_the_web(uint32_t ip) {
    uint8_t a = ip >> 24, b = ip >> 16 & 255;
    return !(a == 0 || a == 10 || a == 127 || (a == 100 && b >= 64 && b < 128) || (a == 169 && b == 254) || (a == 172 && b >= 16 && b < 32) || (a == 192 && b == 168) || ip == 0xffffffff);
}

static bool on_the_web(const struct sockaddr *at) {
    if (at->sa_family == AF_INET) return four_on_the_web(ntohl(((const struct sockaddr_in *)at)->sin_addr.s_addr));
    if (at->sa_family != AF_INET6) return false;
    const struct in6_addr *ip = &((const struct sockaddr_in6 *)at)->sin6_addr;
    const uint8_t *b = ip->s6_addr;
    if (IN6_IS_ADDR_V4MAPPED(ip)) return four_on_the_web((uint32_t)b[12] << 24 | b[13] << 16 | b[14] << 8 | b[15]);
    return !(IN6_IS_ADDR_LOOPBACK(ip) || IN6_IS_ADDR_UNSPECIFIED(ip) || (b[0] & 0xfe) == 0xfc || (b[0] == 0xfe && (b[1] & 0xc0) == 0x80));
}

// `look`: the name's looked up too; else only what's written is judged, and nothing is asked.
static bool web_address(NSURL *u, bool look) {
    NSString *host = u.host.lowercaseString;
    if (![@[@"http", @"https"] containsObject:u.scheme.lowercaseString ?: @""] || !host.length || u.user || u.password) return false;
    while ([host hasSuffix:@"."]) host = [host substringToIndex:host.length - 1];
    for (NSString *end in @[@".localhost", @".local", @".lan", @".internal", @".home.arpa"]) if ([host hasSuffix:end]) return false;
    // (a bare name is the local network's)
    if (![host containsString:@"."] && ![host containsString:@":"]) return false;
    struct addrinfo ask = { .ai_socktype = SOCK_STREAM, .ai_flags = look ? 0 : AI_NUMERICHOST }, *all = NULL;
    int no = getaddrinfo(host.UTF8String, NULL, &ask, &all);
    if (!look && no == EAI_NONAME) return true;
    if (no || !all) return false;
    bool good = true;
    for (struct addrinfo *a = all; a; a = a->ai_next) good = good && on_the_web(a->ai_addr);
    freeaddrinfo(all);
    return good;
}

@interface Fetching : NSObject <NSURLSessionDataDelegate>
@end
@implementation Fetching {
    @public uint32_t window;
    NSString *key;
    NSMutableData *got;
    NSString *why;
    int turns;
}
- (void)URLSession:(NSURLSession *)s task:(NSURLSessionTask *)t willPerformHTTPRedirection:(NSHTTPURLResponse *)r newRequest:(NSURLRequest *)to completionHandler:(void (^)(NSURLRequest *))go {
    bool on = ++turns <= 5 && web_address(to.URL, true);
    if (!on) why = @"it leads off the web";
    go(on ? to : nil);
}
- (void)URLSession:(NSURLSession *)s dataTask:(NSURLSessionDataTask *)t didReceiveResponse:(NSURLResponse *)r completionHandler:(void (^)(NSURLSessionResponseDisposition))go {
    NSInteger code = [r isKindOfClass:NSHTTPURLResponse.class] ? ((NSHTTPURLResponse *)r).statusCode : 0;
    if (!why && (code < 200 || code > 299)) why = [NSString stringWithFormat:@"%@: %ld", r.URL.absoluteString, (long)code];
    if (!why && r.expectedContentLength > (long long)MOST) why = @"it's too large";
    go(why ? NSURLSessionResponseCancel : NSURLSessionResponseAllow);
}
- (void)URLSession:(NSURLSession *)s dataTask:(NSURLSessionDataTask *)t didReceiveData:(NSData *)d {
    if (got.length + d.length > MOST) { why = @"it's too large"; [t cancel]; return; }
    [got appendData:d];
}
- (void)URLSession:(NSURLSession *)s task:(NSURLSessionTask *)t didCompleteWithError:(NSError *)e {
    if (why || e) refuse(window, key, why ?: e.localizedDescription);
    else answer(window, key, @{ @"data": [got base64EncodedStringWithOptions:0], @"size": @(got.length) });
    [s finishTasksAndInvalidate];
}
@end

// (off the main thread: the name is looked up here)
void fetch_picture(uint32_t window, NSString *key, NSString *url) {
    NSURL *u = [NSURL URLWithString:url];
    note([@"! fetch " stringByAppendingString:url]);
    if (!u || !web_address(u, false)) return refuse(window, key, @"not an address on the web");
    // A test asks nothing of the web: its pictures are the files of a folder of its own, by the end of their address.
    if (g_headless || g_quiet) {
        const char *folder = getenv("BAUDE_TEST_WEB");
        NSString *name = u.lastPathComponent;
        NSData *d = folder && name.length && ![name containsString:@"/"] && ![name isEqualToString:@".."] ? [NSData dataWithContentsOfFile:[@(folder) stringByAppendingPathComponent:name]] : nil;
        if (!d) return refuse(window, key, @"nothing's fetched in a test");
        return answer(window, key, @{ @"data": [d base64EncodedStringWithOptions:0], @"size": @(d.length) });
    }
    if (!web_address(u, true)) return refuse(window, key, @"not an address on the web");
    Fetching *f = [Fetching new];
    f->window = window; f->key = key; f->got = [NSMutableData data];
    NSURLSessionConfiguration *c = NSURLSessionConfiguration.ephemeralSessionConfiguration;
    c.timeoutIntervalForResource = 60;
    c.HTTPShouldSetCookies = NO;
    [[[NSURLSession sessionWithConfiguration:c delegate:f delegateQueue:nil] dataTaskWithURL:u] resume];
}
