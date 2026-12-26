// A Bot's way to this process's terminals (rust/client-core/src/terminal/link.rs): a socket named by the process in `<run>/multiplex-blood`, a line of JSON asked and
// one answered. What's asked goes to the app as "link", the number it's to be answered by first; `native_link_answer` gives it its line. And a start of
// Multiplex with one running already is a tab of that one's (`native_hand_over`). The folder is ours alone: the Rust apps' is `<run>/multiplex`, and neither's
// terminals are ever opened in the other's.
#import "native.h"
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/un.h>

static NSString *g_ours;
static NSMutableDictionary<NSNumber *, NSNumber *> *g_asked;

static bool own_dir(NSString *path) {
    [NSFileManager.defaultManager createDirectoryAtPath:path withIntermediateDirectories:YES attributes:@{ NSFilePosixPermissions: @0700 } error:nil];
    struct stat st;
    if (lstat(path.fileSystemRepresentation, &st) || !S_ISDIR(st.st_mode) || st.st_uid != getuid()) return false;
    return !(st.st_mode & 077) || !chmod(path.fileSystemRepresentation, 0700);
}

// (a test that names no folder never reaches the person's, nor the one in /tmp)
static NSString *folder(const uint8_t *run, size_t n) {
    NSString *up = [[NSString alloc] initWithBytes:run length:n encoding:NSUTF8StringEncoding], *at = [up stringByAppendingPathComponent:@"multiplex-blood"];
    // (asked before the app has begun, too)
    bool test = [NSProcessInfo.processInfo.environment[@"BAUDE_QUIET"] length] > 0;
    for (NSString *a in NSProcessInfo.processInfo.arguments) if ([a hasPrefix:@"--headless"]) test = true;
    if (test && ![NSProcessInfo.processInfo.environment[@"BAUDE_RUNTIME_DIR"] length]) return nil;
    if (strlen(at.fileSystemRepresentation) + 13 > 100) {
        if (test) return nil;
        at = [NSString stringWithFormat:@"/tmp/multiplex-blood-%u", getuid()];
    } else if (!own_dir(up)) return nil;
    return own_dir(at) ? at : nil;
}

static int sock(NSString *path, struct sockaddr_un *a) {
    const char *p = path.fileSystemRepresentation;
    memset(a, 0, sizeof *a);
    a->sun_family = AF_UNIX;
    if (strlen(p) >= sizeof a->sun_path) return -1;
    strcpy(a->sun_path, p);
    int s = socket(AF_UNIX, SOCK_STREAM, 0), on = 1;
    if (s < 0) return -1;
    fcntl(s, F_SETFD, FD_CLOEXEC);
    setsockopt(s, SOL_SOCKET, SO_NOSIGPIPE, &on, sizeof on);
    return s;
}

static void within(int s, int secs) {
    struct timeval t = { .tv_sec = secs };
    setsockopt(s, SOL_SOCKET, SO_RCVTIMEO, &t, sizeof t);
    setsockopt(s, SOL_SOCKET, SO_SNDTIMEO, &t, sizeof t);
}

static bool put(int s, NSData *line) {
    const char *p = line.bytes;
    size_t left = line.length;
    while (left) {
        ssize_t n = write(s, p, left);
        if (n < 0 && errno == EINTR) continue;
        if (n <= 0) return false;
        p += n; left -= (size_t)n;
    }
    return write(s, "\n", 1) == 1;
}

// A line, without its end; nil if none came whole.
static NSData *line_of(int s) {
    NSMutableData *all = [NSMutableData new];
    char b[8192];
    while (all.length < 16 << 20) {
        ssize_t n = read(s, b, sizeof b);
        if (n < 0 && errno == EINTR) continue;
        if (n <= 0) return nil;
        char *end = memchr(b, '\n', (size_t)n);
        [all appendBytes:b length:end ? (size_t)(end - b) : (size_t)n];
        if (end) return all;
    }
    return nil;
}

void native_link_listens(const uint8_t *run, size_t n) {
    @autoreleasepool {
        if (g_ours) return;
        NSString *at = folder(run, n);
        if (!at) return;
        NSString *path = [at stringByAppendingPathComponent:[NSString stringWithFormat:@"%d.sock", getpid()]];
        struct sockaddr_un a;
        int s = sock(path, &a);
        if (s < 0) return;
        unlink(a.sun_path);
        mode_t was = umask(0077);
        int bad = bind(s, (struct sockaddr *)&a, sizeof a) || listen(s, 16);
        umask(was);
        if (bad) { close(s); return; }
        g_ours = path;
        g_asked = [NSMutableDictionary new];
        dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{
            for (int next = 1;; next++) {
                int c = accept(s, NULL, NULL);
                if (c < 0) { if (errno == EINTR || errno == ECONNABORTED) continue; return; }
                int on = 1;
                fcntl(c, F_SETFD, FD_CLOEXEC);
                setsockopt(c, SOL_SOCKET, SO_NOSIGPIPE, &on, sizeof on);
                within(c, 10);
                int me = next;
                AWAY({
                    NSData *line = line_of(c);
                    NSString *text = line ? [[NSString alloc] initWithData:line encoding:NSUTF8StringEncoding] : nil;
                    if (!text) { close(c); return; }
                    on_main(^{
                        g_asked[@(me)] = @(c);
                        tell(0, @"link", @{ @"n": @(me), @"line": text });
                    });
                });
            }
        });
    }
}

void native_link_answer(uint64_t call, const uint8_t *p, size_t n) {
    @autoreleasepool {
        NSNumber *c = g_asked[@(call)];
        if (!c) return;
        [g_asked removeObjectForKey:@(call)];
        NSData *line = [NSData dataWithBytes:p length:n];
        AWAY({ put(c.intValue, line); close(c.intValue); });
    }
}

void terms_end(void) { if (g_ours) unlink(g_ours.fileSystemRepresentation); }

static NSDictionary *ask(NSString *path, NSData *line, int secs) {
    struct sockaddr_un a;
    int s = sock(path, &a);
    if (s < 0) return nil;
    within(s, secs);
    NSDictionary *d = nil;
    if (connect(s, (struct sockaddr *)&a, sizeof a)) { if (errno == ECONNREFUSED) unlink(a.sun_path); }
    else if (put(s, line)) { NSData *got = line_of(s); if (got) d = [NSJSONSerialization JSONObjectWithData:got options:0 error:nil]; }
    close(s);
    return [d isKindOfClass:NSDictionary.class] && !d[@"error"] ? d : nil;
}

// Whether a Multiplex that runs here took it.
uint32_t native_hand_over(const uint8_t *run, size_t rn, const uint8_t *p, size_t n) {
    @autoreleasepool {
        NSString *at = folder(run, rn);
        NSData *line = [NSData dataWithBytes:p length:n], *info = [@"{\"op\":\"info\"}" dataUsingEncoding:NSUTF8StringEncoding];
        for (NSString *name in [[NSFileManager.defaultManager contentsOfDirectoryAtPath:at ?: @"" error:nil] sortedArrayUsingSelector:@selector(compare:)]) {
            if (![name hasSuffix:@".sock"] || name.intValue == getpid()) continue;
            NSString *path = [at stringByAppendingPathComponent:name];
            if ([ask(path, info, 3)[@"opens"] boolValue] && ask(path, line, 10)) return 1;
        }
        return 0;
    }
}
