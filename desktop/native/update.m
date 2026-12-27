// This app's own updates (client/update.blood decides; nothing here runs unless it asks, and it asks nothing till settings.json has a feed and a key).
// A package is fetched into a folder of the app's own, unpacked beside it, looked over, and put in this app's place by one swap: the app that was goes
// where the new one lay, and is kept there till the next.
#import "native.h"
#import <CommonCrypto/CommonDigest.h>
#import <Security/Security.h>
#include <sys/stat.h>
#include <libproc.h>
#include <sys/stdio.h>

static NSString *name_here(void) { return native_is_record() ? @"record-blood" : native_is_emission() ? @"emission-blood" : native_is_multiplex() ? @"multiplex-blood" : @"baude-blood"; }

static NSString *folder(void) {
    NSString *given = NSProcessInfo.processInfo.environment[@"BAUDE_APPS_DIR"];
    NSString *at = given.length ? [given stringByAppendingPathComponent:name_here()] : [g_folder stringByAppendingPathComponent:@"apps"];
    [NSFileManager.defaultManager createDirectoryAtPath:at withIntermediateDirectories:YES attributes:nil error:nil];
    return at;
}

// A bundle's version as a number: 20261225.1130 is 202612251130.
static unsigned long long code_of(NSDictionary *info) {
    NSString *v = [info[@"CFBundleVersion"] isKindOfClass:NSString.class] ? info[@"CFBundleVersion"] : @"";
    return strtoull([v stringByReplacingOccurrencesOfString:@"." withString:@""].UTF8String, NULL, 10);
}

static NSDictionary *info_of(NSString *bundle) { return [NSDictionary dictionaryWithContentsOfFile:[bundle stringByAppendingPathComponent:@"Contents/Info.plist"]] ?: @{}; }

static NSString *said_in(NSDictionary *info, NSString *key) { return [info[key] isKindOfClass:NSString.class] ? info[key] : @""; }

static NSDictionary *mine(void) {
    NSBundle *b = NSBundle.mainBundle;
    NSDictionary *info = b.infoDictionary ?: @{};
#ifdef __arm64__
    NSString *target = @"aarch64-apple-darwin";
#else
    NSString *target = @"x86_64-apple-darwin";
#endif
    NSString *release = said_in(info, @"BaudeRelease"), *pending = [folder() stringByAppendingPathComponent:@"pending.json"];
    NSMutableDictionary *out = [@{ @"code": @(code_of(info)), @"release": release.length ? @YES : @NO, @"given": release.length ? @YES : @NO, @"name": release, @"commit": said_in(info, @"BaudeCommit"), @"made": @(said_in(info, @"BaudeMade").longLongValue), @"folder": said_in(info, @"BaudeCheckout"),
                                   @"bundled": [b.bundlePath hasSuffix:@".app"] ? @YES : @NO, @"app": name_here(), @"target": target,
                                   @"idle": @(NSProcessInfo.processInfo.environment[@"BAUDE_IDLE_S"].longLongValue * 1000) } mutableCopy];
    // (what the start before this one went for, said once, within a day)
    NSData *raw = [NSData dataWithContentsOfFile:pending];
    NSDictionary *went = raw ? [NSJSONSerialization JSONObjectWithData:raw options:0 error:nil] : nil;
    [NSFileManager.defaultManager removeItemAtPath:pending error:nil];
    if ([went isKindOfClass:NSDictionary.class] && fabs(NSDate.date.timeIntervalSince1970 - [went[@"at"] doubleValue]) < 86400) out[@"went"] = went;
    return out;
}

// https, or this computer itself; wherever it's sent on to, too.
static bool may_ask(NSURL *u) {
    if ([u.scheme isEqualToString:@"https"]) return true;
    return [u.scheme isEqualToString:@"http"] && ([u.host isEqualToString:@"127.0.0.1"] || [u.host isEqualToString:@"localhost"]);
}

@interface Fetch : NSObject <NSURLSessionDownloadDelegate>
@property NSString *to, *key;
@property uint32_t window;
@property int64_t most;
@property bool whole;
@property (copy) NSString *(^took)(NSURL *file);
@end
@implementation Fetch
- (void)URLSession:(NSURLSession *)s task:(NSURLSessionTask *)t willPerformHTTPRedirection:(NSHTTPURLResponse *)r newRequest:(NSURLRequest *)n completionHandler:(void (^)(NSURLRequest *))go { go(may_ask(n.URL) ? n : nil); }
- (void)URLSession:(NSURLSession *)s downloadTask:(NSURLSessionDownloadTask *)t didWriteData:(int64_t)some totalBytesWritten:(int64_t)n totalBytesExpectedToWrite:(int64_t)of { if (n > self.most) [t cancel]; }
- (void)URLSession:(NSURLSession *)s downloadTask:(NSURLSessionDownloadTask *)t didFinishDownloadingToURL:(NSURL *)file {
    NSInteger code = [t.response isKindOfClass:NSHTTPURLResponse.class] ? ((NSHTTPURLResponse *)t.response).statusCode : 0;
    self.whole = true;
    if (code != 200) { refuse(self.window, self.key, [NSString stringWithFormat:@"%@: %ld", t.originalRequest.URL.host, (long)code]); return; }
    NSString *why = self.took(file);
    if (why) refuse(self.window, self.key, why);
}
- (void)URLSession:(NSURLSession *)s task:(NSURLSessionTask *)t didCompleteWithError:(NSError *)e {
    if (!self.whole) refuse(self.window, self.key, t.countOfBytesReceived > self.most ? @"it's larger than was said" : e.localizedDescription ?: @"no answer");
    [s finishTasksAndInvalidate];
}
@end

static void fetch(uint32_t window, NSString *key, NSString *url, int64_t most, NSTimeInterval seconds, NSString *(^took)(NSURL *)) {
    NSURL *u = [NSURL URLWithString:url];
    if (!u || !may_ask(u)) return refuse(window, key, @"not an address");
    note([@"! fetch " stringByAppendingString:url]);
    NSURLSessionConfiguration *c = NSURLSessionConfiguration.ephemeralSessionConfiguration;
    c.requestCachePolicy = NSURLRequestReloadIgnoringLocalCacheData;
    c.timeoutIntervalForRequest = 30;
    c.timeoutIntervalForResource = seconds;
    c.HTTPAdditionalHeaders = @{ @"User-Agent": @"baude-app" };
    Fetch *f = [Fetch new];
    f.window = window; f.key = key; f.most = most; f.took = took;
    [[[NSURLSession sessionWithConfiguration:c delegate:f delegateQueue:nil] downloadTaskWithURL:u] resume];
}

static NSString *sha256_of(NSString *path, unsigned long long *size) {
    FILE *f = fopen(path.fileSystemRepresentation, "rb");
    if (!f) return @"";
    CC_SHA256_CTX c;
    CC_SHA256_Init(&c);
    static const size_t ROOM = 1 << 16;
    uint8_t *buf = malloc(ROOM), out[CC_SHA256_DIGEST_LENGTH];
    size_t n;
    *size = 0;
    while (buf && (n = fread(buf, 1, ROOM, f)) > 0) { CC_SHA256_Update(&c, buf, (CC_LONG)n); *size += n; }
    CC_SHA256_Final(out, &c);
    free(buf);
    fclose(f);
    NSMutableString *hex = [NSMutableString string];
    for (int i = 0; i < CC_SHA256_DIGEST_LENGTH; i++) [hex appendFormat:@"%02x", out[i]];
    return hex;
}

static NSString *zip_of(NSNumber *code) { return [folder() stringByAppendingPathComponent:[NSString stringWithFormat:@"new-%@.zip", code]]; }

// This app, whole: its own id, that version, and every file as it was sealed.
static bool is_ours(NSString *bundle, NSString *identifier, unsigned long long code, bool *other) {
    NSDictionary *info = info_of(bundle);
    *other = ![said_in(info, @"CFBundleIdentifier") isEqualToString:identifier] || code_of(info) != code;
    if (*other) return false;
    SecStaticCodeRef it = NULL;
    if (SecStaticCodeCreateWithPath((__bridge CFURLRef)[NSURL fileURLWithPath:bundle], kSecCSDefaultFlags, &it) != errSecSuccess) return false;
    OSStatus ok = SecStaticCodeCheckValidity(it, kSecCSCheckAllArchitectures | kSecCSStrictValidate | kSecCSCheckNestedCode, NULL);
    CFRelease(it);
    return ok == errSecSuccess;
}

static NSString *app_in(NSString *at) {
    for (NSString *x in [NSFileManager.defaultManager contentsOfDirectoryAtPath:at error:nil]) if ([x hasSuffix:@".app"]) return [at stringByAppendingPathComponent:x];
    return nil;
}

static NSString *extract(NSString *zip, NSString *at, NSString *to, NSString *identifier, NSNumber *code) {
    NSFileManager *fm = NSFileManager.defaultManager;
    bool other = false;
    [fm removeItemAtPath:at error:nil];
    NSString *why = nil;
    if (!why && ![fm createDirectoryAtPath:at withIntermediateDirectories:YES attributes:nil error:nil]) why = @"unwritable";
    if (!why) {
        NSTask *t = [NSTask new];
        t.launchPath = @"/usr/bin/ditto";
        t.arguments = @[@"-x", @"-k", zip, at];
        t.standardInput = t.standardOutput = t.standardError = NSFileHandle.fileHandleWithNullDevice;
        if (![t launchAndReturnError:nil]) why = @"unreadable"; else { [t waitUntilExit]; if (t.terminationStatus) why = @"unreadable"; }
    }
    NSString *app = why ? nil : app_in(at);
    if (!why && (!app || !is_ours(app, identifier, code.unsignedLongLongValue, &other))) why = other ? @"other app" : @"unreadable";
    if (!why) {
        [fm removeItemAtPath:to error:nil];
        if (rename(at.fileSystemRepresentation, to.fileSystemRepresentation)) why = @"unwritable";
    }
    return why;
}

static void unpack(uint32_t window, NSString *key, NSDictionary *d) {
    NSFileManager *fm = NSFileManager.defaultManager;
    NSNumber *code = d[@"code"];
    NSString *zip = zip_of(code), *at = [folder() stringByAppendingPathComponent:[NSString stringWithFormat:@"new-%@", code]], *to = [folder() stringByAppendingPathComponent:code.stringValue];
    unsigned long long size;
    // (as it was when it came: looked at again here, where it's used)
    bool same = [sha256_of(zip, &size) isEqualToString:d[@"sha256"]];
    NSString *why = same ? extract(zip, at, to, NSBundle.mainBundle.bundleIdentifier, code) : @"unreadable";
    [fm removeItemAtPath:zip error:nil];
    [fm removeItemAtPath:at error:nil];
    if (why) return refuse(window, key, why);
    // (one that was got before and never put in place)
    for (NSString *x in [fm contentsOfDirectoryAtPath:folder() error:nil])
        if (x.length && strspn(x.UTF8String, "0123456789") == x.length && ![x isEqualToString:code.stringValue]) [fm removeItemAtPath:[folder() stringByAppendingPathComponent:x] error:nil];
    answer(window, key, @{});
}

// The updater runs on a utility queue. The engine is independent of the host.
static bool refresh_suite_engine(void) {
    NSString *home = NSProcessInfo.processInfo.environment[@"HOME"];
    if (![home hasPrefix:@"/"] || g_headless || g_quiet) return true;
    NSString *path = [home stringByAppendingPathComponent:@".local/share/baude-blood/suite-engine"];
    if (![NSFileManager.defaultManager fileExistsAtPath:path]) return true;
    NSTask *task = [NSTask new];
    task.executableURL = [NSURL fileURLWithPath:path];
    task.arguments = @[@"suite", @"_engine"];
    task.standardInput = task.standardOutput = task.standardError = NSFileHandle.fileHandleWithNullDevice;
    if (![task launchAndReturnError:nil]) return false;
    [task waitUntilExit];
    return task.terminationStatus == 0;
}

// The two bundles change places in one step: at no moment is there none.
static void place(uint32_t window, NSString *key, NSDictionary *d) {
    NSFileManager *fm = NSFileManager.defaultManager;
    NSNumber *code = d[@"code"];
    NSString *at = [folder() stringByAppendingPathComponent:code.stringValue], *app = app_in(at), *here = NSBundle.mainBundle.bundlePath, *before = [folder() stringByAppendingPathComponent:@"before"];
    bool other = false;
    if (![here hasSuffix:@".app"]) return refuse(window, key, @"it isn't in a bundle");
    if (!app || !is_ours(app, NSBundle.mainBundle.bundleIdentifier, code.unsignedLongLongValue, &other)) return refuse(window, key, @"the new version isn't whole");
    bool refreshed = refresh_suite_engine();
    NSString *pending = [folder() stringByAppendingPathComponent:@"pending.json"];
    [[NSJSONSerialization dataWithJSONObject:@{ @"code": code, @"to": d[@"to"] ?: @"", @"at": @(NSDate.date.timeIntervalSince1970) } options:0 error:nil] writeToFile:pending atomically:YES];
    if (renamex_np(app.fileSystemRepresentation, here.fileSystemRepresentation, RENAME_SWAP)) {
        NSString *why = @(strerror(errno));
        [fm removeItemAtPath:pending error:nil];
        return refuse(window, key, why);
    }
    [fm removeItemAtPath:before error:nil];
    rename(at.fileSystemRepresentation, before.fileSystemRepresentation);
    note([NSString stringWithFormat:@"! placed %@ in %@", code, here]);
    answer(window, key, @{ @"engine_failed": @(!refreshed) });
}

// Only the three names desktop/bundle.sh installs alongside Baude. Never follow a
// link to a different installation, or replace a newer copy put there by hand.
static NSDictionary *companions(void) {
    return @{ @"record-blood": @"Record", @"emission-blood": @"Emission", @"multiplex-blood": @"Multiplex" };
}

static NSString *identifier_for(NSString *name) { return [NSString stringWithFormat:@"dev.baude.%@.Blood", name]; }

static NSString *older(NSString *name, unsigned long long code) {
    if (!name || ![name_here() isEqual:@"baude-blood"]) return nil;
    NSString *parent = NSBundle.mainBundle.bundlePath.stringByDeletingLastPathComponent;
    NSString *path = [parent stringByAppendingPathComponent:[name stringByAppendingString:@" Blood.app"]];
    struct stat s;
    if (lstat(path.fileSystemRepresentation, &s) || !S_ISDIR(s.st_mode)) return nil;
    NSDictionary *info = info_of(path);
    if (![said_in(info, @"CFBundleIdentifier") isEqual:identifier_for(name)]) return nil;
    return code_of(info) && code_of(info) < code ? path : nil;
}

static bool in_use(NSString *path) {
    NSString *exe = [path stringByAppendingPathComponent:[@"Contents/MacOS" stringByAppendingPathComponent:said_in(info_of(path), @"CFBundleExecutable")]];
    pid_t pid;
    return proc_listpidspath(PROC_ALL_PIDS, 0, exe.fileSystemRepresentation, PROC_LISTPIDSPATH_EXCLUDE_EVTONLY, &pid, sizeof(pid)) != 0;
}

// Keep the signed package while the old program has live work. On the next
// tick (or after Baude restarts), check it against the feed again before use.
static NSString *install_companion(uint32_t window, NSString *key, NSDictionary *d, NSString *dir, NSString *zip) {
    NSString *name = companions()[d[@"app"]];
    NSNumber *code = d[@"code"];
    NSString *here = older(name, code.unsignedLongLongValue);
    NSFileManager *fm = NSFileManager.defaultManager;
    unsigned long long size = 0;
    if (!here) { answer(window, key, @{}); return nil; }
    if (in_use(here)) { answer(window, key, @{@"running": @YES}); return nil; }
    NSString *at = [dir stringByAppendingPathComponent:@"unpacking"], *to = [dir stringByAppendingPathComponent:@"ready"];
    NSString *why = [sha256_of(zip, &size) isEqual:d[@"sha256"]] && size == [d[@"size"] unsignedLongLongValue]
        ? extract(zip, at, to, identifier_for(name), code) : @"unreadable";
    [fm removeItemAtPath:at error:nil];
    if (!why && older(name, code.unsignedLongLongValue)) {
        if (in_use(here)) { answer(window, key, @{@"running": @YES}); return nil; }
        NSString *app = app_in(to);
        if (!app || renamex_np(app.fileSystemRepresentation, here.fileSystemRepresentation, RENAME_SWAP)) why = @"unwritable";
        else {
            NSString *before = [dir stringByAppendingPathComponent:@"before"];
            [fm removeItemAtPath:before error:nil];
            rename(to.fileSystemRepresentation, before.fileSystemRepresentation);
        }
    }
    [fm removeItemAtPath:zip error:nil];
    if (!why) answer(window, key, @{});
    return why;
}

static void companion(uint32_t window, NSString *key, NSDictionary *d) {
    NSString *name = companions()[d[@"app"]];
    if (!older(name, [d[@"code"] unsignedLongLongValue])) return answer(window, key, @{});
    NSFileManager *fm = NSFileManager.defaultManager;
    NSString *dir = [folder() stringByAppendingPathComponent:name], *zip = [dir stringByAppendingPathComponent:@"pending.zip"];
    if (![fm createDirectoryAtPath:dir withIntermediateDirectories:YES attributes:nil error:nil]) return refuse(window, key, @"unwritable");
    if ([fm fileExistsAtPath:zip] && [[fm attributesOfItemAtPath:zip error:nil] fileSize] == [d[@"size"] unsignedLongLongValue]) {
        NSString *why = install_companion(window, key, d, dir, zip);
        if (why) refuse(window, key, why);
        return;
    }
    NSNumber *room = [fm attributesOfFileSystemForPath:dir error:nil][NSFileSystemFreeSize];
    if (g_quiet && NSProcessInfo.processInfo.environment[@"BAUDE_TEST_FULL"]) room = @0;
    if (room && room.unsignedLongLongValue < [d[@"size"] unsignedLongLongValue]) return refuse(window, key, @"unwritable");
    fetch(window, key, d[@"url"], [d[@"size"] longLongValue], 120, ^NSString *(NSURL *file) {
        [fm removeItemAtPath:zip error:nil];
        if (![fm moveItemAtURL:file toURL:[NSURL fileURLWithPath:zip] error:nil]) return @"unwritable";
        return install_companion(window, key, d, dir, zip);
    });
}

// Settings' Show in Applications: a small app for each of this suite's, in the person's Applications folder, that opens the one it's named after wherever that is.
// (Nothing of theirs there is touched: one that isn't marked as such a launcher is neither written over nor removed.)
static NSString *launchers(void) {
    NSString *given = NSProcessInfo.processInfo.environment[@"BAUDE_LAUNCHERS"];
    if (given.length) return given;
    return g_headless || g_quiet ? nil : [NSHomeDirectory() stringByAppendingPathComponent:@"Applications"];
}

// This app, and those built with it that lie beside it (desktop/bundle.sh marks them).
static NSArray<NSString *> *suite(NSString *here) {
    NSString *own = here.stringByDeletingLastPathComponent;
    NSMutableArray *all = [NSMutableArray arrayWithObject:here];
    for (NSString *x in [[NSFileManager.defaultManager contentsOfDirectoryAtPath:own error:nil] sortedArrayUsingSelector:@selector(compare:)]) {
        NSString *at = [own stringByAppendingPathComponent:x];
        if ([x hasSuffix:@".app"] && ![at isEqualToString:here] && info_of(at)[@"BaudeCheckout"]) [all addObject:at];
    }
    return all;
}

static NSString *write_launcher(NSString *to, NSString *app) {
    NSFileManager *fm = NSFileManager.defaultManager;
    NSError *e = nil;
    NSString *name = app.lastPathComponent.stringByDeletingPathExtension, *in = [to stringByAppendingPathComponent:@"Contents"], *program = [in stringByAppendingPathComponent:@"MacOS/open"];
    NSString *quoted = [NSString stringWithFormat:@"'%@'", [app stringByReplacingOccurrencesOfString:@"'" withString:@"'\\''"]];
    NSDictionary *info = @{ @"CFBundleIdentifier": [said_in(info_of(app), @"CFBundleIdentifier") stringByAppendingString:@".launcher"], @"CFBundleName": name, @"CFBundleDisplayName": name, @"CFBundleExecutable": @"open", @"CFBundlePackageType": @"APPL",
                            @"CFBundleIconFile": @"icon", @"CFBundleShortVersionString": @"1", @"CFBundleVersion": @"1", @"LSUIElement": @YES, @"BaudeOpens": app };
    bool ok = [fm createDirectoryAtPath:program.stringByDeletingLastPathComponent withIntermediateDirectories:YES attributes:nil error:&e]
        && [fm createDirectoryAtPath:[in stringByAppendingPathComponent:@"Resources"] withIntermediateDirectories:YES attributes:nil error:&e]
        && [info writeToURL:[NSURL fileURLWithPath:[in stringByAppendingPathComponent:@"Info.plist"]] error:&e]
        && [[NSString stringWithFormat:@"#!/bin/sh\nexec open %@\n", quoted] writeToFile:program atomically:YES encoding:NSUTF8StringEncoding error:&e]
        && [fm setAttributes:@{ NSFilePosixPermissions: @0755 } ofItemAtPath:program error:&e];
    if (!ok) { [fm removeItemAtPath:to error:nil]; return e.localizedDescription ?: @"it couldn't be written"; }
    [fm copyItemAtPath:[app stringByAppendingPathComponent:@"Contents/Resources/icon.icns"] toPath:[in stringByAppendingPathComponent:@"Resources/icon.icns"] error:nil];
    return nil;
}

// The command that starts an app, in ~/.local/bin: its own name in small letters ("Baude Blood": baude-blood), so ours stand beside others'. One nobody of ours
// wrote is left.
static NSString *const COMMAND = @"#!/bin/sh\n# baude:";
static NSString *command_of(NSString *app) {
    NSString *given = NSProcessInfo.processInfo.environment[@"BAUDE_BINS"];
    NSString *folder = given.length ? given : g_headless || g_quiet ? nil : [NSHomeDirectory() stringByAppendingPathComponent:@".local/bin"];
    return [folder stringByAppendingPathComponent:[app.lastPathComponent.stringByDeletingPathExtension.lowercaseString stringByReplacingOccurrencesOfString:@" " withString:@"-"]];
}
static bool commands_ours(NSString *at) {
    return ![NSFileManager.defaultManager fileExistsAtPath:at] || [[NSString stringWithContentsOfFile:at encoding:NSUTF8StringEncoding error:nil] hasPrefix:COMMAND];
}
static NSString *write_command(NSString *at, NSString *app) {
    NSFileManager *fm = NSFileManager.defaultManager;
    NSError *e = nil;
    NSString *program = [NSString stringWithFormat:@"%@/Contents/MacOS/%@", app, said_in(info_of(app), @"CFBundleExecutable")];
    NSString *text = [NSString stringWithFormat:@"%@ %@\nexec '%@' \"$@\"\n", COMMAND, at.lastPathComponent, [program stringByReplacingOccurrencesOfString:@"'" withString:@"'\\''"]];
    bool ok = [fm createDirectoryAtPath:at.stringByDeletingLastPathComponent withIntermediateDirectories:YES attributes:nil error:&e]
        && [text writeToFile:at atomically:YES encoding:NSUTF8StringEncoding error:&e] && [fm setAttributes:@{ NSFilePosixPermissions: @0755 } ofItemAtPath:at error:&e];
    return ok ? nil : e.localizedDescription ?: @"it couldn't be written";
}

static bool launches(NSString *at) { return said_in(info_of(at), @"BaudeOpens").length > 0; }
// (one that lives there is there already)
static bool lives_in(NSString *folder) {
    NSString *own = NSBundle.mainBundle.bundlePath.stringByDeletingLastPathComponent;
    return [own isEqualToString:@"/Applications"] || [own isEqualToString:folder];
}

// All of the suite put in, with their commands, or taken out (the commands stay). `paths`: what was written, or what went. Why not, or nil.
static NSString *set_launchers(bool on, NSMutableArray<NSString *> *paths) {
    NSFileManager *fm = NSFileManager.defaultManager;
    NSString *here = NSBundle.mainBundle.bundlePath, *folder = launchers();
    if (!folder || ![here hasSuffix:@".app"]) return @"it isn't in a bundle";
    bool lives = lives_in(folder);
    NSString *(^place)(NSString *) = ^(NSString *app) { return [folder stringByAppendingPathComponent:app.lastPathComponent]; };
    for (NSString *app in suite(here)) {
        if (!lives && [fm fileExistsAtPath:place(app)] && !launches(place(app))) return [place(app) stringByAppendingString:@" is another app"];
        NSString *command = command_of(app);
        if (on && command && !commands_ours(command)) return [command stringByAppendingString:@" is not a Baude command"];
    }
    if (on) for (NSString *app in suite(here)) {
        NSString *command = command_of(app), *why = command ? write_command(command, app) : nil;
        if (why) return why;
        if (command) [paths addObject:command];
    }
    if (!lives) for (NSString *app in suite(here)) {
        NSError *e = nil;
        bool was = [fm fileExistsAtPath:place(app)];
        if (was && ![fm removeItemAtPath:place(app) error:&e]) return e.localizedDescription;
        NSString *why = on ? write_launcher(place(app), app) : nil;
        if (why) return why;
        if (on || was) [paths addObject:place(app)];
    }
    return nil;
}

// The small apps that are there, each with the app it opens.
NSDictionary<NSString *, NSString *> *launchers_there(void) {
    NSString *here = NSBundle.mainBundle.bundlePath, *folder = launchers();
    NSMutableDictionary *all = [NSMutableDictionary new];
    if (folder && [here hasSuffix:@".app"] && !lives_in(folder))
        for (NSString *app in suite(here)) { NSString *at = [folder stringByAppendingPathComponent:app.lastPathComponent]; if (launches(at)) all[at] = app; }
    return all;
}

// `--install` and `--uninstall`, before there's an app: the paths, a line each, or `!` and why not.
uint64_t native_launchers(uint32_t on, uint8_t *out, size_t room) {
    @autoreleasepool {
        NSMutableArray *paths = [NSMutableArray new];
        NSString *why = set_launchers(on != 0, paths);
        NSData *d = [why ? [@"!" stringByAppendingString:why] : [paths componentsJoinedByString:@"\n"] dataUsingEncoding:NSUTF8StringEncoding];
        size_t n = MIN(room, d.length);
        memcpy(out, d.bytes, n);
        return n;
    }
}

static void launcher(uint32_t window, NSString *key, NSDictionary *d) {
    NSString *here = NSBundle.mainBundle.bundlePath, *folder = launchers();
    if (!folder || ![here hasSuffix:@".app"]) return refuse(window, key, @"it isn't in a bundle");
    bool lives = lives_in(folder);
    NSString *at = [folder stringByAppendingPathComponent:here.lastPathComponent];
    NSNumber *want = d[@"on"];
    NSString *why = want && !lives ? set_launchers(want.boolValue, [NSMutableArray new]) : nil;
    if (why) return refuse(window, key, why);
    if (want.boolValue) logos_redrawn(launchers_there());
    answer(window, key, @{ @"on": lives || launches(at) ? @YES : @NO, @"fixed": lives ? @YES : @NO, @"path": at, @"did": want ? @YES : @NO });
}

void update(uint32_t window, NSString *key, NSDictionary *d) {
    NSString *what = d[@"do"];
    dispatch_async(dispatch_get_global_queue(QOS_CLASS_UTILITY, 0), ^{ @autoreleasepool {
        if ([what isEqualToString:@"mine"]) return answer(window, key, mine());
        if ([what isEqualToString:@"stamp"]) {
            struct stat s;
            NSString *program = NSBundle.mainBundle.executablePath;
            return answer(window, key, @{ @"stamp": stat(program.fileSystemRepresentation, &s) ? @"" : [NSString stringWithFormat:@"%llu %ld %lld", (unsigned long long)s.st_ino, s.st_mtimespec.tv_sec, s.st_size] });
        }
        if ([what isEqualToString:@"feed"])
            return fetch(window, key, d[@"url"], 4 << 20, 60, ^NSString *(NSURL *file) {
                NSString *text = [NSString stringWithContentsOfURL:file encoding:NSUTF8StringEncoding error:nil];
                if (!text) return @"it isn't text";
                NSMutableDictionary *reply = [@{ @"text": text } mutableCopy];
                for (NSString *app in companions()) {
                    NSString *path = older(companions()[app], ULLONG_MAX);
                    if (path) reply[app] = @(code_of(info_of(path)));
                }
                answer(window, key, reply);
                return nil;
            });
        if ([what isEqualToString:@"companion"]) return companion(window, key, d);
        if ([what isEqualToString:@"get"]) {
            NSString *to = zip_of(d[@"code"]);
            return fetch(window, key, d[@"url"], [d[@"size"] longLongValue], 1800, ^NSString *(NSURL *file) {
                [NSFileManager.defaultManager removeItemAtPath:to error:nil];
                NSError *e;
                if (![NSFileManager.defaultManager moveItemAtURL:file toURL:[NSURL fileURLWithPath:to] error:&e]) return e.localizedDescription;
                unsigned long long size = 0;
                NSString *sum = sha256_of(to, &size);
                answer(window, key, @{ @"size": @(size), @"sha256": sum });
                return nil;
            });
        }
        if ([what isEqualToString:@"unpack"]) return unpack(window, key, d);
        if ([what isEqualToString:@"place"]) return place(window, key, d);
        if ([what isEqualToString:@"launcher"]) return launcher(window, key, d);
        refuse(window, key, @"this shell can't do that");
    } });
}
