// The queue of what's said to the app, the small services, and what Blood calls.
#import "native.h"
#import <UniformTypeIdentifiers/UniformTypeIdentifiers.h>
#import <objc/runtime.h>
#import <ImageIO/ImageIO.h>
#include <CommonCrypto/CommonDigest.h>
#import <os/lock.h>
#include <stdatomic.h>
#include <fcntl.h>
#include <sys/stat.h>
#include <execinfo.h>
#import <QuickLookThumbnailing/QuickLookThumbnailing.h>
#include <signal.h>

bool g_headless, g_quiet;
NSString *g_folder;
static FILE *g_log;
static bool g_own;
static NSPasteboard *g_board;
static os_unfair_lock g_log_lock = OS_UNFAIR_LOCK_INIT;

typedef struct Said {
    struct Said *next;
    const void *from;
    uint32_t window, what;
    uint64_t split, len;
    uint8_t bytes[];
} Said;

static os_unfair_lock g_lock = OS_UNFAIR_LOCK_INIT;
static Said *g_first, *g_last;
static _Atomic uint64_t g_first_shell;
static atomic_bool g_waking;

bool waking(void) { return atomic_load(&g_waking); }
void wake(void) {
    if (g_headless) {
        uint64_t s = atomic_load(&g_first_shell);
        if (s) blood_ui_post_event(s, EV_WOKEN, 0, 0, 0);
        return;
    }
    if (atomic_exchange(&g_waking, true)) return;
    dispatch_async(dispatch_get_main_queue(), ^{
        atomic_store(&g_waking, false);
        if (!NSApp) return;
        [NSApp postEvent:[NSEvent otherEventWithType:NSEventTypeApplicationDefined location:NSZeroPoint modifierFlags:0 timestamp:0
                                        windowNumber:0 context:nil subtype:0 data1:0 data2:0] atStart:NO];
    });
}

// On the thread that draws. (With no window server there's no loop of AppKit's to run it: ours is woken for it, native_sleep.)
void on_main(void (^what)(void)) {
    dispatch_async(dispatch_get_main_queue(), what);
    if (g_headless) wake();
}

void say_bytes(uint32_t window, uint32_t what, NSString *key, const void *bytes, size_t len, const void *from) {
    const char *k = key.UTF8String ?: "";
    size_t kn = strlen(k);
    Said *s = malloc(sizeof(Said) + kn + len);
    if (!s) return;
    if (from) CFRetain(from);
    *s = (Said){ .from = from, .window = window, .what = what, .split = kn, .len = kn + len };
    memcpy(s->bytes, k, kn);
    if (len) memcpy(s->bytes + kn, bytes, len);
    os_unfair_lock_lock(&g_lock);
    bool first = !g_first;
    if (g_last) g_last->next = s; else g_first = s;
    g_last = s;
    os_unfair_lock_unlock(&g_lock);
    if (first) wake();
}

static NSData *json_of(id json) {
    if (!json) return [@"{}" dataUsingEncoding:NSUTF8StringEncoding];
    if ([json isKindOfClass:NSString.class]) return [json dataUsingEncoding:NSUTF8StringEncoding];
    return [NSJSONSerialization dataWithJSONObject:json options:NSJSONWritingFragmentsAllowed | NSJSONWritingWithoutEscapingSlashes error:nil]
        ?: [@"{}" dataUsingEncoding:NSUTF8StringEncoding];
}

void say(uint32_t window, uint32_t what, NSString *key, id json) {
    NSData *d = json_of(json);
    say_bytes(window, what, key, d.bytes, d.length, NULL);
}
void answer(uint32_t window, NSString *key, id json) { if (key.length && !lent_answer(key, json)) say(window, SAY_ANSWER, key, json); }
void refuse(uint32_t window, NSString *key, NSString *why) { if (key.length && !lent_answer(key, @{ @"error": why.length ? why : @"it didn't work" })) say(window, SAY_ERROR, key, why ?: @"it didn't work"); }
void tell(uint32_t window, NSString *op, id json) {
    // (one app hears for all its windows: which of them it was goes with it)
    if (window && window != EVERY && (!json || [json isKindOfClass:NSDictionary.class])) {
        NSMutableDictionary *d = [NSMutableDictionary dictionaryWithDictionary:json ?: @{}];
        d[@"window"] = @(window);
        json = d;
    }
    say(window, SAY_SHELL, op, json);
}

void note(NSString *line) {
    if (!g_log) return;
    os_unfair_lock_lock(&g_log_lock);
    fprintf(g_log, "%.3f %s\n", CFAbsoluteTimeGetCurrent() + kCFAbsoluteTimeIntervalSince1970, line.UTF8String);
    fflush(g_log);
    os_unfair_lock_unlock(&g_log_lock);
}

// ---- Files ----

NSDictionary *about_file(NSString *path) {
    struct stat st;
    bool there = stat(path.fileSystemRepresentation, &st) == 0;
    return @{ @"path": path, @"name": path.lastPathComponent, @"size": @(there ? (long long)st.st_size : 0), @"folder": there && S_ISDIR(st.st_mode) ? @YES : @NO };
}

static NSString *full(NSString *path) { return path.stringByExpandingTildeInPath; }

static dispatch_queue_t files(void) {
    static dispatch_queue_t q;
    static dispatch_once_t once;
    dispatch_once(&once, ^{ q = dispatch_queue_create("baude.files", DISPATCH_QUEUE_SERIAL); });
    return q;
}

static NSString *g_shared;
// One of the app's own files: a name, or a name in a folder of its own; never out of the app's folder.
NSString *own_file(NSString *name) {
    if (!name.length || [name hasPrefix:@"/"] || [[name componentsSeparatedByString:@"/"] containsObject:@".."]) return nil;
    return [[name isEqual:@"settings.json"] || [name isEqual:@"theme.json"] ? g_shared : g_folder stringByAppendingPathComponent:name];
}

// settings.json is one for the apps of a computer, as is the theme that's on (theme.json: Emission, which has no host, wears it by that). What this app last wrote or read there: anything else is another's.
static NSData *g_settings;
static dispatch_source_t g_watch;
static bool is_settings(NSString *path) { return [path isEqual:own_file(@"settings.json")]; }
static void watch_settings(void) {
    [NSFileManager.defaultManager createDirectoryAtPath:g_shared withIntermediateDirectories:YES attributes:@{ NSFilePosixPermissions: @0700 } error:nil];
    int fd = open(g_shared.fileSystemRepresentation, O_EVTONLY | O_CLOEXEC);
    if (fd < 0) return;
    // (each write puts a new file in the old one's place, which is a change of the folder's)
    g_watch = dispatch_source_create(DISPATCH_SOURCE_TYPE_VNODE, (uintptr_t)fd, DISPATCH_VNODE_WRITE, files());
    dispatch_source_set_event_handler(g_watch, ^{ @autoreleasepool {
        NSData *now = [NSData dataWithContentsOfFile:own_file(@"settings.json")];
        if (!now || !g_settings || [now isEqual:g_settings]) return;
        g_settings = now;
        NSString *text = [[NSString alloc] initWithData:now encoding:NSUTF8StringEncoding];
        if (text) tell(EVERY, @"kept", @{ @"text": text });
    } });
    dispatch_source_set_cancel_handler(g_watch, ^{ close(fd); });
    dispatch_resume(g_watch);
}

static void keep(uint32_t window, NSString *key, NSDictionary *d) {
    dispatch_async(files(), ^{ @autoreleasepool {
        NSString *path = own_file(d[@"name"]);
        if (!path) return refuse(window, key, @"no such name");
        NSError *e = nil;
        [NSFileManager.defaultManager createDirectoryAtPath:path.stringByDeletingLastPathComponent withIntermediateDirectories:YES
                                                 attributes:@{ NSFilePosixPermissions: @0700 } error:&e];
        NSString *text = [d[@"text"] isKindOfClass:NSString.class] ? d[@"text"] : @"";
        // (its old text stays whole until the new one is)
        NSData *all = [text dataUsingEncoding:NSUTF8StringEncoding];
        // (a full disk is said in the same words each time: client.DISK_FULL. BAUDE_FAKE_DISK_FULL has it so for a check, as in today's Baude)
        BOOL kept = !getenv("BAUDE_FAKE_DISK_FULL") && [all writeToFile:path options:NSDataWritingAtomic error:&e];
        if (!kept) return refuse(window, key, !e || e.code == NSFileWriteOutOfSpaceError ? @"the disk is full" : e.localizedDescription);
        if (is_settings(path)) g_settings = all;
        chmod(path.fileSystemRepresentation, 0600);
        answer(window, key, nil);
    } });
}

static void kept(uint32_t window, NSString *key, NSDictionary *d) {
    dispatch_async(files(), ^{ @autoreleasepool {
        // (the commits it was made of aren't its own to keep: they came with it)
        BOOL made = [d[@"name"] isEqual:@"+commits"];
        NSString *path = made ? NSProcessInfo.processInfo.environment[@"BAUDE_COMMITS"] ?: came_with(@"commits") : own_file(d[@"name"]);
        if (!path) return refuse(window, key, @"no such name");
        NSString *text = [NSString stringWithContentsOfFile:path encoding:NSUTF8StringEncoding error:nil];
        // (Record's, from when it had one of its own)
        if (is_settings(path)) {
            if (!text) text = [NSString stringWithContentsOfFile:[g_folder stringByAppendingPathComponent:@"settings.json"] encoding:NSUTF8StringEncoding error:nil];
            if (!text) text = before(@"settings.json");
            g_settings = [text ?: @"" dataUsingEncoding:NSUTF8StringEncoding];
        }
        else if (!text && !made && ![NSFileManager.defaultManager fileExistsAtPath:path]) text = before(d[@"name"]);
        answer(window, key, @{ @"text": text ?: @"" });
    } });
}

void fetch_picture(uint32_t window, NSString *key, NSString *url);

// Decode one attachment at a time. Independent file pieces and the app's own writes need not wait for a batch.
static dispatch_queue_t previews(void) {
    static dispatch_queue_t q;
    static dispatch_once_t once;
    dispatch_once(&once, ^{ q = dispatch_queue_create("baude.previews", DISPATCH_QUEUE_SERIAL); });
    return q;
}

static void read_file(uint32_t window, NSString *key, NSDictionary *d) {
    if ([d[@"attach"] boolValue]) {
        dispatch_async(previews(), ^{ @autoreleasepool {
            NSString *path = full(d[@"path"] ?: @"");
            if (![NSFileManager.defaultManager isReadableFileAtPath:path]) return refuse(window, key, @"it can't be read");
            answer(window, key, file_ready(path));
        } });
        return;
    }
    AWAY({
        if ([d[@"url"] isKindOfClass:NSString.class]) return fetch_picture(window, key, d[@"url"]);
        NSString *path = full(d[@"path"] ?: @"");
        NSError *e = nil;
        if ([d[@"look"] boolValue]) {
            NSMutableDictionary *about = [about_file(path) mutableCopy];
            about[@"there"] = [NSFileManager.defaultManager fileExistsAtPath:path] ? @YES : @NO;
            return answer(window, key, about);
        }
        if ([d[@"thumb"] doubleValue] > 0) {
            // (as Finder has it: a film's frame, a paper's first page)
            QLThumbnailGenerationRequest *ask = [[QLThumbnailGenerationRequest alloc] initWithFileAtURL:[NSURL fileURLWithPath:path] size:CGSizeMake([d[@"thumb"] doubleValue], [d[@"thumb"] doubleValue]) scale:1 representationTypes:QLThumbnailGenerationRequestRepresentationTypeThumbnail];
            [QLThumbnailGenerator.sharedGenerator generateBestRepresentationForRequest:ask completionHandler:^(QLThumbnailRepresentation *r, NSError *why) {
                NSData *png = r ? [[[NSBitmapImageRep alloc] initWithCGImage:r.CGImage] representationUsingType:NSBitmapImageFileTypePNG properties:@{}] : nil;
                if (!png) return refuse(window, key, why.localizedDescription ?: @"there's no picture of it");
                answer(window, key, @{ @"data": [png base64EncodedStringWithOptions:0], @"length": @(film_length(path)) });
            }];
            return;
        }
        NSFileHandle *f = [NSFileHandle fileHandleForReadingFromURL:[NSURL fileURLWithPath:path] error:&e];
        if (!f) return refuse(window, key, e.localizedDescription);
        NSDictionary *about = about_file(path);
        if ([about[@"folder"] boolValue]) return refuse(window, key, @"it's a folder");
        double most = [d[@"most"] doubleValue], from = [d[@"at"] doubleValue];
        if (from > 0 && ![f seekToOffset:(unsigned long long)from error:&e]) return refuse(window, key, e.localizedDescription);
        NSData *data = most > 0 ? [f readDataUpToLength:(NSUInteger)most error:&e] : [f readDataToEndOfFileAndReturnError:&e];
        if (!data && e) return refuse(window, key, e.localizedDescription);
        answer(window, key, @{ @"data": [data ?: NSData.data base64EncodedStringWithOptions:0], @"size": about[@"size"] });
    });
}

static void pick(uint32_t window, NSString *key, NSDictionary *d) {
    void (^chosen)(NSArray<NSURL *> *) = ^(NSArray<NSURL *> *urls) {
        AWAY({
            NSMutableArray *out = [NSMutableArray array];
            for (NSURL *u in urls) if (u.path) [out addObject:about_file(u.path)];
            answer(window, key, @{ @"files": out });
        });
    };
    if (g_headless || g_quiet) {
        NSMutableArray *urls = [NSMutableArray array];
        for (NSString *p in [NSProcessInfo.processInfo.environment[@"BAUDE_PICK"] componentsSeparatedByString:@"|"]) if (p.length) [urls addObject:[NSURL fileURLWithPath:p]];
        return chosen(urls);
    }
    on_main(^{
        NSOpenPanel *p = [NSOpenPanel openPanel];
        bool folders = [d[@"folders"] boolValue];
        p.canChooseDirectories = folders;
        p.canChooseFiles = !folders;
        p.canCreateDirectories = folders;
        p.allowsMultipleSelection = [d[@"many"] boolValue];
        if ([d[@"title"] length]) p.message = d[@"title"];
        if ([d[@"at"] length]) p.directoryURL = [NSURL fileURLWithPath:full(d[@"at"])];
        NSMutableArray *types = [NSMutableArray array];
        for (NSString *t in d[@"types"]) { UTType *u = [UTType typeWithFilenameExtension:t]; if (u) [types addObject:u]; }
        if (types.count) p.allowedContentTypes = types;
        void (^done)(NSModalResponse) = ^(NSModalResponse r) { chosen(r == NSModalResponseOK ? p.URLs : @[]); };
        NSWindow *w = window_of(window);
        if (w) [p beginSheetModalForWindow:w completionHandler:done]; else [p beginWithCompletionHandler:done];
    });
}

// A name in a folder that nothing has yet.
static NSURL *unused(NSURL *folder, NSString *name) {
    NSURL *to = [folder URLByAppendingPathComponent:name];
    NSString *stem = name.stringByDeletingPathExtension, *end = name.pathExtension;
    for (int n = 2; [NSFileManager.defaultManager fileExistsAtPath:to.path]; n++) {
        NSString *other = [NSString stringWithFormat:@"%@ (%d)", stem, n];
        to = [folder URLByAppendingPathComponent:end.length ? [other stringByAppendingPathExtension:end] : other];
    }
    return to;
}

// A file that comes a piece at a time, on its way to Downloads: it has its name once it's whole.
static void save_piece(uint32_t window, NSString *key, NSDictionary *d) {
    AWAY({
        NSUUID *named = [[NSUUID alloc] initWithUUIDString:d[@"id"]];
        NSString *name = [d[@"name"] lastPathComponent];
        NSString *at = g_headless || g_quiet ? NSProcessInfo.processInfo.environment[@"BAUDE_SAVE"] : nil;
        NSURL *folder = at.length ? [NSURL fileURLWithPath:at] : g_headless || g_quiet ? nil : [NSFileManager.defaultManager URLsForDirectory:NSDownloadsDirectory inDomains:NSUserDomainMask].firstObject;
        if (!named || !folder) return refuse(window, key, @"there's nowhere here to save it");
        NSURL *part = [folder URLByAppendingPathComponent:[NSString stringWithFormat:@".%@.part", named.UUIDString]];
        NSFileManager *files = NSFileManager.defaultManager;
        if ([d[@"stop"] boolValue]) { [files removeItemAtURL:part error:nil]; return answer(window, key, nil); }
        unsigned long long from = [d[@"offset"] unsignedLongLongValue], size = [d[@"size"] unsignedLongLongValue];
        NSData *data = [[NSData alloc] initWithBase64EncodedString:d[@"data"] ?: @"" options:0];
        if (!data || from + data.length > size) return refuse(window, key, @"it didn't come whole");
        NSError *e = nil;
        if (from == 0 && ![NSData.data writeToURL:part options:0 error:&e]) return refuse(window, key, e.localizedDescription);
        NSFileHandle *f = [NSFileHandle fileHandleForWritingToURL:part error:&e];
        unsigned long long had = 0;
        BOOL ok = f && [f seekToEndReturningOffset:&had error:&e] && had == from && [f writeData:data error:&e];
        ok = [f closeAndReturnError:ok ? &e : nil] && ok;
        NSURL *to = nil;
        if (ok && from + data.length == size) {
            to = unused(folder, name.length ? name : @"Untitled");
            ok = [files moveItemAtURL:part toURL:to error:&e];
        }
        if (!ok) { [files removeItemAtURL:part error:nil]; return refuse(window, key, e.localizedDescription ?: @"it didn't come whole"); }
        answer(window, key, to ? @{ @"path": to.path } : nil);
    });
}

static void save(uint32_t window, NSString *key, NSDictionary *d) {
    if (d[@"id"]) return save_piece(window, key, d);
    NSString *name = [d[@"name"] lastPathComponent] ?: @"";
    if (!name.length) name = @"Untitled";
    void (^write)(NSURL *) = ^(NSURL *to) {
        if (!to) return answer(window, key, @{ @"path": @"" });
        AWAY({
            // (`path`: a file of ours that's saved elsewhere, as a page's PDF)
            NSError *e = nil;
            NSData *data = [d[@"path"] length] ? [NSData dataWithContentsOfFile:d[@"path"] options:0 error:&e] : d[@"data"] ? [[NSData alloc] initWithBase64EncodedString:d[@"data"] options:NSDataBase64DecodingIgnoreUnknownCharacters]
                                      : [(d[@"text"] ?: @"") dataUsingEncoding:NSUTF8StringEncoding];
            if (e) return refuse(window, key, e.localizedDescription);
            if (![data ?: NSData.data writeToURL:to options:NSDataWritingAtomic error:&e]) return refuse(window, key, e.localizedDescription);
            answer(window, key, @{ @"path": to.path });
        });
    };
    if (g_headless || g_quiet) {
        NSString *at = NSProcessInfo.processInfo.environment[@"BAUDE_SAVE"];
        return write(at.length ? [[NSURL fileURLWithPath:at] URLByAppendingPathComponent:name] : nil);
    }
    on_main(^{
        NSSavePanel *p = [NSSavePanel savePanel];
        p.nameFieldStringValue = name;
        p.canCreateDirectories = YES;
        void (^done)(NSModalResponse) = ^(NSModalResponse r) { write(r == NSModalResponseOK ? p.URL : nil); };
        NSWindow *w = window_of(window);
        if (w) [p beginSheetModalForWindow:w completionHandler:done]; else [p beginWithCompletionHandler:done];
    });
}

// ---- The clipboard ----

static NSPasteboard *board(void) { return NSPasteboard.generalPasteboard; }

static NSData *data_or_file(NSString *s) {
    if (!s.length) return nil;
    if ([s hasPrefix:@"/"] && [NSFileManager.defaultManager fileExistsAtPath:s]) return [NSData dataWithContentsOfFile:s];
    return [[NSData alloc] initWithBase64EncodedString:s options:NSDataBase64DecodingIgnoreUnknownCharacters];
}

static void clip(uint32_t window, NSString *key, NSDictionary *d) {
    AWAY({
        NSData *png = data_or_file(d[@"png"]);
        on_main(^{
            NSPasteboard *b = board();
            [b clearContents];
            NSMutableArray *things = [NSMutableArray array];
            for (NSString *f in d[@"files"]) [things addObject:[NSURL fileURLWithPath:full(f)]];
            NSPasteboardItem *item = [NSPasteboardItem new];
            if ([d[@"text"] length]) [item setString:d[@"text"] forType:NSPasteboardTypeString];
            if ([d[@"html"] length]) [item setString:d[@"html"] forType:NSPasteboardTypeHTML];
            if (png) [item setData:png forType:NSPasteboardTypePNG];
            if (item.types.count) [things addObject:item];
            [b writeObjects:things];
            answer(window, key, nil);
        });
    });
}

static void paste(uint32_t window, NSString *key) {
    AWAY({
        // (an app may only make what it copied once it's asked for: not waited for in the drawing)
        NSPasteboard *b = board();
        NSMutableDictionary *out = [NSMutableDictionary dictionary];
        NSString *text = [b stringForType:NSPasteboardTypeString] ?: @"", *html = [b stringForType:NSPasteboardTypeHTML];
        out[@"text"] = text;
        if (html) out[@"html"] = html;
        NSMutableArray *paths = [NSMutableArray array];
        for (NSURL *u in [b readObjectsForClasses:@[NSURL.class] options:@{ NSPasteboardURLReadingFileURLsOnlyKey: @YES }]) if (u.path) [paths addObject:u.path];
        out[@"files"] = paths;
        if (!paths.count && !text.length) {
            NSMutableDictionary *ready = nil;
            for (NSPasteboardType t in @[NSPasteboardTypePNG, @"public.jpeg", @"public.heic", @"com.compuserve.gif", NSPasteboardTypeTIFF]) {
                NSData *raw = [b dataForType:t];
                if (raw && (ready = [picture_ready(raw) mutableCopy])) {
                    NSString *ext = [UTType typeWithIdentifier:t].preferredFilenameExtension;
                    NSString *dir = [NSTemporaryDirectory() stringByAppendingPathComponent:NSUUID.UUID.UUIDString];
                    NSString *path = [dir stringByAppendingPathComponent:[@"paste" stringByAppendingPathExtension:ext ?: @"png"]];
                    if ([NSFileManager.defaultManager createDirectoryAtPath:dir withIntermediateDirectories:NO attributes:@{NSFilePosixPermissions:@0700} error:nil] &&
                        [raw writeToFile:path options:NSDataWritingWithoutOverwriting error:nil]) {
                        ready[@"original_path"] = path;
                        ready[@"size"] = @(raw.length);
                    }
                    break;
                }
            }
            if (ready) {
                ready[@"picture"] = ready[@"data"];
                [ready removeObjectForKey:@"data"];
                [out addEntriesFromDictionary:ready];
            }
        }
        answer(window, key, out);
    });
}

// ---- Programs ----

static void open_url(uint32_t window, NSString *key, NSString *text);

static bool there(NSString *name, NSString *path) {
    if ([name containsString:@"/"]) return [NSFileManager.defaultManager isExecutableFileAtPath:full(name)];
    for (NSString *at in [path componentsSeparatedByString:@":"])
        if ([NSFileManager.defaultManager isExecutableFileAtPath:[at stringByAppendingPathComponent:name]]) return true;
    return false;
}

/// What opens a file at a line where Settings names no editor: $VISUAL or $EDITOR if it's one with a window, else VS Code if it's
/// installed; nil: what opens such files.
static NSArray *editor_for(NSString *file, long line, NSString *path) {
    NSDictionary *env = NSProcessInfo.processInfo.environment;
    NSArray *windowed = @[@"code", @"codium", @"cursor", @"zed", @"subl", @"gedit", @"gnome-text-editor", @"kate", @"kwrite", @"geany"];
    NSMutableArray *cmd = nil;
    for (NSString *v in @[@"VISUAL", @"EDITOR"]) {
        NSArray *said = [[env[v] ?: @"" componentsSeparatedByString:@" "] filteredArrayUsingPredicate:[NSPredicate predicateWithFormat:@"length > 0"]];
        if (said.count && [windowed containsObject:[said[0] lastPathComponent]]) { cmd = [said mutableCopy]; break; }
    }
    if (!cmd && there(@"code", path)) cmd = [@[@"code"] mutableCopy];
    if (!cmd) return nil;
    NSString *name = [cmd[0] lastPathComponent], *at = [NSString stringWithFormat:@"%@:%ld", file, line];
    if (line < 1) [cmd addObject:file];
    else if ([@[@"code", @"codium", @"cursor"] containsObject:name]) [cmd addObjectsFromArray:@[@"-g", at]];
    else if ([@[@"zed", @"subl"] containsObject:name]) [cmd addObject:at];
    else [cmd addObjectsFromArray:@[[NSString stringWithFormat:@"+%ld", line], file]];
    return cmd;
}

/// `file`, where there's one, is to be opened in an editor (`argv`, or the one found): by what opens such files if that isn't to be had.
static void run(uint32_t window, NSString *key, NSDictionary *d) {
    AWAY({
        NSArray *argv = d[@"argv"];
        NSString *file = d[@"file"];
        if (!file && (![argv isKindOfClass:NSArray.class] || !argv.count)) return refuse(window, key, @"nothing to run");
        if (!file) note([@"! run " stringByAppendingString:[argv componentsJoinedByString:@" "]]);
        NSTask *t = [NSTask new];
        NSMutableDictionary *env = [NSProcessInfo.processInfo.environment mutableCopy];
        // (an app started from the Finder is given only the system's own folders)
        NSString *path = env[@"PATH"] ?: @"/usr/bin:/bin:/usr/sbin:/sbin";
        // (in a test only what the test gives is found, never a program of the person's)
        bool test = g_headless || g_quiet;
        for (NSString *more in test ? @[] : @[@"/usr/local/bin", @"/opt/homebrew/bin", [NSHomeDirectory() stringByAppendingPathComponent:@".local/bin"]])
            if (![[path componentsSeparatedByString:@":"] containsObject:more]) path = [path stringByAppendingFormat:@":%@", more];
        env[@"PATH"] = path;
        if (file) {
            if (!argv.count) argv = editor_for(file, [d[@"line"] longValue], path);
            if (!argv.count || !there(argv[0], path)) { open_url(window, key, [NSURL fileURLWithPath:file].absoluteString); return; }
            note([@"! run " stringByAppendingString:[argv componentsJoinedByString:@" "]]);
        }
        // (what starts this app again needs to know which it is)
        env[@"BAUDE_PROGRAM"] = NSBundle.mainBundle.executablePath ?: @"";
        t.environment = env;
        NSString *program = full(argv[0]);
        if (![program containsString:@"/"]) {
            NSString *found = nil;
            for (NSString *at in [path componentsSeparatedByString:@":"]) {
                NSString *p = [at stringByAppendingPathComponent:program];
                if ([NSFileManager.defaultManager isExecutableFileAtPath:p]) { found = p; break; }
            }
            if (!found) return refuse(window, key, [NSString stringWithFormat:@"%@: not found", program]);
            program = found;
        }
        t.executableURL = [NSURL fileURLWithPath:program];
        t.arguments = [argv subarrayWithRange:NSMakeRange(1, argv.count - 1)];
        if ([d[@"cwd"] length]) t.currentDirectoryURL = [NSURL fileURLWithPath:full(d[@"cwd"])];
        NSPipe *in = [NSPipe pipe], *out = [NSPipe pipe], *err = [NSPipe pipe];
        t.standardInput = in; t.standardOutput = out; t.standardError = err;
        NSError *e = nil;
        if (![t launchAndReturnError:&e]) return refuse(window, key, e.localizedDescription);
        dispatch_group_t g = dispatch_group_create();
        dispatch_queue_t q = dispatch_get_global_queue(QOS_CLASS_UTILITY, 0);
        __block NSData *o = nil, *r = nil;
        dispatch_group_async(g, q, ^{ o = [out.fileHandleForReading readDataToEndOfFileAndReturnError:nil]; });
        dispatch_group_async(g, q, ^{ r = [err.fileHandleForReading readDataToEndOfFileAndReturnError:nil]; });
        if ([d[@"stdin"] length]) [in.fileHandleForWriting writeData:[d[@"stdin"] dataUsingEncoding:NSUTF8StringEncoding] error:nil];
        [in.fileHandleForWriting closeAndReturnError:nil];
        dispatch_group_wait(g, DISPATCH_TIME_FOREVER);
        [t waitUntilExit];
        NSString *(^text)(NSData *) = ^(NSData *x) {
            NSString *s = [[NSString alloc] initWithData:x ?: NSData.data encoding:NSUTF8StringEncoding];
            return s ?: [[NSString alloc] initWithData:x encoding:NSISOLatin1StringEncoding] ?: @"";
        };
        answer(window, key, @{ @"code": @(t.terminationReason == NSTaskTerminationReasonExit ? t.terminationStatus : 128 + t.terminationStatus), @"out": text(o), @"err": text(r) });
    });
}

static void reveal(uint32_t window, NSString *key, NSString *path);

NSURL *address_of(NSString *text) {
    if ([text hasPrefix:@"/"] || [text hasPrefix:@"~"]) return [NSURL fileURLWithPath:full(text)];
    return [NSURL URLWithString:text] ?: [NSURL URLWithString:[text stringByAddingPercentEncodingWithAllowedCharacters:NSCharacterSet.URLFragmentAllowedCharacterSet]];
}

// A picture with no file here, as one of the app's own: named by what's in it, so one asked for twice is one file; nil if it's no picture.
static NSString *picture_kept(NSString *base64) {
    NSData *d = [[NSData alloc] initWithBase64EncodedString:base64 ?: @"" options:NSDataBase64DecodingIgnoreUnknownCharacters];
    CGImageSourceRef from = d.length ? CGImageSourceCreateWithData((__bridge CFDataRef)d, NULL) : NULL;
    NSString *kind = from ? (__bridge NSString *)CGImageSourceGetType(from) : nil;
    NSString *ends = kind ? [UTType typeWithIdentifier:kind].preferredFilenameExtension : nil;
    if (from) CFRelease(from);
    if (!ends) return nil;
    unsigned char h[CC_SHA256_DIGEST_LENGTH];
    CC_SHA256(d.bytes, (CC_LONG)d.length, h);
    NSMutableString *name = [@"baude-" mutableCopy];
    for (int i = 0; i < 8; i++) [name appendFormat:@"%02x", h[i]];
    NSString *path = [NSTemporaryDirectory() stringByAppendingPathComponent:[name stringByAppendingPathExtension:ends]];
    return [d writeToFile:path options:NSDataWritingAtomic error:nil] ? path : nil;
}

// Another computer's page, film, sound or PDF, kept under its own name in a folder named by what's in it; nil for a kind that could run.
static NSString *file_kept(NSString *name, NSString *base64) {
    name = name.lastPathComponent;
    NSArray *shown = @[@"html", @"htm", @"xhtml", @"pdf", @"mp4", @"mov", @"webm", @"m4v", @"mkv", @"mp3", @"m4a", @"wav", @"ogg", @"flac"];
    NSData *d = [[NSData alloc] initWithBase64EncodedString:base64 options:NSDataBase64DecodingIgnoreUnknownCharacters];
    if (!d || ![shown containsObject:name.pathExtension.lowercaseString]) return nil;
    unsigned char h[CC_SHA256_DIGEST_LENGTH];
    CC_SHA256(d.bytes, (CC_LONG)d.length, h);
    NSMutableString *folder = [@"baude-" mutableCopy];
    for (int i = 0; i < 8; i++) [folder appendFormat:@"%02x", h[i]];
    NSString *at = [NSTemporaryDirectory() stringByAppendingPathComponent:folder], *path = [at stringByAppendingPathComponent:name];
    [NSFileManager.defaultManager createDirectoryAtPath:at withIntermediateDirectories:YES attributes:@{ NSFilePosixPermissions: @0700 } error:nil];
    return [d writeToFile:path options:NSDataWritingAtomic error:nil] ? path : nil;
}

static void open_url(uint32_t window, NSString *key, NSString *text) {
    if ([text hasPrefix:@"{"]) {
        NSDictionary *d = [NSJSONSerialization JSONObjectWithData:[text dataUsingEncoding:NSUTF8StringEncoding] options:0 error:nil];
        BOOL file = [d[@"name"] isKindOfClass:NSString.class] && [d[@"data"] isKindOfClass:NSString.class];
        NSString *path = file ? file_kept(d[@"name"], d[@"data"]) : [d[@"picture"] isKindOfClass:NSString.class] ? picture_kept(d[@"picture"]) : nil;
        if (!path) return refuse(window, key, file ? @"it can't be opened" : @"not a picture");
        if ([d[@"folder"] boolValue]) return reveal(window, key, path);
        text = path;
    }
    NSURL *u = address_of(text);
    // (nothing that would run something: an address, a file, or an app's own scheme with a page behind it)
    if (!u.scheme.length || [u.scheme caseInsensitiveCompare:@"javascript"] == NSOrderedSame) return refuse(window, key, @"not an address");
    note([@"! url " stringByAppendingString:u.absoluteString]);
    if (g_headless || g_quiet) return answer(window, key, nil);
    NSWorkspaceOpenConfiguration *c = [NSWorkspaceOpenConfiguration configuration];
    [NSWorkspace.sharedWorkspace openURL:u configuration:c completionHandler:^(NSRunningApplication *app, NSError *e) {
        (void)app;
        if (e) refuse(window, key, e.localizedDescription); else answer(window, key, nil);
    }];
}

static void reveal(uint32_t window, NSString *key, NSString *path) {
    path = full(path);
    note([@"! reveal " stringByAppendingString:path]);
    if (![NSFileManager.defaultManager fileExistsAtPath:path]) return refuse(window, key, @"it isn't there");
    if (!g_headless && !g_quiet) [NSWorkspace.sharedWorkspace activateFileViewerSelectingURLs:@[[NSURL fileURLWithPath:path]]];
    answer(window, key, nil);
}

// Beside the program, or in its bundle.
NSString *came_with(NSString *name) {
    NSString *in = [NSBundle.mainBundle.resourcePath stringByAppendingPathComponent:name];
    if ([NSFileManager.defaultManager fileExistsAtPath:in]) return in;
    NSString *at = NSBundle.mainBundle.executablePath.stringByResolvingSymlinksInPath.stringByDeletingLastPathComponent;
    // (built where its source is, not bundled: the icons are look/'s)
    if ([name isEqualToString:@"icons.ttf"]) return [at.stringByDeletingLastPathComponent stringByAppendingPathComponent:@"look/icons.ttf"];
    if ([name hasPrefix:@"ruler-"]) return [at.stringByDeletingLastPathComponent stringByAppendingPathComponent:[@".tmp" stringByAppendingPathComponent:name]];
    return [at stringByAppendingPathComponent:name];
}

// ---- What Blood calls ----

static NSString *text_of(const uint8_t *p, size_t n) { return n ? [[NSString alloc] initWithBytes:p length:n encoding:NSUTF8StringEncoding] ?: @"" : @""; }

// The person's clock, as client.Zone.read has it: every change of its offset over twenty years back and five on, and whether it says 14:00.
static void zone(void) {
    NSTimeZone *z = NSTimeZone.localTimeZone;
    NSDate *at = [NSDate dateWithTimeIntervalSinceNow:-20 * 31557600.0], *last = [NSDate dateWithTimeIntervalSinceNow:5 * 31557600.0];
    NSMutableArray *shifts = [NSMutableArray array];
    while (at && [at compare:last] == NSOrderedAscending && shifts.count < 200) {
        [shifts addObject:@[@((long long)ceil(at.timeIntervalSince1970)), @([z secondsFromGMTForDate:[at dateByAddingTimeInterval:1]])]];
        at = [z nextDaylightSavingTimeTransitionAfterDate:at];
    }
    NSString *hour = [NSDateFormatter dateFormatFromTemplate:@"j" options:0 locale:NSLocale.autoupdatingCurrentLocale];
    tell(EVERY, @"zone", @{ @"shifts": shifts, @"h24": [hour containsString:@"a"] ? @NO : @YES });
}

// The clocks dump.blood reads.
uint64_t native_clock(int32_t which) { return clock_gettime_nsec_np((clockid_t)which); }

// What it says as it ends, for the next one: a trap of Blood's is said on stderr and the program ends there, by no signal. In the app's own
// folder with what was on screen; only where stderr goes nowhere, as it does for an app opened from the Finder (or a test asks).
static int g_said = -1;
static void keep_said(void) {
    [NSFileManager.defaultManager createDirectoryAtPath:g_folder withIntermediateDirectories:YES attributes:@{ NSFilePosixPermissions: @0700 } error:nil];
    const char *now = [g_folder stringByAppendingPathComponent:@"said.txt"].fileSystemRepresentation;
    const char *before = [g_folder stringByAppendingPathComponent:@"said-before.txt"].fileSystemRepresentation;
    struct stat s;
    // (when it ended is when that was last written to)
    long ended = stat(now, &s) == 0 ? (long)s.st_mtime : 0;
    unlink(before);
    if (ended && rename(now, before) == 0) { FILE *f = fopen(before, "a"); if (f) { fprintf(f, "\nended %ld\n", ended); fclose(f); } }
    g_said = open(now, O_WRONLY | O_CREAT | O_TRUNC | O_APPEND | O_CLOEXEC, 0600);
    if (g_said < 0) return;
    const char *asked = getenv("BAUDE_KEEP_SAID");
    if ((asked && *asked) || fstat(2, &s) != 0 || (S_ISCHR(s.st_mode) && !isatty(2))) dup2(g_said, 2);
}
void native_on_screen(const uint8_t *p, size_t n) {
    if (g_said < 0) return;
    @autoreleasepool { NSData *d = [[NSString stringWithFormat:@"screen %@\n", text_of(p, n)] dataUsingEncoding:NSUTF8StringEncoding]; (void)!write(g_said, d.bytes, d.length); }
}

// What ended a run by a fault, for the next one to tell Telemetry of (client.App.fell): "SIGNAL SECONDS", then where it was, a line a frame,
// the innermost first. Only what a signal's handler may call.
static const int FAULTS[] = { SIGILL, SIGTRAP, SIGABRT, SIGFPE, SIGBUS, SIGSEGV };
static struct sigaction g_were[NSIG];
static char g_fault[1024];
static void put_number(int fd, unsigned long long n, char after) {
    char s[24]; int i = sizeof s;
    s[--i] = after;
    do s[--i] = '0' + n % 10; while (n /= 10);
    (void)!write(fd, s + i, sizeof s - i);
}
static void faulted(int sig) {
    int fd = open(g_fault, O_WRONLY | O_CREAT | O_TRUNC, 0600);
    if (fd >= 0) {
        void *at[48];
        put_number(fd, sig, ' '); put_number(fd, time(NULL), '\n');
        backtrace_symbols_fd(at, backtrace(at, 48), fd);
        close(fd);
    }
    // (then as it would have gone: the system's own report of it too)
    sigaction(sig, &g_were[sig], NULL);
    raise(sig);
}
static void watch_faults(void) {
    NSString *path = [g_folder stringByAppendingPathComponent:@"fault.txt"];
    if (![path getFileSystemRepresentation:g_fault maxLength:sizeof g_fault]) return;
    static char room[65536];       // (one that ran out of stack has none to say so on)
    sigaltstack(&(stack_t){ .ss_sp = room, .ss_size = sizeof room }, NULL);
    struct sigaction a = { .sa_handler = faulted, .sa_flags = SA_ONSTACK };
    for (size_t i = 0; i < sizeof FAULTS / sizeof *FAULTS; i++) sigaction(FAULTS[i], &a, &g_were[FAULTS[i]]);
}

uint32_t native_begin(void) {
    int code = models_install();
    if (code >= 0) exit(code);
    NSDictionary *env = NSProcessInfo.processInfo.environment;
    for (NSString *a in NSProcessInfo.processInfo.arguments) if ([a hasPrefix:@"--headless"]) g_headless = true;
    g_quiet = [env[@"BAUDE_QUIET"] length] > 0;
    // (a test that names no folder has one of its own, gone with it: never the person's)
    g_own = ![env[@"BAUDE_BLOOD_HOME"] length] && (g_headless || g_quiet);
    g_folder = g_own ? [NSTemporaryDirectory() stringByAppendingPathComponent:[NSString stringWithFormat:@"baude-blood-%d", getpid()]]
        : [env[@"BAUDE_BLOOD_HOME"] length] ? full(env[@"BAUDE_BLOOD_HOME"]) : [NSHomeDirectory() stringByAppendingPathComponent:native_is_record() ? @".config/record-blood" : native_is_multiplex() ? @".config/multiplex-blood" : native_is_emission() ? @".config/emission-blood" : @".config/baude-blood"];
    g_shared = g_own || [env[@"BAUDE_BLOOD_HOME"] length] ? g_folder : [NSHomeDirectory() stringByAppendingPathComponent:@".config/baude-blood"];
    watch_settings();
    const char *log = getenv("BAUDE_WIRE_LOG");
    if (log && *log) { g_log = fopen(log, "a"); if (g_log) chmod(log, 0600); }
    signal(SIGPIPE, SIG_IGN);
    keep_said();
    watch_faults();
    // (a test's clipboard is its own, whoever asks for it: never the person's)
    if (g_headless || g_quiet) {
        g_board = [NSPasteboard pasteboardWithName:[NSString stringWithFormat:@"baude-blood-%d", getpid()]];
        method_setImplementation(class_getClassMethod(NSPasteboard.class, @selector(generalPasteboard)), imp_implementationWithBlock(^(id c) { (void)c; return g_board; }));
    }
    zone();
    for (NSNotificationName n in @[NSSystemTimeZoneDidChangeNotification, NSCurrentLocaleDidChangeNotification])
        [NSNotificationCenter.defaultCenter addObserverForName:n object:nil queue:nil usingBlock:^(NSNotification *x) { (void)x; [NSTimeZone resetSystemTimeZone]; zone(); }];
    if (!g_headless) app_begin();
    return g_headless ? 1 : 0;
}

// Record's bundle, Emission's and Multiplex's have ids of their own; a program on its own is told by BAUDE_APP.
static bool is_app(NSString *name, NSString *bundle) {
    NSString *said = NSProcessInfo.processInfo.environment[@"BAUDE_APP"];
    return said.length ? [said isEqualToString:name] : [NSBundle.mainBundle.bundleIdentifier hasPrefix:bundle];
}
// (what only ../linux/ has: its faces, and being told where the keys are)
uint32_t native_is_linux(void) { return 0; }
uint64_t native_system_faces(uint8_t *out, size_t n) { (void)out; (void)n; return 0; }
void native_focus(uint32_t window, uint32_t on) { (void)window; (void)on; }
uint32_t native_is_record(void) { return is_app(@"record", @"dev.baude.Record"); }
uint32_t native_is_multiplex(void) { return is_app(@"multiplex", @"dev.baude.Multiplex"); }
uint32_t native_is_emission(void) { return is_app(@"emission", @"dev.baude.Emission"); }

void native_window(uint64_t shell, uint32_t n) {
    if (!shell) { web_forget(n); if (!g_headless) app_forget(n); return; }
    uint64_t none = 0;
    atomic_compare_exchange_strong(&g_first_shell, &none, shell);
    @autoreleasepool { app_window(shell, n); }
}
// The window waking goes through (headless) is this one now.
void native_wakes(uint64_t shell) { atomic_store(&g_first_shell, shell); }

void native_ask(uint32_t asked, uint32_t what, const uint8_t *k, size_t kn, const uint8_t *p, size_t n) {
    @autoreleasepool {
        NSString *key = text_of(k, kn);
        uint32_t window = asked ? asked : app_front();
        if (what == DO_PORTRAIT) return portrait(window, [NSData dataWithBytes:p length:n]);
        if (what == DO_SEND) return link_send(key, p, n);
        if (what == DO_OPEN) return link_open(key, text_of(p, n));
        if (what == DO_CLOSE) return link_close(key, n > 0);
        if (what == DO_URL) return open_url(window, key, text_of(p, n));
        if (what == DO_REVEAL) return reveal(window, key, text_of(p, n));
        if (what == DO_COPY) return clip(window, key, @{ @"text": text_of(p, n) });
        if (what == DO_PASTE) return paste(window, key);
        if (what == DO_NOTES) return notes(window, key, [NSData dataWithBytes:p length:n]);
        if (what == DO_BADGE) {
            if (!g_headless) NSApp.dockTile.badgeLabel = n ? text_of(p, n) : nil;
            return answer(window, key, nil);
        }
        uint32_t window_asked = window;
        NSData *raw = [NSData dataWithBytes:p length:n];
        void (^go)(void) = ^{
            NSDictionary *d = raw.length ? [NSJSONSerialization JSONObjectWithData:raw options:NSJSONReadingFragmentsAllowed error:nil] : @{};
            if (![d isKindOfClass:NSDictionary.class]) d = @{};
            // (a key said to be null is one that isn't there)
            if ([d.allValues containsObject:NSNull.null]) {
                NSMutableDictionary *m = [d mutableCopy];
                for (id x in d) if (d[x] == NSNull.null) [m removeObjectForKey:x];
                d = m;
            }
            uint32_t window = [d[@"window"] unsignedIntValue] ?: window_asked;
            switch (what) {
                case DO_CLIP: return clip(window, key, d);
                case DO_PICK: return pick(window, key, d);
                case DO_SAVE: return save(window, key, d);
                case DO_READ: return d[@"pdf"] ? pdf_page(window, key, d) : read_file(window, key, d);
                case DO_KEEP: return keep(window, key, d);
                case DO_KEPT: return kept(window, key, d);
                case DO_RUN: return run(window, key, d);
                case DO_NOTIFY: return notify(window, key, d);
                case DO_UNNOTIFY: unnotify(d[@"id"]); return answer(window, key, nil);
                case DO_MIC: return microphone(window, key, d);
                case DO_PLAY: return d[@"film"] ? film(window, key, d) : play(window, key, d);
                case DO_WEB: return web(window, key, d);
                case DO_LOOK: return app_look(window, key, d);
                case DO_FONT: return font(window, key, d);
                case DO_SAVED: return saved_notes(window, key, d);
                case DO_FOLDERS: return follow_folders(window, key, d);
                case DO_SPEECH: return speak(window, key, d);
                case DO_UPDATE: return update(window, key, d);
                case DO_RELAY: return relay(window, key, d);
                default: return refuse(window, key, @"this shell can't do that");
            }
        };
        // Reading a big one (a file to save) would hold up the drawing.
        if (n > 262144 && what != DO_WEB) AWAY({ go(); }); else go();
    }
}

// The oldest thing said: what, for which window, where its key ends, how long it is. False when there's none.
uint32_t native_peek(uint64_t *head, size_t n) {
    if (n < 4) return 0;
    for (;;) {
        os_unfair_lock_lock(&g_lock);
        Said *s = g_first;
        if (s && link_stale(s->from)) {
            g_first = s->next;
            if (!g_first) g_last = NULL;
            os_unfair_lock_unlock(&g_lock);
            CFRelease(s->from);
            free(s);
            continue;
        }
        if (s) { head[0] = s->what; head[1] = s->window; head[2] = s->split; head[3] = s->len; }
        os_unfair_lock_unlock(&g_lock);
        return s != NULL;
    }
}

// Takes it, into room for all of it.
void native_take(uint8_t *out, size_t n) {
    os_unfair_lock_lock(&g_lock);
    Said *s = g_first;
    if (s) { g_first = s->next; if (!g_first) g_last = NULL; }
    os_unfair_lock_unlock(&g_lock);
    if (!s) return;
    memcpy(out, s->bytes, s->len < n ? s->len : n);
    if (s->from) CFRelease(s->from);
    free(s);
}

// For the tests: what the shell would hear.
void native_pretend(uint32_t window, const uint8_t *k, size_t kn, const uint8_t *p, size_t n) {
    @autoreleasepool {
        NSString *op = text_of(k, kn);
        if ([op isEqualToString:@"files"]) {
            NSMutableDictionary *d = [([NSJSONSerialization JSONObjectWithData:[NSData dataWithBytes:p length:n] options:0 error:nil] ?: @{}) mutableCopy];
            NSMutableArray *out = [NSMutableArray array];
            for (NSString *f in d[@"paths"]) [out addObject:about_file(f)];
            [d removeObjectForKey:@"paths"];
            d[@"files"] = out;
            d[@"window"] = @(window);
            return tell(window, op, d);
        }
        id d = [NSJSONSerialization JSONObjectWithData:[NSData dataWithBytes:p length:n] options:0 error:nil];
        if ([op isEqualToString:@"ime"]) return ime_pretend(window, d);
        if ([op isEqualToString:@"event"]) return app_pretend(window, d);
        if ([op isEqualToString:@"choose"]) return app_choose(d[@"title"]);
        tell(window, op, d ?: @{});
    }
}
void native_set_clip(const uint8_t *p, size_t n) { @autoreleasepool { [board() clearContents]; [board() setString:text_of(p, n) forType:NSPasteboardTypeString]; } }
uint64_t native_clip(uint8_t *out, size_t n) {
    @autoreleasepool {
        NSData *d = [([board() stringForType:NSPasteboardTypeString] ?: @"") dataUsingEncoding:NSUTF8StringEncoding];
        memcpy(out, d.bytes, d.length < n ? d.length : n);
        return d.length < n ? d.length : n;
    }
}
void native_note(const uint8_t *p, size_t n) { @autoreleasepool { note(text_of(p, n)); } }

// ---- At the start and the end, when waiting is right ----

// One of the app's own files, or one that came with it (a "+" before its name); how long it is, whatever the room.
uint64_t native_file(const uint8_t *k, size_t kn, uint8_t *out, size_t n) {
    @autoreleasepool {
        NSString *name = text_of(k, kn);
        NSString *path = [name hasPrefix:@"+"] ? came_with([name substringFromIndex:1]) : own_file(name);
        NSData *d = path ? [NSData dataWithContentsOfFile:path] : nil;
        memcpy(out, d.bytes, d.length < n ? d.length : n);
        return d.length;
    }
}
// Where something that came with the app is.
uint64_t native_came_with(const uint8_t *k, size_t kn, uint8_t *out, size_t n) {
    @autoreleasepool {
        NSData *d = [came_with(text_of(k, kn)) dataUsingEncoding:NSUTF8StringEncoding];
        if (d.length > n) return 0;
        memcpy(out, d.bytes, d.length);
        return d.length;
    }
}
void native_keep(const uint8_t *k, size_t kn, const uint8_t *p, size_t n) {
    @autoreleasepool {
        NSString *name = text_of(k, kn), *path = [name hasPrefix:@"+"] ? came_with([name substringFromIndex:1]) : own_file(name);
        NSData *d = [NSData dataWithBytes:p length:n];
        if (path) dispatch_async(files(), ^{ @autoreleasepool {
            [NSFileManager.defaultManager createDirectoryAtPath:path.stringByDeletingLastPathComponent withIntermediateDirectories:YES attributes:@{ NSFilePosixPermissions: @0700 } error:nil];
            [d writeToFile:path options:NSDataWritingAtomic error:nil];
            chmod(path.fileSystemRepresentation, 0600);
        } });
    }
}
// What was still to be written, and sent, is.
void native_end(void) {
    links_end();
    notes_end();
    quits_end();
    routes_end();
    terms_end();
    dispatch_sync(files(), ^{});
    [g_board releaseGlobally];
    if (g_own) [NSFileManager.defaultManager removeItemAtPath:g_folder error:nil];
}
