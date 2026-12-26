// The feedback notes Baude has saved on this computer (its data folder's baude/feedback, a folder a note), read, and followed while the page is open.
#import <CoreServices/CoreServices.h>
#import "native.h"

static FSEventStreamRef g_saved;

// Where they are. A test's app has no business in the person's own.
static NSString *saved_folder(void) {
    NSString *data = NSProcessInfo.processInfo.environment[@"XDG_DATA_HOME"];
    if (!data.length) {
        if (g_headless || g_quiet) return nil;
        data = [NSHomeDirectory() stringByAppendingPathComponent:@".local/share"];
    }
    return [data stringByAppendingPathComponent:@"baude/feedback"];
}

static NSString *text_in(NSString *folder, NSString *name) {
    return [NSString stringWithContentsOfFile:[folder stringByAppendingPathComponent:name] encoding:NSUTF8StringEncoding error:nil];
}

static double changed_at(NSString *path) {
    return [[NSFileManager.defaultManager attributesOfItemAtPath:path error:nil].fileModificationDate timeIntervalSince1970];
}

static NSDictionary *saved_note(NSString *folder) {
    NSString *md = text_in(folder, @"feedback.md");
    if (!md) return nil;
    NSMutableArray *pictures = [NSMutableArray array];
    NSRegularExpression *capture = [NSRegularExpression regularExpressionWithPattern:@"^capture-([0-9]+)\\.png$" options:0 error:nil];
    NSArray *names = [[NSFileManager.defaultManager contentsOfDirectoryAtPath:folder error:nil] sortedArrayUsingSelector:@selector(localizedStandardCompare:)];
    for (NSString *name in names) {
        if ([capture firstMatchInString:name options:0 range:NSMakeRange(0, name.length)]) [pictures addObject:[folder stringByAppendingPathComponent:name]];
    }
    NSMutableDictionary *out = [@{ @"folder": folder, @"text": md, @"at": @(changed_at(folder)), @"captures": pictures } mutableCopy];
    NSData *issue = [NSData dataWithContentsOfFile:[folder stringByAppendingPathComponent:@"issue.json"]];
    id filed = issue ? [NSJSONSerialization JSONObjectWithData:issue options:0 error:nil] : nil;
    if ([filed isKindOfClass:NSDictionary.class]) out[@"issue"] = filed;
    NSString *resolution = text_in(folder, @"resolution.md");
    if (resolution) {
        out[@"resolution"] = resolution;
        out[@"resolved"] = @(changed_at([folder stringByAppendingPathComponent:@"resolution.md"]));
    }
    return out;
}

static void saved_changed(ConstFSEventStreamRef s, void *info, size_t n, void *paths, const FSEventStreamEventFlags *flags, const FSEventStreamEventId *ids) {
    tell(EVERY, @"saved", @{});
}

static void follow(NSString *folder, bool on) {
    on_main(^{
        if (!on || !folder) {
            if (!g_saved) return;
            FSEventStreamStop(g_saved);
            FSEventStreamInvalidate(g_saved);
            FSEventStreamRelease(g_saved);
            g_saved = NULL;
            return;
        }
        if (g_saved) return;
        // (its folder may not be there yet: made, as Baude makes it, so the first note is seen too)
        [NSFileManager.defaultManager createDirectoryAtPath:folder withIntermediateDirectories:YES attributes:nil error:nil];
        g_saved = FSEventStreamCreate(NULL, saved_changed, NULL, (__bridge CFArrayRef)@[ folder ], kFSEventStreamEventIdSinceNow, 0.1, kFSEventStreamCreateFlagNoDefer | kFSEventStreamCreateFlagFileEvents);
        if (!g_saved) return;
        FSEventStreamSetDispatchQueue(g_saved, dispatch_get_main_queue());
        FSEventStreamStart(g_saved);
    });
}

// {on}: → {notes}, the newest folder first; followed from then on, and not any more with on false.
void saved_notes(uint32_t window, NSString *key, NSDictionary *d) {
    NSString *root = saved_folder();
    bool on = [d[@"on"] boolValue];
    follow(root, on);
    if (!on || !root) return answer(window, key, @{ @"notes": @[] });
    dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{ @autoreleasepool {
        NSMutableArray *out = [NSMutableArray array];
        NSArray *names = [[NSFileManager.defaultManager contentsOfDirectoryAtPath:root error:nil] sortedArrayUsingSelector:@selector(compare:)];
        for (NSString *name in names.reverseObjectEnumerator) {
            NSDictionary *note = saved_note([root stringByAppendingPathComponent:name]);
            if (note) [out addObject:note];
        }
        answer(window, key, @{ @"notes": out });
    } });
}
