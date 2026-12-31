// baude-speech: hears words in the sound it's given, with models on this computer (views/voice/README.md has its lines). It opens no
// microphone, no file but its models, and no connection, and ends when the app that started it does: its input closes.
#import <Foundation/Foundation.h>
#include <pthread.h>
#include <stdatomic.h>
#include <sys/stat.h>
#include <unistd.h>
#include "sherpa.h"
#ifdef TINYASR
#include "tinyasr.h"
#endif

#define RATE 16000
#define WINDOW 512
// About half a second from before speech is noticed, so its first letter is heard.
#define BEFORE 8192

static NSString *const STREAMING = @"sherpa-onnx-nemo-streaming-fast-conformer-transducer-en-480ms-int8";
static NSString *const PARAKEET2 = @"sherpa-onnx-nemo-parakeet-tdt-0.6b-v2-int8";
static NSString *const PARAKEET3 = @"sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8";
static NSString *const WHISPER = @"sherpa-onnx-whisper-base.en";
static NSString *const POCKET = @"sherpa-onnx-pocket-tts-int8-2026-01-26";

// ---- what's said back

static void tell(NSDictionary *d) {
    NSMutableData *line = [[NSJSONSerialization dataWithJSONObject:d options:NSJSONWritingWithoutEscapingSlashes error:nil] mutableCopy];
    [line appendBytes:"\n" length:1];
    static NSObject *one;
    static dispatch_once_t once;
    dispatch_once(&once, ^{ one = [NSObject new]; });
    @synchronized (one) { fwrite(line.bytes, 1, line.length, stdout); fflush(stdout); }
}
static void say(int64_t to, NSString *what, NSString *text) { tell(text ? @{ @"to": @(to), @"what": what, @"text": text } : @{ @"to": @(to), @"what": what }); }

// ---- the models' files

static NSString *folder(void) {
    const char *own = getenv("BAUDE_VOICE_DIR");
    if (own && *own) return @(own);
    const char *home = getenv("HOME");
    return [home && *home ? @(home) : NSHomeDirectory() stringByAppendingPathComponent:@".cache/baude-voice"];
}
static NSString *at(NSString *model, NSString *name) { return [[folder() stringByAppendingPathComponent:model] stringByAppendingPathComponent:name]; }

static bool there(NSString *model, NSArray<NSString *> *names) {
    for (NSString *n in names) {
        struct stat st;
        if (stat(at(model, n).fileSystemRepresentation, &st) != 0 || !S_ISREG(st.st_mode) || st.st_size == 0) return false;
    }
    return true;
}
static bool has_transducer(NSString *model) { return there(model, @[ @"encoder.int8.onnx", @"decoder.int8.onnx", @"joiner.int8.onnx", @"tokens.txt" ]); }
static bool has_whisper(void) { return there(WHISPER, @[ @"base.en-encoder.int8.onnx", @"base.en-decoder.int8.onnx", @"base.en-tokens.txt" ]); }

static NSString *transducer_of(NSString *input) { return [input isEqual:@"parakeet-v2"] ? PARAKEET2 : [input isEqual:@"parakeet-v3"] ? PARAKEET3 : nil; }

static NSString *const DETECTOR = @"Silero VAD", *const SPEAKS = @"CPU / Pocket TTS";

// What hearing with this one needs that isn't here, by its row's name in Settings → Dependencies, or nil. `input` "" is made the one it hears
// with when nobody's chosen. Every input is looked for: one that isn't would be found out as the first phrase ends.
static NSString *missing(NSString **input) {
    if (!(*input).length) *input = has_transducer(STREAMING) ? @"streaming" : @"whisper";
    if ([*input isEqual:@"tinyasr"]) {
#ifdef TINYASR
        if (!there(@"tinyasr", @[ @"en-ru-uk.tzf", @"silero_vad.onnx" ]))
#endif
            return @"CPU / tinyasr (English)";
        return there(@"", @[ @"silero_vad.onnx" ]) ? nil : DETECTOR;
    }
    if (!there(@"", @[ @"silero_vad.onnx" ])) return DETECTOR;
    if ([*input isEqual:@"streaming"]) return has_transducer(STREAMING) ? nil : @"CPU / NeMo Streaming";
    if ([*input isEqual:@"whisper"]) return has_whisper() ? nil : @"CPU / Whisper Base";
    NSString *t = transducer_of(*input);
    if (t) return has_transducer(t) ? nil : t == PARAKEET2 ? @"CPU / Parakeet TDT v2" : @"CPU / Parakeet TDT v3";
    return *input;
}

static bool has_pocket(NSString *voice) {
    return there(POCKET, @[ @"lm_flow.int8.onnx", @"lm_main.int8.onnx", @"encoder.onnx", @"decoder.int8.onnx", @"text_conditioner.onnx", @"vocab.json", @"token_scores.json" ])
        && there(@"", @[ [voice stringByAppendingPathExtension:@"wav"] ]);
}

// ---- the recognisers: all on one queue, so a late caption never comes after its phrase's last word

static dispatch_queue_t decoder(void) {
    static dispatch_queue_t q;
    static dispatch_once_t once;
    dispatch_once(&once, ^{ q = dispatch_queue_create("baude.decode", dispatch_queue_attr_make_with_qos_class(DISPATCH_QUEUE_SERIAL, QOS_CLASS_USER_INITIATED, 0)); });
    return q;
}
static _Atomic int g_waiting;
static const Online *g_online;
static const OnlineStream *g_stream;
// The other one is read beside the captions, on a queue of its own: whoever uses it, or reads it, has the lock.
static const Offline *g_offline;
static NSString *g_offline_is;
static pthread_mutex_t g_reading = PTHREAD_MUTEX_INITIALIZER;
static dispatch_queue_t reader(void) {
    static dispatch_queue_t q;
    static dispatch_once_t once;
    dispatch_once(&once, ^{ q = dispatch_queue_create("baude.read", dispatch_queue_attr_make_with_qos_class(DISPATCH_QUEUE_SERIAL, QOS_CLASS_USER_INITIATED, 0)); });
    return q;
}

// Paths handed to sherpa are read as it's made: kept till then by the pool they're in.
#define C(x) ((x).fileSystemRepresentation)

static NSString *load_online(void) {
    if (g_online) return nil;
    OnlineRecognizerConfig c = { .feat_config = { RATE, 80 } };
    c.model_config.transducer = (Transducer){ C(at(STREAMING, @"encoder.int8.onnx")), C(at(STREAMING, @"decoder.int8.onnx")), C(at(STREAMING, @"joiner.int8.onnx")) };
    c.model_config.tokens = C(at(STREAMING, @"tokens.txt"));
    c.model_config.num_threads = 2;
    c.model_config.provider = "cpu";
    c.decoding_method = "greedy_search";
    c.ctc_fst_decoder_config.max_active = 4;
    g_online = SherpaOnnxCreateOnlineRecognizer(&c);
    if (!g_online) return @"Failed to load streaming voice model";
    g_stream = SherpaOnnxCreateOnlineStream(g_online);
    return nil;
}

static NSString *load_offline(NSString *input) {
    if (g_offline && [g_offline_is isEqual:input]) return nil;
    if (g_offline) { SherpaOnnxDestroyOfflineRecognizer(g_offline); g_offline = NULL; }
    OfflineRecognizerConfig c = { .feat_config = { RATE, 80 }, .lm_config = { .scale = 1.0f }, .max_active_paths = 4, .ctc_fst_decoder_config = { .max_active = 3000 } };
    OfflineModelConfig *m = &c.model_config;
    m->provider = "cpu";
    m->num_threads = 4;
    m->funasr_nano.temperature = m->funasr_nano.top_p = 1.0f;
    m->qwen3_asr = (Qwen3){ .max_total_len = 512, .max_new_tokens = 128, .temperature = 1e-6f, .top_p = 0.8f, .seed = 42 };
    NSString *t = transducer_of(input);
    if (t) {
        m->transducer = (Transducer){ C(at(t, @"encoder.int8.onnx")), C(at(t, @"decoder.int8.onnx")), C(at(t, @"joiner.int8.onnx")) };
        m->tokens = C(at(t, @"tokens.txt"));
        m->model_type = "nemo_transducer";
    } else {
        m->whisper = (Whisper){ .encoder = C(at(WHISPER, @"base.en-encoder.int8.onnx")), .decoder = C(at(WHISPER, @"base.en-decoder.int8.onnx")), .language = "en", .task = "transcribe" };
        m->tokens = C(at(WHISPER, @"base.en-tokens.txt"));
    }
    g_offline = SherpaOnnxCreateOfflineRecognizer(&c);
    g_offline_is = input;
    return g_offline ? nil : t ? @"Could not load Parakeet TDT" : @"Could not load Whisper";
}

static NSDictionary *read_out(const char *json, void (*done)(const char *)) {
    if (!json) return @{};
    NSDictionary *d = [NSJSONSerialization JSONObjectWithData:[NSData dataWithBytes:json length:strlen(json)] options:0 error:nil];
    done(json);
    return [d isKindOfClass:NSDictionary.class] ? d : @{};
}
static NSString *trimmed(id t) { return [t isKindOfClass:NSString.class] ? [t stringByTrimmingCharactersInSet:NSCharacterSet.whitespaceAndNewlineCharacterSet] : @""; }

static NSString *offline(const float *p, size_t n) {
    NSMutableArray *parts = [NSMutableArray array];
    bool whisper = !transducer_of(g_offline_is);
    // (28 s at a time: Whisper hears no more at once)
    for (size_t i = 0; i < n; i += RATE * 28) {
        size_t k = MIN(n - i, (size_t)RATE * 28);
        const OfflineStream *s = SherpaOnnxCreateOfflineStream(g_offline);
        NSMutableData *all = [NSMutableData data];
        if (whisper) {
            // (a word cut close at its start is misheard)
            SherpaOnnxOfflineStreamSetOption(s, "max_tokens_per_second", "12");
            all.length = 4000 * sizeof(float);
        }
        [all appendBytes:p + i length:k * sizeof(float)];
        SherpaOnnxAcceptWaveformOffline(s, RATE, all.bytes, (int32_t)(all.length / sizeof(float)));
        SherpaOnnxDecodeOfflineStream(g_offline, s);
        [parts addObject:trimmed(read_out(SherpaOnnxGetOfflineStreamResultAsJson(s), SherpaOnnxDestroyOfflineStreamResultJson)[@"text"])];
        SherpaOnnxDestroyOfflineStream(s);
    }
    NSString *t = [parts componentsJoinedByString:@" "];
    // ([MUSIC], [BLANK_AUDIO]: nobody said that)
    return [t hasPrefix:@"["] ? @"" : t;
}

// ---- the voice: a queue of its own, so a long answer keeps nobody from being heard

static dispatch_queue_t speaker(void) {
    static dispatch_queue_t q;
    static dispatch_once_t once;
    dispatch_once(&once, ^{ q = dispatch_queue_create("baude.say", dispatch_queue_attr_make_with_qos_class(DISPATCH_QUEUE_SERIAL, QOS_CLASS_USER_INITIATED, 0)); });
    return q;
}
static const Tts *g_tts;
static NSString *g_voice;
static const Wave *g_sample;
// Which turn is being said: what's of one before isn't made any further.
static _Atomic int64_t g_turn;

static NSString *load_voice(NSString *voice) {
    if (!g_tts) {
        OfflineTtsConfig c = { 0 };
        c.model.num_threads = 3;
        c.model.provider = "cpu";
        c.model.vits.noise_scale = 0.667f, c.model.vits.noise_scale_w = 0.8f, c.model.vits.length_scale = 1.0f;
        c.model.matcha.noise_scale = c.model.matcha.length_scale = c.model.kokoro.length_scale = c.model.kitten.length_scale = 1.0f;
        c.model.pocket = (Pocket){ C(at(POCKET, @"lm_flow.int8.onnx")), C(at(POCKET, @"lm_main.int8.onnx")), C(at(POCKET, @"encoder.onnx")), C(at(POCKET, @"decoder.int8.onnx")),
                                   C(at(POCKET, @"text_conditioner.onnx")), C(at(POCKET, @"vocab.json")), C(at(POCKET, @"token_scores.json")), 4 };
        g_tts = SherpaOnnxCreateOfflineTts(&c);
        if (!g_tts) return @"Could not load Pocket TTS";
    }
    if (g_sample && [g_voice isEqual:voice]) return nil;
    const Wave *w = SherpaOnnxReadWave(C(at(@"", [voice stringByAppendingPathExtension:@"wav"])));
    if (!w) return @"Missing voice sample. See Settings \u2192 Dependencies \u2192 Voice";
    g_sample = w;   // (nine of them at most: the ones before are kept)
    g_voice = voice;
    return nil;
}

static int32_t said(const float *p, int32_t n, float progress, void *turn) {
    (void)progress;
    int64_t nth = *(int64_t *)turn;
    if (nth != atomic_load(&g_turn)) return 0;
    NSMutableData *pcm = [NSMutableData dataWithLength:(NSUInteger)n * 2];
    int16_t *o = pcm.mutableBytes;
    for (int32_t i = 0; i < n; i++) o[i] = (int16_t)(MAX(-1.0f, MIN(1.0f, p[i])) * 32767.0f);
    tell(@{ @"what": @"sound", @"turn": @(nth), @"rate": @(SherpaOnnxOfflineTtsSampleRate(g_tts)), @"pcm": [pcm base64EncodedStringWithOptions:0] });
    return 1;
}

static void speak(int64_t to, int64_t turn, NSString *text, NSString *voice) {
    dispatch_async(speaker(), ^{ @autoreleasepool {
        int64_t nth = turn;
        NSString *why = load_voice(voice);
        if (why) return say(to, @"failed", why);
        if (nth == atomic_load(&g_turn) && text.length) {
            GenerationConfig c = { .silence_scale = 0.2f, .speed = 1.0f, .num_steps = 5, .reference_audio = g_sample->samples, .reference_audio_len = g_sample->num_samples, .reference_sample_rate = g_sample->sample_rate };
            const Generated *g = SherpaOnnxOfflineTtsGenerateWithConfig(g_tts, text.UTF8String, &c, said, &nth);
            if (g) SherpaOnnxDestroyOfflineTtsGeneratedAudio(g);
        }
        tell(@{ @"what": @"spoke", @"turn": @(nth) });
    } });
}

// ---- one listening

@interface Listening : NSObject {
@public
    int64_t to;
    const Vad *vad;
    NSMutableData *pending, *before;
    bool speaking;
    atomic_bool over;
}
@property(copy) NSString *input, *voice;
@end
@implementation Listening
- (void)dealloc { if (vad) SherpaOnnxDestroyVoiceActivityDetector(vad); }
@end

static void fail(Listening *l, int64_t to, NSString *why) { if (!atomic_exchange(&l->over, true)) say(to, @"failed", why); }

// ---- a phrase, piece by piece, and the messages sent in the middle of it. (All of it on the decoder's queue.)
//
// A message sent as somebody speaks has the words begun by then, whole; those begun after are the next one's. The sound's never cut for it: that
// would lose the words either side.

typedef enum { SOUND, END, ONWARD, ROUTE } Piece;

// So much sound after a send, and every word begun before it is whole. (Mostly sooner: the next word's begun, or the phrase is over.)
#define KNOWN (RATE * 2)
// How long after a word's begun the recogniser says it was (0.3 to 0.45 s as measured).
#define LATE 0.4
// How far after a send a recording may be parted, with no captions to say where its words are.
#define AROUND 6400
// So much quieter than its loudest, nobody's speaking.
#define QUIET 0.04f
#define NONE (-1)

// Some words of the streaming one's: so far, or (`final`) all up to a send or the phrase's end. Where its last word began, and the one after it.
@interface Words : NSObject {
@public
    bool final;
    long last, next;
}
@property(copy) NSString *text;
@end
@implementation Words
@end
static Words *words(NSString *text, bool final, long last, long next) { Words *w = [Words new]; w.text = text; w->final = final; w->last = last; w->next = next; return w; }

// Whose the words are, and the sends in this phrase whose words aren't given yet: where in the recording, and who's next.
static int64_t g_to;
static NSMutableArray<NSNumber *> *g_sends, *g_nexts;
// The streaming one's: how much sound of the phrase it's had, its tokens given already, where the sends were, and what it said last.
static size_t g_heard, g_given;
static NSMutableArray<NSNumber *> *g_cuts;
static NSString *g_partial;
// The other's: the phrase's recording, how much of it went with messages before, how far it's been captioned, the loudest of what's gone, and whether
// the rest is given as captioned.
static NSMutableData *g_audio;
static size_t g_gone, g_captioned;
static float g_most;
static bool g_as_captioned;

static void phrase_begins(void) {
    g_heard = g_given = g_gone = g_captioned = 0;
    g_most = 0;
    g_as_captioned = false;
    g_partial = nil;
    g_audio = [NSMutableData data];
    g_cuts = [NSMutableArray array];
    g_sends = [NSMutableArray array];
    g_nexts = [NSMutableArray array];
}

static bool begins(NSString *token) { return [token hasPrefix:@" "] || [token hasPrefix:@"\u2581"]; }
static NSString *joined(NSArray<NSString *> *tokens, size_t from, size_t to) {
    return trimmed([[[tokens subarrayWithRange:NSMakeRange(from, to - from)] componentsJoinedByString:@""] stringByReplacingOccurrencesOfString:@"\u2581" withString:@" "]);
}
static long begun_at(NSArray<NSNumber *> *times, size_t i) { return i < times.count ? (long)(MAX(0, times[i].doubleValue - LATE) * RATE) : 0; }

static NSArray<Words *> *captions(const float *p, size_t n, Piece x, size_t ahead) {
    if (x == ONWARD) { [g_cuts addObject:@(g_heard + ahead)]; return @[]; }
    if (n) { g_heard += n; SherpaOnnxOnlineStreamAcceptWaveform(g_stream, RATE, p, (int32_t)n); }
    bool over = x == END;
    if (over) {
        // (a second: with less, a last word stopped at its very end loses its own)
        static const float still[RATE];
        SherpaOnnxOnlineStreamAcceptWaveform(g_stream, RATE, still, RATE);
        SherpaOnnxOnlineStreamInputFinished(g_stream);
    }
    if (!over && !SherpaOnnxIsOnlineStreamReady(g_online, g_stream) && !(g_cuts.count && g_heard >= g_cuts[0].unsignedLongValue + KNOWN)) return @[];
    while (SherpaOnnxIsOnlineStreamReady(g_online, g_stream)) SherpaOnnxDecodeOnlineStream(g_online, g_stream);
    NSDictionary *d = read_out(SherpaOnnxGetOnlineStreamResultAsJson(g_online, g_stream), SherpaOnnxDestroyOnlineStreamResultJson);
    NSArray<NSString *> *tokens = [d[@"tokens"] isKindOfClass:NSArray.class] ? d[@"tokens"] : @[];
    NSArray<NSNumber *> *times = [d[@"timestamps"] isKindOfClass:NSArray.class] ? d[@"timestamps"] : @[];
    NSMutableArray<Words *> *out = [NSMutableArray array];
    while (g_cuts.count) {
        size_t cut = g_cuts[0].unsignedLongValue, to = g_given;
        while (to < tokens.count && !(begins(tokens[to]) && to < times.count && times[to].doubleValue - LATE > (double)cut / RATE)) to++;
        bool followed = to < tokens.count;
        // (tokens only ever follow: one after the send, and all before it are in)
        if (!followed && !over && g_heard < cut + KNOWN) break;
        long last = NONE;
        for (size_t i = g_given; i < to; i++) if (begins(tokens[i])) last = begun_at(times, i);
        [out addObject:words(joined(tokens, MIN(g_given, to), to), true, last, followed ? begun_at(times, to) : NONE)];
        g_given = to;
        [g_cuts removeObjectAtIndex:0];
        g_partial = nil;
    }
    NSString *t = g_given == 0 ? trimmed(d[@"text"]) : joined(tokens, MIN(g_given, tokens.count), tokens.count);
    if (over) {
        SherpaOnnxDestroyOnlineStream(g_stream);
        g_stream = SherpaOnnxCreateOnlineStream(g_online);
        g_heard = g_given = 0;
        g_partial = nil;
        [out addObject:words(t, true, NONE, NONE)];
    } else if (t.length && ![t isEqual:g_partial]) {
        g_partial = t;
        [out addObject:words(t, false, NONE, NONE)];
    }
    return out;
}

// How loud 20 ms of it is, and the loudest there.
#define STEP 320
static float loud(const float *p, size_t n) { float sum = 0; for (size_t i = 0; i < n; i++) sum += p[i] * p[i]; return n ? sqrtf(sum / (float)n) : 0; }
static float loudest(const float *p, size_t n) { float most = 0; for (size_t i = 0; i < n; i += STEP) most = MAX(most, loud(p + i, MIN((size_t)STEP, n - i))); return most; }

// The middle of a silence there, of a sixth of a second or more, or NONE.
static long silence(const float *p, size_t n, long from, long to) {
    float most = loudest(p, n);
    long best = 0, best_end = 0, run = 0;
    for (long at = from / STEP; at < to / STEP && (size_t)at * STEP < n; at++) {
        run = loud(p + at * STEP, MIN((size_t)STEP, n - (size_t)at * STEP)) < most * QUIET ? run + 1 : 0;
        if (run > best) { best = run; best_end = at + 1; }
    }
    return best >= 8 ? (2 * best_end - best) / 2 * STEP : NONE;
}

// Its quietest moment there.
static long quietest(const float *p, size_t n, size_t from, size_t to) {
    from = MIN(from, n), to = MIN(to, n);
    size_t best = from;
    float least = INFINITY;
    for (size_t at = from; at < to; at += 160) {
        size_t a = at > 160 ? at - 160 : 0, b = MIN(at + 160, n);
        float x = loud(p + a, b - a);
        if (x < least) { least = x; best = at; }
    }
    return (long)best;
}

// What the phrase's own model hears in it, nil when it can't: then it's been said why.
static NSString *recognise(Listening *l, const float *p, size_t n) {
    if (!n) return @"";
    pthread_mutex_lock(&g_reading);
    NSString *why = load_offline(l.input), *t = why ? nil : offline(p, n);
    pthread_mutex_unlock(&g_reading);
    if (why) fail(l, l->to, why);
    return t;
}

// The message sent there has this, and all that it's to have. What comes is the next one's.
static void given(NSString *text) {
    say(g_to, @"said", text);
    if (!g_nexts.count) return;
    say(g_to, @"done", nil);
    g_to = g_nexts[0].longLongValue;
    [g_nexts removeObjectAtIndex:0];
    [g_sends removeObjectAtIndex:0];
}

#ifdef TINYASR
static tinyasr_models *g_tiny;
static tinyasr_session *g_live;
static NSMutableArray *g_fixed;
static NSArray *g_open;
static double g_until;

static NSString *tiny_start(void) {
    char error[512] = {0};
    if (!g_tiny) g_tiny = tinyasr_load_file(C(at(@"tinyasr", @"en-ru-uk.tzf")), C(at(@"tinyasr", @"silero_vad.onnx")), error, sizeof error);
    if (!g_tiny) return @(error);
    g_live = tinyasr_session_new(g_tiny, "en", NULL, 0, 0, error, sizeof error);
    g_fixed = [NSMutableArray array];
    g_open = @[];
    g_until = -1;
    return g_live ? nil : @(error);
}

// A live pass can revise even the number of words. Keep a send's place in seconds.
static void tiny_hear(Listening *l, const float *p, size_t n, Piece x, size_t ahead) {
    if (x == ONWARD) { [g_cuts addObject:@(g_heard + ahead)]; return; }
    if (!g_live) {
        NSString *why = tiny_start();
        if (why) return fail(l, g_to, why);
    }
    g_heard += n;
    bool end = x == END;
    const char *json = end ? tinyasr_session_finish(g_live) : tinyasr_session_push(g_live, p, n);
    NSArray *events = [NSJSONSerialization JSONObjectWithData:[NSData dataWithBytes:json length:strlen(json)] options:0 error:nil];
    for (NSDictionary *event in events) {
        if ([event[@"type"] isEqual:@"commit"]) { [g_fixed addObjectsFromArray:event[@"words"]]; g_open = @[]; }
        if ([event[@"type"] isEqual:@"partial"]) g_open = [event[@"open"] arrayByAddingObjectsFromArray:event[@"tail"]];
    }
    if (!end && !events.count && !g_cuts.count) return;
    NSArray *all = end ? g_fixed : [g_fixed arrayByAddingObjectsFromArray:g_open];
    NSUInteger i = 0;
    while (i < all.count && [all[i][@"start"] doubleValue] <= g_until) i++;
    while (g_cuts.count) {
        size_t cut = g_cuts[0].unsignedLongValue;
        if (!end && g_heard < cut + KNOWN) return;
        g_until = (double)cut / RATE;
        NSUInteger from = i;
        while (i < all.count && [all[i][@"start"] doubleValue] <= g_until) i++;
        given([[[all subarrayWithRange:NSMakeRange(from, i - from)] valueForKey:@"text"] componentsJoinedByString:@" "]);
        [g_cuts removeObjectAtIndex:0];
        g_partial = nil;
    }
    NSString *t = [[[all subarrayWithRange:NSMakeRange(i, all.count - i)] valueForKey:@"text"] componentsJoinedByString:@" "];
    if (end) {
        given(t);
        tinyasr_session_free(g_live);
        g_live = NULL;
        phrase_begins();
    } else if (t.length && ![t isEqual:g_partial]) {
        g_partial = t;
        say(g_to, @"partial", t);
    }
}
#endif

// Its recording up to there goes with the message, as heard, or as it's written already.
static bool part(Listening *l, size_t at, NSString *text) {
    size_t n = g_audio.length / sizeof(float);
    at = MIN(at, n);
    g_most = MAX(g_most, loudest(g_audio.bytes, n));
    if (!text) text = recognise(l, g_audio.bytes, at);
    if (!text) return false;
    [g_audio replaceBytesInRange:NSMakeRange(0, at * sizeof(float)) withBytes:NULL length:0];
    g_gone += at;
    g_captioned = 0;
    given(text);
    return true;
}

static size_t less(size_t a, size_t b) { return a > b ? a - b : 0; }

// `ahead`: how much sound there was at a send that hasn't come here yet.
static void decode(Listening *l, NSData *sound, Piece x, int64_t next, size_t ahead, bool last) {
    if (x == ROUTE) { g_to = next; return; }
    const float *p = sound.bytes;
    size_t n = sound.length / sizeof(float);
    bool over = x == END, streams = [l.input isEqual:@"streaming"];
    if (x == ONWARD) { [g_sends addObject:@(g_gone + g_audio.length / sizeof(float) + ahead)]; [g_nexts addObject:@(next)]; }
#ifdef TINYASR
    if ([l.input isEqual:@"tinyasr"]) return tiny_hear(l, p, n, x, ahead);
#endif
    if (!streams) [g_audio appendData:sound];
    NSArray<Words *> *heard = g_online ? captions(p, n, x, ahead) : @[];
    if (streams) {
        for (Words *w in heard) if (w->final) given(w.text); else say(g_to, @"partial", w.text);
        return;
    }
    if (!g_online) while (g_sends.count) {
        // (from the recording's start as it is now: a press soon after another may be in what's gone)
        size_t all = g_audio.length / sizeof(float), cut = less(g_sends[0].unsignedLongValue, g_gone);
        if (!over && all < cut + AROUND) break;
        if (!part(l, (size_t)quietest(g_audio.bytes, all, less(cut, 1600), cut + AROUND), nil)) return;
    }
    // (its captions say which words are whose. A recording parted in a silence is heard as ever; one that would be parted in running speech isn't, a
    // word at such an edge being misheard: its phrase is given as captioned)
    NSUInteger at = 0;
    for (; g_sends.count && at < heard.count && heard[at]->final; at++) {
        Words *w = heard[at];
        if (!w.text.length) { given(@""); continue; }
        size_t all = g_audio.length / sizeof(float), cut = less(g_sends[0].unsignedLongValue, g_gone);
        long from = w->last == NONE ? 0 : (long)less((size_t)w->last, g_gone), to = w->next == NONE ? NONE : (long)less((size_t)w->next, g_gone), here;
        if (to == NONE) { here = over ? (long)all : silence(g_audio.bytes, all, MAX((long)cut, from), (long)all); if (here == NONE) here = (long)all; }
        else here = silence(g_audio.bytes, all, MAX((long)less(cut, 4800), from), to + 1600);
        if (here == NONE) g_as_captioned = true;
        if (!part(l, (size_t)(here == NONE ? to : here), g_as_captioned ? w.text : nil)) return;
    }
    size_t all = g_audio.length / sizeof(float);
    if (over) {
        NSString *t;
        if (g_as_captioned && at < heard.count) t = heard[at].text;
        // (nothing said since the last: a recogniser given a silence makes words up)
        else if (loudest(g_audio.bytes, all) < g_most * QUIET) t = @"";
        else t = recognise(l, g_audio.bytes, all);
        if (!t) return;
        say(g_to, @"said", t);
        phrase_begins();
    } else if (g_sends.count) {
        // (its captions are of both messages till they're parted)
    } else if (g_online) {
        for (; at < heard.count; at++) if (!heard[at]->final) say(g_to, @"partial", heard[at].text);
    } else if (!transducer_of(l.input) && all >= g_captioned + RATE && last) {
        // (captions by Whisper itself, where there's nothing quicker: once a second, when it isn't behind)
        g_captioned = all;
        NSString *t = recognise(l, g_audio.bytes, all);
        if (t.length) say(g_to, @"partial", t);
    }
}

static void hear(Listening *l, NSData *sound, Piece x, int64_t next) {
    size_t ahead = x == ONWARD ? l->pending.length / sizeof(float) : 0;
    atomic_fetch_add(&g_waiting, 1);
    dispatch_async(decoder(), ^{ @autoreleasepool {
        bool last = atomic_fetch_sub(&g_waiting, 1) == 1;
        if (!atomic_load(&l->over)) decode(l, sound, x, next, ahead, last);
    } });
}

static Listening *g_on;

static void take(Listening *l, NSData *pcm) {
    const int16_t *p = pcm.bytes;
    size_t n = pcm.length / 2;
    size_t was = l->pending.length;
    l->pending.length = was + n * sizeof(float);
    float *f = (float *)((uint8_t *)l->pending.mutableBytes + was);
    for (size_t i = 0; i < n; i++) f[i] = p[i] / 32768.0f;
    size_t used = 0, whole = l->pending.length / sizeof(float);
    for (; whole - used >= WINDOW; used += WINDOW) {
        const float *w = (const float *)l->pending.bytes + used;
        SherpaOnnxVoiceActivityDetectorAcceptWaveform(l->vad, w, WINDOW);
        [l->before appendBytes:w length:WINDOW * sizeof(float)];
        bool ended = !SherpaOnnxVoiceActivityDetectorEmpty(l->vad);
        if (!l->speaking && (ended || SherpaOnnxVoiceActivityDetectorDetected(l->vad))) { l->speaking = true; say(l->to, @"onset", nil); }
        if (l->speaking) { hear(l, [l->before copy], SOUND, 0); l->before.length = 0; }
        else if (l->before.length > BEFORE * sizeof(float)) [l->before replaceBytesInRange:NSMakeRange(0, WINDOW * sizeof(float)) withBytes:NULL length:0];
        if (ended) { SherpaOnnxVoiceActivityDetectorPop(l->vad); hear(l, NSData.data, END, 0); l->speaking = false; }
    }
    [l->pending replaceBytesInRange:NSMakeRange(0, used * sizeof(float)) withBytes:NULL length:0];
}

// The phrase being said ends here, and none begins for this one any more.
static void cut(Listening *l) {
    if (l->speaking) { hear(l, [l->pending copy], SOUND, 0); hear(l, NSData.data, END, 0); }
    l->speaking = false;
    l->pending.length = l->before.length = 0;
    int64_t to = l->to;
    say(to, @"cut", nil);
    dispatch_async(decoder(), ^{ if (!atomic_load(&l->over)) say(to, @"done", nil); });
}

// What's been said by now is a message's, and it's heard on for the next. (Nothing said: what the detector's had so far may be a word's beginning, which
// is the next one's.)
static void onward(Listening *l, int64_t next) {
    int64_t to = l->to;
    say(to, @"cut", nil);
    l->to = next;
    if (l->speaking) say(next, @"onset", nil);
    hear(l, NSData.data, l->speaking ? ONWARD : ROUTE, next);
    if (!l->speaking) dispatch_async(decoder(), ^{ if (!atomic_load(&l->over)) say(to, @"done", nil); });
}

static NSString *begin(Listening *l, bool call) {
    if (!l->vad) {
        VadModelConfig c = { .sample_rate = RATE, .num_threads = 1, .provider = "cpu" };
        // (0.72 s of silence ends a phrase: schema/tokens dictation.pause. A call answers sooner, but with Whisper)
        c.silero_vad = (VadOne){ C(at(@"", @"silero_vad.onnx")), 0.6f, call && ![l.input isEqual:@"whisper"] ? 0.42f : 0.72f, 0.085f, WINDOW, 26.0f };
        l->vad = SherpaOnnxCreateVoiceActivityDetector(&c, 32.0f);
    }
    return l->vad ? nil : @"Could not load Silero";
}

static void asked(NSDictionary *d) {
    NSString *what = d[@"do"];
    if ([what isEqual:@"check"]) {
        // What isn't here of what was chosen: "" for nothing.
        NSString *input = d[@"input"] ?: @"", *voice = d[@"voice"] ?: @"";
        tell(@{ @"what": @"checked", @"text": missing(&input) ?: voice.length && !has_pocket(voice) ? SPEAKS : @"" });
    } else if ([what isEqual:@"say"] && g_on.voice) {
        speak(g_on->to, [d[@"turn"] longLongValue], d[@"text"] ?: @"", g_on.voice);
    } else if ([what isEqual:@"hush"]) {
        atomic_store(&g_turn, [d[@"turn"] longLongValue]);
    } else if ([what isEqual:@"dictate"] || [what isEqual:@"call"]) {
        bool call = [what isEqual:@"call"];
        Listening *l = [Listening new];
        l->to = [d[@"to"] longLongValue];
        l->pending = [NSMutableData data];
        l->before = [NSMutableData data];
        NSString *input = d[@"input"] ?: @"";
        NSString *why = missing(&input);
        l.input = input;
        l.voice = call ? d[@"voice"] : nil;
        if (!why && call && !has_pocket(l.voice)) why = SPEAKS;
        // (looked for before anything's recorded. The detector's nobody's choice)
        if (why) return tell(@{ @"to": @(l->to), @"what": @"missing", @"text": why, @"picked": @(why != DETECTOR) });
        why = begin(l, call);
        if (why) return say(l->to, @"failed", why);
        if (call) {
            atomic_store(&g_turn, 0);
            speak(l->to, 0, @"", l.voice);
        }
        int64_t first = l->to;
        g_on = l;
        say(l->to, @"open", nil);
        // (read while the microphone starts and the first words are said)
        dispatch_async(decoder(), ^{ @autoreleasepool {
            phrase_begins();
            g_to = first;
#ifdef TINYASR
            tinyasr_session_free(g_live);
            g_live = NULL;
            if ([l.input isEqual:@"tinyasr"]) {
                NSString *bad = tiny_start();
                if (bad) fail(l, first, bad);
                return;
            }
#endif
            NSString *bad = has_transducer(STREAMING) ? load_online() : nil;
            if (bad && [l.input isEqual:@"streaming"]) fail(l, l->to, bad);
        } });
        if ([l.input isEqual:@"streaming"] || [l.input isEqual:@"tinyasr"]) return;
        // (beside the captions, not before them: Parakeet takes a second or more, many on a busy computer. That it can't be read is said at once, not as
        // the first phrase ends)
        tell(@{ @"what": @"loading", @"on": @YES });
        dispatch_async(reader(), ^{ @autoreleasepool {
            pthread_mutex_lock(&g_reading);
            NSString *bad = load_offline(l.input);
            pthread_mutex_unlock(&g_reading);
            tell(@{ @"what": @"loading", @"on": @NO });
            if (bad) fail(l, l->to, bad);
        } });
    } else if ([what isEqual:@"route"] && g_on) {
        cut(g_on);
        SherpaOnnxVoiceActivityDetectorReset(g_on->vad);
        g_on->to = [d[@"to"] longLongValue];
        hear(g_on, NSData.data, ROUTE, g_on->to);
    } else if ([what isEqual:@"onward"] && g_on) {
        onward(g_on, [d[@"to"] longLongValue]);
    } else if ([what isEqual:@"stop"] && g_on) {
        cut(g_on);
        g_on = nil;
    }
}

static bool get(void *p, size_t n) { return n == 0 || fread(p, 1, n, stdin) == n; }

int main(void) {
    for (;;) @autoreleasepool {
        uint8_t head[5];
        if (!get(head, 5)) break;
        size_t n = head[1] | head[2] << 8 | head[3] << 16 | (size_t)head[4] << 24;
        if (n > 1 << 24) break;
        NSMutableData *body = [NSMutableData dataWithLength:n];
        if (!get(body.mutableBytes, n)) break;
        if (head[0] == 'A') { if (g_on && !atomic_load(&g_on->over)) take(g_on, body); }
        else {
            NSDictionary *d = [NSJSONSerialization JSONObjectWithData:body options:0 error:nil];
            if ([d isKindOfClass:NSDictionary.class]) asked(d);
        }
    }
    // (nobody's left to tell: whatever a model's in the middle of is let go)
    _exit(0);
}
