// Playing sound, and the microphone (../native/more.m): through PulseAudio's own simple calls, which PipeWire answers too, found when they're first wanted.
// A whole file is read by libsndfile (wav, flac, ogg, opus, mp3). In a test nothing's heard and no microphone's opened: sound goes by at its own pace, unless
// the test brought a server of its own (BAUDE_SOUND).
#include "native.h"
#include <dlfcn.h>
#include <errno.h>
#include <math.h>
#include <pthread.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>

typedef struct { int format; uint32_t rate; uint8_t channels; } Spec;                       // pa_sample_spec; 3: 16 bits, little end first
typedef struct { uint32_t most, target, before, least, part; } Attr;                        // pa_buffer_attr
static struct {
    void *(*open)(const char *, const char *, int, const char *, const char *, const Spec *, const void *, const Attr *, int *);
    void (*close)(void *);
    int (*write)(void *, const void *, size_t, int *), (*read)(void *, void *, size_t, int *), (*drain)(void *, int *), (*flush)(void *, int *);
    uint64_t (*latency)(void *, int *);
    const char *(*why)(int);
} pa;
typedef struct { int64_t frames; int rate, channels, format, sections, seekable; } Info;    // SF_INFO
static struct {
    void *(*open)(const char *, int, Info *), *(*open_fd)(int, int, Info *, int);
    int64_t (*read)(void *, short *, int64_t);
    int (*close)(void *);
    const char *(*why)(void *);
} sf;
static pthread_once_t g_once = PTHREAD_ONCE_INIT;
static void finds(void) {
    void *l = dlopen("libpulse-simple.so.0", RTLD_NOW | RTLD_LOCAL), *m = dlopen("libpulse.so.0", RTLD_NOW | RTLD_LOCAL), *s = dlopen("libsndfile.so.1", RTLD_NOW | RTLD_LOCAL);
#define GET(l, f, name) if (l) *(void **)&f = dlsym(l, name)
    GET(l, pa.open, "pa_simple_new"); GET(l, pa.close, "pa_simple_free"); GET(l, pa.write, "pa_simple_write"); GET(l, pa.read, "pa_simple_read");
    GET(l, pa.drain, "pa_simple_drain"); GET(l, pa.flush, "pa_simple_flush"); GET(l, pa.latency, "pa_simple_get_latency"); GET(m, pa.why, "pa_strerror");
    GET(s, sf.open, "sf_open"); GET(s, sf.open_fd, "sf_open_fd"); GET(s, sf.read, "sf_readf_short"); GET(s, sf.close, "sf_close"); GET(s, sf.why, "sf_strerror");
}
static bool pretends(void) { return (g_headless || g_quiet) && !getenv("BAUDE_SOUND"); }
static double clock_now(void) { struct timespec t; clock_gettime(CLOCK_MONOTONIC, &t); return (double)t.tv_sec + (double)t.tv_nsec / 1e9; }

// ---- A way out, or in: the server's, or only its pace

typedef struct { void *to; double rate, at; int channels; } Way;
static const char *way_open(Way *w, bool in, double rate, int channels) {
    *w = (Way){ .rate = rate, .channels = channels, .at = clock_now() };
    if (pretends()) return NULL;
    pthread_once(&g_once, finds);
    if (!pa.open || !pa.close || !pa.write || !pa.read || !pa.drain || !pa.flush || !pa.latency) return "there's no PulseAudio here (libpulse)";
    Spec s = { 3, (uint32_t)rate, (uint8_t)channels };
    uint32_t bytes = (uint32_t)(rate * 0.04) * 2 * (uint32_t)channels;
    Attr a = { UINT32_MAX, bytes * 3, UINT32_MAX, UINT32_MAX, bytes };
    int bad = 0;
    w->to = pa.open(NULL, app_name(), in ? 2 : 1, NULL, in ? "Microphone" : "Sound", &s, NULL, &a, &bad);
    return w->to ? NULL : pa.why ? pa.why(bad) : "no sound here";
}
static void naps(double s) { if (s > 0) nanosleep(&(struct timespec){ (time_t)s, (long)((s - floor(s)) * 1e9) }, NULL); }
static bool way_put(Way *w, const int16_t *p, size_t frames) {
    int bad;
    if (w->to) return pa.write(w->to, p, frames * 2 * (size_t)w->channels, &bad) >= 0;
    // (a tenth of a second is taken ahead, as a server does)
    double now = clock_now();
    if (w->at < now) w->at = now;
    w->at += (double)frames / w->rate;
    naps(w->at - now - 0.1);
    return true;
}
static double way_ahead(Way *w) {
    int bad = 0;
    if (w->to) { uint64_t us = pa.latency(w->to, &bad); return bad || us > 5000000 ? 0 : (double)us / 1e6; }
    double left = w->at - clock_now();
    return left > 0 ? left : 0;
}
static void way_close(Way *w) { if (w->to) pa.close(w->to); w->to = NULL; }

// ---- Players: a thread each, for as long as it has something to play

typedef struct Player {
    struct Player *next;
    char *which;
    uint32_t window;
    double rate, speed;
    int channels;
    int16_t *pcm;
    size_t n, room, at;         // in frames: how much there is, how much there's room for, the next to go out
    bool whole, paused, ended, stopped, moved;
    pthread_cond_t more;
} Player;
static pthread_mutex_t g_mu = PTHREAD_MUTEX_INITIALIZER;
static Player *g_players;

static Player *player(const char *which) { for (Player *p = g_players; p; p = p->next) if (!strcmp(p->which, which)) return p; return NULL; }
// (told while it's held: what's said of one that's stopped is never said after another of its name has begun)
static void said(const char *op, Player *p, double at, bool on) {
    Text t = { 0 };
    puts_(&t, "{\"id\":");
    quote(&t, p->which);
    if (!strcmp(op, "playing")) putf(&t, ",\"at\":%.3f,\"length\":%.3f,\"on\":%s", at, (double)p->n / p->rate, on ? "true" : "false");
    puts_(&t, "}");
    tell(p->window, op, t.p);
    free(t.p);
}
static void gone(Player *p) {
    for (Player **at = &g_players; *at; at = &(*at)->next) if (*at == p) { *at = p->next; said("played", p, 0, false); break; }
    p->stopped = true;
    pthread_cond_signal(&p->more);
}

// Faster or slower at the same pitch: pieces of 30 ms laid over each other by half, each where it goes on best from the one before.
typedef struct { size_t piece, step, seek; float *tail; bool begun; } Pace;
static void pace_begin(Pace *c, double rate, int ch) {
    c->piece = (size_t)(rate * 0.03) & ~(size_t)1;
    c->step = c->piece / 2;
    c->seek = (size_t)(rate * 0.008);
    c->tail = calloc(c->step * (size_t)ch, sizeof(float));
    c->begun = false;
}
// `step` frames into `out`, from about `at`.
static void pace(Pace *c, const int16_t *pcm, size_t n, size_t at, int ch, int16_t *out) {
    size_t w = (size_t)ch, best = at;
#define S(i) ((i) < n * w ? pcm[i] : 0)
    if (c->begun) {
        double most = -1e300;
        for (size_t o = at > c->seek ? at - c->seek : 0; o <= at + c->seek; o += 2) {
            double sum = 0;
            for (size_t i = 0; i < c->step; i += 4) sum += (double)c->tail[i * w] * S((o + i) * w);
            if (sum > most) { most = sum; best = o; }
        }
    }
    for (size_t i = 0; i < c->step; i++) for (size_t k = 0; k < w; k++) {
        float up = c->begun ? (float)i / (float)c->step : 1, v = c->tail[i * w + k] * (1 - up) + S((best + i) * w + k) * up;
        out[i * w + k] = (int16_t)(v > 32767 ? 32767 : v < -32768 ? -32768 : v);
        c->tail[i * w + k] = S((best + c->step + i) * w + k);
    }
#undef S
    c->begun = true;
}

static void plays(void *arg) {
    Player *p = arg;
    Way w;
    Pace c;
    const char *why = way_open(&w, false, p->rate, p->channels);
    pace_begin(&c, p->rate, p->channels);
    size_t some = (size_t)(p->rate * 0.02);
    int16_t *out = malloc((some + c.step) * 2 * (size_t)p->channels);
    double told = 0;
    pthread_mutex_lock(&g_mu);
    while (!p->stopped && !why) {
        if (p->moved) { p->moved = false; c.begun = false; memset(c.tail, 0, c.step * (size_t)p->channels * sizeof(float)); if (w.to) { int bad; pa.flush(w.to, &bad); } w.at = 0; }
        if (p->whole && !p->paused && clock_now() - told > 0.25) {
            told = clock_now();
            double ahead = way_ahead(&w) * p->speed, at = (double)p->at / p->rate;
            said("playing", p, at > ahead ? at - ahead : 0, true);
        }
        if (p->paused || p->at >= p->n) {
            // (all of it has gone out: it's over once it's been heard)
            if (!p->paused && p->ended) {
                pthread_mutex_unlock(&g_mu);
                double left = way_ahead(&w);
                if (left > 0.02) naps(left < 0.05 ? left : 0.05); else if (w.to) { int bad; pa.drain(w.to, &bad); }
                pthread_mutex_lock(&g_mu);
                if (left <= 0.02 && !p->stopped && !p->moved && !p->paused && p->at >= p->n) gone(p);
                continue;
            }
            pthread_cond_wait(&p->more, &g_mu);
            continue;
        }
        size_t n;
        if (p->whole && fabs(p->speed - 1) > 0.01) {
            n = c.step;
            pace(&c, p->pcm, p->n, p->at, p->channels, out);
            p->at += (size_t)((double)c.step * p->speed);
            if (p->at > p->n) p->at = p->n;
        } else {
            n = p->n - p->at < some ? p->n - p->at : some;
            memcpy(out, p->pcm + p->at * (size_t)p->channels, n * 2 * (size_t)p->channels);
            p->at += n;
            c.begun = false;
            // (what's been said of a voice isn't kept)
            if (!p->whole && p->at > (size_t)p->rate * 4) { memmove(p->pcm, p->pcm + p->at * (size_t)p->channels, (p->n - p->at) * 2 * (size_t)p->channels); p->n -= p->at; p->at = 0; }
        }
        pthread_mutex_unlock(&g_mu);
        if (!way_put(&w, out, n)) why = "the sound stopped";
        pthread_mutex_lock(&g_mu);
    }
    if (why) { note("! sound: %s", why); if (!p->stopped) gone(p); }
    pthread_mutex_unlock(&g_mu);
    if (w.to) { int bad; pa.flush(w.to, &bad); }
    way_close(&w);
    pthread_cond_destroy(&p->more);
    free(c.tail); free(out); free(p->pcm); free(p->which); free(p);
}
static Player *begins(const char *which, uint32_t window, double rate, int channels) {
    Player *p = calloc(1, sizeof *p);
    *p = (Player){ .next = g_players, .which = strdup(which), .window = window, .rate = rate, .channels = channels, .speed = 1 };
    pthread_cond_init(&p->more, NULL);
    g_players = p;
    return p;
}
static void adds(Player *p, const int16_t *pcm, size_t frames) {
    size_t w = (size_t)p->channels;
    if (!frames) return;
    if (p->n + frames > p->room) { p->room = (p->n + frames) * 2; p->pcm = realloc(p->pcm, p->room * 2 * w); }
    memcpy(p->pcm + p->n * w, pcm, frames * 2 * w);
    p->n += frames;
}

// Raw sound, a piece at a time, each after the last.
void play_piece(const char *which, uint32_t window, double rate, const int16_t *pcm, size_t n, bool end) {
    pthread_mutex_lock(&g_mu);
    Player *p = player(which);
    bool fresh = !p;
    if (!p) p = begins(which, window, rate, 1);
    adds(p, pcm, n);
    if (end) p->ended = true;
    pthread_cond_signal(&p->more);
    pthread_mutex_unlock(&g_mu);
    if (fresh) away(plays, p);
}
void play_stop(const char *which) {
    pthread_mutex_lock(&g_mu);
    Player *p = player(which);
    if (p) gone(p);
    pthread_mutex_unlock(&g_mu);
}

// A file, or one's bytes, as sound. Why not, or NULL.
static const char *whole_of(const J *d, Player *to) {
    pthread_once(&g_once, finds);
    if (!sf.open || !sf.open_fd || !sf.read || !sf.close) return "there's nothing here to read sound with (libsndfile)";
    Info i = { 0 };
    void *f = NULL;
    FILE *tmp = NULL;
    if (*j_str(d, "file")) { char *at = full(j_str(d, "file")); f = sf.open(at, 0x10, &i); free(at); }
    else {
        const char *s = j_str(d, "sound");
        size_t n;
        uint8_t *p = unbase64(s, strlen(s), &n);
        if (p && n && (tmp = tmpfile())) { fwrite(p, 1, n, tmp); fflush(tmp); rewind(tmp); f = sf.open_fd(fileno(tmp), 0x10, &i, 0); }
        free(p);
    }
    if (!f || i.channels < 1 || i.channels > 8 || i.rate < 1000) {
        const char *why = !f && sf.why ? sf.why(NULL) : "it isn't sound";
        if (f) sf.close(f);
        if (tmp) fclose(tmp);
        return why;
    }
    to->rate = i.rate;
    to->channels = i.channels;
    int16_t part[4096 * 8];
    for (int64_t n; (n = sf.read(f, part, 4096)) > 0 && to->n < (size_t)i.rate * 4 * 3600;) adds(to, part, (size_t)n);
    sf.close(f);
    if (tmp) fclose(tmp);
    return to->n ? NULL : "it isn't sound";
}

typedef struct { uint32_t window; char *key; J *d; } Play;
static Queue *g_does;
static void does(void *arg) {
    Play *a = arg;
    const J *d = a->d;
    J *id = j_at(d, "id");
    char *which = !id ? strdup("") : id->kind == J_STR ? strdup(id->s) : strf("%.0f", id->n), *said_ = NULL;
    const char *why = NULL;
    if (j_on(d, "stop")) play_stop(which);
    else {
        bool fresh = *j_str(d, "file") || *j_str(d, "sound");
        Player got = { 0 }, *run = NULL;
        if (fresh) { play_stop(which); why = whole_of(d, &got); }
        pthread_mutex_lock(&g_mu);
        if (fresh && !why) {
            run = begins(which, a->window, got.rate, got.channels);
            run->pcm = got.pcm; run->n = got.n; run->room = got.room;
            run->whole = run->ended = true;
        } else free(got.pcm);
        Player *p = player(which);
        if (!why && p && p->whole) {
            if (j_at(d, "speed")) { double s = j_num(d, "speed"); p->speed = s < 0.25 ? 0.25 : s > 4 ? 4 : s; }
            if (j_at(d, "at")) { double at = j_num(d, "at") * p->rate; p->at = at < 0 ? 0 : at > (double)p->n ? p->n : (size_t)at; p->moved = true; }
            bool pause = j_on(d, "pause");
            if (pause != p->paused) p->moved = true;
            p->paused = pause;
            pthread_cond_signal(&p->more);
            said("playing", p, (double)p->at / p->rate, !pause);
            said_ = strf("{\"length\":%.3f}", (double)p->n / p->rate);
            pthread_mutex_unlock(&g_mu);
            if (run) away(plays, run);
        } else {
            pthread_mutex_unlock(&g_mu);
            const char *data = j_str(d, "pcm");
            size_t n = 0;
            uint8_t *pcm = why || !*data ? NULL : unbase64(data, strlen(data), &n);
            double rate = j_num(d, "rate");
            // (nothing to play, and no more to come: there's none to begin)
            if (!why && (n >= 2 || p)) play_piece(which, a->window, rate >= 1000 ? rate : 24000, (int16_t *)pcm, n / 2, j_on(d, "end"));
            free(pcm);
        }
    }
    if (why) refuse(a->window, a->key, why); else answer(a->window, a->key, said_);
    free(said_); free(which); free(a->key); json_free(a->d); free(a);
}
static Queue *order(void) {
    static pthread_mutex_t mu = PTHREAD_MUTEX_INITIALIZER;
    pthread_mutex_lock(&mu);
    if (!g_does) g_does = queue_new();
    pthread_mutex_unlock(&mu);
    return g_does;
}
// {id, file | sound | pcm, rate, at?, speed?, pause?, end?, stop?}. It keeps d.
void play(uint32_t window, const char *key, J *d) {
    Play *a = malloc(sizeof *a);
    *a = (Play){ window, strdup(key), d };
    queue_put(order(), does, a);
}

// ---- The microphone: 40 ms at a time to whoever has it

typedef struct Mic { double rate; void (*sound)(void *, const int16_t *, size_t); void (*ready)(void *, const char *); void (*over)(void *); void *of; atomic_bool off; atomic_int held; } Mic;
static pthread_mutex_t g_mic_mu = PTHREAD_MUTEX_INITIALIZER;
static Mic *g_mic;
static void mic_drop(Mic *m) { if (atomic_fetch_sub(&m->held, 1) == 1) { if (m->over) m->over(m->of); free(m); } }
static void listens(void *arg) {
    Mic *m = arg;
    size_t n = (size_t)(m->rate * 0.04), at = 0, had = 0;
    int16_t *b = calloc(n, 2), *own = NULL;
    Way w;
    const char *why = way_open(&w, true, m->rate, 1);
    if (!m->off && m->ready) m->ready(m->of, why);
    // A test's: the 16-bit sound in the file BAUDE_MIC names, then silence.
    const char *from = getenv("BAUDE_MIC");
    if (!why && !w.to && from && *from) { own = (int16_t *)read_all(from, 0, &had); had /= 2; }
    double next = clock_now();
    while (!why && !m->off) {
        int bad = 0;
        if (w.to) { if (pa.read(w.to, b, n * 2, &bad) < 0) { note("! microphone: %s", pa.why ? pa.why(bad) : ""); break; } }
        else {
            memset(b, 0, n * 2);
            if (at < had) memcpy(b, own + at, (had - at < n ? had - at : n) * 2);
            at += n;
            next += 0.04;
            naps(next - clock_now());
        }
        // (given while it's held: once mic_end has come back, nothing more is)
        pthread_mutex_lock(&g_mic_mu);
        if (!m->off) m->sound(m->of, b, n);
        pthread_mutex_unlock(&g_mic_mu);
    }
    way_close(&w);
    free(b); free(own);
    mic_drop(m);
}
void mic_end(void) {
    pthread_mutex_lock(&g_mic_mu);
    Mic *m = g_mic;
    g_mic = NULL;
    if (m) m->off = true;
    pthread_mutex_unlock(&g_mic_mu);
    if (m) mic_drop(m);
}
// `ready`: why it can't be heard, or NULL, once; `sound` from then on, both on the microphone's own thread; `over` once neither will be again.
void mic_give(double rate, void (*sound)(void *, const int16_t *, size_t), void (*ready)(void *, const char *), void (*over)(void *), void *of) {
    mic_end();
    Mic *m = calloc(1, sizeof *m);
    m->rate = rate; m->sound = sound; m->ready = ready; m->over = over; m->of = of;
    m->held = 2;
    pthread_mutex_lock(&g_mic_mu);
    g_mic = m;
    pthread_mutex_unlock(&g_mic_mu);
    away(listens, m);
}

typedef struct { uint32_t window; double rate; char *key; } Hears;
static void heard(void *of, const int16_t *pcm, size_t n) {
    Hears *h = of;
    char *b = base64(pcm, n * 2), *t = strf("{\"rate\":%.0f,\"pcm\":\"%s\"}", h->rate, b);
    tell(h->window, "sound", t);
    free(b); free(t);
}
static void ready(void *of, const char *why) { Hears *h = of; if (why) refuse(h->window, h->key, why); else answer(h->window, h->key, NULL); }
static void over(void *of) { Hears *h = of; free(h->key); free(h); }
void microphone(uint32_t window, const char *key, const J *d) {
    double rate = j_num(d, "rate");
    if (!j_on(d, "on")) { mic_end(); return answer(window, key, NULL); }
    Hears *h = malloc(sizeof *h);
    *h = (Hears){ window, rate >= 1000 ? rate : 16000, strdup(key) };
    mic_give(h->rate, heard, ready, over, h);
}
void sound_end(void) {
    mic_end();
    pthread_mutex_lock(&g_mu);
    while (g_players) gone(g_players);
    pthread_mutex_unlock(&g_mu);
}
