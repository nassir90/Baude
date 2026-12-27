// Stands in for sherpa-onnx behind baude-speech (desktop/speech/speech.m) in test/speech_helper.py: no model, no sound of anybody's.
// A word is 0.2 s of one loudness: 0.10 is "w0", 0.11 "w1" and so on. The streaming one says a word 0.4 s after it began, in pieces of 0.48 s; the other
// writes them capitalised, and one it's given only a part of as "BROKEN". FAKE_READS is how long the other takes to be read, in seconds, FAKE_UNREAD
// that it can't be.
#include "../../desktop/speech/sherpa.h"
#include <math.h>
#include <stdbool.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#define RATE 16000
struct Vad { bool speaking, ended; float least; int still; };
struct OnlineStream { float *p; int n, read; bool over; };
struct OfflineStream { float *p; int n; };

const Vad *SherpaOnnxCreateVoiceActivityDetector(const VadModelConfig *c, float s) { (void)s; Vad *v = calloc(1, sizeof *v); v->least = c->silero_vad.min_silence_duration; return v; }
void SherpaOnnxDestroyVoiceActivityDetector(const Vad *v) { free((void *)v); }
void SherpaOnnxVoiceActivityDetectorAcceptWaveform(const Vad *cv, const float *p, int32_t n) {
    Vad *v = (Vad *)cv;
    bool loud = false;
    for (int i = 0; i < n; i++) loud |= p[i] > 0.05f;
    if (loud) { v->speaking = true; v->still = 0; } else if (v->speaking && (v->still += n) >= v->least * RATE) { v->speaking = false; v->ended = true; }
}
int32_t SherpaOnnxVoiceActivityDetectorEmpty(const Vad *v) { return !v->ended; }
int32_t SherpaOnnxVoiceActivityDetectorDetected(const Vad *v) { return v->speaking; }
void SherpaOnnxVoiceActivityDetectorPop(const Vad *v) { ((Vad *)v)->ended = false; }
void SherpaOnnxVoiceActivityDetectorReset(const Vad *v) { ((Vad *)v)->speaking = ((Vad *)v)->ended = false; ((Vad *)v)->still = 0; }

static int word_at(float x) { return x > 0.05f ? (int)lroundf(x * 100) - 10 : -1; }
static void add(float **to, int *n, const float *p, int k) { *to = realloc(*to, (size_t)(*n + k) * sizeof(float)); memcpy(*to + *n, p, (size_t)k * sizeof(float)); *n += k; }

const Online *SherpaOnnxCreateOnlineRecognizer(const OnlineRecognizerConfig *c) { (void)c; return malloc(1); }
const OnlineStream *SherpaOnnxCreateOnlineStream(const Online *o) { (void)o; return calloc(1, sizeof(OnlineStream)); }
void SherpaOnnxDestroyOnlineStream(const OnlineStream *s) { free(s->p); free((void *)s); }
void SherpaOnnxOnlineStreamAcceptWaveform(const OnlineStream *s, int32_t rate, const float *p, int32_t n) { (void)rate; OnlineStream *o = (OnlineStream *)s; add(&o->p, &o->n, p, n); }
int32_t SherpaOnnxIsOnlineStreamReady(const Online *o, const OnlineStream *s) { (void)o; return s->n - s->read >= 7680; }
void SherpaOnnxDecodeOnlineStream(const Online *o, const OnlineStream *s) { (void)o; ((OnlineStream *)s)->read += 7680; }
void SherpaOnnxOnlineStreamInputFinished(const OnlineStream *s) { ((OnlineStream *)s)->over = true; }
void SherpaOnnxDestroyOnlineStreamResultJson(const char *j) { free((void *)j); }
const char *SherpaOnnxGetOnlineStreamResultAsJson(const Online *o, const OnlineStream *s) {
    (void)o;
    char text[4096] = "", tokens[4096] = "", times[4096] = "";
    int was = -1;
    for (int i = 0; i < s->read; i++) {
        int w = word_at(s->p[i]);
        if (w != was && w >= 0 && i + 0.4 * RATE <= s->read) {
            char one[32];
            snprintf(one, sizeof one, "%sw%d", *text ? " " : "", w); strcat(text, one);
            // (in two pieces, as a word is)
            snprintf(one, sizeof one, "%s\" w\",\"%d\"", *tokens ? "," : "", w); strcat(tokens, one);
            snprintf(one, sizeof one, "%s%.3f,%.3f", *times ? "," : "", (double)i / RATE + 0.4, (double)i / RATE + 0.45); strcat(times, one);
        }
        was = w;
    }
    char *out = malloc(13000);
    snprintf(out, 13000, "{\"text\":\"%s\",\"tokens\":[%s],\"timestamps\":[%s]}", text, tokens, times);
    return out;
}

const Offline *SherpaOnnxCreateOfflineRecognizer(const OfflineRecognizerConfig *c) {
    (void)c;
    const char *s = getenv("FAKE_READS");
    if (s) usleep((useconds_t)(atof(s) * 1e6));
    return getenv("FAKE_UNREAD") ? NULL : malloc(1);
}
void SherpaOnnxDestroyOfflineRecognizer(const Offline *o) { free((void *)o); }
const OfflineStream *SherpaOnnxCreateOfflineStream(const Offline *o) { (void)o; return calloc(1, sizeof(OfflineStream)); }
void SherpaOnnxDestroyOfflineStream(const OfflineStream *s) { free(s->p); free((void *)s); }
void SherpaOnnxAcceptWaveformOffline(const OfflineStream *s, int32_t rate, const float *p, int32_t n) { (void)rate; OfflineStream *o = (OfflineStream *)s; add(&o->p, &o->n, p, n); }
void SherpaOnnxOfflineStreamSetOption(const OfflineStream *s, const char *k, const char *v) { (void)s; (void)k; (void)v; }
void SherpaOnnxDecodeOfflineStream(const Offline *o, const OfflineStream *s) { (void)o; (void)s; }
void SherpaOnnxDestroyOfflineStreamResultJson(const char *j) { free((void *)j); }
const char *SherpaOnnxGetOfflineStreamResultAsJson(const OfflineStream *s) {
    char *out = malloc(8192), one[32];
    strcpy(out, "{\"text\":\"");
    bool any = false;
    for (int i = 0; i < s->n;) {
        int w = word_at(s->p[i]), from = i;
        while (i < s->n && word_at(s->p[i]) == w) i++;
        if (w < 0) continue;
        if (i - from < 0.19 * RATE) snprintf(one, sizeof one, "%sBROKEN", any ? " " : ""); else snprintf(one, sizeof one, "%sW%d", any ? " " : "", w);
        strcat(out, one);
        any = true;
    }
    strcat(out, any ? ".\"}" : "[BLANK_AUDIO]\"}");
    return out;
}

const Tts *SherpaOnnxCreateOfflineTts(const OfflineTtsConfig *c) { (void)c; return malloc(1); }
int32_t SherpaOnnxOfflineTtsSampleRate(const Tts *t) { (void)t; return 24000; }
const Generated *SherpaOnnxOfflineTtsGenerateWithConfig(const Tts *t, const char *text, const GenerationConfig *c, int32_t (*each)(const float *, int32_t, float, void *), void *arg) {
    (void)t; (void)text; (void)c;
    static const float still[2400];
    each(still, 2400, 1, arg);
    return NULL;
}
void SherpaOnnxDestroyOfflineTtsGeneratedAudio(const Generated *g) { (void)g; }
const Wave *SherpaOnnxReadWave(const char *path) { (void)path; static const float still[1]; static const Wave w = { still, 24000, 1 }; return &w; }
