// Notifications, the microphone, playing sound, and fonts.
#import "native.h"
#import <AVFoundation/AVFoundation.h>
#import <CoreText/CoreText.h>
#import <UserNotifications/UserNotifications.h>
#include <stdatomic.h>

// ---- Notifications ----

@interface Told : NSObject <UNUserNotificationCenterDelegate>
@end
@implementation Told
- (void)userNotificationCenter:(UNUserNotificationCenter *)c willPresentNotification:(UNNotification *)n withCompletionHandler:(void (^)(UNNotificationPresentationOptions))done {
    (void)c; (void)n;
    done(UNNotificationPresentationOptionBanner | UNNotificationPresentationOptionList);
}
- (void)userNotificationCenter:(UNUserNotificationCenter *)c didReceiveNotificationResponse:(UNNotificationResponse *)r withCompletionHandler:(void (^)(void))done {
    (void)c;
    if (![r.actionIdentifier isEqualToString:UNNotificationDismissActionIdentifier]) {
        id open = r.notification.request.content.userInfo[@"open"];
        on_main(^{
            [NSApp activateIgnoringOtherApps:YES];
            NSWindow *w = window_of(0) ?: NSApp.windows.firstObject;
            if (w.isMiniaturized) [w deminiaturize:nil];
            [w makeKeyAndOrderFront:nil];
            tell(0, @"opened", open ?: @{});
        });
    }
    done();
}
@end

static Told *g_told;

// (Notification Center has nothing to do with a program that isn't an app: asking for it then throws)
static UNUserNotificationCenter *center(void) {
    if (g_headless || (g_quiet && !getenv("BAUDE_NOTIFY")) || !NSBundle.mainBundle.bundleIdentifier.length) return nil;
    return UNUserNotificationCenter.currentNotificationCenter;
}

void notify_begin(void) {
    UNUserNotificationCenter *c = center();
    if (!c) return;
    g_told = [Told new];
    // (before launching's over: the press that started the app is told then)
    c.delegate = g_told;
    [c getNotificationSettingsWithCompletionHandler:^(UNNotificationSettings *s) { note([NSString stringWithFormat:@"! notifications allowed: %ld", (long)s.authorizationStatus]); }];
}

void notify(uint32_t window, NSString *key, NSDictionary *d) {
    note([NSString stringWithFormat:@"! notify %@ | %@%@", d[@"title"] ?: @"", d[@"body"] ?: @"", [d[@"picture"] length] ? @" | with a picture" : @""]);
    if (g_headless || (g_quiet && !getenv("BAUDE_NOTIFY"))) return answer(window, key, nil);
    UNUserNotificationCenter *c = center();
    if (!c) return refuse(window, key, @"only the app itself may notify");
    [c requestAuthorizationWithOptions:UNAuthorizationOptionAlert | UNAuthorizationOptionBadge completionHandler:^(BOOL ok, NSError *e) {
        if (!ok) return refuse(window, key, e.localizedDescription ?: @"notifications are off for this app");
        NSString *label = [d[@"button"] length] ? d[@"button"] : nil;
        if (label) {
            UNNotificationAction *a = [UNNotificationAction actionWithIdentifier:@"open" title:label options:UNNotificationActionOptionForeground];
            [c setNotificationCategories:[NSSet setWithObject:[UNNotificationCategory categoryWithIdentifier:@"open" actions:@[a] intentIdentifiers:@[] options:0]]];
        }
        UNMutableNotificationContent *n = [UNMutableNotificationContent new];
        n.title = d[@"title"] ?: @"";
        n.body = d[@"body"] ?: @"";
        NSString *which = [d[@"id"] description] ?: NSUUID.UUID.UUIDString;
        n.threadIdentifier = which;
        if (label) n.categoryIdentifier = @"open";
        n.userInfo = @{ @"open": d[@"open"] ?: @{} };
        NSData *picture = [d[@"picture"] length] ? [[NSData alloc] initWithBase64EncodedString:d[@"picture"] options:NSDataBase64DecodingIgnoreUnknownCharacters] : nil;
        picture = picture ? picture_round(picture) : nil;
        if (picture) {
            // (Notification Center moves the file into its own store)
            NSURL *f = [[NSURL fileURLWithPath:NSTemporaryDirectory()] URLByAppendingPathComponent:[NSUUID.UUID.UUIDString stringByAppendingPathExtension:@"png"]];
            [picture writeToURL:f atomically:YES];
            UNNotificationAttachment *a = [UNNotificationAttachment attachmentWithIdentifier:@"picture" URL:f options:nil error:nil];
            if (a) n.attachments = @[a]; else [NSFileManager.defaultManager removeItemAtURL:f error:nil];
        }
        [c addNotificationRequest:[UNNotificationRequest requestWithIdentifier:which content:n trigger:nil] withCompletionHandler:^(NSError *x) {
            if (x) refuse(window, key, x.localizedDescription); else answer(window, key, nil);
        }];
    }];
}

void unnotify(NSString *which) {
    note([NSString stringWithFormat:@"! unnotify %@", which]);
    UNUserNotificationCenter *c = center();
    if (!c || !which) return;
    [c removeDeliveredNotificationsWithIdentifiers:@[which.description]];
    [c removePendingNotificationRequestsWithIdentifiers:@[which.description]];
}

// ---- Sound ----

static dispatch_queue_t sounds(void) {
    static dispatch_queue_t q;
    static dispatch_once_t once;
    dispatch_once(&once, ^{ q = dispatch_queue_create("baude.sound", dispatch_queue_attr_make_with_qos_class(DISPATCH_QUEUE_SERIAL, QOS_CLASS_USER_INTERACTIVE, 0)); });
    return q;
}

static AVAudioEngine *g_mic;
static NSMutableData *g_heard;
// Who has its sound, where that isn't the app (speech.m).
static void (^g_given)(NSData *pcm);
static dispatch_source_t g_pretend;
static _Atomic uint64_t g_wanted;
// When it last gave sound, or was opened. It gives some always, silence too: none for so long, and it's opened again. One just opened has longer:
// earphones take a few seconds to become a headset.
static double g_sounded, g_opened;
static bool g_gives;
#define DEAF (g_gives ? 1.5 : 4)
#define TRIES 4
static double sound_now(void) { return (double)clock_gettime_nsec_np(CLOCK_UPTIME_RAW) / NSEC_PER_SEC; }

static void mic_stop(void) {
    if (g_pretend) { dispatch_source_cancel(g_pretend); g_pretend = nil; }
    if (!g_mic) return;
    [g_mic.inputNode removeTapOnBus:0];
    [g_mic stop];
    g_mic = nil;
    if (g_given && g_heard.length) g_given(g_heard);
    g_heard = nil;
}

static void mic_start(uint32_t window, NSString *key, double rate, bool echo, void (^ready)(NSString *why)) {
    mic_stop();
    g_sounded = g_opened = sound_now();
    g_gives = false;
    AVAudioEngine *e = [AVAudioEngine new];
    NSError *err = nil;
    if (echo) [e.inputNode setVoiceProcessingEnabled:YES error:nil];
    AVAudioFormat *from = [e.inputNode outputFormatForBus:0];
    if (from.sampleRate <= 0 || from.channelCount == 0) return ready(@"no microphone");
    AVAudioFormat *mono = [[AVAudioFormat alloc] initWithCommonFormat:AVAudioPCMFormatFloat32 sampleRate:from.sampleRate channels:1 interleaved:NO];
    AVAudioFormat *to = [[AVAudioFormat alloc] initWithCommonFormat:AVAudioPCMFormatInt16 sampleRate:rate channels:1 interleaved:YES];
    AVAudioConverter *turn = [[AVAudioConverter alloc] initFromFormat:mono toFormat:to];
    g_heard = [NSMutableData data];
    size_t chunk = (size_t)(rate * 0.04) * 2;
    [e.inputNode installTapOnBus:0 bufferSize:(AVAudioFrameCount)(from.sampleRate / 50) format:from block:^(AVAudioPCMBuffer *b, AVAudioTime *t) {
        (void)t;
        // (the first of its channels: with voice processing on there are more, and they aren't sound)
        AVAudioPCMBuffer *one = [[AVAudioPCMBuffer alloc] initWithPCMFormat:mono frameCapacity:b.frameLength];
        one.frameLength = b.frameLength;
        if (!b.floatChannelData) return;
        float *src = b.floatChannelData[0], *dst = one.floatChannelData[0];
        for (AVAudioFrameCount i = 0; i < b.frameLength; i++) dst[i] = src[i * b.stride];
        AVAudioPCMBuffer *out = [[AVAudioPCMBuffer alloc] initWithPCMFormat:to frameCapacity:(AVAudioFrameCount)(b.frameLength * rate / from.sampleRate) + 32];
        __block bool given = false;
        [turn convertToBuffer:out error:nil withInputFromBlock:^AVAudioBuffer *(AVAudioPacketCount n, AVAudioConverterInputStatus *s) {
            (void)n;
            *s = given ? AVAudioConverterInputStatus_NoDataNow : AVAudioConverterInputStatus_HaveData;
            if (given) return nil;
            given = true;
            return one;
        }];
        NSData *pcm = [NSData dataWithBytes:out.int16ChannelData[0] length:out.frameLength * 2];
        dispatch_async(sounds(), ^{
            if (!g_heard || g_mic != e) return;
            g_sounded = sound_now();
            g_gives = true;
            [g_heard appendData:pcm];
            while (g_heard.length >= chunk) {
                NSData *one = [g_heard subdataWithRange:NSMakeRange(0, chunk)];
                if (g_given) g_given(one);
                else tell(window, @"sound", @{ @"rate": @(rate), @"pcm": [one base64EncodedStringWithOptions:0] });
                [g_heard replaceBytesInRange:NSMakeRange(0, chunk) withBytes:NULL length:0];
            }
        });
    }];
    if (![e startAndReturnError:&err]) { [e.inputNode removeTapOnBus:0]; return ready(err.localizedDescription); }
    g_mic = e;
    // (another microphone is the Mac's now, earphones put in or taken out: the engine has stopped, and goes on with that one)
    __block id watch;
    watch = [NSNotificationCenter.defaultCenter addObserverForName:AVAudioEngineConfigurationChangeNotification object:e queue:nil usingBlock:^(NSNotification *n) {
        (void)n;
        dispatch_async(sounds(), ^{
            [NSNotificationCenter.defaultCenter removeObserver:watch];
            // (its own keeper opens it again, if this can't yet)
            if (g_mic == e) mic_start(window, @"", rate, echo, ^(NSString *why) { if (why) note([@"! microphone " stringByAppendingString:why]); });
        });
    }];
    ready(nil);
}

static void mic_allowed(void (^then)(NSString *why)) {
    [AVCaptureDevice requestAccessForMediaType:AVMediaTypeAudio completionHandler:^(BOOL ok) {
        // (refused, the Mac gives silence and no error: said instead)
        dispatch_async(sounds(), ^{ then(ok ? nil : @"microphone access is off for Baude"); });
    }];
}

// A test's microphone, never the Mac's: the 16-bit sound in the file BAUDE_MIC names, then silence, as fast as it would be said. BAUDE_MIC_STOPS: so
// many of its openings, from the first on, go quiet after half a second.
static void mic_pretend(double rate) {
    static int opened;
    const char *stops = getenv("BAUDE_MIC_STOPS");
    bool short_lived = opened++ < (stops ? atoi(stops) : 0);
    mic_stop();
    g_sounded = g_opened = sound_now();
    g_gives = false;
    size_t chunk = (size_t)(rate * 0.04) * 2;
    const char *from = getenv("BAUDE_MIC");
    NSData *pcm = from && *from ? [NSData dataWithContentsOfFile:@(from)] : nil;
    __block size_t at = 0;
    g_pretend = dispatch_source_create(DISPATCH_SOURCE_TYPE_TIMER, 0, 0, sounds());
    dispatch_source_set_timer(g_pretend, DISPATCH_TIME_NOW, 40 * NSEC_PER_MSEC, NSEC_PER_MSEC);
    dispatch_source_set_event_handler(g_pretend, ^{
        if (short_lived && at >= chunk * 12) return;
        g_sounded = sound_now();
        g_gives = true;
        NSMutableData *one = [NSMutableData dataWithLength:chunk];
        if (at < pcm.length) memcpy(one.mutableBytes, (const uint8_t *)pcm.bytes + at, MIN(chunk, pcm.length - at));
        at += chunk;
        if (g_given) g_given(one);
    });
    dispatch_resume(g_pretend);
}

// Looked at while it's wanted for `nth`: gone quiet altogether, it's opened again, and `lost` says why once that has been tried enough.
static void mic_keep(uint64_t nth, int tried, void (^again)(void (^)(NSString *)), void (^lost)(NSString *why)) {
    dispatch_after(dispatch_time(DISPATCH_TIME_NOW, (int64_t)(0.5 * NSEC_PER_SEC)), sounds(), ^{
        if (nth != atomic_load(&g_wanted)) return;
        if (sound_now() - g_sounded < DEAF) return mic_keep(nth, g_gives && sound_now() - g_opened > 5 ? 0 : tried, again, lost);
        if (tried >= TRIES) { atomic_fetch_add(&g_wanted, 1); mic_stop(); g_given = nil; return lost(@"The microphone stopped"); }
        note([NSString stringWithFormat:@"! microphone again %d", tried + 1]);
        again(^(NSString *why) { if (why) note([@"! microphone " stringByAppendingString:why]); });
        mic_keep(nth, tried + 1, again, lost);
    });
}

void mic_give(double rate, bool echo, void (^sound)(NSData *pcm), void (^ready)(NSString *why)) {
    uint64_t nth = atomic_fetch_add(&g_wanted, 1) + 1;
    if (g_headless || g_quiet) {
        dispatch_async(sounds(), ^{
            g_given = sound;
            mic_pretend(rate);
            ready(nil);
            mic_keep(nth, 0, ^(void (^then)(NSString *)) { mic_pretend(rate); then(nil); }, ready);
        });
        return;
    }
    mic_allowed(^(NSString *why) {
        // (stopped while the person was being asked)
        if (nth != atomic_load(&g_wanted)) return;
        if (why) return ready(why);
        g_given = sound;
        mic_start(0, @"", rate, echo, ^(NSString *no) {
            ready(no);
            if (!no) mic_keep(nth, 0, ^(void (^then)(NSString *)) { mic_start(0, @"", rate, echo, then); }, ready);
        });
    });
}

void mic_end(void (^then)(void)) { atomic_fetch_add(&g_wanted, 1); dispatch_async(sounds(), ^{ mic_stop(); g_given = nil; if (then) then(); }); }

void microphone(uint32_t window, NSString *key, NSDictionary *d) {
    double rate = [d[@"rate"] doubleValue] ?: 16000;
    if (![d[@"on"] boolValue]) { dispatch_async(sounds(), ^{ mic_stop(); answer(window, key, nil); }); return; }
    if (g_headless || g_quiet) {
        // A test's: a second of a low note, and no microphone opened.
        dispatch_async(sounds(), ^{
            answer(window, key, nil);
            size_t n = (size_t)(rate * 0.04);
            for (int c = 0; c < 25; c++) {
                NSMutableData *pcm = [NSMutableData dataWithLength:n * 2];
                int16_t *p = pcm.mutableBytes;
                for (size_t i = 0; i < n; i++) p[i] = (int16_t)(8000 * sin(2 * M_PI * 220 * (double)(c * n + i) / rate));
                tell(window, @"sound", @{ @"rate": @(rate), @"pcm": [pcm base64EncodedStringWithOptions:0] });
            }
        });
        return;
    }
    mic_allowed(^(NSString *why) {
        void (^ready)(NSString *) = ^(NSString *w) { if (w) refuse(window, key, w); else answer(window, key, nil); };
        if (why) return ready(why);
        mic_start(window, key, rate, [d[@"echo"] boolValue], ready);
    });
}

@interface Player : NSObject <AVAudioPlayerDelegate>
@property(strong) NSString *which;
@property uint32_t window;
@property(strong) AVAudioPlayer *whole;
@property(strong) AVAudioPlayerNode *node;
@property(strong) AVAudioFormat *format;
@property int waiting;
@property bool ended;
@property(strong) dispatch_source_t clock;
@end
static AVAudioEngine *g_out;
static NSMutableDictionary<NSString *, Player *> *g_players;

static void played(Player *p) {
    if (!p || g_players[p.which] != p) return;
    [g_players removeObjectForKey:p.which];
    if (p.clock) dispatch_source_cancel(p.clock);
    if (p.node) { [p.node stop]; [g_out detachNode:p.node]; }
    tell(p.window, @"played", @{ @"id": p.which });
    // (an engine left running keeps the sound hardware awake)
    bool any = false;
    for (Player *o in g_players.allValues) any = any || o.node;
    if (!any) { [g_out stop]; g_out = nil; }
}
@implementation Player
- (void)audioPlayerDidFinishPlaying:(AVAudioPlayer *)a successfully:(BOOL)ok { (void)a; (void)ok; dispatch_async(sounds(), ^{ played(self); }); }
@end

static void where(Player *p) {
    tell(p.window, @"playing", @{ @"id": p.which, @"at": @(p.whole.currentTime), @"length": @(p.whole.duration), @"on": @(p.whole.isPlaying) });
}

void play(uint32_t window, NSString *key, NSDictionary *d) {
    dispatch_async(sounds(), ^{ @autoreleasepool {
        if (!g_players) g_players = [NSMutableDictionary dictionary];
        NSString *which = [d[@"id"] description] ?: @"";
        Player *p = g_players[which];
        NSError *e = nil;
        if ([d[@"stop"] boolValue]) {
            [p.whole stop];
            played(p);
            return answer(window, key, nil);
        }
        if (d[@"file"] || d[@"sound"]) {
            if (p) { [p.whole stop]; played(p); }
            p = [Player new];
            p.which = which;
            p.window = window;
            p.whole = d[@"file"] ? [[AVAudioPlayer alloc] initWithContentsOfURL:[NSURL fileURLWithPath:[d[@"file"] stringByExpandingTildeInPath]] error:&e]
                                 : [[AVAudioPlayer alloc] initWithData:[[NSData alloc] initWithBase64EncodedString:d[@"sound"] options:0] ?: NSData.data error:&e];
            if (!p.whole) return refuse(window, key, e.localizedDescription);
            p.whole.delegate = p;
            p.whole.enableRate = YES;
            if (g_quiet || g_headless) p.whole.volume = 0;
            g_players[which] = p;
            dispatch_source_t t = dispatch_source_create(DISPATCH_SOURCE_TYPE_TIMER, 0, 0, sounds());
            dispatch_source_set_timer(t, DISPATCH_TIME_NOW, 250 * NSEC_PER_MSEC, 50 * NSEC_PER_MSEC);
            __weak Player *weak = p;
            dispatch_source_set_event_handler(t, ^{ if (weak.whole.isPlaying) where(weak); });
            dispatch_resume(t);
            p.clock = t;
        }
        if (p.whole) {
            if (d[@"speed"]) p.whole.rate = [d[@"speed"] floatValue];
            if (d[@"at"]) p.whole.currentTime = [d[@"at"] doubleValue];
            if ([d[@"pause"] boolValue]) [p.whole pause]; else [p.whole play];
            where(p);
            return answer(window, key, @{ @"length": @(p.whole.duration) });
        }
        // Raw sound, a piece at a time, each after the last. {end: true} once there's no more.
        double rate = [d[@"rate"] doubleValue] ?: 24000;
        if (!p) {
            p = [Player new];
            p.which = which;
            p.window = window;
            p.format = [[AVAudioFormat alloc] initWithCommonFormat:AVAudioPCMFormatFloat32 sampleRate:rate channels:1 interleaved:NO];
            if (!g_out) {
                AVAudioEngine *out = g_out = [AVAudioEngine new];
                // (it goes on through the new way out when that changes)
                [NSNotificationCenter.defaultCenter addObserverForName:AVAudioEngineConfigurationChangeNotification object:out queue:nil usingBlock:^(NSNotification *n) {
                    dispatch_async(sounds(), ^{
                        if (n.object != g_out || g_out.isRunning || ![g_out startAndReturnError:nil]) return;
                        for (Player *o in g_players.allValues) if (o.node) [o.node play];
                    });
                }];
            }
            p.node = [AVAudioPlayerNode new];
            [g_out attachNode:p.node];
            [g_out connect:p.node to:g_out.mainMixerNode format:p.format];
            if (g_quiet || g_headless) g_out.mainMixerNode.outputVolume = 0;
            if (!g_out.isRunning && ![g_out startAndReturnError:&e]) { [g_out detachNode:p.node]; return refuse(window, key, e.localizedDescription); }
            g_players[which] = p;
            [p.node play];
        }
        NSData *pcm = [d[@"pcm"] length] ? [[NSData alloc] initWithBase64EncodedString:d[@"pcm"] options:NSDataBase64DecodingIgnoreUnknownCharacters] : nil;
        if ([d[@"end"] boolValue]) p.ended = true;
        if (pcm.length >= 2) {
            AVAudioFrameCount n = (AVAudioFrameCount)(pcm.length / 2);
            AVAudioPCMBuffer *b = [[AVAudioPCMBuffer alloc] initWithPCMFormat:p.format frameCapacity:n];
            b.frameLength = n;
            const int16_t *s = pcm.bytes;
            for (AVAudioFrameCount i = 0; i < n; i++) b.floatChannelData[0][i] = s[i] / 32768.0f;
            p.waiting++;
            Player *me = p;
            [p.node scheduleBuffer:b completionCallbackType:AVAudioPlayerNodeCompletionDataPlayedBack completionHandler:^(AVAudioPlayerNodeCompletionCallbackType t) {
                (void)t;
                dispatch_async(sounds(), ^{ if (--me.waiting == 0 && me.ended) played(me); });
            }];
        } else if (p.ended && p.waiting == 0) played(p);
        answer(window, key, nil);
    } });
}

// ---- Fonts ----

static NSString *fonts_folder(void) {
    NSString *own = NSProcessInfo.processInfo.environment[@"BAUDE_FONTS"];
    if (own.length) return own;
    return came_with(@"fonts");
}

// Ours are given to this app only: nothing's installed. {descriptors of its faces}, [] for a family that isn't ours.
static NSArray *ours(NSString *family) {
    NSString *at = [fonts_folder() stringByAppendingPathComponent:[family stringByReplacingOccurrencesOfString:@" " withString:@""]];
    NSMutableArray *all = [NSMutableArray array];
    if (family.length) for (NSString *f in [NSFileManager.defaultManager contentsOfDirectoryAtPath:at error:nil]) {
        if (![@[@"ttf", @"otf"] containsObject:f.pathExtension]) continue;
        CFURLRef u = (__bridge CFURLRef)[NSURL fileURLWithPath:[at stringByAppendingPathComponent:f]];
        CTFontManagerRegisterFontsForURL(u, kCTFontManagerScopeProcess, NULL);
        [all addObjectsFromArray:CFBridgingRelease(CTFontManagerCreateFontDescriptorsFromURL(u)) ?: @[]];
    }
    return all;
}

// How a face looks beside what's wanted: weight as CSS counts it, and slanted or not.
static double beside(id x, double weight, bool slanted) {
    NSDictionary *t = CFBridgingRelease(CTFontDescriptorCopyAttribute((__bridge CTFontDescriptorRef)x, kCTFontTraitsAttribute));
    static const double at[7][2] = { { 300, -0.4 }, { 400, 0 }, { 500, 0.23 }, { 600, 0.3 }, { 700, 0.4 }, { 800, 0.56 }, { 900, 0.62 } };
    double want = 0;
    for (int i = 0; i < 7; i++) if (at[i][0] <= weight) want = at[i][1];
    bool is = [t[(id)kCTFontSymbolicTrait] unsignedIntValue] & kCTFontItalicTrait;
    return fabs([t[(id)kCTFontWeightTrait] doubleValue] - want) + fabs([t[(id)kCTFontWidthTrait] doubleValue]) * 4 + (is != slanted) * 4;
}

// A theme's fonts, from the files in what the app says ({"id", "theme":[{"for", "weight", "files":[base64…]}]}): kept in the app's folder, given
// to this app only. A line for each: what it's for, then the names of its regular, medium, semibold, bold, slanted and bold slanted faces.
uint64_t native_theme_faces(const uint8_t *p, size_t n, uint8_t *out, size_t room) {
    @autoreleasepool {
        NSDictionary *d = [NSJSONSerialization JSONObjectWithData:[NSData dataWithBytes:p length:n] options:0 error:nil];
        NSString *id_ = [d[@"id"] isKindOfClass:NSString.class] ? d[@"id"] : @"";
        id_ = [[id_ componentsSeparatedByCharactersInSet:NSCharacterSet.alphanumericCharacterSet.invertedSet] componentsJoinedByString:@""];
        NSString *folder = own_file(@"theme-fonts"), *mine = id_.length > 12 ? [id_ substringToIndex:12] : id_;
        NSFileManager *fm = NSFileManager.defaultManager;
        [fm createDirectoryAtPath:folder withIntermediateDirectories:YES attributes:@{ NSFilePosixPermissions: @0700 } error:nil];
        // (the last theme's go: this one's are all there's use for)
        for (NSString *f in [fm contentsOfDirectoryAtPath:folder error:nil]) if (!mine.length || ![f hasPrefix:mine]) [fm removeItemAtPath:[folder stringByAppendingPathComponent:f] error:nil];
        NSMutableArray *lines = [NSMutableArray array];
        int count = 0;
        for (NSDictionary *one in [d[@"theme"] isKindOfClass:NSArray.class] ? d[@"theme"] : @[]) {
            NSMutableArray *all = [NSMutableArray array];
            for (NSString *text in one[@"files"]) {
                NSData *b = [[NSData alloc] initWithBase64EncodedString:text options:0];
                NSString *path = [folder stringByAppendingPathComponent:[NSString stringWithFormat:@"%@-%d.ttf", mine, count++]];
                if (!b.length || (![fm fileExistsAtPath:path] && ![b writeToFile:path options:NSDataWritingAtomic error:nil])) continue;
                CFURLRef u = (__bridge CFURLRef)[NSURL fileURLWithPath:path];
                CTFontManagerRegisterFontsForURL(u, kCTFontManagerScopeProcess, NULL);
                [all addObjectsFromArray:CFBridgingRelease(CTFontManagerCreateFontDescriptorsFromURL(u)) ?: @[]];
            }
            if (!all.count) continue;
            double plain = [one[@"weight"] doubleValue] ?: 400;
            NSMutableArray *names = [NSMutableArray arrayWithObject:one[@"for"]];
            for (int i = 0; i < 6; i++) {
                double weight = i == 0 || i == 4 ? plain : i == 1 ? 500 : i == 2 ? 600 : 700, off = 99;
                NSString *best = nil;
                for (id x in all) {
                    double o = beside(x, weight, i > 3);
                    if (o < off) { off = o; best = CFBridgingRelease(CTFontDescriptorCopyAttribute((__bridge CTFontDescriptorRef)x, kCTFontNameAttribute)); }
                }
                [names addObject:best ?: @""];
            }
            [lines addObject:[names componentsJoinedByString:@"\t"]];
        }
        NSData *s = [[lines componentsJoinedByString:@"\n"] dataUsingEncoding:NSUTF8StringEncoding];
        if (s.length > room) return 0;
        memcpy(out, s.bytes, s.length);
        return s.length;
    }
}

// The names of a family's plain, bold and slanted faces, a line each; the same one again for what it hasn't got.
uint64_t native_faces(const uint8_t *p, size_t n, uint8_t *out, size_t room) {
    @autoreleasepool {
        NSString *family = [[NSString alloc] initWithBytes:p length:n encoding:NSUTF8StringEncoding];
        NSArray *all = ours(family);
        if (!all.count) {
            NSDictionary *want = @{ (id)kCTFontFamilyNameAttribute: family ?: @"" };
            CTFontDescriptorRef d = CTFontDescriptorCreateWithAttributes((__bridge CFDictionaryRef)want);
            all = CFBridgingRelease(CTFontDescriptorCreateMatchingFontDescriptors(d, (__bridge CFSetRef)[NSSet setWithObject:(id)kCTFontFamilyNameAttribute]));
            CFRelease(d);
        }
        NSString *best[3] = { nil, nil, nil };
        double off[3] = { 9, 9, 9 };
        for (id x in all) {
            NSDictionary *t = CFBridgingRelease(CTFontDescriptorCopyAttribute((__bridge CTFontDescriptorRef)x, kCTFontTraitsAttribute));
            NSString *name = CFBridgingRelease(CTFontDescriptorCopyAttribute((__bridge CTFontDescriptorRef)x, kCTFontNameAttribute));
            double weight = [t[(id)kCTFontWeightTrait] doubleValue], width = fabs([t[(id)kCTFontWidthTrait] doubleValue]);
            bool slanted = [t[(id)kCTFontSymbolicTrait] unsignedIntValue] & kCTFontItalicTrait;
            double o[3] = { fabs(weight) + width * 4 + slanted * 4, fabs(weight - 0.4) + width * 4 + slanted * 4, fabs(weight) + width * 4 + !slanted * 4 };
            for (int i = 0; i < 3; i++) if (o[i] < off[i]) { off[i] = o[i]; best[i] = name; }
        }
        if (!best[0] && [family isEqualToString:@"SF Mono"]) {
            best[0] = [NSFont monospacedSystemFontOfSize:12 weight:NSFontWeightRegular].fontName;
            best[1] = [NSFont monospacedSystemFontOfSize:12 weight:NSFontWeightBold].fontName;
        }
        if (!best[0]) return 0;
        if (off[2] >= 4) best[2] = best[0];
        NSData *s = [[NSString stringWithFormat:@"%@\n%@\n%@", best[0], best[1] ?: best[0], best[2] ?: best[0]] dataUsingEncoding:NSUTF8StringEncoding];
        if (s.length > room) return 0;
        memcpy(out, s.bytes, s.length);
        return s.length;
    }
}

void font(uint32_t window, NSString *key, NSDictionary *d) { (void)d; answer(window, key, nil); }
