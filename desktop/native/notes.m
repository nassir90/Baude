// Record's notebooks: the folder they're in, saved so that whatever stops it leaves a whole file; and being the one Record that runs
// here (record.sock). The Rust app's client-core/src/record/{store,listen}.rs keep the same files by the same rules.
#import "native.h"
#include <fcntl.h>
#include <signal.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/un.h>

// Off till the person says otherwise: this Record keeps notebooks of its own, begun as a copy of the other's, which it reads once and never
// writes. On: the two share one folder, and only one of them runs at a time.
static const bool SHARES = false;

static NSString *g_notes;
static int g_listens = -1;
static NSMutableDictionary<NSString *, NSString *> *g_mirrored;
static NSMutableDictionary<NSNumber *, void (^)(bool)> *g_asked;
static int g_n;

static dispatch_queue_t queue(void) {
    static dispatch_queue_t q;
    static dispatch_once_t once;
    dispatch_once(&once, ^{ q = dispatch_queue_create("baude.notes", DISPATCH_QUEUE_SERIAL); });
    return q;
}

// The other Record's folder: RECORD_DATA, or the person's. None in a test that doesn't say one.
static NSString *theirs(void) {
    NSString *said = NSProcessInfo.processInfo.environment[@"RECORD_DATA"];
    if (said.length) return said.stringByExpandingTildeInPath;
    return g_headless || g_quiet ? nil : [NSHomeDirectory() stringByAppendingPathComponent:@"Library/Application Support/Record"];
}

// The folder this one writes in, and nowhere else.
static NSString *folder(void) {
    if (g_notes) return g_notes;
    NSString *said = NSProcessInfo.processInfo.environment[@"RECORD_BLOOD_DATA"];
    if (SHARES && theirs()) g_notes = theirs();
    else if (said.length) g_notes = said.stringByExpandingTildeInPath;
    else if (g_headless || g_quiet) g_notes = [g_folder stringByAppendingPathComponent:@"record"];
    else g_notes = [NSHomeDirectory() stringByAppendingPathComponent:@"Library/Application Support/Record Blood"];
    return g_notes;
}
static NSString *in(NSString *name) { return [folder() stringByAppendingPathComponent:name]; }

// Whole, in place of what was there: beside it first, on the disk, then renamed over it.
static NSString *write_whole(NSString *path, NSData *d, mode_t mode) {
    NSError *e = nil;
    NSString *dir = path.stringByDeletingLastPathComponent;
    if (![NSFileManager.defaultManager createDirectoryAtPath:dir withIntermediateDirectories:YES attributes:nil error:&e]) return e.localizedDescription;
    char tmp[PATH_MAX];
    if (snprintf(tmp, sizeof tmp, "%s/.tmpXXXXXX", dir.fileSystemRepresentation) >= (int)sizeof tmp) return @"its path is too long";
    int f = mkstemp(tmp);
    if (f < 0) return @(strerror(errno));
    const char *b = d.bytes;
    size_t left = d.length;
    int bad = 0;
    while (left && !bad) {
        ssize_t n = write(f, b, left);
        if (n < 0 && errno == EINTR) continue;
        if (n <= 0) bad = errno ?: EIO; else { b += n; left -= n; }
    }
    if (!bad && fsync(f)) bad = errno;
    if (!bad && fchmod(f, mode)) bad = errno;
    if (close(f) && !bad) bad = errno;
    if (!bad && rename(tmp, path.fileSystemRepresentation)) bad = errno;
    if (bad) { unlink(tmp); return @(strerror(bad)); }
    return nil;
}

static NSString *stamp(void) {
    NSDateFormatter *f = [NSDateFormatter new];
    f.locale = [NSLocale localeWithLocaleIdentifier:@"en_US_POSIX"];
    f.dateFormat = @"yyyyMMdd-HHmmss";
    return [f stringFromDate:NSDate.date];
}

// The file as it is, kept, unless one was in the last 10 minutes; the last 50 of them.
static void back_up(void) {
    NSFileManager *fm = NSFileManager.defaultManager;
    NSString *from = in(@"records.json"), *dir = in(@"backups");
    if (![fm fileExistsAtPath:from]) return;
    [fm createDirectoryAtPath:dir withIntermediateDirectories:YES attributes:nil error:nil];
    NSPredicate *ours = [NSPredicate predicateWithBlock:^BOOL(NSString *n, id x) { (void)x; return [n hasPrefix:@"records-"] && [n hasSuffix:@".json"]; }];
    NSArray<NSString *> *all = [[[fm contentsOfDirectoryAtPath:dir error:nil] ?: @[] filteredArrayUsingPredicate:ours] sortedArrayUsingSelector:@selector(compare:)];
    if (all.count) {
        NSDate *at = [fm attributesOfItemAtPath:[dir stringByAppendingPathComponent:all.lastObject] error:nil].fileModificationDate;
        if (at && -at.timeIntervalSinceNow < 600) return;
    }
    NSString *to = [dir stringByAppendingPathComponent:[NSString stringWithFormat:@"records-%@.json", stamp()]];
    NSData *was = [NSData dataWithContentsOfFile:from];
    if (!was || write_whole(to, was, 0600)) return;
    for (NSUInteger i = 0; i + 49 < all.count; i++) [fm removeItemAtPath:[dir stringByAppendingPathComponent:all[i]] error:nil];
}

// Each page a read-only file under pages/. Nothing's removed but what was written here.
static void mirror(NSArray *pages) {
    NSString *root = in(@"pages");
    if (!g_mirrored) g_mirrored = [NSMutableDictionary new];
    NSMutableDictionary<NSString *, NSString *> *want = [NSMutableDictionary new];
    for (NSArray *p in pages) if ([p isKindOfClass:NSArray.class] && p.count == 2 && ![[p[0] componentsSeparatedByString:@"/"] containsObject:@".."]) want[p[0]] = p[1];
    for (NSString *path in g_mirrored.allKeys) {
        if (want[path]) continue;
        NSString *full = [root stringByAppendingPathComponent:path];
        if (unlink(full.fileSystemRepresentation) && errno != ENOENT) continue;
        [g_mirrored removeObjectForKey:path];
        for (NSString *d = path.stringByDeletingLastPathComponent; d.length; d = d.stringByDeletingLastPathComponent)
            if (rmdir([root stringByAppendingPathComponent:d].fileSystemRepresentation)) break;
    }
    for (NSString *path in want) {
        if ([g_mirrored[path] isEqualToString:want[path]]) continue;
        [g_mirrored removeObjectForKey:path];
        if (!write_whole([root stringByAppendingPathComponent:path], [want[path] dataUsingEncoding:NSUTF8StringEncoding], 0444)) g_mirrored[path] = want[path];
    }
}

// ---- The one Record that runs here ----

static bool address(struct sockaddr_un *a) {
    const char *p = in(@"record.sock").fileSystemRepresentation;
    memset(a, 0, sizeof *a);
    a->sun_family = AF_UNIX;
    if (strlen(p) >= sizeof a->sun_path) return false;
    strcpy(a->sun_path, p);
    return true;
}

static NSData *line_of(int s) {
    struct timeval t = { .tv_sec = 5 };
    setsockopt(s, SOL_SOCKET, SO_RCVTIMEO, &t, sizeof t);
    NSMutableData *d = [NSMutableData new];
    char b[4096];
    for (;;) {
        ssize_t n = read(s, b, sizeof b);
        if (n < 0 && errno == EINTR) continue;
        if (n <= 0) return d.length ? d : nil;
        char *end = memchr(b, '\n', n);
        [d appendBytes:b length:end ? (size_t)(end - b) : (size_t)n];
        if (end || d.length > 64 << 20) return d;
    }
}

static void heard(int s) {
    NSData *line = line_of(s);
    NSDictionary *d = line ? [NSJSONSerialization JSONObjectWithData:line options:0 error:nil] : nil;
    if (![d isKindOfClass:NSDictionary.class]) { close(s); return; }
    if ([d[@"notes"] isKindOfClass:NSArray.class]) {
        // Said to be taken in only once it's in the file.
        dispatch_semaphore_t done = dispatch_semaphore_create(0);
        __block bool took = false;
        __block NSNumber *n;
        dispatch_sync(queue(), ^{
            n = @(++g_n);
            if (!g_asked) g_asked = [NSMutableDictionary new];
            g_asked[n] = ^(bool yes) { took = yes; dispatch_semaphore_signal(done); };
        });
        tell(0, @"notes", @{ @"n": n, @"changes": d[@"notes"] });
        dispatch_semaphore_wait(done, dispatch_time(DISPATCH_TIME_NOW, 4 * NSEC_PER_SEC));
        dispatch_sync(queue(), ^{ [g_asked removeObjectForKey:n]; });
        const char *say = took ? "notes\n" : "no\n";
        (void)!write(s, say, strlen(say));
        close(s);
        return;
    }
    char say[32];
    snprintf(say, sizeof say, "ok %d\n", getpid());
    (void)!write(s, say, strlen(say));
    close(s);
    tell(0, @"asked", d);
    on_main(^{ if (!g_headless && !g_quiet) [NSApp activateIgnoringOtherApps:YES]; });
}

// Another Record answered there: it's asked to show what this one was. 0 with none.
static int other(NSDictionary *ask) {
    struct sockaddr_un a;
    if (!address(&a)) return 0;
    int s = socket(AF_UNIX, SOCK_STREAM, 0);
    if (s < 0) return 0;
    int pid = 0;
    if (!connect(s, (struct sockaddr *)&a, sizeof a)) {
        NSMutableData *d = [[NSJSONSerialization dataWithJSONObject:ask options:0 error:nil] mutableCopy];
        [d appendBytes:"\n" length:1];
        pid = -1;
        if (write(s, d.bytes, d.length) == (ssize_t)d.length) {
            NSString *said = [[NSString alloc] initWithData:line_of(s) ?: NSData.data encoding:NSUTF8StringEncoding];
            if ([said hasPrefix:@"ok "]) pid = [said substringFromIndex:3].intValue;
        }
    }
    close(s);
    return pid;
}

static NSString *listens(void) {
    struct sockaddr_un a;
    if (!address(&a)) return @"its folder's path is too long for a socket";
    unlink(a.sun_path);
    int s = socket(AF_UNIX, SOCK_STREAM, 0);
    if (s < 0) return @(strerror(errno));
    fcntl(s, F_SETFD, FD_CLOEXEC);
    mode_t was = umask(0077);
    int bad = bind(s, (struct sockaddr *)&a, sizeof a) || listen(s, 8) ? errno : 0;
    umask(was);
    if (bad) { close(s); return @(strerror(bad)); }
    g_listens = s;
    dispatch_async(dispatch_get_global_queue(QOS_CLASS_UTILITY, 0), ^{
        for (;;) {
            int c = accept(s, NULL, NULL);
            if (c < 0) { if (errno == EINTR || errno == ECONNABORTED) continue; return; }
            fcntl(c, F_SETFD, FD_CLOEXEC);
            int on = 1;
            setsockopt(c, SOL_SOCKET, SO_NOSIGPIPE, &on, sizeof on);
            dispatch_async(dispatch_get_global_queue(QOS_CLASS_UTILITY, 0), ^{ @autoreleasepool { heard(c); } });
        }
    });
    return nil;
}

// ---- A copy of the other's ----

// Where a path truly is, links followed, whether there's anything there yet or not. Ends in /.
static NSString *real(NSString *path) {
    if (!path.length) return nil;
    NSString *up = path, *rest = @"";
    char at[PATH_MAX];
    while (!realpath(up.fileSystemRepresentation, at)) {
        if (up.length < 2 || !up.stringByDeletingLastPathComponent.length) return nil;
        rest = [[@"/" stringByAppendingString:up.lastPathComponent] stringByAppendingString:rest];
        up = up.stringByDeletingLastPathComponent;
    }
    return [[@(at) stringByAppendingString:rest] stringByAppendingString:@"/"];
}

// Whether this one's folder is apart from the other's: asked before anything's made there.
static bool apart(void) {
    NSString *own = real(folder()), *other = real(theirs());
    return SHARES || !theirs() || (own && other && ![own hasPrefix:other] && ![other hasPrefix:own]);
}

// A file read without a trace: not even when it was last read changes. Its size when it isn't there: nil and ENOENT.
static NSData *read_only(NSString *path, int *why) {
    int was = getiopolicy_np(IOPOL_TYPE_VFS_ATIME_UPDATES, IOPOL_SCOPE_THREAD);
    setiopolicy_np(IOPOL_TYPE_VFS_ATIME_UPDATES, IOPOL_SCOPE_THREAD, IOPOL_ATIME_UPDATES_OFF);
    NSMutableData *d = [NSMutableData new];
    int f = open(path.fileSystemRepresentation, O_RDONLY | O_CLOEXEC);
    *why = f < 0 ? errno : 0;
    char b[65536];
    while (f >= 0) {
        ssize_t n = read(f, b, sizeof b);
        if (n < 0 && errno == EINTR) continue;
        if (n < 0) *why = errno;
        if (n <= 0) break;
        [d appendBytes:b length:(size_t)n];
    }
    if (f >= 0) close(f);
    setiopolicy_np(IOPOL_TYPE_VFS_ATIME_UPDATES, IOPOL_SCOPE_THREAD, was < 0 ? IOPOL_DEFAULT : was);
    return *why ? nil : d;
}

// With no notebooks here yet, the other's are copied. Why they can't be, or nil.
static NSString *copy_theirs(void) {
    NSString *from = theirs();
    if (SHARES || !from || [NSFileManager.defaultManager fileExistsAtPath:in(@"records.json")]) return nil;
    int bad = 0;
    NSData *d = read_only([from stringByAppendingPathComponent:@"records.json"], &bad);
    if (bad == ENOENT) return nil;
    if (!d) return [NSString stringWithFormat:@"Record's own can't be read: %s", strerror(bad)];
    // (what it's a copy of is written first: notebooks with no word of that would look like the person's own)
    NSData *of = [NSJSONSerialization dataWithJSONObject:@{ @"from": from, @"at": @(floor(NSDate.date.timeIntervalSince1970)) } options:NSJSONWritingSortedKeys error:nil];
    return write_whole(in(@"copy-of.json"), of, 0600) ?: write_whole(in(@"records.json"), d, 0600);
}

// What this was started to show, if anything: {chat?, host?, notebook?}, as Baude's Open in Record says it, or on the command line as
// --host HOST --notebook NAME_OR_ID and --chat ID.
static NSDictionary *wanted(void) {
    NSString *said = NSProcessInfo.processInfo.environment[@"BAUDE_RECORD_ASK"];
    NSDictionary *ask = said.length ? [NSJSONSerialization JSONObjectWithData:[said dataUsingEncoding:NSUTF8StringEncoding] options:0 error:nil] : nil;
    if ([ask isKindOfClass:NSDictionary.class]) return ask;
    NSMutableDictionary *typed = [NSMutableDictionary new];
    NSArray<NSString *> *args = NSProcessInfo.processInfo.arguments;
    for (NSUInteger i = 1; i + 1 < args.count; i++)
        if ([@[@"--chat", @"--host", @"--notebook"] containsObject:args[i]]) { typed[[args[i] substringFromIndex:2]] = args[i + 1]; i++; }
    return typed;
}

// ---- What the app asks ----

static void opens(uint32_t window, NSString *key, NSDictionary *d) {
    if (!apart()) return refuse(window, key, @"its folder is the other Record's");
    [NSFileManager.defaultManager createDirectoryAtPath:folder() withIntermediateDirectories:YES attributes:@{ NSFilePosixPermissions: @0700 } error:nil];
    // (Meta starts in it, also before there's a page)
    [NSFileManager.defaultManager createDirectoryAtPath:in(@"pages") withIntermediateDirectories:YES attributes:nil error:nil];
    if (g_listens < 0) {
        NSString *copied = copy_theirs();
        if (copied) return refuse(window, key, copied);
        int pid = other(wanted());
        if (pid < 0) return refuse(window, key, @"another Record is running and doesn't answer");
        if (pid) {
            // That one shows what this was to, and is the only one there is.
            answer(window, key, @{ @"running": @(pid) });
            return on_main(^{
                if (!g_headless && !g_quiet) [[NSRunningApplication runningApplicationWithProcessIdentifier:pid] activateWithOptions:0];
                app_quits();
            });
        }
        NSString *why = listens();
        // (two that would each write over the other's notes: this one isn't to write)
        if (why) return refuse(window, key, why);
    }
    NSString *path = in(@"records.json");
    NSError *e = nil;
    NSData *was = [NSData dataWithContentsOfFile:path options:0 error:&e];
    if (!was && [NSFileManager.defaultManager fileExistsAtPath:path]) return refuse(window, key, e.localizedDescription);
    NSString *text = was ? [[NSString alloc] initWithData:was encoding:NSUTF8StringEncoding] : @"";
    NSData *of = SHARES ? nil : [NSData dataWithContentsOfFile:in(@"copy-of.json")];
    NSDictionary *copy = of ? [NSJSONSerialization JSONObjectWithData:of options:0 error:nil] : nil;
    // (what this app was made of, as it was bundled: its commit, when that was made, how many came before it)
    NSString *stamp = NSProcessInfo.processInfo.environment[@"BAUDE_BUILD_STAMP"] ?: [NSBundle.mainBundle.resourcePath stringByAppendingPathComponent:@"build"];
    NSString *build = [NSString stringWithContentsOfFile:stamp encoding:NSUTF8StringEncoding error:nil];
    // (what it was started to show is shown once: not again as the notebooks are read again)
    static bool shown;
    NSString *ask = shown ? @"" : [[NSString alloc] initWithData:[NSJSONSerialization dataWithJSONObject:wanted() options:0 error:nil] encoding:NSUTF8StringEncoding];
    shown = true;
    answer(window, key, @{ @"ask": ask, @"program": NSBundle.mainBundle.executablePath ?: @"", @"build": build ?: @"", @"folder": folder(), @"text": text ?: @"", @"broken": text ? @NO : @YES, @"copy": [copy isKindOfClass:NSDictionary.class] ? copy[@"from"] ?: @"" : @"" });
}

// Baude's: Record brought forward with what's to be shown in it, the one that runs, else the app that came with this one. Never the
// `record` command, and in a test nothing's started.
static void shows(uint32_t window, NSString *key, NSDictionary *d) {
    NSMutableDictionary *ask = [NSMutableDictionary new];
    for (NSString *k in @[@"chat", @"host", @"notebook"]) if ([d[k] isKindOfClass:NSString.class] && [d[k] length]) ask[k] = d[k];
    NSString *json = [[NSString alloc] initWithData:[NSJSONSerialization dataWithJSONObject:ask options:NSJSONWritingSortedKeys error:nil] encoding:NSUTF8StringEncoding];
    note([@"! record " stringByAppendingString:json]);
    if (g_headless || g_quiet) return answer(window, key, nil);
    int pid = other(ask);
    NSURL *app = pid > 0 ? [NSRunningApplication runningApplicationWithProcessIdentifier:pid].bundleURL : nil;
    if (pid > 0 && !app) return answer(window, key, nil);
    NSString *name = @"Record Blood.app";
    if (!app) app = [NSBundle.mainBundle.bundleURL.URLByDeletingLastPathComponent URLByAppendingPathComponent:name];
    if (![app checkResourceIsReachableAndReturnError:nil]) return refuse(window, key, [NSString stringWithFormat:@"%@ isn't beside this app", name]);
    NSWorkspaceOpenConfiguration *c = [NSWorkspaceOpenConfiguration configuration];
    if (pid <= 0) c.environment = @{ @"BAUDE_RECORD_ASK": json };
    [NSWorkspace.sharedWorkspace openApplicationAtURL:app configuration:c completionHandler:^(NSRunningApplication *a, NSError *e) {
        (void)a;
        if (e) refuse(window, key, e.localizedDescription); else answer(window, key, nil);
    }];
}

// {do: show, chat?, host?, notebook?}: from Baude, any time. {do: open} → {folder, text, broken} or {running: another's process}. {do: save, text, pages: [[path, text]]}. {do: aside}: what couldn't be
// read is kept under another name. {do: zip, data}: the notebooks as Export makes them, in place of the zip before. {do: learn, word}: into this person's own dictionary. {do: spell, text} → {text}: what's wrong in it; with {from, to}, what that word of it could be instead. {do: took, n, yes}: the answer to `notes`.
void notes(uint32_t window, NSString *key, NSData *raw) {
    dispatch_async(queue(), ^{ @autoreleasepool {
        NSDictionary *d = [NSJSONSerialization JSONObjectWithData:raw options:0 error:nil];
        NSString *what = [d isKindOfClass:NSDictionary.class] ? d[@"do"] : nil;
        if ([what isEqualToString:@"open"]) return opens(window, key, d);
        if ([what isEqualToString:@"show"]) return shows(window, key, d);
        if ([what isEqualToString:@"spell"]) {
            NSString *text = [d[@"text"] isKindOfClass:NSString.class] ? d[@"text"] : @"";
            NSNumber *from = d[@"from"], *to = d[@"to"];
            if ([from isKindOfClass:NSNumber.class] && [to isKindOfClass:NSNumber.class])
                return dispatch_async(dispatch_get_main_queue(), ^{ answer(window, key, @{ @"text": guesses(text, from.unsignedLongLongValue, to.unsignedLongLongValue) }); });
            dispatch_async(dispatch_get_main_queue(), ^{ spelling(text, ^(NSString *said) { answer(window, key, @{ @"text": said }); }); });
            return;
        }
        if ([what isEqualToString:@"learn"]) {
            NSString *word = d[@"word"];
            if (!g_headless && !g_quiet && [word isKindOfClass:NSString.class] && word.length) dispatch_async(dispatch_get_main_queue(), ^{ [NSSpellChecker.sharedSpellChecker learnWord:word]; });
            return answer(window, key, nil);
        }
        if (g_listens < 0) return refuse(window, key, @"its notebooks aren't open");
        if ([what isEqualToString:@"took"]) {
            void (^say)(bool) = g_asked[d[@"n"]];
            if (say) say([d[@"yes"] boolValue]);
            return answer(window, key, nil);
        }
        if ([what isEqualToString:@"aside"]) {
            NSString *to = in([NSString stringWithFormat:@"records.unreadable-%ld.json", time(NULL)]);
            if (rename(in(@"records.json").fileSystemRepresentation, to.fileSystemRepresentation)) return refuse(window, key, @(strerror(errno)));
            return answer(window, key, @{ @"path": to });
        }
        if ([what isEqualToString:@"save"]) {
            back_up();
            NSString *why = write_whole(in(@"records.json"), [d[@"text"] dataUsingEncoding:NSUTF8StringEncoding], 0600);
            if (why) return refuse(window, key, why);
            mirror(d[@"pages"]);
            return answer(window, key, nil);
        }
        if ([what isEqualToString:@"zip"]) {
            NSData *zip = [d[@"data"] isKindOfClass:NSString.class] ? [[NSData alloc] initWithBase64EncodedString:d[@"data"] options:0] : nil;
            NSString *why = zip.length ? write_whole(in(@"notebooks-backup.zip"), zip, 0600) : @"nothing to keep";
            return why ? refuse(window, key, why) : answer(window, key, nil);
        }
        refuse(window, key, @"no such thing to do");
    } });
}

// What was still to be written is, and the socket goes.
void notes_end(void) {
    dispatch_sync(queue(), ^{
        if (g_listens < 0) return;
        close(g_listens);
        unlink(in(@"record.sock").fileSystemRepresentation);
        g_listens = -1;
    });
}
