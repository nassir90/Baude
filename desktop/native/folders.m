// The folders the Files page shows, followed for what changes in them, by anything.
#import <CoreServices/CoreServices.h>
#import "native.h"

static FSEventStreamRef g_folders;
// Each folder as it was asked for, by where it really is: what the system says changes by.
static NSDictionary<NSString *, NSArray<NSString *> *> *g_real;

static NSString *real_of(NSString *path) {
    char at[PATH_MAX];
    return realpath(path.fileSystemRepresentation, at) ? [NSFileManager.defaultManager stringWithFileSystemRepresentation:at length:strlen(at)] : path;
}

static void folders_changed(ConstFSEventStreamRef s, void *info, size_t n, void *paths, const FSEventStreamEventFlags *flags, const FSEventStreamEventId *ids) {
    NSMutableOrderedSet *said = [NSMutableOrderedSet orderedSet];
    NSArray<NSString *> *all = (__bridge NSArray *)paths;
    for (size_t i = 0; i < n; i++) {
        // (too much at once to say what, or some of it lost)
        if (flags[i] & (kFSEventStreamEventFlagMustScanSubDirs | kFSEventStreamEventFlagRootChanged)) {
            for (NSArray *names in g_real.allValues) [said addObjectsFromArray:names];
            break;
        }
        // (git's own work isn't the folder's)
        if ([all[i].lastPathComponent isEqualToString:@".git"]) continue;
        [said addObjectsFromArray:g_real[all[i].stringByDeletingLastPathComponent] ?: @[]];
        [said addObjectsFromArray:g_real[all[i]] ?: @[]];
    }
    if (said.count) tell(EVERY, @"folders", @{ @"folders": said.array });
}

// {folders}: these from now on, and no others.
void follow_folders(uint32_t window, NSString *key, NSDictionary *d) {
    NSArray<NSString *> *asked = [d[@"folders"] isKindOfClass:NSArray.class] ? d[@"folders"] : @[];
    // (a folder on a drive that's stopped answering holds up nothing else)
    static dispatch_queue_t line;
    static dispatch_once_t once;
    dispatch_once(&once, ^{ line = dispatch_queue_create("folders", DISPATCH_QUEUE_SERIAL); });
    dispatch_async(line, ^{ @autoreleasepool {
        NSMutableDictionary *real = [NSMutableDictionary dictionary];
        for (NSString *f in asked) { NSString *r = real_of(f); real[r] = [real[r] ?: @[] arrayByAddingObject:f]; }
        on_main(^{
            if (g_folders) {
                FSEventStreamStop(g_folders);
                FSEventStreamInvalidate(g_folders);
                FSEventStreamRelease(g_folders);
                g_folders = NULL;
            }
            g_real = real;
            if (real.count) g_folders = FSEventStreamCreate(NULL, folders_changed, NULL, (__bridge CFArrayRef)real.allKeys, kFSEventStreamEventIdSinceNow, 0.5,
                kFSEventStreamCreateFlagNoDefer | kFSEventStreamCreateFlagFileEvents | kFSEventStreamCreateFlagUseCFTypes | kFSEventStreamCreateFlagWatchRoot);
            if (g_folders) {
                FSEventStreamSetDispatchQueue(g_folders, dispatch_get_main_queue());
                FSEventStreamStart(g_folders);
            }
            answer(window, key, nil);
        });
    } });
}
