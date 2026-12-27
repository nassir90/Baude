// The connections: each has a thread that reads and a queue that writes, so no size of message holds up the drawing.
#import "native.h"
#include <errno.h>
#include <fcntl.h>
#include <os/lock.h>
#include <poll.h>
#include <pthread.h>
#include <CommonCrypto/CommonDigest.h>
#include <spawn.h>
#include <stdatomic.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/wait.h>
#include <sys/un.h>

@interface Link : NSObject {
@public
    int fd;
    // The connection's over; and the app let go of it, so what it still had to say is nobody's.
    atomic_bool gone, dropped;
    // The ssh it goes by, and where what that says of itself comes; none for a socket.
    pid_t ssh;
    int errs;
}
@property(copy) NSString *key;
@property(copy) NSString *path;
@property(strong) dispatch_queue_t writes;
@end
@implementation Link
@end

static NSMutableDictionary<NSString *, Link *> *g_links;
static os_unfair_lock g_lock = OS_UNFAIR_LOCK_INIT;

bool link_stale(const void *from) { return from && atomic_load(&((__bridge Link *)from)->dropped); }

static void logged(Link *l, const char *way, const void *p, size_t n) {
    // Dedicated connections can carry sign-in codes and callback pages.
    if (!getenv("BAUDE_WIRE_LOG") || [l.key containsString:@" "]) return;
    size_t most = n > 4096 ? 4096 : n;
    NSString *s = [[NSString alloc] initWithBytes:p length:most encoding:NSUTF8StringEncoding] ?: [[NSString alloc] initWithBytes:p length:most encoding:NSISOLatin1StringEncoding];
    note([NSString stringWithFormat:@"%s %@ %@%@", way, l.key, s, n > most ? [NSString stringWithFormat:@"… (%zu bytes)", n] : @""]);
}

static void lost(Link *l, NSString *why) {
    if (atomic_exchange(&l->gone, true)) return;
    note([NSString stringWithFormat:@"- %@ %@", l.key, why]);
    NSData *d = [why dataUsingEncoding:NSUTF8StringEncoding];
    say_bytes(0, SAY_CLOSED, l.key, d.bytes, d.length, (__bridge const void *)l);
}

// It never came to be.
static void *none(Link *l, NSString *why) {
    lost(l, why);
    dispatch_resume(l.writes);
    return NULL;
}

static NSString *const NOT_HERE = @"Baude isn't running on this computer";

// ---- by ssh, which runs Baude's command there and carries its lines. Its shared connection is kept beside the socket.

static NSString *ssh_program(void) {
    const char *own = getenv("BAUDE_SSH");
    return own && *own ? @(own) : @"/usr/bin/ssh";
}

static bool own_folder(NSString *folder) {
    mkdir(folder.fileSystemRepresentation, 0700);
    struct stat st;
    return lstat(folder.fileSystemRepresentation, &st) == 0 && S_ISDIR(st.st_mode) && st.st_uid == getuid() && (st.st_mode & 077) == 0;
}

// Short enough for the socket ssh makes beside it, in a folder only this user can use; nil where there's none.
static NSString *shared_way(NSString *run, NSString *dest) {
    unsigned char h[CC_SHA256_DIGEST_LENGTH];
    NSData *d = [dest dataUsingEncoding:NSUTF8StringEncoding];
    CC_SHA256(d.bytes, (CC_LONG)d.length, h);
    NSMutableString *name = [NSMutableString stringWithString:@"b-"];
    for (int i = 0; i < 6; i++) [name appendFormat:@"%02x", h[i]];
    for (NSString *folder in @[ run, [NSString stringWithFormat:@"/tmp/baude-blood-%d", getuid()] ]) {
        NSString *path = [folder stringByAppendingPathComponent:name];
        if (strlen(path.fileSystemRepresentation) + 17 < 104 && own_folder(folder)) return path;
    }
    return nil;
}

static pid_t run(NSArray<NSString *> *args, int in_out, int errs) {
    char **argv = calloc(args.count + 1, sizeof *argv);
    for (NSUInteger i = 0; i < args.count; i++) argv[i] = strdup(args[i].UTF8String);
    posix_spawn_file_actions_t fa;
    posix_spawn_file_actions_init(&fa);
    if (in_out >= 0) { posix_spawn_file_actions_adddup2(&fa, in_out, 0); posix_spawn_file_actions_adddup2(&fa, in_out, 1); }
    else { posix_spawn_file_actions_addopen(&fa, 0, "/dev/null", O_RDWR, 0); posix_spawn_file_actions_adddup2(&fa, 0, 1); }
    posix_spawn_file_actions_adddup2(&fa, errs >= 0 ? errs : 0, 2);
    posix_spawnattr_t at;
    posix_spawnattr_init(&at);
    // (a group of its own: a ^C where the app was started isn't its; and nothing of ours left open in it)
    posix_spawnattr_setflags(&at, POSIX_SPAWN_CLOEXEC_DEFAULT | POSIX_SPAWN_SETPGROUP);
    pid_t pid = 0;
    extern char **environ;
    int bad = posix_spawnp(&pid, argv[0], &fa, &at, argv, environ);
    posix_spawn_file_actions_destroy(&fa);
    posix_spawnattr_destroy(&at);
    for (NSUInteger i = 0; i < args.count; i++) free(argv[i]);
    free(argv);
    return bad ? 0 : pid;
}

static int ssh_to(Link *l, NSString *dest, bool strict, NSString *folder) {
    int two[2], errs[2];
    if (socketpair(AF_UNIX, SOCK_STREAM, 0, two) != 0) return -1;
    if (pipe(errs) != 0) { close(two[0]); close(two[1]); return -1; }
    fcntl(two[0], F_SETFD, FD_CLOEXEC);
    fcntl(errs[0], F_SETFD, FD_CLOEXEC);
    fcntl(errs[0], F_SETFL, O_NONBLOCK);
    NSMutableArray *a = [@[ ssh_program(), @"-T", @"-o", @"BatchMode=yes", @"-o", @"ConnectTimeout=10", @"-o", @"ServerAliveInterval=15", @"-o", @"ServerAliveCountMax=3" ] mutableCopy];
    NSString *way = shared_way(folder, dest);
    if (way) [a addObjectsFromArray:@[ @"-o", @"ControlMaster=auto", @"-o", [@"ControlPath=" stringByAppendingString:way], @"-o", @"ControlPersist=60" ]];
    else [a addObjectsFromArray:@[ @"-o", @"ControlMaster=no", @"-o", @"ControlPath=none" ]];
    if (strict) [a addObjectsFromArray:@[ @"-o", @"StrictHostKeyChecking=yes" ]];
    [a addObjectsFromArray:@[ @"--", dest, @"~/.local/bin/baude-headless connect" ]];
    l->ssh = run(a, two[1], errs[1]);
    close(two[1]);
    close(errs[1]);
    if (!l->ssh) { close(two[0]); close(errs[0]); return -1; }
    l->errs = errs[0];
    return two[0];
}

// ssh ended, with the last of what it said. (Its shared connection may hold the pipe on: only what's there is read.)
static NSString *ssh_ended(Link *l, NSString *why) {
    NSMutableData *said = [NSMutableData data];
    int st = 0;
    for (int i = 0; i < 20 && waitpid(l->ssh, &st, WNOHANG) == 0; i++) { if (i == 10) kill(l->ssh, SIGTERM); if (i == 19) { kill(l->ssh, SIGKILL); waitpid(l->ssh, &st, 0); } usleep(50000); }
    uint8_t part[1024];
    for (ssize_t n; (n = read(l->errs, part, sizeof part)) > 0;) {
        [said appendBytes:part length:(size_t)n];
        if (said.length > 4096) [said replaceBytesInRange:NSMakeRange(0, said.length - 4096) withBytes:NULL length:0];
    }
    close(l->errs);
    NSString *text = [[[NSString alloc] initWithData:said encoding:NSUTF8StringEncoding] stringByTrimmingCharactersInSet:NSCharacterSet.whitespaceAndNewlineCharacterSet];
    return text.length ? text : why;
}

// A connection that's gone silent isn't gone by again: its shared one takes no more, and what still goes over it is left.
static void ssh_retire(NSString *place) {
    NSArray<NSString *> *at = [place componentsSeparatedByString:@"\n"];
    if (at.count < 2) return;
    NSDictionary *d = [NSJSONSerialization JSONObjectWithData:[at[1] dataUsingEncoding:NSUTF8StringEncoding] options:0 error:nil];
    if (![d isKindOfClass:NSDictionary.class] || ![d[@"via"] isEqual:@"ssh"]) return;
    NSString *way = shared_way([at[0] stringByDeletingLastPathComponent], d[@"dest"]);
    if (!way || access(way.fileSystemRepresentation, F_OK) != 0) return;
    dispatch_async(dispatch_get_global_queue(QOS_CLASS_UTILITY, 0), ^{
        pid_t p = run(@[ ssh_program(), @"-O", @"stop", @"-o", [@"ControlPath=" stringByAppendingString:way], @"--", d[@"dest"] ], -1, -1);
        int st;
        for (int i = 0; p && i < 100 && waitpid(p, &st, WNOHANG) == 0; i++) { if (i == 99) { kill(p, SIGKILL); waitpid(p, &st, 0); } usleep(50000); }
    });
}

static int unix_to(NSString *at) {
    struct sockaddr_un a = { .sun_family = AF_UNIX };
    const char *path = at.fileSystemRepresentation;
    int fd = socket(AF_UNIX, SOCK_STREAM, 0);
    if (fd < 0) return -1;
    if (strlen(path) >= sizeof a.sun_path) { close(fd); return -1; }
    strcpy(a.sun_path, path);
    fcntl(fd, F_SETFD, FD_CLOEXEC);
    if (connect(fd, (struct sockaddr *)&a, sizeof a) != 0) { close(fd); return -1; }
    return fd;
}

static void *reads(void *arg) {
    Link *l = (__bridge_transfer Link *)arg;
    pthread_setname_np("baude.link");
    @autoreleasepool {
        // (this computer's socket; then, for one elsewhere, a line saying where)
        NSArray<NSString *> *at = [l.path componentsSeparatedByString:@"\n"];
        NSString *why = NOT_HERE;
        int fd = -1;
        if (at.count < 2) fd = unix_to(at[0]);
        else {
            NSDictionary *d = [NSJSONSerialization JSONObjectWithData:[at[1] dataUsingEncoding:NSUTF8StringEncoding] options:0 error:nil];
            if ([d[@"via"] isEqual:@"unix"] && [d[@"path"] isKindOfClass:NSString.class]) fd = unix_to(d[@"path"]);
            else if ([d[@"via"] isEqual:@"ssh"] && [d[@"dest"] isKindOfClass:NSString.class] && ![d[@"dest"] hasPrefix:@"-"]) { fd = ssh_to(l, d[@"dest"], [d[@"strict"] boolValue], [at[0] stringByDeletingLastPathComponent]); why = @"ssh couldn't be started"; }
        }
        if (fd < 0) return none(l, why);
        int big = 1 << 20;
        setsockopt(fd, SOL_SOCKET, SO_RCVBUF, &big, sizeof big);
        os_unfair_lock_lock(&g_lock);
        bool gone = atomic_load(&l->gone);
        if (!gone) l->fd = fd;
        os_unfair_lock_unlock(&g_lock);
        if (gone) { close(fd); if (l->ssh) ssh_ended(l, @""); return none(l, NOT_HERE); }
        note([NSString stringWithFormat:@"+ %@", l.key]);
        say_bytes(0, SAY_OPENED, l.key, NULL, 0, (__bridge const void *)l);
        dispatch_resume(l.writes);
    }
    int fd = l->fd;
    size_t room = 1 << 18, held = 0, looked = 0;
    uint64_t told = clock_gettime_nsec_np(CLOCK_UPTIME_RAW);
    uint8_t *buf = malloc(room);
    for (;;) {
        if (room - held < 1 << 16) { room *= 2; buf = realloc(buf, room); }
        ssize_t n = read(fd, buf + held, room - held);
        if (n < 0 && errno == EINTR) continue;
        if (n <= 0) break;
        held += (size_t)n;
        // (a line that takes long to come isn't silence)
        uint64_t now = clock_gettime_nsec_np(CLOCK_UPTIME_RAW);
        if (now - told > 2000000000) { told = now; @autoreleasepool { say_bytes(0, SAY_HEARING, l.key, NULL, 0, (__bridge const void *)l); } }
        size_t from = 0;
        for (;;) {
            uint8_t *end = memchr(buf + looked, '\n', held - looked);
            if (!end) { looked = held; break; }
            size_t at = (size_t)(end - buf);
            if (at > from) @autoreleasepool {
                logged(l, "<", buf + from, at - from);
                say_bytes(0, SAY_LINE, l.key, buf + from, at - from, (__bridge const void *)l);
            }
            from = looked = at + 1;
        }
        if (from) { memmove(buf, buf + from, held - from); held -= from; looked -= from; }
        // (a big message's room is let go of after it)
        if (room > 1 << 22 && held < 1 << 18) { room = 1 << 18; buf = realloc(buf, room); }
    }
    free(buf);
    @autoreleasepool { lost(l, l->ssh ? ssh_ended(l, @"the connection ended") : @"the connection ended"); }
    // (closed only once nothing's still being written, so its number isn't another's by then)
    dispatch_async(l.writes, ^{ close(fd); });
    return NULL;
}

void link_open(NSString *key, NSString *path) {
    link_close(key, false);
    Link *l = [Link new];
    l->fd = -1;
    l.key = key;
    l.path = path;
    l.writes = dispatch_queue_create("baude.write", dispatch_queue_attr_make_initially_inactive(DISPATCH_QUEUE_SERIAL));
    dispatch_activate(l.writes);
    dispatch_suspend(l.writes);
    os_unfair_lock_lock(&g_lock);
    if (!g_links) g_links = [NSMutableDictionary dictionary];
    g_links[key] = l;
    os_unfair_lock_unlock(&g_lock);
    pthread_attr_t at;
    pthread_attr_init(&at);
    pthread_attr_setdetachstate(&at, PTHREAD_CREATE_DETACHED);
    pthread_attr_set_qos_class_np(&at, QOS_CLASS_USER_INITIATED, 0);
    pthread_t t;
    if (pthread_create(&t, &at, reads, (__bridge_retained void *)l) != 0) none(l, NOT_HERE);
    pthread_attr_destroy(&at);
}

static void drop(Link *l) {
    atomic_store(&l->dropped, true);
    atomic_store(&l->gone, true);
    if (l->fd >= 0) shutdown(l->fd, SHUT_RDWR);
}

void link_close(NSString *key, bool silent) {
    os_unfair_lock_lock(&g_lock);
    Link *l = g_links[key];
    if (l) { [g_links removeObjectForKey:key]; drop(l); }
    os_unfair_lock_unlock(&g_lock);
    if (l && silent) ssh_retire(l.path);
}

// The app's going: what it said last is given a moment to go out.
void links_end(void) {
    os_unfair_lock_lock(&g_lock);
    NSArray<Link *> *all = g_links.allValues;
    [g_links removeAllObjects];
    os_unfair_lock_unlock(&g_lock);
    dispatch_group_t g = dispatch_group_create();
    for (Link *l in all) dispatch_group_async(g, l.writes, ^{});
    dispatch_group_wait(g, dispatch_time(DISPATCH_TIME_NOW, 300 * NSEC_PER_MSEC));
    for (Link *l in all) drop(l);
}

void link_send(NSString *key, const void *bytes, size_t len) {
    os_unfair_lock_lock(&g_lock);
    Link *l = g_links[key];
    os_unfair_lock_unlock(&g_lock);
    if (!l || atomic_load(&l->gone)) return;
    logged(l, ">", bytes, len);
    NSMutableData *line = [NSMutableData dataWithCapacity:len + 1];
    [line appendBytes:bytes length:len];
    [line appendBytes:"\n" length:1];
    dispatch_async(l.writes, ^{
        if (atomic_load(&l->gone)) return;
        const uint8_t *p = line.bytes;
        size_t left = line.length;
        while (left) {
            ssize_t n = write(l->fd, p, left);
            if (n < 0 && errno == EINTR) continue;
            if (n <= 0) { shutdown(l->fd, SHUT_RDWR); return; }
            p += n; left -= (size_t)n;
        }
    });
}
