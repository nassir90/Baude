// A Bot given the person's sign-ins for some sites: handed to its own browser, which is a program of its own and has its cookies to itself.
#import "native.h"
#import <sys/socket.h>

NSString *bot_data(void) {
    NSDictionary *env = NSProcessInfo.processInfo.environment;
    return [([env[@"XDG_DATA_HOME"] length] ? env[@"XDG_DATA_HOME"] : [env[@"HOME"] ?: NSHomeDirectory() stringByAppendingPathComponent:@".local/share"]) stringByAppendingPathComponent:@"baude/emission-blood"];
}

// The program that answers for a browser: beside this one, as the host starts it. None in a test that names none.
NSTask *bot_task(NSArray<NSString *> *with) {
    NSString *own = NSProcessInfo.processInfo.environment[@"BAUDE_EMISSION_BLOOD_AGENT_BIN"];
    NSURL *at = own.length ? [NSURL fileURLWithPath:own] : [NSBundle.mainBundle.executableURL.URLByDeletingLastPathComponent URLByAppendingPathComponent:@"emission-blood-agent"];
    if (((g_quiet || g_headless) && !own.length) || !bot_run() || ![NSFileManager.defaultManager isExecutableFileAtPath:at.path]) return nil;
    NSTask *t = [NSTask new];
    NSMutableDictionary *env = [NSProcessInfo.processInfo.environment mutableCopy];
    char real[PATH_MAX];
    env[@"BAUDE_RUNTIME_DIR"] = realpath(bot_run().fileSystemRepresentation, real) ? @(real) : bot_run();
    [env removeObjectForKey:@"BAUDE_APP"];
    t.environment = env;
    t.executableURL = at;
    t.arguments = with;
    t.standardOutput = t.standardError = NSFileHandle.fileHandleWithNullDevice;
    return t;
}

// The Bots with a browser on this computer.
void bots(uint32_t window, NSString *key) {
    NSData *file = [NSData dataWithContentsOfFile:[bot_data() stringByAppendingPathComponent:@"profiles.json"]];
    id all = file ? [NSJSONSerialization JSONObjectWithData:file options:0 error:nil] : nil;
    NSMutableArray *out = [NSMutableArray array];
    if ([all isKindOfClass:NSDictionary.class]) for (NSDictionary *p in all[@"profiles"]) {
        if (![p isKindOfClass:NSDictionary.class] || ![p[@"bot"] length] || ![p[@"id"] length]) continue;
        [out addObject:@{ @"id": p[@"id"], @"name": p[@"name"] ?: @"Bot", @"bot": p[@"bot"] }];
    }
    answer(window, key, @{ @"bots": out });
}

static NSDictionary *asked(int s, NSDictionary *what) {
    NSMutableData *line = [[NSJSONSerialization dataWithJSONObject:what options:0 error:nil] mutableCopy];
    [line appendBytes:"\n" length:1];
    struct timeval t = { .tv_sec = 30 };
    setsockopt(s, SOL_SOCKET, SO_RCVTIMEO, &t, sizeof t);
    for (size_t i = 0; i < line.length;) { ssize_t k = write(s, (const char *)line.bytes + i, line.length - i); if (k <= 0) { close(s); return nil; } i += (size_t)k; }
    NSMutableData *got = [NSMutableData data];
    char b[4096];
    for (ssize_t k; got.length < 1 << 20 && !memchr(got.bytes ?: "", '\n', got.length) && (k = read(s, b, sizeof b)) > 0;) [got appendBytes:b length:(size_t)k];
    close(s);
    id d = got.length ? [NSJSONSerialization JSONObjectWithData:got options:0 error:nil] : nil;
    return [d isKindOfClass:NSDictionary.class] ? d : nil;
}

void cookies_to_bot(uint32_t window, NSString *key, NSDictionary *d, NSArray *cookies) {
    NSString *profile = d[@"to"] ?: @"", *bot = d[@"bot"] ?: @"";
    dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{ @autoreleasepool {
        int s = bot_dial(bot_data(), profile);
        if (s < 0) {
            // (it isn't running: started as its host would, out of sight, and gone again when nobody's asked it anything for a while)
            NSTask *t = bot.length ? bot_task(@[@"--agent", @"--bot", bot]) : nil;
            if (!t) return refuse(window, key, @"the Bot's browser isn't running");
            t.standardInput = NSFileHandle.fileHandleWithNullDevice;
            NSError *e = nil;
            if (![t launchAndReturnError:&e]) return refuse(window, key, [@"couldn't start the Bot's browser: " stringByAppendingString:e.localizedDescription ?: @""]);
            for (int i = 0; i < 80 && s < 0; i++) {
                usleep(250000);
                s = bot_dial(bot_data(), profile);
                if (s < 0 && !t.isRunning && t.terminationStatus) return refuse(window, key, @"the Bot's browser didn't start");
            }
            if (s < 0) return refuse(window, key, @"the Bot's browser didn't start");
        }
        NSDictionary *r = asked(s, @{ @"op": @"add_cookies", @"cookies": cookies });
        if (![r[@"added"] isKindOfClass:NSNumber.class]) return refuse(window, key, [r[@"error"] isKindOfClass:NSString.class] ? r[@"error"] : @"the Bot's browser didn't answer");
        answer(window, key, @{ @"added": r[@"added"] });
    } });
}
