// ☰ → Quit Baude ends each Emission here too (rust/client-core/src/restart.rs, `quit_emissions`). A Bot's browser takes `quit` on its profile's socket, in the
// folder `emission-blood` beside the host's own; the person's own window has one there for this alone, `window-PID.sock`. The folder is
// ours alone: the Rust apps' is `emission`, and Quit in ours never ends one of theirs.
#import "native.h"
#import <CommonCrypto/CommonDigest.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/un.h>

static NSString *g_ours, *g_run;

// (a test that names no folder never reaches the person's)
static NSString *folder(NSString *run) {
    bool named = [NSProcessInfo.processInfo.environment[@"BAUDE_RUNTIME_DIR"] length] > 0;
    return (g_headless || g_quiet) && !named ? nil : [run stringByAppendingPathComponent:@"emission-blood"];
}

static bool address(NSString *path, struct sockaddr_un *a) {
    const char *p = path.fileSystemRepresentation;
    memset(a, 0, sizeof *a);
    a->sun_family = AF_UNIX;
    if (strlen(p) >= sizeof a->sun_path) return false;
    strcpy(a->sun_path, p);
    return true;
}

static int dial(NSString *path) {
    struct sockaddr_un a;
    if (!address(path, &a)) return -1;
    int s = socket(AF_UNIX, SOCK_STREAM, 0);
    if (s < 0) return -1;
    int on = 1;
    struct timeval t = { .tv_sec = 3 };
    setsockopt(s, SOL_SOCKET, SO_NOSIGPIPE, &on, sizeof on);
    setsockopt(s, SOL_SOCKET, SO_SNDTIMEO, &t, sizeof t);
    if (connect(s, (struct sockaddr *)&a, sizeof a)) { close(s); return -1; }
    return s;
}

// Where the browser that has a profile listens, as its host finds it (browsers/profiles.blood, `socket_of`).
static NSString *socket_of(NSString *data, NSString *profile) {
    NSString *at = folder(g_run);
    if (!at) return nil;
    NSMutableData *key = [[data dataUsingEncoding:NSUTF8StringEncoding] mutableCopy];
    [key appendBytes:"" length:1];
    [key appendData:[profile dataUsingEncoding:NSUTF8StringEncoding]];
    uint8_t h[CC_SHA1_DIGEST_LENGTH];
    CC_SHA1(key.bytes, (CC_LONG)key.length, h);
    NSMutableString *name = [NSMutableString new];
    for (int i = 0; i < 10; i++) [name appendFormat:@"%02x", h[i]];
    NSString *path = [NSString stringWithFormat:@"%@/%@.sock", at, name];
    return path.length > 100 ? [NSString stringWithFormat:@"/tmp/emission-blood-%d/%@.sock", getuid(), name] : path;
}
// -1 when none's listening.
int bot_dial(NSString *data, NSString *profile) {
    NSString *path = socket_of(data, profile);
    return path ? dial(path) : -1;
}
NSString *bot_run(void) { return g_run; }

// Where Baude itself listens: its host asks there before it starts a Bot's browser.
NSString *home_path(void) { return socket_of(bot_data(), @"home"); }

void native_quit_emissions(const uint8_t *run, size_t n) {
    @autoreleasepool {
        g_run = [[NSString alloc] initWithBytes:run length:n encoding:NSUTF8StringEncoding];
        NSString *at = folder(g_run), *home = home_path().lastPathComponent;
        if (!at) return;
        for (NSString *name in [NSFileManager.defaultManager contentsOfDirectoryAtPath:at error:nil]) {
            if (![name hasSuffix:@".sock"] || [name isEqualToString:home]) continue;
            int s = dial([at stringByAppendingPathComponent:name]);
            if (s < 0) continue;
            static const char say[] = "{\"op\": \"quit\"}\n";
            (void)!write(s, say, sizeof say - 1);
            close(s);
            note([@"! quits " stringByAppendingString:name]);
        }
    }
}

static int listens(NSString *path) {
    struct sockaddr_un a;
    int s = address(path, &a) ? socket(AF_UNIX, SOCK_STREAM, 0) : -1;
    if (s < 0) return -1;
    fcntl(s, F_SETFD, FD_CLOEXEC);
    unlink(a.sun_path);
    mode_t was = umask(0077);
    int bad = bind(s, (struct sockaddr *)&a, sizeof a) || listen(s, 16);
    umask(was);
    if (bad) { close(s); return -1; }
    return s;
}
static NSString *g_home;
// Baude's own socket, unless another Baude's there: -1.
int home_listens(NSString *run) {
    if (g_home) return -1;
    g_run = run;
    NSString *path = home_path();
    if (!path) return -1;
    int there = dial(path);
    if (there >= 0) { close(there); return -1; }
    [NSFileManager.defaultManager createDirectoryAtPath:path.stringByDeletingLastPathComponent withIntermediateDirectories:YES attributes:@{ NSFilePosixPermissions: @0700 } error:nil];
    int s = listens(path);
    if (s >= 0) g_home = path;
    return s;
}

// The person's own window can be told to go.
void native_quit_listens(const uint8_t *run, size_t n) {
    @autoreleasepool {
        NSString *up = [[NSString alloc] initWithBytes:run length:n encoding:NSUTF8StringEncoding], *at = folder(up);
        g_run = up;
        if (!at) return;
        [NSFileManager.defaultManager createDirectoryAtPath:at withIntermediateDirectories:YES attributes:@{ NSFilePosixPermissions: @0700 } error:nil];
        // (left by one that was killed)
        for (NSString *name in [NSFileManager.defaultManager contentsOfDirectoryAtPath:at error:nil]) {
            int pid = [name hasPrefix:@"window-"] ? [name substringFromIndex:7].intValue : 0;
            if (pid > 0 && kill(pid, 0) && errno == ESRCH) unlink([at stringByAppendingPathComponent:name].fileSystemRepresentation);
        }
        NSString *path = [at stringByAppendingPathComponent:[NSString stringWithFormat:@"window-%d.sock", getpid()]];
        int s = listens(path);
        if (s < 0) return;
        g_ours = path;
        dispatch_async(dispatch_get_global_queue(QOS_CLASS_UTILITY, 0), ^{
            for (;;) {
                int c = accept(s, NULL, NULL);
                if (c < 0) { if (errno == EINTR || errno == ECONNABORTED) continue; return; }
                struct timeval t = { .tv_sec = 3 };
                setsockopt(c, SOL_SOCKET, SO_RCVTIMEO, &t, sizeof t);
                char b[256];
                ssize_t got = read(c, b, sizeof b);
                close(c);
                @autoreleasepool {
                    NSDictionary *d = got > 0 ? [NSJSONSerialization JSONObjectWithData:[NSData dataWithBytes:b length:(size_t)got] options:0 error:nil] : nil;
                    if ([d isKindOfClass:NSDictionary.class] && [d[@"op"] isEqual:@"quit"]) on_main(^{ app_quits(); });
                }
            }
        });
    }
}

void quits_end(void) {
    if (g_ours) unlink(g_ours.fileSystemRepresentation);
    if (g_home) unlink(g_home.fileSystemRepresentation);
}
