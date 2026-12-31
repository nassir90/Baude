// Speech: the microphone's sound goes to baude-speech, a program beside this one that has the models, and what it hears comes
// back as lines (views/voice/README.md). It's started when it's first wanted and ended when nobody's spoken for a while.
#import "native.h"
#include <fcntl.h>
#include <signal.h>
#include <spawn.h>
#include <sys/wait.h>
#include <unistd.h>

#define RATE 16000.0
// How long its models stay loaded after the last word.
#define RESTS 90

static pid_t g_pid;
static int g_in = -1;
// Which start of it is meant: what an ended one still had to say is nobody's.
static uint64_t g_nth, g_rest;
static bool g_on, g_open, g_muted, g_given;
// A stop that waits for the microphone's last sound: said before anything new is begun, and never of that.
static NSData *g_stops;
static bool give(char kind, NSData *d);
static void stops_now(void) { NSData *d = g_stops; g_stops = nil; if (d) give('J', d); }
// A call: what's read aloud in it, whose turn it is (one more each time the person speaks over it, or stops it), and till when there's sound.
static bool g_call, g_saying, g_speaking;
static int64_t g_turn;
static NSMutableArray<NSDictionary *> *g_say;
static double g_until;
// A call through a host's Codex: no models here, only sound, 48 kHz as Opus (opus.m).
static Opus *g_opus;
static NSMutableData *g_part;
// With this many seconds waiting to be heard, the next isn't made yet.
#define AHEAD 30.0

// All of the above, and every byte to it, in order: a route falls between two pieces of sound.
static dispatch_queue_t speech(void) {
    static dispatch_queue_t q;
    static dispatch_once_t once;
    dispatch_once(&once, ^{ q = dispatch_queue_create("baude.speech", dispatch_queue_attr_make_with_qos_class(DISPATCH_QUEUE_SERIAL, QOS_CLASS_USER_INITIATED, 0)); });
    return q;
}

static NSString *program(void) {
    const char *own = getenv("BAUDE_SPEECH");
    if (own && *own) return @(own);
    return [NSProcessInfo.processInfo.arguments[0].stringByResolvingSymlinksInPath.stringByDeletingLastPathComponent stringByAppendingPathComponent:@"baude-speech"];
}

static void failed(NSString *why) { tell(0, @"speech", @{ @"to": @0, @"what": @"failed", @"text": why }); }

static bool give(char kind, NSData *d) {
    if (g_in < 0) return false;
    uint8_t head[5] = { (uint8_t)kind, d.length & 255, d.length >> 8 & 255, d.length >> 16 & 255, d.length >> 24 & 255 };
    NSMutableData *all = [NSMutableData dataWithBytes:head length:5];
    [all appendData:d];
    const uint8_t *p = all.bytes;
    size_t left = all.length;
    while (left) {
        ssize_t n = write(g_in, p, left);
        if (n < 0 && errno == EINTR) continue;
        if (n <= 0) return false;
        p += n;
        left -= (size_t)n;
    }
    return true;
}

static void sound(NSData *pcm) {
    dispatch_async(speech(), ^{
        if (!g_on || !g_open) return;
        if (!g_given) { g_given = true; tell(0, @"speech", @{ @"what": @"receiving", @"on": @YES }); }
        give('A', g_muted ? [NSMutableData dataWithLength:pcm.length] : pcm);
    });
}

static double clock_now(void) { return (double)clock_gettime_nsec_np(CLOCK_UPTIME_RAW) / NSEC_PER_SEC; }

static void say_next(void) {
    if (g_saying || !g_say.count) return;
    double left = g_until - clock_now() - AHEAD;
    if (left > 0) { dispatch_after(dispatch_time(DISPATCH_TIME_NOW, (int64_t)(left * NSEC_PER_SEC)), speech(), ^{ say_next(); }); return; }
    NSDictionary *d = g_say[0];
    [g_say removeObjectAtIndex:0];
    if ([d[@"turn"] longLongValue] != g_turn) return say_next();
    g_saying = true;
    give('J', [NSJSONSerialization dataWithJSONObject:d options:0 error:nil]);
}

static void speaking(bool on) {
    if (g_speaking == on) return;
    g_speaking = on;
    tell(0, @"speech", @{ @"what": @"speaking", @"on": @(on) });
}
static void still_speaking(void) {
    double left = g_until - clock_now();
    if (left <= 0) return speaking(false);
    dispatch_after(dispatch_time(DISPATCH_TIME_NOW, (int64_t)(left * NSEC_PER_SEC)), speech(), ^{ if (g_speaking) still_speaking(); });
}

static void hush(void) {
    g_turn++;
    [g_say removeAllObjects];
    g_until = 0;
    give('J', [NSJSONSerialization dataWithJSONObject:@{ @"do": @"hush", @"turn": @(g_turn) } options:0 error:nil]);
    if (g_speaking) play(0, @"", @{ @"id": @"speech", @"stop": @YES });
    speaking(false);
}

static void line(NSDictionary *d) {
    if ([d[@"what"] isEqual:@"sound"]) {
        if (!g_call || [d[@"turn"] longLongValue] != g_turn) return;
        double rate = [d[@"rate"] doubleValue] ?: 24000, now = clock_now();
        // (as long as the bytes are, base64 or not)
        g_until = MAX(g_until, now) + (double)[d[@"pcm"] length] * 3 / 4 / 2 / rate;
        play(0, @"", @{ @"id": @"speech", @"rate": @(rate), @"pcm": d[@"pcm"] ?: @"" });
        if (!g_speaking) { speaking(true); still_speaking(); }
        return;
    }
    if ([d[@"what"] isEqual:@"spoke"]) { g_saying = false; return say_next(); }
    // (spoken over: quiet at once, not once the app has heard of it. It counts the same: client/call.blood)
    if (g_call && [d[@"what"] isEqual:@"onset"]) hush();
    if ([d[@"what"] isEqual:@"open"]) {
        // (its models are there: only now is the microphone opened)
        if (!g_on || g_open) return;
        g_open = true;
        uint64_t nth = g_nth;
        // (in a call what's read aloud isn't heard as somebody speaking)
        mic_give(RATE, g_call, ^(NSData *pcm) { sound(pcm); }, ^(NSString *why) {
            if (why) dispatch_async(speech(), ^{ if (nth == g_nth && g_open) { g_on = g_open = g_call = false; failed(why); } });
        });
        return;
    }
    if (([d[@"what"] isEqual:@"failed"] || [d[@"what"] isEqual:@"missing"]) && g_on) { if (g_call) hush(); g_on = g_open = g_call = false; mic_end(nil); }
    tell(0, @"speech", d);
}

// The microphone's sound, a packet for every 20 ms of it.
static void codex_sound(NSData *pcm) {
    dispatch_async(speech(), ^{
        if (!g_on || !g_opus) return;
        if (!g_given) { g_given = true; tell(0, @"speech", @{ @"what": @"receiving", @"on": @YES }); }
        [g_part appendData:g_muted ? [NSMutableData dataWithLength:pcm.length] : pcm];
        NSUInteger at = 0;
        for (; at + 1920 <= g_part.length; at += 1920) {
            NSData *p = opus_pack(g_opus, (const int16_t *)((const uint8_t *)g_part.bytes + at));
            if (p) tell(0, @"speech", @{ @"what": @"opus", @"text": [p base64EncodedStringWithOptions:0] });
        }
        [g_part replaceBytesInRange:NSMakeRange(0, at) withBytes:NULL length:0];
    });
}
// The voice's, as it comes. More than 10 s of it waiting is a speaker that's stopped taking it: what's said now is heard next.
static double g_plays;
static void codex_plays(NSData *pcm) {
    double now = clock_now();
    if (g_plays - now > 10) { play(0, @"", @{ @"id": @"speech", @"stop": @YES }); g_plays = now; }
    g_plays = MAX(g_plays, now) + (double)pcm.length / 2 / 48000;
    play(0, @"", @{ @"id": @"speech", @"rate": @48000, @"pcm": [pcm base64EncodedStringWithOptions:0] });
}
static void codex_says(NSData *packet) {
    if (!g_opus || !g_call) return;
    NSData *pcm = opus_open(g_opus, packet);
    if (!pcm) return;
    codex_plays(pcm);
    // (silence comes too, between the words)
    const int16_t *s = pcm.bytes;
    bool loud = false;
    for (NSUInteger i = 0; i < pcm.length / 2 && !loud; i++) loud = s[i] > 262 || s[i] < -262;
    if (!loud) return;
    g_until = clock_now() + 0.35;
    if (!g_speaking) { speaking(true); still_speaking(); }
}
// Two notes: it's connected.
static void chime(void) {
    NSMutableData *pcm = [NSMutableData dataWithLength:8640 * 2];
    int16_t *s = pcm.mutableBytes;
    for (int i = 0; i < 8640; i++) {
        double t = i / 48000.0, sum = 0;
        for (int k = 0; k < 2; k++) { double at = MAX(t - k * 0.047, 0); sum += sin(2 * M_PI * (k ? 990 : 660) * at) * MIN(at * 200, 1) * exp(-30 * at) * MIN((0.18 - t) * 100, 1); }
        s[i] = (int16_t)(32767 * 0.085 * sum);
    }
    codex_plays(pcm);
}

static void ended(uint64_t nth, NSString *why) {
    if (nth != g_nth) return;
    g_stops = nil;
    if (g_in >= 0) close(g_in);
    g_in = -1;
    g_pid = 0;
    // (a call of Codex's has none of it)
    if (g_opus) return;
    if (g_on) mic_end(nil);
    if (g_call) hush();
    g_on = g_open = g_call = g_saying = false;
    tell(0, @"speech", @{ @"what": @"gone", @"text": why });
}

static NSString *start(void) {
    if (g_in >= 0) return nil;
    NSString *path = program();
    if (access(path.fileSystemRepresentation, X_OK) != 0) return [NSString stringWithFormat:@"%@ isn't there: it's what hears speech", path.lastPathComponent];
    int in[2], out[2], err[2];
    if (pipe(in) != 0) return @(strerror(errno));
    if (pipe(out) != 0) { close(in[0]); close(in[1]); return @(strerror(errno)); }
    if (pipe(err) != 0) { close(in[0]); close(in[1]); close(out[0]); close(out[1]); return @(strerror(errno)); }
    for (int i = 0; i < 2; i++) { fcntl(in[i], F_SETFD, FD_CLOEXEC); fcntl(out[i], F_SETFD, FD_CLOEXEC); fcntl(err[i], F_SETFD, FD_CLOEXEC); }
    posix_spawn_file_actions_t fa;
    posix_spawn_file_actions_init(&fa);
    posix_spawn_file_actions_adddup2(&fa, in[0], 0);
    posix_spawn_file_actions_adddup2(&fa, out[1], 1);
    posix_spawn_file_actions_adddup2(&fa, err[1], 2);
    posix_spawnattr_t at;
    posix_spawnattr_init(&at);
    posix_spawnattr_setflags(&at, POSIX_SPAWN_CLOEXEC_DEFAULT | POSIX_SPAWN_SETPGROUP);
    char *argv[] = { (char *)path.fileSystemRepresentation, NULL };
    extern char **environ;
    int bad = posix_spawn(&g_pid, argv[0], &fa, &at, argv, environ);
    posix_spawn_file_actions_destroy(&fa);
    posix_spawnattr_destroy(&at);
    close(in[0]);
    close(out[1]);
    close(err[1]);
    if (bad) { close(in[1]); close(out[0]); close(err[0]); g_pid = 0; return @(strerror(bad)); }
    g_in = in[1];
    int says = out[0], errs_in = err[0];
    uint64_t nth = ++g_nth;
    pid_t pid = g_pid;
    // What a library of its prints as it gives up is why it ended.
    NSMutableData *errs = [NSMutableData data];
    dispatch_group_t said = dispatch_group_create();
    dispatch_group_async(said, dispatch_get_global_queue(QOS_CLASS_UTILITY, 0), ^{
        uint8_t part[2048];
        for (ssize_t n; (n = read(errs_in, part, sizeof part)) > 0 || (n < 0 && errno == EINTR);) {
            if (n < 0) continue;
            [errs appendBytes:part length:(size_t)n];
            if (errs.length > 4096) [errs replaceBytesInRange:NSMakeRange(0, errs.length - 4096) withBytes:NULL length:0];
        }
        close(errs_in);
    });
    [NSThread detachNewThreadWithBlock:^{
        // (read here, not through a FILE: the app's end would wait for one that's being read)
        NSMutableData *half = [NSMutableData data];
        static const size_t PART = 1 << 16;
        uint8_t *part = malloc(PART);
        for (ssize_t n; (n = read(says, part, PART)) > 0 || (n < 0 && errno == EINTR);) @autoreleasepool {
            if (n < 0) continue;
            NSUInteger from = 0, seen = half.length;
            [half appendBytes:part length:(size_t)n];
            const uint8_t *all = half.bytes;
            for (NSUInteger i = seen; i < half.length; i++) {
                if (all[i] != '\n') continue;
                NSDictionary *d = [NSJSONSerialization JSONObjectWithData:[NSData dataWithBytes:all + from length:i - from] options:0 error:nil];
                if ([d isKindOfClass:NSDictionary.class]) dispatch_async(speech(), ^{ if (nth == g_nth) line(d); });
                from = i + 1;
            }
            [half replaceBytesInRange:NSMakeRange(0, from) withBytes:NULL length:0];
        }
        free(part);
        close(says);
        int st = 0;
        while (waitpid(pid, &st, 0) < 0 && errno == EINTR) {}
        dispatch_group_wait(said, dispatch_time(DISPATCH_TIME_NOW, NSEC_PER_SEC));
        NSString *last = @"";
        for (NSString *l in [[[NSString alloc] initWithData:errs encoding:NSUTF8StringEncoding] componentsSeparatedByString:@"\n"]) {
            NSString *t = [l stringByTrimmingCharactersInSet:NSCharacterSet.whitespaceCharacterSet];
            if (t.length) last = t;
        }
        note([NSString stringWithFormat:@"! speech ended %d %@", st, last]);
        dispatch_async(speech(), ^{ ended(nth, last.length ? last : @"Dictation stopped"); });
    }];
    return nil;
}

// Nobody's speaking: its models, a few hundred MB, are let go of after a while.
static void rest(void) {
    uint64_t nth = ++g_rest;
    dispatch_after(dispatch_time(DISPATCH_TIME_NOW, RESTS * (int64_t)NSEC_PER_SEC), speech(), ^{
        if (nth != g_rest || g_on || g_in < 0) return;
        // (its end is no news)
        g_nth++;
        close(g_in);
        g_in = -1;
        g_pid = 0;
    });
}

void speak(uint32_t window, NSString *key, NSDictionary *d) {
    NSString *what = d[@"do"] ?: @"";
    if ([what isEqual:@"card"]) { card(d); return answer(window, key, nil); }
    if ([what isEqual:@"shot"]) return on_main(^{ screen_shot(window, key, card_screen()); });
    if ([what isEqual:@"record"]) return on_main(^{
        NSScreen *there = NSScreen.mainScreen;
        for (NSScreen *x in NSScreen.screens) if ([x.deviceDescription[@"NSScreenNumber"] unsignedIntValue] == card_screen()) there = x;
        screen_film(window, key, there);
    });
    if ([what isEqual:@"recorded"]) { bool leave = [d[@"leave"] boolValue], sent = [d[@"sent"] boolValue]; on_main(^{ film_end(!leave, sent); }); return answer(window, key, nil); }
    // (what's on it is noted for a test as it changes: test/checks/voice.py waits for it)
    if ([what isEqual:@"note"]) { NSString *t = d[@"text"] ?: @""; bool said = [d[@"said"] boolValue]; on_main(^{ mark_hear(t, said); if (g_headless || g_quiet) note([@"! marks " stringByAppendingString:mark_state()]); }); return answer(window, key, nil); }
    if ([what isEqual:@"mark"]) { if (g_headless || g_quiet) on_main(^{ mark_drive(d); note([@"! marks " stringByAppendingString:mark_state()]); }); return answer(window, key, nil); }
    dispatch_async(speech(), ^{ @autoreleasepool {
        if ([what isEqual:@"install"]) models_get(d[@"kind"] ?: @"");
        if ([what isEqual:@"models"] || [what isEqual:@"install"]) return answer(window, key, @{ @"rows": models_here() });
        NSData *raw = [NSJSONSerialization dataWithJSONObject:d options:0 error:nil];
        if ([what isEqual:@"check"]) {
            NSString *why = start();
            if (why) return refuse(window, key, why);
            give('J', raw);
            if (!g_on) rest();
        } else if ([what isEqual:@"cue"]) {
            // (a sound that says how a call is: played here, and its name to the helper, which a test's writes down)
            if ([d[@"sound"] length]) play(0, @"", @{ @"id": @"voice-cue", @"sound": d[@"sound"] });
            if (g_on && g_in >= 0) give('J', [NSJSONSerialization dataWithJSONObject:@{ @"do": @"cue", @"what": d[@"what"] ?: @"" } options:0 error:nil]);
        } else if ([what isEqual:@"say"]) {
            if (!g_call) return answer(window, key, nil);
            [g_say addObject:d];
            say_next();
        } else if ([what isEqual:@"hush"]) { if (g_call) hush(); }
        else if ([what isEqual:@"dictate"] || [what isEqual:@"call"]) {
            g_rest++;
            stops_now();
            NSString *why = start();
            if (why) return refuse(window, key, why);
            g_on = true;
            g_open = g_muted = g_given = g_saying = false;
            g_call = [what isEqual:@"call"];
            g_say = [NSMutableArray array];
            g_turn = 0;
            g_until = 0;
            // (it begins by loading its voice, which it says it's done with)
            g_saying = g_call;
            give('J', raw);
        } else if ([what isEqual:@"codex"]) {
            Opus *o = opus_new();
            if (!o) return refuse(window, key, @"This Mac has no Opus");
            stops_now();
            opus_end(g_opus);
            g_opus = o;
            g_part = [NSMutableData data];
            g_on = g_open = g_call = true;
            g_muted = g_given = g_saying = false;
            g_say = [NSMutableArray array];
            g_turn = 0;
            g_until = g_plays = 0;
            mic_give(48000, true, ^(NSData *pcm) { codex_sound(pcm); }, ^(NSString *why) {
                if (why) dispatch_async(speech(), ^{ if (g_opus == o) { g_on = g_open = g_call = false; opus_end(g_opus); g_opus = NULL; failed(why); } });
            });
        } else if ([what isEqual:@"opus"]) codex_says([[NSData alloc] initWithBase64EncodedString:d[@"data"] ?: @"" options:0]);
        else if ([what isEqual:@"chime"]) { if (g_opus) chime(); }
        else if ([what isEqual:@"stop"]) {
            if (!g_on) return answer(window, key, nil);
            if (g_call) hush();
            g_call = false;
            if (g_opus) { opus_end(g_opus); g_opus = NULL; g_on = g_open = false; mic_end(nil); return answer(window, key, nil); }
            // (what the microphone has given is heard, then no more)
            g_stops = raw;
            mic_end(^{ dispatch_async(speech(), ^{ if (g_stops != raw) return; g_on = g_open = false; stops_now(); rest(); }); });
        } else if ([what isEqual:@"mute"]) g_muted = [d[@"on"] boolValue];
        else give('J', raw);
        answer(window, key, nil);
    } });
}
