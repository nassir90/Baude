// Speech (../native/speech.m): the microphone's sound goes to baude-speech, a program beside this one that has the models, and what it hears comes back as lines
// (views/voice/README.md). It's started when it's first wanted and ended when nobody's spoken for a while. And a call through a host's Codex, which needs no
// models here: 48 kHz as Opus, by libopus.
#include "native.h"
#include <dlfcn.h>
#include <errno.h>
#include <fcntl.h>
#include <math.h>
#include <pthread.h>
#include <signal.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>

#define RATE 16000.0
// How long its models stay loaded after the last word, in seconds.
#define RESTS 90
// With this many seconds waiting to be heard, the next isn't made yet.
#define AHEAD 30.0
#define FRAMES 960

// All of what follows, and every byte to it, in order: a route falls between two pieces of sound.
static Queue *queue(void) {
    static Queue *q;
    static pthread_mutex_t mu = PTHREAD_MUTEX_INITIALIZER;
    pthread_mutex_lock(&mu);
    if (!q) q = queue_new();
    pthread_mutex_unlock(&mu);
    return q;
}
static pid_t g_pid;
static int g_in = -1;
// Which start of it is meant: what an ended one still had to say is nobody's.
static uint64_t g_nth, g_rest;
static bool g_on, g_open, g_muted, g_given;
// A call: what's read aloud in it, whose turn it is (one more each time the person speaks over it, or stops it), and till when there's sound.
static bool g_call, g_saying, g_speaking;
static int64_t g_turn;
static double g_until, g_plays;
typedef struct Say { struct Say *next; char *json; int64_t turn; } Say;
static Say *g_say;

static double clock_now(void) { struct timespec t; clock_gettime(CLOCK_MONOTONIC, &t); return (double)t.tv_sec + (double)t.tv_nsec / 1e9; }

typedef struct { double s; void (*f)(void *); void *arg; } Later;
static void waits(void *arg) {
    Later *l = arg;
    if (l->s > 0) nanosleep(&(struct timespec){ (time_t)l->s, (long)((l->s - floor(l->s)) * 1e9) }, NULL);
    queue_put(queue(), l->f, l->arg);
    free(l);
}
static void later(double s, void (*f)(void *), void *arg) { Later *l = malloc(sizeof *l); *l = (Later){ s, f, arg }; away(waits, l); }

static void says(const char *what, const char *more) { char *t = strf("{\"what\":\"%s\"%s}", what, more); tell(0, "speech", t); free(t); }
static void failed(const char *why) { Text t = { 0 }; puts_(&t, "{\"to\":0,\"what\":\"failed\",\"text\":"); quote(&t, why); puts_(&t, "}"); tell(0, "speech", t.p); free(t.p); }

static bool give(char kind, const void *d, size_t n) {
    if (g_in < 0) return false;
    uint8_t head[5] = { (uint8_t)kind, n & 255, n >> 8 & 255, n >> 16 & 255, n >> 24 & 255 };
    Text all = { 0 };
    put(&all, head, 5);
    put(&all, d, n);
    size_t done = 0;
    while (done < all.n) {
        ssize_t k = send(g_in, all.p + done, all.n - done, MSG_NOSIGNAL);
        if (k < 0 && errno == EINTR) continue;
        if (k <= 0) break;
        done += (size_t)k;
    }
    bool ok = done == all.n;
    free(all.p);
    return ok;
}
static void give_json(const char *json) { give('J', json, strlen(json)); }

// ---- What's read aloud

static void say_drop(void) { Say *s = g_say; g_say = s->next; free(s->json); free(s); }
static void say_next(void *none) {
    (void)none;
    static bool waiting;
    if (none) waiting = false;
    if (g_saying || !g_say) return;
    double left = g_until - clock_now() - AHEAD;
    if (left > 0) { if (!waiting) { waiting = true; later(left, say_next, &waiting); } return; }
    while (g_say && g_say->turn != g_turn) say_drop();
    if (!g_say) return;
    g_saying = true;
    give_json(g_say->json);
    say_drop();
}
// (each time it speaks is watched by itself: one that was cut short leaves a watch that's long yet, and that one is nobody's)
static uint64_t g_watch;
static void speaking(bool on) { if (g_speaking != on) { g_speaking = on; g_watch++; says("speaking", on ? ",\"on\":true" : ",\"on\":false"); } }
static void still_speaking(void *of) {
    if (!g_speaking || (uint64_t)(uintptr_t)of != g_watch) return;
    double left = g_until - clock_now();
    if (left <= 0) speaking(false); else later(left, still_speaking, of);
}
static void sounds_till(double at) {
    g_until = at;
    if (g_speaking) return;
    speaking(true);
    still_speaking((void *)(uintptr_t)g_watch);
}
static void hush(void) {
    g_turn++;
    while (g_say) say_drop();
    g_until = 0;
    char *t = strf("{\"do\":\"hush\",\"turn\":%lld}", (long long)g_turn);
    give_json(t);
    free(t);
    if (g_speaking) play_stop("speech");
    speaking(false);
}

// ---- The microphone's sound

typedef struct { uint64_t nth; size_t n; int16_t pcm[]; } Heard;
static void to_it(void *arg) {
    Heard *h = arg;
    if (g_on && g_open && h->nth == g_nth) {
        if (!g_given) { g_given = true; says("receiving", ",\"on\":true"); }
        if (g_muted) memset(h->pcm, 0, h->n * 2);
        give('A', h->pcm, h->n * 2);
    }
    free(h);
}
static Heard *copied(void *of, const int16_t *pcm, size_t n) {
    Heard *h = malloc(sizeof *h + n * 2);
    h->nth = (uint64_t)(uintptr_t)of;
    h->n = n;
    memcpy(h->pcm, pcm, n * 2);
    return h;
}
static void sound(void *of, const int16_t *pcm, size_t n) { queue_put(queue(), to_it, copied(of, pcm, n)); }
typedef struct { uint64_t nth; char *text; J *d; } Said;
static void no_mic(void *arg) {
    Said *s = arg;
    if (s->nth == g_nth && g_open) { g_on = g_open = g_call = false; failed(s->text); }
    free(s->text); free(s);
}
static void ready(void *of, const char *why) {
    if (!why) return;
    Said *s = malloc(sizeof *s);
    *s = (Said){ (uint64_t)(uintptr_t)of, strdup(why), NULL };
    queue_put(queue(), no_mic, s);
}

// ---- What it says

static void line(void *arg) {
    Said *s = arg;
    J *d = s->d;
    const char *what = j_str(d, "what");
    if (s->nth != g_nth) {}
    else if (!strcmp(what, "sound")) {
        if (g_call && (int64_t)j_num(d, "turn") == g_turn) {
            const char *data = j_str(d, "pcm");
            size_t n = 0;
            uint8_t *pcm = unbase64(data, strlen(data), &n);
            double rate = j_num(d, "rate"), now = clock_now();
            if (rate < 1000) rate = 24000;
            if (pcm && n >= 2) { play_piece("speech", 0, rate, (int16_t *)pcm, n / 2, false); sounds_till((g_until > now ? g_until : now) + (double)(n / 2) / rate); }
            free(pcm);
        }
    } else if (!strcmp(what, "spoke")) { g_saying = false; say_next(NULL); }
    else {
        // (spoken over: quiet at once, not once the app has heard of it. It counts the same: client/call.blood)
        if (g_call && !strcmp(what, "onset")) hush();
        if (!strcmp(what, "open")) {
            // (its models are there: only now is the microphone opened)
            if (g_on && !g_open) { g_open = true; mic_give(RATE, sound, ready, NULL, (void *)(uintptr_t)g_nth); }
        } else {
            if ((!strcmp(what, "failed") || !strcmp(what, "missing")) && g_on) { if (g_call) hush(); g_on = g_open = g_call = false; mic_end(); }
            tell(0, "speech", s->text);
        }
    }
    json_free(d); free(s->text); free(s);
}

// ---- Codex's call

typedef struct Opus Opus;
static struct {
    Opus *(*in_new)(int32_t, int, int, int *), *(*out_new)(int32_t, int, int *);
    int32_t (*pack)(Opus *, const int16_t *, int, uint8_t *, int32_t);
    int (*set)(Opus *, int, ...), (*open)(Opus *, const uint8_t *, int32_t, int16_t *, int, int);
    void (*in_end)(Opus *), (*out_end)(Opus *);
} op;
static Opus *g_pack, *g_unpack;
// (which call of Codex's: baude-speech's own starts aren't counted with them, for it may be resting meanwhile)
static uint64_t g_codex;
static Text g_part;
static bool opus_begins(void) {
    if (!op.in_new) {
        void *l = dlopen("libopus.so.0", RTLD_NOW | RTLD_LOCAL);
        if (!l) return false;
#define GET(f, name) *(void **)&op.f = dlsym(l, "opus_" name)
        GET(in_new, "encoder_create"); GET(out_new, "decoder_create"); GET(pack, "encode"); GET(set, "encoder_ctl"); GET(open, "decode"); GET(in_end, "encoder_destroy"); GET(out_end, "decoder_destroy");
    }
    if (!op.in_new || !op.out_new || !op.pack || !op.set || !op.open || !op.in_end || !op.out_end) return false;
    int bad = 0;
    // (2048: for speech; 4002: how many bits a second)
    g_pack = op.in_new(48000, 1, 2048, &bad);
    g_unpack = bad ? NULL : op.out_new(48000, 1, &bad);
    if (g_pack) op.set(g_pack, 4002, 32000);
    return g_pack && g_unpack && !bad;
}
static void opus_ends(void) {
    if (g_pack) op.in_end(g_pack);
    if (g_unpack) op.out_end(g_unpack);
    g_pack = g_unpack = NULL;
    free(g_part.p);
    g_part = (Text){ 0 };
}
static void codex_heard(void *arg) {
    Heard *h = arg;
    if (g_on && g_pack && h->nth == g_codex) {
        if (!g_given) { g_given = true; says("receiving", ",\"on\":true"); }
        if (g_muted) memset(h->pcm, 0, h->n * 2);
        put(&g_part, h->pcm, h->n * 2);
        size_t at = 0;
        for (; at + FRAMES * 2 <= g_part.n; at += FRAMES * 2) {
            uint8_t out[1275];
            int16_t in[FRAMES];
            memcpy(in, g_part.p + at, sizeof in);
            int32_t n = op.pack(g_pack, in, FRAMES, out, sizeof out);
            if (n <= 0) continue;
            char *b = base64(out, (size_t)n), *t = strf(",\"text\":\"%s\"", b);
            says("opus", t);
            free(b); free(t);
        }
        memmove(g_part.p, g_part.p + at, g_part.n - at);
        g_part.n -= at;
    }
    free(h);
}
static void codex_sound(void *of, const int16_t *pcm, size_t n) { queue_put(queue(), codex_heard, copied(of, pcm, n)); }
static void codex_no_mic(void *arg) {
    Said *s = arg;
    if (s->nth == g_codex && g_pack) { g_on = g_open = g_call = false; opus_ends(); failed(s->text); }
    free(s->text); free(s);
}
static void codex_ready(void *of, const char *why) {
    if (!why) return;
    Said *s = malloc(sizeof *s);
    *s = (Said){ (uint64_t)(uintptr_t)of, strdup(why), NULL };
    queue_put(queue(), codex_no_mic, s);
}
// The voice's, as it comes. More than 10 s of it waiting is a speaker that's stopped taking it: what's said now is heard next.
static void codex_plays(const int16_t *pcm, size_t n) {
    double now = clock_now();
    if (g_plays - now > 10) { play_stop("speech"); g_plays = now; }
    g_plays = (g_plays > now ? g_plays : now) + (double)n / 48000;
    play_piece("speech", 0, 48000, pcm, n, false);
}
static void codex_says(const char *data) {
    if (!g_unpack || !g_call) return;
    size_t n = 0;
    uint8_t *p = unbase64(data, strlen(data), &n);
    // (up to 120 ms in one)
    static int16_t pcm[FRAMES * 6];
    int got = p && n ? op.open(g_unpack, p, (int32_t)n, pcm, FRAMES * 6, 0) : 0;
    free(p);
    if (got <= 0) return;
    codex_plays(pcm, (size_t)got);
    // (silence comes too, between the words)
    bool loud = false;
    for (int i = 0; i < got && !loud; i++) loud = pcm[i] > 262 || pcm[i] < -262;
    if (loud) sounds_till(clock_now() + 0.35);
}
// Two notes: it's connected.
static void chime(void) {
    static int16_t s[8640];
    for (int i = 0; i < 8640; i++) {
        double t = i / 48000.0, sum = 0;
        for (int k = 0; k < 2; k++) { double at = fmax(t - k * 0.047, 0); sum += sin(2 * M_PI * (k ? 990 : 660) * at) * fmin(at * 200, 1) * exp(-30 * at) * fmin((0.18 - t) * 100, 1); }
        s[i] = (int16_t)(32767 * 0.085 * sum);
    }
    codex_plays(s, 8640);
}

// ---- Its start and its end

static void ended(void *arg) {
    Said *s = arg;
    if (s->nth == g_nth) {
        if (g_in >= 0) close(g_in);
        g_in = -1;
        g_pid = 0;
        // (a call of Codex's has none of it)
        if (!g_pack) {
            if (g_on) mic_end();
            if (g_call) hush();
            g_on = g_open = g_call = g_saying = false;
            Text t = { 0 };
            puts_(&t, ",\"text\":");
            quote(&t, s->text);
            says("gone", t.p);
            free(t.p);
        }
    }
    free(s->text); free(s);
}
typedef struct { uint64_t nth; pid_t pid; int out, err; Text errs; pthread_mutex_t mu; pthread_cond_t over; bool done; } Run;
static void *complains(void *arg) {
    Run *r = arg;
    char b[2048];
    for (ssize_t n; (n = read(r->err, b, sizeof b)) > 0 || (n < 0 && errno == EINTR);) {
        if (n < 0) continue;
        pthread_mutex_lock(&r->mu);
        put(&r->errs, b, (size_t)n);
        if (r->errs.n > 4096) { memmove(r->errs.p, r->errs.p + r->errs.n - 4096, 4096); r->errs.n = 4096; }
        pthread_mutex_unlock(&r->mu);
    }
    return NULL;
}
static void reads(void *arg) {
    Run *r = arg;
    Text half = { 0 };
    static const size_t PART = 1 << 16;
    char *part = malloc(PART);
    pthread_t t;
    bool other = !pthread_create(&t, NULL, complains, r);
    for (ssize_t n; (n = read(r->out, part, PART)) > 0 || (n < 0 && errno == EINTR);) {
        if (n < 0) continue;
        size_t seen = half.n, from = 0;
        put(&half, part, (size_t)n);
        for (char *end; (end = memchr(half.p + seen, '\n', half.n - seen)); seen = from) {
            size_t len = (size_t)(end - half.p) - from;
            J *d = json_read(half.p + from, len);
            if (d && d->kind == J_MAP) { Said *s = malloc(sizeof *s); *s = (Said){ r->nth, strndup(half.p + from, len), d }; queue_put(queue(), line, s); } else json_free(d);
            from = (size_t)(end - half.p) + 1;
        }
        memmove(half.p, half.p + from, half.n - from);
        half.n -= from;
    }
    free(part); free(half.p);
    close(r->out);
    int st = 0;
    while (waitpid(r->pid, &st, 0) < 0 && errno == EINTR) {}
    // What a library of its prints as it gives up is why it ended. (Something it started may still hold that open: it isn't waited for past a second.)
    if (other) {
        struct timespec until;
        clock_gettime(CLOCK_REALTIME, &until);
        until.tv_sec += 1;
        if (pthread_timedjoin_np(t, NULL, &until)) { shutdown(r->err, SHUT_RDWR); pthread_join(t, NULL); }
    }
    close(r->err);
    char *last = NULL;
    put(&r->errs, "", 0);
    for (char *l = r->errs.p, *next; l; l = next) {
        next = strchr(l, '\n');
        if (next) *next++ = 0;
        l += strspn(l, " \t\r");
        size_t k = strlen(l);
        while (k && strchr(" \t\r", l[k - 1])) l[--k] = 0;
        if (k) last = l;
    }
    note("! speech ended %d %s", st, last ? last : "");
    Said *s = malloc(sizeof *s);
    *s = (Said){ r->nth, strdup(last ? last : "Dictation stopped"), NULL };
    queue_put(queue(), ended, s);
    free(r->errs.p);
    pthread_mutex_destroy(&r->mu);
    free(r);
}
// Why it can't be (to be freed), or NULL.
static char *start(void) {
    if (g_in >= 0) return NULL;
    const char *own = getenv("BAUDE_SPEECH");
    char *here = program_folder(), *path = own && *own ? strdup(own) : strf("%s/baude-speech", here), *why = NULL;
    free(here);
    // (sockets and not pipes: writing to one that's gone is an error and never a signal)
    int in[2], out[2], err[2];
    if (access(path, X_OK)) why = strf("%s isn't there: it's what hears speech", strrchr(path, '/') ? strrchr(path, '/') + 1 : path);
    else if (socketpair(AF_UNIX, SOCK_STREAM | SOCK_CLOEXEC, 0, in)) why = strdup(strerror(errno));
    else if (socketpair(AF_UNIX, SOCK_STREAM | SOCK_CLOEXEC, 0, out)) { why = strdup(strerror(errno)); close(in[0]); close(in[1]); }
    else if (socketpair(AF_UNIX, SOCK_STREAM | SOCK_CLOEXEC, 0, err)) { why = strdup(strerror(errno)); close(in[0]); close(in[1]); close(out[0]); close(out[1]); }
    else {
        char *argv[] = { path, NULL };
        g_pid = spawn(argv, NULL, NULL, in[0], out[1], err[1]);
        int bad = errno;
        close(in[0]); close(out[1]); close(err[1]);
        if (!g_pid) { close(in[1]); close(out[0]); close(err[0]); why = strdup(strerror(bad)); }
        else {
            g_in = in[1];
            Run *r = calloc(1, sizeof *r);
            *r = (Run){ .nth = ++g_nth, .pid = g_pid, .out = out[0], .err = err[0] };
            pthread_mutex_init(&r->mu, NULL);
            away(reads, r);
        }
    }
    free(path);
    return why;
}
// Nobody's speaking: its models, a few hundred MB, are let go of after a while.
static void rests(void *of) {
    if ((uint64_t)(uintptr_t)of != g_rest || g_on || g_in < 0) return;
    // (its end is no news)
    g_nth++;
    close(g_in);
    g_in = -1;
    g_pid = 0;
}
static void rest(void) { later(RESTS, rests, (void *)(uintptr_t)++g_rest); }

// ---- What's asked

static void anew(bool call) {
    g_on = true;
    g_open = g_muted = g_given = g_saying = false;
    g_call = call;
    while (g_say) say_drop();
    g_turn = 0;
    g_until = g_plays = 0;
}
static void stops(void *arg) {
    g_on = g_open = false;
    give_json(arg);
    rest();
    free(arg);
}
typedef struct { uint32_t window; char *key; J *d; } Asks;
static void does(void *arg) {
    Asks *a = arg;
    const J *d = a->d;
    const char *what = j_str(d, "do");
    Text raw = { 0 };
    put_json(&raw, d);
    char *why = NULL, *say = NULL;
    // (its little card over other apps' windows, and models to fetch, aren't here yet)
    if (!strcmp(what, "card")) {}
    else if (!strcmp(what, "models")) say = strdup("{\"rows\":[]}");
    else if (!strcmp(what, "check")) { why = start(); if (!why) { give_json(raw.p); if (!g_on) rest(); } }
    else if (!strcmp(what, "say")) {
        if (g_call) {
            Say *s = malloc(sizeof *s), **at = &g_say;
            *s = (Say){ NULL, strdup(raw.p), (int64_t)j_num(d, "turn") };
            while (*at) at = &(*at)->next;
            *at = s;
            say_next(NULL);
        }
    } else if (!strcmp(what, "hush")) { if (g_call) hush(); }
    else if (!strcmp(what, "dictate") || !strcmp(what, "call")) {
        g_rest++;
        why = start();
        if (!why) {
            anew(!strcmp(what, "call"));
            // (it begins by loading its voice, which it says it's done with)
            g_saying = g_call;
            give_json(raw.p);
        }
    } else if (!strcmp(what, "codex")) {
        opus_ends();
        if (!opus_begins()) { opus_ends(); why = strdup("Opus isn't here (libopus)"); }
        else {
            anew(true);
            g_open = true;
            mic_give(48000, codex_sound, codex_ready, NULL, (void *)(uintptr_t)++g_codex);
        }
    } else if (!strcmp(what, "opus")) codex_says(j_str(d, "data"));
    else if (!strcmp(what, "chime")) { if (g_pack) chime(); }
    else if (!strcmp(what, "stop")) {
        if (g_on) {
            if (g_call) hush();
            g_call = false;
            mic_end();
            if (g_pack) { opus_ends(); g_on = g_open = false; }
            else {
                // (what the microphone has given is in line already: it's heard, then no more)
                queue_put(queue(), stops, strdup(raw.p));
            }
        }
    } else if (!strcmp(what, "mute")) g_muted = j_on(d, "on");
    else give_json(raw.p);
    if (why) refuse(a->window, a->key, why); else answer(a->window, a->key, say);
    free(why); free(say); free(raw.p); free(a->key); json_free(a->d); free(a);
}
// It keeps d.
void speak(uint32_t window, const char *key, J *d) {
    Asks *a = malloc(sizeof *a);
    *a = (Asks){ window, strdup(key), d };
    queue_put(queue(), does, a);
}
static void ends(void *none) {
    (void)none;
    g_nth++;
    g_on = false;
    mic_end();
    if (g_in >= 0) { close(g_in); g_in = -1; }
    if (g_pid) kill(g_pid, SIGTERM);
    opus_ends();
}
void speech_end(void) { queue_put(queue(), ends, NULL); queue_wait(queue(), 2000); }
