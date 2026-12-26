// baude-speech: hears words in the sound it's given, with models on this computer (views/voice/README.md has its lines). It opens no
// microphone, no file but its models, and no connection, and ends when the app that started it does: its input closes.
#import <Foundation/Foundation.h>
#include <stdatomic.h>
#include <sys/stat.h>
#include <unistd.h>
#include "sherpa.h"

#define RATE 16000
#define WINDOW 512
// About half a second from before speech is noticed, so its first letter is heard.
#define BEFORE 8192

static NSString *const STREAMING = @"sherpa-onnx-nemo-streaming-fast-conformer-transducer-en-480ms-int8";
static NSString *const PARAKEET2 = @"sherpa-onnx-nemo-parakeet-tdt-0.6b-v2-int8";
static NSString *const PARAKEET3 = @"sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8";
static NSString *const WHISPER = @"sherpa-onnx-whisper-base.en";
static NSString *const POCKET = @"sherpa-onnx-pocket-tts-int8-2026-01-26";
static NSString *const MISSING = @"Install local speech models in Settings \u2192 Dependencies \u2192 Voice";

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

// Why this one can't hear, or nil. `input` "" is made the one it hears with when nobody's chosen.
static NSString *missing(NSString **input) {
    if (!(*input).length) *input = has_transducer(STREAMING) ? @"streaming" : @"whisper";
    if (!there(@"", @[ @"silero_vad.onnx" ])) return MISSING;
    if ([*input isEqual:@"streaming"]) return has_transducer(STREAMING) ? nil : MISSING;
    if ([*input isEqual:@"whisper"]) return has_whisper() ? nil : MISSING;
    NSString *t = transducer_of(*input);
    if (t) return has_transducer(t) ? nil : MISSING;
    return [NSString stringWithFormat:@"Nothing here hears with %@", *input];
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
static const Offline *g_offline;
static NSString *g_offline_is;
static NSString *g_partial;
static NSMutableData *g_audio;
static size_t g_captioned;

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

static NSString *text_of(const char *json, void (*done)(const char *)) {
    if (!json) return @"";
    NSDictionary *d = [NSJSONSerialization JSONObjectWithData:[NSData dataWithBytes:json length:strlen(json)] options:0 error:nil];
    done(json);
    NSString *t = [d isKindOfClass:NSDictionary.class] && [d[@"text"] isKindOfClass:NSString.class] ? d[@"text"] : @"";
    return [t stringByTrimmingCharactersInSet:NSCharacterSet.whitespaceAndNewlineCharacterSet];
}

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
        [parts addObject:text_of(SherpaOnnxGetOfflineStreamResultAsJson(s), SherpaOnnxDestroyOfflineStreamResultJson)];
        SherpaOnnxDestroyOfflineStream(s);
    }
    NSString *t = [parts componentsJoinedByString:@" "];
    // ([MUSIC], [BLANK_AUDIO]: nobody said that)
    return [t hasPrefix:@"["] ? @"" : t;
}

// What the streaming one has so far; at the phrase's end, all of it.
static NSString *stream(const float *p, size_t n, bool over) {
    if (n) SherpaOnnxOnlineStreamAcceptWaveform(g_stream, RATE, p, (int32_t)n);
    if (over) {
        static const float still[8000];
        SherpaOnnxOnlineStreamAcceptWaveform(g_stream, RATE, still, 8000);
        SherpaOnnxOnlineStreamInputFinished(g_stream);
    }
    if (!over && !SherpaOnnxIsOnlineStreamReady(g_online, g_stream)) return nil;
    while (SherpaOnnxIsOnlineStreamReady(g_online, g_stream)) SherpaOnnxDecodeOnlineStream(g_online, g_stream);
    NSString *t = text_of(SherpaOnnxGetOnlineStreamResultAsJson(g_online, g_stream), SherpaOnnxDestroyOnlineStreamResultJson);
    if (over) { SherpaOnnxDestroyOnlineStream(g_stream); g_stream = SherpaOnnxCreateOnlineStream(g_online); }
    return t;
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

static void hear(Listening *l, NSData *sound, bool over) {
    int64_t to = l->to;
    atomic_fetch_add(&g_waiting, 1);
    dispatch_async(decoder(), ^{ @autoreleasepool {
        bool last = atomic_fetch_sub(&g_waiting, 1) == 1;
        if (atomic_load(&l->over)) return;
        const float *p = sound.bytes;
        size_t n = sound.length / sizeof(float);
        bool streams = [l.input isEqual:@"streaming"];
        if (!streams) { if (!g_audio) g_audio = [NSMutableData data]; [g_audio appendData:sound]; }
        NSString *t = nil;
        if (g_online) {
            t = stream(p, n, over);
            if (!over) {
                if (t.length && ![t isEqual:g_partial]) { g_partial = t; say(to, @"partial", t); }
                return;
            }
        }
        size_t all = g_audio.length / sizeof(float);
        if (!streams) {
            // (captions by Whisper itself, where there's nothing quicker: once a second, when it isn't behind)
            if (!over && (transducer_of(l.input) || all < g_captioned + RATE || !last)) return;
            g_captioned = all;
            NSString *why = load_offline(l.input);
            if (why) return fail(l, to, why);
            t = offline(g_audio.bytes, all);
        }
        if (over) { g_partial = nil; g_captioned = 0; g_audio.length = 0; say(to, @"said", t ?: @""); }
        else if (t.length) say(to, @"partial", t);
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
        if (l->speaking) { hear(l, [l->before copy], false); l->before.length = 0; }
        else if (l->before.length > BEFORE * sizeof(float)) [l->before replaceBytesInRange:NSMakeRange(0, WINDOW * sizeof(float)) withBytes:NULL length:0];
        if (ended) { SherpaOnnxVoiceActivityDetectorPop(l->vad); hear(l, NSData.data, true); l->speaking = false; }
    }
    [l->pending replaceBytesInRange:NSMakeRange(0, used * sizeof(float)) withBytes:NULL length:0];
}

// The phrase being said ends here, and none begins for this one any more.
static void cut(Listening *l) {
    if (l->speaking) { hear(l, [l->pending copy], false); hear(l, NSData.data, true); }
    l->speaking = false;
    l->pending.length = l->before.length = 0;
    int64_t to = l->to;
    say(to, @"cut", nil);
    dispatch_async(decoder(), ^{ if (!atomic_load(&l->over)) say(to, @"done", nil); });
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
        tell(@{ @"what": @"checked", @"text": missing(&input) ?: voice.length && !has_pocket(voice) ? MISSING : @"" });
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
        if (!why && call && !has_pocket(l.voice)) why = MISSING;
        if (!why) why = begin(l, call);
        if (why) return say(l->to, @"failed", why);
        if (call) {
            atomic_store(&g_turn, 0);
            speak(l->to, 0, @"", l.voice);
        }
        g_on = l;
        say(l->to, @"open", nil);
        // (read while the microphone starts and the first words are said)
        dispatch_async(decoder(), ^{ @autoreleasepool {
            g_audio.length = 0;
            g_captioned = 0;
            g_partial = nil;
            NSString *bad = has_transducer(STREAMING) ? load_online() : nil;
            if (bad && ![l.input isEqual:@"streaming"]) bad = nil;
            if (!bad && transducer_of(l.input)) bad = load_offline(l.input);
            if (bad) fail(l, l->to, bad);
        } });
    } else if ([what isEqual:@"route"] && g_on) {
        cut(g_on);
        SherpaOnnxVoiceActivityDetectorReset(g_on->vad);
        g_on->to = [d[@"to"] longLongValue];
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
