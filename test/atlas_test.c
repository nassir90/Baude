// The text atlas of the Android host under scrolling, with a made-up source of line pictures. Each frame's uploads go to
// a copy, as a GPU would have them, and every quad it gives back must find its own line there with nothing beside it.
#include <stdio.h>
#include <math.h>
#include <stdlib.h>
#include <string.h>

#include "text_atlas_android.h"
#include "ui_clips.h"
#include "frame_marks.h"

uint64_t blood_frame_marks[MARKS];

static float SCALE = 2.625f;
static uint32_t TALL = 0;       // rows of a line's picture, 0: by its size
static uint32_t WIDE = 0;       // its width, 0: by its words

static uint32_t key_of(const uint8_t *text, uint64_t len, uint32_t face) {
    uint32_t h = 2166136261u ^ face;
    for (uint64_t i = 0; i < len; i++) { h ^= text[i]; h *= 16777619u; }
    return h;
}

static bool draw(void *ctx, const uint8_t *text, uint64_t len, float size_pt, uint32_t face, float scale, uint32_t ink, BloodAndroidTextBitmap *out) {
    (void)ctx; (void)ink;
    uint32_t k = key_of(text, len, face);
    out->width = WIDE ? WIDE : 40u + k % 960u;
    out->height = TALL ? TALL : (uint32_t)(size_pt * scale * 1.3f);
    out->offset_x = 0;
    out->baseline_y = (int32_t)(out->height * 3u / 4u);
    out->advance_dp = (float)out->width / scale;
    out->alpha = malloc((size_t)out->width * out->height);
    if (!out->alpha) return false;
    memset(out->alpha, (int)(1u + k % 255u), (size_t)out->width * out->height);
    if (len == 1 && (*text == 'x' || *text == 'H')) {
        int rows = (int)roundf(size_pt * scale * (*text == 'x' ? 1118.f : 1490.f) / 2048.f);
        memset(out->alpha, 0, (size_t)out->width * out->height);
        memset(out->alpha + (out->baseline_y - rows) * out->width, 255, rows * out->width);
    }
    return true;
}

static void release(BloodAndroidTextBitmap *b) { free(b->alpha); b->alpha = NULL; }

typedef struct Line { char text[2100]; uint32_t len; uint16_t size; uint8_t face; } Line;

static Line line_of(uint32_t id, uint32_t long_keys) {
    Line l = { .size = (uint16_t)((id % 7u == 0u ? 13u : id % 11u == 0u ? 22u : 15u) * 64u), .face = (uint8_t)(id % 3u) };
    l.len = (uint32_t)snprintf(l.text, sizeof(l.text), "line %u of the made-up chat", id);
    if (long_keys) { memset(l.text + l.len, 'x', long_keys); l.len += long_keys; }
    return l;
}

typedef struct Rig {
    BloodAndroidTextAtlas *a;
    uint8_t *gpu;
    uint32_t dim, height;
    uint64_t frames, most_rows, quads, missing;
} Rig;

// One frame showing lines `first..first + n`: false, with why printed, if what it gives back is wrong.
static bool frame(Rig *r, uint32_t first, uint32_t n, uint32_t long_keys) {
    static TextRun runs[4096];
    static BloodAndroidTextQuad quads[4096];
    static uint8_t bytes[4096 * 2100];
    static uint32_t keys[4096];
    uint64_t at = 0;
    for (uint32_t i = 0; i < n; i++) {
        Line l = line_of(first + i, long_keys);
        memcpy(bytes + at, l.text, l.len);
        runs[i] = (TextRun){ .rect = { 10.0f, 100.0f * (float)i, 4000.0f, 20.0f }, .byte_off = (uint32_t)at, .byte_len = l.len,
                             .size_milli = l.size, .face = l.face, .rgba = { 255, 255, 255, 255 } };
        keys[i] = key_of((const uint8_t *)l.text, l.len, l.face);
        at += l.len;
    }
    uint32_t base = 0, over = 0;
    if (!blood_android_text_atlas_shape(r->a, runs, n, bytes, at, NULL, 0, quads, 4096, &base, &over)) { printf("shape failed\n"); return false; }
    uint32_t spans[BLOOD_ANDROID_ATLAS_SPANS][2];
    uint32_t sn = blood_android_text_atlas_take_dirty(r->a, spans);
    const uint8_t *pixels = blood_android_text_atlas_pixels(r->a, NULL);
    uint64_t rows = 0;
    for (uint32_t i = 0; i < sn; i++) {
        if (spans[i][1] <= spans[i][0] || spans[i][1] > r->height) { printf("a span %u..%u of %u rows\n", spans[i][0], spans[i][1], r->height); return false; }
        for (uint32_t k = 0; k < i; k++) if (spans[i][0] < spans[k][1] && spans[k][0] < spans[i][1]) { printf("spans overlap\n"); return false; }
        memcpy(r->gpu + (size_t)spans[i][0] * r->dim, pixels + (size_t)spans[i][0] * r->dim, (size_t)(spans[i][1] - spans[i][0]) * r->dim);
        rows += spans[i][1] - spans[i][0];
    }
    // (the first frame has a whole window to upload)
    if (r->frames > 0 && rows > r->most_rows) r->most_rows = rows;
    r->frames++;
    r->quads += base;
    r->missing += n - base;
    for (uint32_t q = 0; q < base; q++) {
        uint32_t slot = (uint32_t)((quads[q].rect[1] + 50.0f) / 100.0f);
        if (slot >= n) { printf("a quad at y %f\n", (double)quads[q].rect[1]); return false; }
        uint8_t want = (uint8_t)(1u + keys[slot] % 255u);
        uint32_t x0 = (uint32_t)(quads[q].uv[0] * (float)r->dim + 0.5f), x1 = (uint32_t)(quads[q].uv[2] * (float)r->dim + 0.5f);
        uint32_t y0 = (uint32_t)(quads[q].uv[1] * (float)r->height + 0.5f), y1 = (uint32_t)(quads[q].uv[3] * (float)r->height + 0.5f);
        if (x0 < 1 || y0 < 1 || x1 >= r->dim || y1 >= r->height || x1 <= x0 || y1 <= y0) { printf("a quad's place %u,%u..%u,%u\n", x0, y0, x1, y1); return false; }
        for (uint32_t y = y0 - 1; y <= y1; y++) for (uint32_t x = x0 - 1; x <= x1; x++) {
            bool inside = y >= y0 && y < y1 && x >= x0 && x < x1;
            uint8_t got = r->gpu[(size_t)y * r->dim + x];
            if (got != (inside ? want : 0)) { printf("frame %llu line %u: %u at %u,%u of its place %u,%u..%u,%u, not %u\n", (unsigned long long)r->frames, first + slot, got, x, y, x0, y0, x1, y1, inside ? want : 0); return false; }
        }
    }
    return true;
}

static Rig rig(uint32_t dim, uint32_t height) {
    const BloodAndroidTextSource src = { .rasterize = draw, .free_bitmap = release };
    Rig r = { .a = blood_android_text_atlas_create(dim, height, SCALE, &src), .dim = dim, .height = height ? height : dim };
    r.gpu = malloc((size_t)r.dim * r.height);
    // (what a GPU has where nothing was uploaded is anything)
    memset(r.gpu, 0xAB, (size_t)r.dim * r.height);
    memset(blood_frame_marks, 0, sizeof(blood_frame_marks));
    return r;
}

static void done(Rig *r) { blood_android_text_atlas_destroy(r->a); free(r->gpu); }

#define CHECK(ok, ...) do { if (!(ok)) { printf(__VA_ARGS__); printf("\n"); return 1; } } while (0)

int main(void) {
    // Inter's x-height and cap height in a single-line Git label at both phone sizes.
    SCALE = 3.15f;
    Rig labels = rig(2048, 2048);
    for (unsigned scale = 10; scale <= 13; scale += 3) {
        for (const char *c = "xH"; *c; ++c) {
            TextRun run = { .rect = { 0, 17, 360, 32 }, .align = UI_RUN_TRIM_CAP, .byte_len = 1,
                            .size_milli = (uint16_t)roundf(14.f * 64 * scale / 10), .rgba = {255,255,255,255} };
            BloodAndroidTextQuad q;
            uint32_t base, over;
            CHECK(blood_android_text_atlas_shape(labels.a, &run, 1, (const uint8_t *)c, 1, NULL, 0, &q, 1, &base, &over) && base == 1, "label missing");
            const uint8_t *pixels = blood_android_text_atlas_pixels(labels.a, NULL);
            int x = lroundf(q.uv[0] * labels.dim), y = lroundf(q.uv[1] * labels.height);
            int top = 0, bottom = lroundf(q.rect[3] * SCALE);
            while (top < bottom && !pixels[(y + top) * labels.dim + x]) ++top;
            while (bottom > top && !pixels[(y + bottom - 1) * labels.dim + x]) --bottom;
            float dy = (q.rect[1] - 33.f) * SCALE + (top + bottom) * .5f;
            CHECK(top < bottom && fabsf(dy) <= .5001f, "Git %c at %u/10 offset %f px", *c, scale, dy);
        }
    }
    done(&labels);
    SCALE = 2.625f;
    // A window of 54 lines down a long chat a line a frame, then back up: no line drawn twice on the way down, never emptied.
    for (uint32_t tall = 2048; tall <= 4096; tall += 2048) {
        Rig r = rig(2048, tall);
        for (uint32_t i = 0; i < 3000; i++) CHECK(frame(&r, i, 54, 0), "down, %u rows", tall);
        CHECK(blood_frame_marks[MARK_DRAWN] == 3053, "down a chat drew %llu lines for 3053", (unsigned long long)blood_frame_marks[MARK_DRAWN]);
        for (uint32_t i = 3000; i-- > 0;) CHECK(frame(&r, i, 54, 0), "up, %u rows", tall);
        CHECK(blood_frame_marks[MARK_WIPED] == 0, "emptied %llu times", (unsigned long long)blood_frame_marks[MARK_WIPED]);
        CHECK(r.missing == 0, "%llu lines missing", (unsigned long long)r.missing);
        CHECK(r.most_rows < 400, "%llu rows uploaded in one frame", (unsigned long long)r.most_rows);
        printf("ok   a chat down and up, %u rows: %llu drawn in %llu frames, most rows in one upload %llu\n", tall, (unsigned long long)blood_frame_marks[MARK_DRAWN], (unsigned long long)r.frames, (unsigned long long)r.most_rows);
        done(&r);
    }
    // A fast one: a third of the window new each frame.
    {
        Rig r = rig(2048, 4096);
        for (uint32_t i = 0; i < 600; i++) CHECK(frame(&r, i * 18, 54, 0), "fast");
        CHECK(blood_frame_marks[MARK_WIPED] == 0 && r.missing == 0, "fast: emptied %llu, missing %llu", (unsigned long long)blood_frame_marks[MARK_WIPED], (unsigned long long)r.missing);
        CHECK(blood_frame_marks[MARK_DRAWN] == 599 * 18 + 54, "fast drew %llu", (unsigned long long)blood_frame_marks[MARK_DRAWN]);
        printf("ok   a fast one\n");
        done(&r);
    }
    // To and fro over the same two windows: nothing drawn again.
    {
        Rig r = rig(2048, 4096);
        for (uint32_t i = 0; i < 400; i++) CHECK(frame(&r, i % 2 ? 40 : 0, 54, 0), "to and fro");
        CHECK(blood_frame_marks[MARK_DRAWN] == 94, "to and fro drew %llu for 94", (unsigned long long)blood_frame_marks[MARK_DRAWN]);
        printf("ok   to and fro\n");
        done(&r);
    }
    // Many small runs: the table fills before the rows do.
    {
        Rig r = rig(2048, 4096);
        WIDE = 12; TALL = 10;
        for (uint32_t i = 0; i < 400; i++) CHECK(frame(&r, i * 100, 900, 0), "small runs");
        CHECK(blood_frame_marks[MARK_WIPED] == 0 && r.missing == 0, "small runs: emptied %llu, missing %llu", (unsigned long long)blood_frame_marks[MARK_WIPED], (unsigned long long)r.missing);
        WIDE = 0; TALL = 0;
        printf("ok   many small runs\n");
        done(&r);
    }
    // Long keys: their arena fills and is packed.
    {
        Rig r = rig(2048, 4096);
        for (uint32_t i = 0; i < 1500; i++) CHECK(frame(&r, i * 3, 20, 2000), "long keys");
        CHECK(blood_frame_marks[MARK_WIPED] == 0 && r.missing == 0, "long keys: emptied %llu, missing %llu", (unsigned long long)blood_frame_marks[MARK_WIPED], (unsigned long long)r.missing);
        printf("ok   long keys\n");
        done(&r);
    }
    // Another chat's window, nothing of the last one in it, where both don't fit: all of it is there at once.
    {
        Rig r = rig(2048, 2048);
        WIDE = 1000; TALL = 60;
        for (uint32_t i = 0; i < 40; i++) CHECK(frame(&r, i * 1000, 54, 0), "another chat");
        CHECK(blood_frame_marks[MARK_WIPED] == 0 && r.missing == 0, "another chat: emptied %llu, missing %llu", (unsigned long long)blood_frame_marks[MARK_WIPED], (unsigned long long)r.missing);
        CHECK(blood_frame_marks[MARK_DRAWN] == 40 * 54, "another chat drew %llu for %u", (unsigned long long)blood_frame_marks[MARK_DRAWN], 40 * 54);
        WIDE = 0; TALL = 0;
        printf("ok   another chat's window\n");
        done(&r);
    }
    // More in one frame than it holds: what fits is right and stays, the rest is left out without being drawn, and the frame after is whole.
    {
        Rig r = rig(2048, 2048);
        WIDE = 1900; TALL = 60;
        for (uint32_t i = 0; i < 50; i++) CHECK(frame(&r, 0, 60, 0), "too much");
        CHECK(r.missing == 50 * 27, "sixty lines of a row each, 33 rows: %llu left out in 50 frames", (unsigned long long)r.missing);
        CHECK(blood_frame_marks[MARK_DRAWN] == 33 + 50, "too much drew %llu lines for 33 that fit", (unsigned long long)blood_frame_marks[MARK_DRAWN]);
        WIDE = 0; TALL = 0;
        uint64_t before = r.missing;
        for (uint32_t i = 0; i < 50; i++) CHECK(frame(&r, 5000 + i, 54, 0), "after too much");
        CHECK(r.missing == before && blood_frame_marks[MARK_WIPED] == 0, "after too much: %llu more left out", (unsigned long long)(r.missing - before));
        printf("ok   more than it holds\n");
        done(&r);
    }
    return 0;
}
