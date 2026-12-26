// What the Baude, Record and Emission this one follows kept on this computer, for an app that has none of its own yet: read once, never written, so those go on as they were.
#import "native.h"
#import <sqlite3.h>

static NSString *home_of(NSString *name, NSString *otherwise) {
    NSString *said = NSProcessInfo.processInfo.environment[name];
    return [said hasPrefix:@"/"] ? said : [NSHomeDirectory() stringByAppendingPathComponent:otherwise];
}
// A test says where each is (`by`), or there is none.
static NSString *of_before(NSString *by, NSString *path) {
    NSString *said = NSProcessInfo.processInfo.environment[by];
    return said.length ? said.stringByExpandingTildeInPath : g_headless || g_quiet ? nil : path;
}
static NSString *text_of(NSString *path) { return path ? [NSString stringWithContentsOfFile:path encoding:NSUTF8StringEncoding error:nil] : nil; }
static id json_of(NSString *path) {
    NSData *d = [NSData dataWithContentsOfFile:path];
    return d ? [NSJSONSerialization JSONObjectWithData:d options:0 error:nil] : nil;
}
static NSString *as_text(id d) { return [[NSString alloc] initWithData:[NSJSONSerialization dataWithJSONObject:d options:0 error:nil] encoding:NSUTF8StringEncoding]; }

// The tabs a profile's window had, as this one keeps a window's ("" for none).
static NSString *tabs_of(NSString *folder, NSString *profile) {
    id d = json_of([folder stringByAppendingPathComponent:[NSString stringWithFormat:@"profiles/%@.open", profile]]);
    NSArray *urls = [d isKindOfClass:NSDictionary.class] ? d[@"urls"] : d;
    if (![urls isKindOfClass:NSArray.class] || !urls.count) return @"";
    NSMutableArray *tabs = [NSMutableArray array];
    for (id u in urls) if ([u isKindOfClass:NSString.class]) [tabs addObject:@[ u, @"" ]];
    id front = [d isKindOfClass:NSDictionary.class] ? d[@"selected"] : nil;
    return as_text(@{ @"tabs": tabs, @"front": [front isKindOfClass:NSNumber.class] ? front : @0 });
}

// Emission's profiles by the ids they have, what each blocks and the tabs it had; a Bot's own is its host's to keep.
static NSString *profiles_of(NSString *folder) {
    NSDictionary *kept = json_of([folder stringByAppendingPathComponent:@"profiles.json"]), *track = json_of([folder stringByAppendingPathComponent:@"tracking.json"]);
    NSArray *all = [kept isKindOfClass:NSDictionary.class] ? kept[@"profiles"] : nil, *blocked = [track isKindOfClass:NSDictionary.class] ? track[@"blocked"] : nil;
    if (![blocked isKindOfClass:NSArray.class]) blocked = @[];
    NSMutableArray *out = [NSMutableArray array];
    void (^add)(NSString *, NSString *) = ^(NSString *id, NSString *name) {
        [out addObject:@{ @"id": id, @"name": name, @"blocks": @([blocked containsObject:id]), @"was": tabs_of(folder, id) }];
    };
    add(@"d2fc1f17-830c-5be0-87f4-f503058a443b", @"Default");
    if ([all isKindOfClass:NSArray.class]) for (NSDictionary *p in all) {
        if (![p isKindOfClass:NSDictionary.class] || ![p[@"id"] isKindOfClass:NSString.class] || ![p[@"name"] isKindOfClass:NSString.class]) continue;
        if (![p[@"bot"] isKindOfClass:NSString.class] && [[NSUUID alloc] initWithUUIDString:p[@"id"]]) add([p[@"id"] lowercaseString], p[@"name"]);
    }
    return as_text(@{ @"profiles": out, @"before": @YES });
}

// Where a profile has been. Its database is copied and the copy read: one that's read has files made beside it.
static NSString *been_of(NSString *folder, NSString *profile) {
    NSFileManager *f = NSFileManager.defaultManager;
    NSString *from = [folder stringByAppendingPathComponent:[NSString stringWithFormat:@"profiles/%@.history.sqlite", profile]];
    if (![[NSUUID alloc] initWithUUIDString:profile] || ![f fileExistsAtPath:from]) return nil;
    NSString *in = [NSTemporaryDirectory() stringByAppendingPathComponent:NSUUID.UUID.UUIDString], *to = [in stringByAppendingPathComponent:@"history.sqlite"];
    if (![f createDirectoryAtPath:in withIntermediateDirectories:YES attributes:@{ NSFilePosixPermissions: @0700 } error:nil]) return nil;
    NSMutableArray *pages = [NSMutableArray array];
    [f copyItemAtPath:[from stringByAppendingString:@"-wal"] toPath:[to stringByAppendingString:@"-wal"] error:nil];
    sqlite3 *db = NULL;
    sqlite3_stmt *q = NULL;
    if ([f copyItemAtPath:from toPath:to error:nil] && !sqlite3_open_v2(to.fileSystemRepresentation, &db, SQLITE_OPEN_READWRITE, NULL)
        && !sqlite3_prepare_v2(db, "SELECT url, title, visits, last FROM pages ORDER BY last DESC", -1, &q, NULL)) while (sqlite3_step(q) == SQLITE_ROW) {
        const char *url = (const char *)sqlite3_column_text(q, 0), *title = (const char *)sqlite3_column_text(q, 1);
        NSString *at = url ? @(url) : nil;
        if (at) [pages addObject:@[ at, title ? @(title) ?: @"" : @"", @(MAX(sqlite3_column_int64(q, 2), 1)), @((int64_t)MAX(sqlite3_column_double(q, 3), 0)) ]];
    }
    sqlite3_finalize(q);
    sqlite3_close(db);
    [f removeItemAtPath:in error:nil];
    return pages.count ? as_text(@{ @"pages": pages }) : nil;
}

// What one of the app's files begins as, by its name.
NSString *before(NSString *name) {
    if ([name isEqual:@"settings.json"]) return text_of(of_before(@"BAUDE_BEFORE", [NSHomeDirectory() stringByAppendingPathComponent:@".config/baude/settings.json"]));
    NSString *data = home_of(@"XDG_DATA_HOME", @".local/share");
    if ([name isEqual:@"hosts.json"]) return text_of(of_before(@"BAUDE_BEFORE_HOSTS", [data stringByAppendingPathComponent:@"baude/network/servers.json"]));
    if (![name hasPrefix:@"emission-"]) return nil;
    NSString *folder = of_before(@"BAUDE_BEFORE_EMISSION", [data stringByAppendingPathComponent:@"baude/emission"]);
    if (!folder || ![NSFileManager.defaultManager fileExistsAtPath:folder]) return nil;
    if ([name isEqual:@"emission-profiles.json"]) return profiles_of(folder);
    if ([name hasPrefix:@"emission-been-"] && [name hasSuffix:@".json"]) return been_of(folder, [name substringWithRange:NSMakeRange(14, name.length - 19)]);
    return nil;
}
