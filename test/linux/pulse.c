// Stands in for libpulse-simple in test/linux/parts.py: what's played is written to a file in FAKE_PULSE at the pace it would be heard, and the microphone
// hears a rising count. Nothing is heard, and no sound server is asked.
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>
typedef struct { int format; uint32_t rate; uint8_t channels; } Spec;
typedef struct { FILE *f; double at; Spec s; int16_t n; } Way;
static double now(void) { struct timespec t; clock_gettime(CLOCK_MONOTONIC, &t); return (double)t.tv_sec + (double)t.tv_nsec / 1e9; }
static FILE *in(const char *name) { char b[512]; snprintf(b, sizeof b, "%s/%s", getenv("FAKE_PULSE"), name); return fopen(b, "ae"); }
static void logs(const char *what, Way *w) { FILE *f = in("log"); fprintf(f, "%s %u %d\n", what, w->s.rate, w->s.channels); fclose(f); }
void *pa_simple_new(const char *server, const char *name, int way, const char *dev, const char *stream, const Spec *s, const void *map, const void *attr, int *bad) {
    (void)server; (void)name; (void)dev; (void)stream; (void)map; (void)attr;
    char b[512];
    snprintf(b, sizeof b, "%s/refuses", getenv("FAKE_PULSE"));
    if (!access(b, F_OK)) { *bad = 6; return NULL; }
    Way *w = calloc(1, sizeof *w);
    w->s = *s;
    w->at = now();
    w->f = way == 1 ? in("played") : NULL;
    logs(way == 1 ? "out" : "in", w);
    return w;
}
void pa_simple_free(Way *w) { logs("closed", w); if (w->f) fclose(w->f); free(w); }
int pa_simple_write(Way *w, const void *p, size_t n, int *bad) {
    (void)bad;
    fwrite(p, 1, n, w->f);
    fflush(w->f);
    if (w->at < now()) w->at = now();
    w->at += (double)n / 2 / w->s.channels / w->s.rate;
    double left = w->at - now() - 0.1;
    if (left > 0) usleep((useconds_t)(left * 1e6));
    return 0;
}
int pa_simple_read(Way *w, void *p, size_t n, int *bad) {
    (void)bad;
    for (size_t i = 0; i < n / 2; i++) ((int16_t *)p)[i] = (int16_t)(w->n++ % 1000 * 10);
    w->at += (double)n / 2 / w->s.rate;
    double left = w->at - now();
    if (left > 0) usleep((useconds_t)(left * 1e6));
    return 0;
}
uint64_t pa_simple_get_latency(Way *w, int *bad) { (void)bad; double left = w->at - now(); return left > 0 ? (uint64_t)(left * 1e6) : 0; }
int pa_simple_drain(Way *w, int *bad) { (void)bad; double left = w->at - now(); if (left > 0) usleep((useconds_t)(left * 1e6)); return 0; }
int pa_simple_flush(Way *w, int *bad) { (void)bad; w->at = now(); return 0; }
