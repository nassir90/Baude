// What's attached to a message, made ready as Baude's client-core/src/attach.rs does, and pictures for notifications. What reads pictures is the desktop's own
// gdk-pixbuf, found when it's first wanted: without it a picture goes as its file's path.
#include "native.h"
#include <dlfcn.h>
#include <errno.h>
#include <math.h>
#include <pthread.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <zlib.h>

#define EDGE 1568
#define MOST 3750000
#define PDF_MOST (10 << 20)
#define READ_MOST (64ll << 20)
#define SMALL 144

typedef struct Pix Pix;
static struct {
    void *(*loader)(void);
    int (*write)(void *, const uint8_t *, size_t, void **);
    int (*close)(void *, void **);
    Pix *(*got)(void *);
    Pix *(*turned)(const Pix *);
    int (*wide)(const Pix *), (*high)(const Pix *), (*row)(const Pix *), (*channels)(const Pix *);
    uint8_t *(*pixels)(const Pix *);
    Pix *(*of)(const uint8_t *, int, int, int, int, int, int, void *, void *);
    int (*save)(Pix *, char **, size_t *, const char *, char **, char **, void **);
    void (*unref)(void *), (*free)(void *), (*error)(void *);
} g;
static bool g_there;
static void find(void) {
    void *l = dlopen("libgdk_pixbuf-2.0.so.0", RTLD_NOW | RTLD_LOCAL), *o = dlopen("libgobject-2.0.so.0", RTLD_NOW | RTLD_LOCAL), *b = dlopen("libglib-2.0.so.0", RTLD_NOW | RTLD_LOCAL);
    if (!l || !o || !b) return;
#define GET(from, at, name) *(void **)&g.at = dlsym(from, name)
    GET(l, loader, "gdk_pixbuf_loader_new"); GET(l, write, "gdk_pixbuf_loader_write"); GET(l, close, "gdk_pixbuf_loader_close"); GET(l, got, "gdk_pixbuf_loader_get_pixbuf");
    GET(l, turned, "gdk_pixbuf_apply_embedded_orientation"); GET(l, wide, "gdk_pixbuf_get_width"); GET(l, high, "gdk_pixbuf_get_height"); GET(l, row, "gdk_pixbuf_get_rowstride");
    GET(l, channels, "gdk_pixbuf_get_n_channels"); GET(l, pixels, "gdk_pixbuf_get_pixels"); GET(l, of, "gdk_pixbuf_new_from_data"); GET(l, save, "gdk_pixbuf_save_to_bufferv");
    GET(o, unref, "g_object_unref"); GET(b, free, "g_free"); GET(b, error, "g_error_free");
#undef GET
    g_there = g.loader && g.write && g.close && g.got && g.turned && g.wide && g.high && g.row && g.channels && g.pixels && g.of && g.save && g.unref && g.free && g.error;
}

typedef struct { uint32_t w, h; uint8_t *p; } Pic;   // four bytes a point, not multiplied
static Pic read_picture(const uint8_t *p, size_t n) {
    static pthread_once_t once = PTHREAD_ONCE_INIT;
    pthread_once(&once, find);
    Pic out = { 0 };
    if (!g_there || !n) return out;
    void *l = g.loader(), *e = NULL;
    bool ok = g.write(l, p, n, &e);
    if (e) { g.error(e); e = NULL; }
    ok = g.close(l, &e) && ok;
    if (e) g.error(e);
    Pix *x = ok ? g.got(l) : NULL, *t = x ? g.turned(x) : NULL;
    if (t) {
        int w = g.wide(t), h = g.high(t), row = g.row(t), c = g.channels(t);
        const uint8_t *from = g.pixels(t);
        if (w > 0 && h > 0 && (int64_t)w * h < 400000000 && (out.p = malloc((size_t)w * (size_t)h * 4))) {
            out.w = (uint32_t)w;
            out.h = (uint32_t)h;
            for (int y = 0; y < h; y++) for (int i = 0; i < w; i++) {
                const uint8_t *s = from + (size_t)y * (size_t)row + (size_t)i * (size_t)c;
                uint8_t *d = out.p + ((size_t)y * (size_t)w + (size_t)i) * 4;
                d[0] = s[0]; d[1] = s[1]; d[2] = s[2]; d[3] = c == 4 ? s[3] : 255;
            }
        }
        g.unref(t);
    }
    g.unref(l);
    return out;
}

// Made smaller, each point the mean of those it covers.
static Pic sized(Pic a, uint32_t edge) {
    uint32_t most = a.w > a.h ? a.w : a.h;
    double k = most > edge ? (double)most / edge : 1;
    Pic b = { (uint32_t)fmax(1, round(a.w / k)), (uint32_t)fmax(1, round(a.h / k)), NULL };
    if (!(b.p = malloc((size_t)b.w * b.h * 4))) return (Pic){ 0 };
    double kx = (double)a.w / b.w, ky = (double)a.h / b.h;
    for (uint32_t y = 0; y < b.h; y++) for (uint32_t x = 0; x < b.w; x++) {
        double x0 = x * kx, x1 = (x + 1) * kx, y0 = y * ky, y1 = (y + 1) * ky, sum[4] = { 0 }, all = 0;
        for (uint32_t j = (uint32_t)y0; j < a.h && j < y1; j++) for (uint32_t i = (uint32_t)x0; i < a.w && i < x1; i++) {
            double part = (fmin(i + 1, x1) - fmax(i, x0)) * (fmin(j + 1, y1) - fmax(j, y0));
            const uint8_t *s = a.p + ((size_t)j * a.w + i) * 4;
            double seen = part * s[3];
            for (int c = 0; c < 3; c++) sum[c] += s[c] * seen;
            sum[3] += seen;
            all += part;
        }
        uint8_t *d = b.p + ((size_t)y * b.w + x) * 4;
        for (int c = 0; c < 3; c++) d[c] = sum[3] > 0 ? (uint8_t)lround(sum[c] / sum[3]) : 0;
        d[3] = all > 0 ? (uint8_t)lround(sum[3] / all) : 0;
    }
    return b;
}

static void be32(uint8_t *p, uint32_t v) { p[0] = (uint8_t)(v >> 24); p[1] = (uint8_t)(v >> 16); p[2] = (uint8_t)(v >> 8); p[3] = (uint8_t)v; }
static void part(Text *t, const char *kind, const uint8_t *p, size_t n) {
    uint8_t b[8];
    be32(b, (uint32_t)n);
    memcpy(b + 4, kind, 4);
    put(t, b, 8);
    put(t, p, n);
    uLong c = crc32(crc32(0, b + 4, 4), n ? p : (const Bytef *)"", (uInt)n);
    be32(b, (uint32_t)c);
    put(t, b, 4);
}
uint8_t *png_of(const uint8_t *rgba, uint32_t w, uint32_t h, size_t *n) {
    size_t row = (size_t)w * 4 + 1, len = compressBound((uLong)(row * h));
    uint8_t *raw = malloc(row * h), *z = malloc(len);
    uLongf zn = (uLongf)len;
    Text t = { 0 };
    if (raw && z) {
        // (each row as what it adds to the one above: much smaller for a window's flat parts)
        for (uint32_t y = 0; y < h; y++) {
            raw[y * row] = 2;
            const uint8_t *s = rgba + (size_t)y * w * 4, *above = y ? s - (row - 1) : NULL;
            for (size_t i = 0; i < row - 1; i++) raw[y * row + 1 + i] = (uint8_t)(s[i] - (above ? above[i] : 0));
        }
        if (compress2(z, &zn, raw, (uLong)(row * h), 5) == Z_OK) {
            uint8_t head[13] = { 0 };
            be32(head, w);
            be32(head + 4, h);
            head[8] = 8;
            head[9] = 6;
            put(&t, "\x89PNG\r\n\x1a\n", 8);
            part(&t, "IHDR", head, 13);
            part(&t, "IDAT", z, zn);
            part(&t, "IEND", NULL, 0);
        }
    }
    free(raw);
    free(z);
    *n = t.n;
    return (uint8_t *)t.p;
}
bool write_png(const char *path, const uint8_t *rgba, uint32_t w, uint32_t h) {
    size_t n;
    uint8_t *p = png_of(rgba, w, h, &n);
    const char *why = p ? write_whole(path, p, n, 0600) : "out of memory";
    free(p);
    return !why;
}

const char *picture_kind(const uint8_t *p, size_t n) {
    if (n > 8 && !memcmp(p, "\x89PNG\r\n\x1a\n", 8)) return "png";
    if (n > 3 && !memcmp(p, "\xFF\xD8\xFF", 3)) return "jpg";
    if (n > 6 && (!memcmp(p, "GIF87a", 6) || !memcmp(p, "GIF89a", 6))) return "gif";
    if (n > 12 && !memcmp(p, "RIFF", 4) && !memcmp(p + 8, "WEBP", 4)) return "webp";
    return NULL;
}

// (a JPEG has nothing clear in it: laid on white, and given as three colours, or some of the library's writers refuse it)
static uint8_t *jpeg_of(Pic a, const char *quality, size_t *n) {
    size_t all = (size_t)a.w * a.h;
    uint8_t *flat = malloc(all * 3), *out = NULL;
    *n = 0;
    if (!flat) return NULL;
    for (size_t i = 0; i < all; i++) for (size_t c = 0; c < 3; c++) flat[i * 3 + c] = (uint8_t)((a.p[i * 4 + c] * a.p[i * 4 + 3] + 255 * (255 - a.p[i * 4 + 3])) / 255);
    void *e = NULL;
    char *to = NULL, *keys[] = { "quality", NULL }, *values[] = { (char *)quality, NULL };
    Pix *x = g.of(flat, 0, 0, 8, (int)a.w, (int)a.h, (int)a.w * 3, NULL, NULL);
    if (x && g.save(x, &to, n, "jpeg", keys, values, &e)) { out = malloc(*n); memcpy(out, to, *n); }
    if (e) g.error(e);
    if (to) g.free(to);
    if (x) g.unref(x);
    free(flat);
    return out;
}

uint8_t *picture_points(const uint8_t *p, size_t n, uint32_t edge) {
    Pic a = read_picture(p, n);
    if (!a.p || (a.w == edge && a.h == edge)) return a.p;
    // (the nearest point of each, or it as it comes where it's smaller)
    uint8_t *out = malloc((size_t)edge * edge * 4);
    Pic b = sized(a, edge);
    for (uint32_t y = 0; y < edge; y++) for (uint32_t x = 0; x < edge; x++) memcpy(out + ((size_t)y * edge + x) * 4, b.p + ((size_t)(y * b.h / edge) * b.w + x * b.w / edge) * 4, 4);
    if (b.p != a.p) free(b.p);
    free(a.p);
    return out;
}

char *picture_ready(const uint8_t *p, size_t n) {
    Pic a = read_picture(p, n);
    if (!a.p) return NULL;
    const char *kind = picture_kind(p, n), *media = kind ? !strcmp(kind, "jpg") ? "image/jpeg" : !strcmp(kind, "png") ? "image/png" : !strcmp(kind, "gif") ? "image/gif" : "image/webp" : NULL;
    Pic little = sized(a, SMALL);
    size_t sn = 0, dn = n;
    uint8_t *small = little.p ? png_of(little.p, little.w, little.h, &sn) : NULL, *data = NULL;
    free(little.p);
    uint32_t w = a.w, h = a.h;
    if (!(media && w <= EDGE && h <= EDGE && n <= MOST)) {
        Pic b = sized(a, EDGE);
        w = b.w;
        h = b.h;
        media = "image/png";
        data = b.p ? png_of(b.p, w, h, &dn) : NULL;
        static const char *const TRY[] = { "90", "75", "60" };
        for (int i = 0; i < 3 && data && dn > MOST; i++) { media = "image/jpeg"; free(data); data = jpeg_of(b, TRY[i], &dn); }
        free(b.p);
        if (!data || dn > MOST) { free(a.p); free(small); free(data); return NULL; }
    }
    free(a.p);
    char *d = base64(data ? data : p, dn), *s = base64(small, sn), *out = strf("\"media\":\"%s\",\"data\":\"%s\",\"small\":\"%s\",\"w\":%u,\"h\":%u", media, d, s, w, h);
    free(d); free(s); free(small); free(data);
    return out;
}

// What a file is as it's attached: `media` is "" for one whose path goes in the message instead.
char *file_ready(const char *path) {
    struct stat st;
    Text t = { 0 };
    const char *at = strrchr(path, '/');
    if (stat(path, &st)) return NULL;
    puts_(&t, "{\"name\":");
    quote(&t, at ? at + 1 : path);
    putf(&t, ",\"size\":%lld,\"folder\":%s,", (long long)st.st_size, S_ISDIR(st.st_mode) ? "true" : "false");
    char *more = NULL;
    if (S_ISREG(st.st_mode) && st.st_size > 0 && st.st_size <= READ_MOST) {
        size_t n;
        // (only the start of it is read to tell what it is)
        uint8_t *head = read_all(path, 512, &n);
        bool pdf = head && n >= 4 && !memcmp(head, "%PDF", 4);
        const char *ends = at ? strrchr(at, '.') : NULL;
        bool picture = head && (picture_kind(head, n) || (ends && strcasestr(".heic.heif.avif.bmp.tif.tiff.svg.ico.jxl", ends)));
        free(head);
        if (pdf ? st.st_size <= PDF_MOST : picture) {
            uint8_t *p = read_all(path, 0, &n);
            if (p && pdf) { char *b = base64(p, n); more = strf("\"media\":\"application/pdf\",\"data\":\"%s\"", b); free(b); }
            else if (p) more = picture_ready(p, n);
            free(p);
        }
    }
    puts_(&t, more ? more : "\"media\":\"\"");
    puts_(&t, "}");
    free(more);
    return t.p;
}

// Laid over what's there, `k` of it.
static void over(uint8_t *d, const uint8_t *s, double k) {
    double a = s[3] / 255.0 * k, b = d[3] / 255.0 * (1 - a), all = a + b;
    for (int c = 0; c < 3; c++) d[c] = all > 0 ? (uint8_t)lround((s[c] * a + d[c] * b) / all) : 0;
    d[3] = (uint8_t)lround(all * 255);
}
// How much of a point is in a circle.
static double in_circle(double x, double y, double cx, double cy, double r) { double d = r - hypot(x + 0.5 - cx, y + 0.5 - cy) + 0.5; return d < 0 ? 0 : d > 1 ? 1 : d; }

// The middle of a picture as a circle, a PNG: who a notification's from; with `badge`, a picture of the app's logo at its lower right, a clear
// ring round it.
bool picture_round(const uint8_t *p, size_t n, const char *badge, const char *to) {
    enum { SIDE = 192 };
    Pic a = read_picture(p, n);
    if (!a.p) return false;
    uint32_t least = a.w < a.h ? a.w : a.h, most = a.w > a.h ? a.w : a.h;
    Pic b = sized(a, (uint32_t)ceil((double)SIDE * most / least)), out = { SIDE, SIDE, calloc(SIDE * SIDE, 4) };
    double k = (double)(b.w < b.h ? b.w : b.h) / SIDE;
    for (uint32_t y = 0; y < SIDE; y++) for (uint32_t x = 0; x < SIDE; x++) {
        uint32_t i = (uint32_t)((b.w - SIDE * k) / 2 + (x + 0.5) * k), j = (uint32_t)((b.h - SIDE * k) / 2 + (y + 0.5) * k);
        if (i >= b.w) i = b.w - 1;
        if (j >= b.h) j = b.h - 1;
        over(out.p + (y * SIDE + x) * 4, b.p + ((size_t)j * b.w + i) * 4, in_circle(x, y, SIDE / 2.0, SIDE / 2.0, SIDE / 2.0));
    }
    size_t bn = 0;
    uint8_t *bp = badge ? read_all(badge, 0, &bn) : NULL;
    Pic logo = read_picture(bp, bn), l = logo.p ? sized(logo, 72) : (Pic){ 0 };
    if (l.p) {
        double c = SIDE - 36.0;
        for (uint32_t y = 0; y < SIDE; y++) for (uint32_t x = 0; x < SIDE; x++) { uint8_t *d = out.p + (y * SIDE + x) * 4; d[3] = (uint8_t)lround(d[3] * (1 - in_circle(x, y, c, c, 42))); }
        for (uint32_t y = 0; y < l.h; y++) for (uint32_t x = 0; x < l.w; x++) over(out.p + ((SIDE - 72 + y) * SIDE + SIDE - 72 + x) * 4, l.p + ((size_t)y * l.w + x) * 4, 1);
    }
    bool ok = write_png(to, out.p, SIDE, SIDE);
    free(a.p); free(b.p); free(out.p); free(bp); free(logo.p); free(l.p);
    return ok;
}
