// C23 shelf-packed RGBA8 text-run atlas, collision-free run cache, and `TextRun` quad emitter.
//
// The shelves are a ring: when the rows run out, the next shelf starts at the top again and takes the place of
// what's there, unless that was drawn in this frame or the last, which is stepped over (the last frame's only
// while there's room without them). So scrolling drops the lines that went out of sight longest ago, and
// nothing is drawn twice unless one frame alone is more than the atlas holds: then the rest of that frame's
// new lines are left out. Rows no shelf has are zero. Only a shelf's rows and the row above and under it are
// uploaded: nothing else is ever sampled.
#include "text_atlas_android.h"
#include "frame_marks.h"

#include <math.h>
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

#include "../../ui_clips.h"

#ifndef UI_RUN_OVERLAY
#define UI_RUN_OVERLAY 0x80u
#endif

#define BLOOD_ATLAS_HASH_CAP      4096u
#define BLOOD_ATLAS_HASH_MASK     (BLOOD_ATLAS_HASH_CAP - 1u)
#define BLOOD_ATLAS_MAX_LOAD      2867u
#define BLOOD_ATLAS_KEY_ARENA_CAP (1024u * 1024u)
#define BLOOD_ATLAS_METRICS_CAP   32u
#define BLOOD_ATLAS_BUCKETS       (2u * (UI_MAX_DRAW_BAND + 1u))

static_assert((BLOOD_ATLAS_HASH_CAP & (BLOOD_ATLAS_HASH_CAP - 1u)) == 0u,
              "hash capacity must be a power of two");
static_assert(BLOOD_ATLAS_MAX_LOAD < BLOOD_ATLAS_HASH_CAP,
              "hash max load must leave at least one empty slot");
static_assert((BLOOD_ATLAS_METRICS_CAP & (BLOOD_ATLAS_METRICS_CAP - 1u)) == 0u,
              "metrics cache capacity must be a power of two");
static_assert(BLOOD_ANDROID_ATLAS_MAX_KEY_BYTES <= BLOOD_ATLAS_KEY_ARENA_CAP,
              "single key limit must fit within key arena");
static_assert(BLOOD_ANDROID_ATLAS_MAX_DIM <= UINT16_MAX,
              "atlas dimension must fit in uint16_t entry coordinates");

typedef struct AtlasEntry {
    uint64_t hash;
    uint32_t key_off;
    uint32_t key_len;
    int32_t offset_x;
    int32_t baseline_y;
    uint32_t ink_edges; // sum of first and one-past-last ink rows, zero until measured
    float advance_dp;
    uint16_t size_milli;
    uint16_t x;
    uint16_t y;
    uint16_t w;
    uint16_t h;
    uint8_t face;
    bool used;
} AtlasEntry;

typedef struct MetricsSlot {
    uint16_t size_milli;
    uint8_t face;
    bool valid;
    bool ok;
    float metrics[4];
} MetricsSlot;

typedef enum LookupStatus {
    LOOKUP_OK = 0,
    LOOKUP_FULL = 1,
    LOOKUP_SKIP = 2,
} LookupStatus;

struct BloodAndroidTextAtlas {
    uint32_t dim, height, stride;
    BloodAndroidTextAtlas *color;
    float scale;
    uint32_t scale_bits;
    BloodAndroidTextSource src;

    uint8_t *pixels;
    float linear[256];
    // The open shelf, which runs go into at `cursor_x` while they fit, and the row the next one starts at.
    uint32_t cursor_x;
    uint32_t shelf_y;
    uint32_t shelf_h;
    uint32_t hand;
    // By a shelf's first row: how tall it is (0: none starts there), and the frame its runs were last asked for in.
    uint16_t *tall;
    uint64_t *seen;
    uint64_t frame;
    // How many frames back a shelf's last use still holds it, and the frame in which this one's own lines filled it.
    uint64_t hold;
    uint64_t full;
    uint32_t spans[BLOOD_ANDROID_ATLAS_SPANS][2];
    uint32_t span_n;
    uint64_t generation;

    AtlasEntry entries[BLOOD_ATLAS_HASH_CAP];
    uint32_t entry_count;
    uint8_t *key_arena;
    uint32_t key_used;
    uint32_t key_cap;

    MetricsSlot metrics[BLOOD_ATLAS_METRICS_CAP];

    uint32_t *order;
    uint32_t order_cap;
};

static bool dim_valid(uint32_t dim) {
    return dim >= BLOOD_ANDROID_ATLAS_MIN_DIM
        && dim <= BLOOD_ANDROID_ATLAS_MAX_DIM
        && (dim & (dim - 1u)) == 0u;
}

static bool scale_valid(float scale) {
    return isfinite(scale) && scale > 0.0f;
}

static bool rect4_finite(float x, float y, float w, float h) {
    return isfinite(x) && isfinite(y) && isfinite(w) && isfinite(h);
}

static float srgb_u8_to_lin(uint8_t c) {
    float v = (float)c / 255.0f;
    return v <= 0.04045f ? v / 12.92f : powf((v + 0.055f) / 1.055f, 2.4f);
}

static uint64_t fnv1a_step(uint64_t h, const uint8_t *data, size_t len) {
    for (size_t i = 0u; i < len; ++i) {
        h ^= (uint64_t)data[i];
        h *= 1099511628211uLL;
    }
    return h;
}

static uint64_t hash_run_key(uint8_t face, uint16_t size_milli, uint32_t scale_bits,
                             const uint8_t *text, uint32_t byte_len) {
    uint8_t hdr[11];
    hdr[0] = face;
    memcpy(hdr + 1, &size_milli, sizeof(size_milli));
    memcpy(hdr + 3, &scale_bits, sizeof(scale_bits));
    memcpy(hdr + 7, &byte_len, sizeof(byte_len));
    uint64_t h = fnv1a_step(14695981039346656037uLL, hdr, sizeof(hdr));
    h = fnv1a_step(h, text, (size_t)byte_len);
    return h == 0uLL ? 1uLL : h;
}

// Rows `[y0, y1)` are to be uploaded.
static void mark_rows(BloodAndroidTextAtlas *a, uint32_t y0, uint32_t y1) {
    if (y1 > a->height) y1 = a->height;
    if (y1 <= y0) return;
    uint32_t n = a->span_n;
    // Every span it touches becomes part of it.
    for (uint32_t i = 0u; i < n;) {
        if (y0 <= a->spans[i][1] && y1 >= a->spans[i][0]) {
            if (a->spans[i][0] < y0) y0 = a->spans[i][0];
            if (a->spans[i][1] > y1) y1 = a->spans[i][1];
            a->spans[i][0] = a->spans[n - 1u][0];
            a->spans[i][1] = a->spans[n - 1u][1];
            n--;
            i = 0u;
            continue;
        }
        ++i;
    }
    if (n == BLOOD_ANDROID_ATLAS_SPANS) {
        // No room for another: the nearest one and it become one, with the rows between.
        uint32_t best = 0u, least = UINT32_MAX;
        for (uint32_t i = 0u; i < n; ++i) {
            uint32_t gap = y0 > a->spans[i][1] ? y0 - a->spans[i][1] : a->spans[i][0] - y1;
            if (gap < least) { least = gap; best = i; }
        }
        if (a->spans[best][0] < y0) y0 = a->spans[best][0];
        if (a->spans[best][1] > y1) y1 = a->spans[best][1];
        a->spans[best][0] = a->spans[n - 1u][0];
        a->spans[best][1] = a->spans[n - 1u][1];
        a->span_n = n - 1u;
        mark_rows(a, y0, y1);
        return;
    }
    a->spans[n][0] = y0;
    a->spans[n][1] = y1;
    a->span_n = n + 1u;
}

// The slot at `i` is emptied, and what was put past it for want of its own place moves back.
static void forget_at(BloodAndroidTextAtlas *a, uint32_t i) {
    uint32_t j = i;
    for (;;) {
        j = (j + 1u) & BLOOD_ATLAS_HASH_MASK;
        AtlasEntry *e = &a->entries[j];
        if (!e->used) break;
        uint32_t home = (uint32_t)e->hash & BLOOD_ATLAS_HASH_MASK;
        // It stays where it is if its own place is after `i` on the way to `j`.
        bool stays = i <= j ? (home > i && home <= j) : (home > i || home <= j);
        if (stays) continue;
        a->entries[i] = *e;
        i = j;
    }
    a->entries[i] = (AtlasEntry){0};
    a->entry_count--;
}

// A shelf was drawn in this frame or the last: what's on it is likely needed again.
static bool shelf_held(const BloodAndroidTextAtlas *a, uint32_t y) {
    return a->frame - a->seen[y] <= a->hold;
}

// The first shelf starting in rows `[y0, y1)` that's held, or `UINT32_MAX`.
static uint32_t held_in(const BloodAndroidTextAtlas *a, uint32_t y0, uint32_t y1) {
    if (y1 > a->height) y1 = a->height;
    for (uint32_t y = y0; y < y1; ++y) {
        if (a->tall[y] != 0u && shelf_held(a, y)) return y;
    }
    return UINT32_MAX;
}

// Every shelf starting in rows `[y0, y1)` goes, with its runs: all its rows are zero and free again.
static void drop_shelves(BloodAndroidTextAtlas *a, uint32_t y0, uint32_t y1) {
    if (y1 > a->height) y1 = a->height;
    uint32_t lo = UINT32_MAX, hi = 0u;
    for (uint32_t y = y0; y < y1; ++y) {
        if (a->tall[y] == 0u) continue;
        if (y < lo) lo = y;
        if (y + a->tall[y] > hi) hi = y + a->tall[y];
        a->tall[y] = 0u;
    }
    if (hi == 0u) return;
    for (uint32_t i = 0u; i < BLOOD_ATLAS_HASH_CAP;) {
        const AtlasEntry *e = &a->entries[i];
        if (e->used && e->y >= lo && e->y < hi) { forget_at(a, i); continue; }
        ++i;
    }
    memset(a->pixels + (size_t)lo * a->dim * a->stride, 0, (size_t)(hi - lo) * a->dim * a->stride);
    if (a->shelf_h != 0u && a->shelf_y >= lo && a->shelf_y < hi) a->shelf_h = 0u;
}

// The keys of the runs still held, moved to the start of their arena.
static bool pack_keys(BloodAndroidTextAtlas *a) {
    uint8_t *fresh = (uint8_t *)malloc(a->key_cap);
    if (fresh == NULL) return false;
    uint32_t used = 0u;
    uint32_t more = a->stride == 4u ? (uint32_t)sizeof(uint32_t) : 0u;
    for (uint32_t i = 0u; i < BLOOD_ATLAS_HASH_CAP; ++i) {
        AtlasEntry *e = &a->entries[i];
        if (!e->used) continue;
        memcpy(fresh + used, a->key_arena + e->key_off, (size_t)e->key_len + more);
        e->key_off = used;
        used += e->key_len + more;
    }
    free(a->key_arena);
    a->key_arena = fresh;
    a->key_used = used;
    return true;
}

// A new shelf `h` rows tall where the hand is, over whatever isn't held there. False when everything is.
static bool open_shelf(BloodAndroidTextAtlas *a, uint32_t h) {
    uint32_t y = a->hand;
    uint32_t laps = 0u;
    for (;;) {
        if (y < 1u || h > a->height - 1u || y > a->height - 1u - h) {
            if (++laps > 1u) return false;
            y = 1u;
            if (h > a->height - 2u) return false;
        }
        uint32_t held = held_in(a, y, y + h + 1u);
        if (held != UINT32_MAX) { y = held + a->tall[held] + 1u; continue; }
        break;
    }
    drop_shelves(a, y, y + h + 1u);
    a->tall[y] = (uint16_t)h;
    a->seen[y] = a->frame;
    a->shelf_y = y;
    a->shelf_h = h;
    a->cursor_x = 1u;
    a->hand = y + h + 1u;
    return true;
}

// The first shelf from the hand on that isn't held goes, to make room in the table or for keys. False when all are.
static bool drop_one(BloodAndroidTextAtlas *a) {
    for (uint32_t pass = 0u; pass < 2u; ++pass) {
        uint32_t y = a->hand >= a->height ? 1u : a->hand;
        for (uint32_t n = 0u; n < a->height; ++n, y = (y + 1u >= a->height) ? 1u : y + 1u) {
            if (a->tall[y] == 0u || shelf_held(a, y)) continue;
            drop_shelves(a, y, y + 1u);
            a->hold = 1uLL;
            return true;
        }
        // (the last frame's give way too, when this frame's own need the room)
        a->hold = 0uLL;
    }
    a->hold = 1uLL;
    return false;
}

static bool shelf_alloc(BloodAndroidTextAtlas *a, uint32_t w, uint32_t h,
                        uint32_t *out_x, uint32_t *out_y) {
    uint32_t limit = a->dim - 1u; // Reserve 1 px zero-alpha outer border on all 4 sides.
    uint32_t max_item = a->dim - 2u;
    if (w == 0u || h == 0u || w > max_item || h > a->height - 2u) return false;

    bool fits = a->shelf_h != 0u && w <= limit - a->cursor_x;
    if (fits && h > a->shelf_h) {
        // The open shelf grows while the rows under it aren't held.
        uint32_t under = a->shelf_y + a->shelf_h;
        fits = a->shelf_y + h <= a->height - 1u && held_in(a, under, a->shelf_y + h + 1u) == UINT32_MAX;
        if (fits) {
            drop_shelves(a, under, a->shelf_y + h + 1u);
            a->shelf_h = h;
            a->tall[a->shelf_y] = (uint16_t)h;
            a->hand = a->shelf_y + h + 1u;
        }
    }
    if (!fits && !open_shelf(a, h)) {
        // The last frame's lines give way too, when this frame's own need the room.
        a->hold = 0uLL;
        bool opened = open_shelf(a, h);
        a->hold = 1uLL;
        if (!opened) return false;
    }

    uint32_t x = a->cursor_x;
    a->cursor_x = (w < limit - x) ? (x + w + 1u) : limit;
    a->seen[a->shelf_y] = a->frame;
    // (with the row above and under, which linear filtering reads at the edges)
    mark_rows(a, a->shelf_y - 1u, a->shelf_y + a->shelf_h + 1u);
    *out_x = x;
    *out_y = a->shelf_y;
    return true;
}

static BloodAndroidTextAtlas *create_atlas(uint32_t dim, uint32_t rows, float scale,
                                           const BloodAndroidTextSource *src, bool color);

// Return either a matching entry or the insertion slot in this plane.
static AtlasEntry *find_slot(BloodAndroidTextAtlas *a, uint64_t h, uint8_t face,
                             uint16_t size_milli, const uint8_t *text, uint32_t byte_len,
                             uint32_t ink) {
    uint32_t idx = (uint32_t)h & BLOOD_ATLAS_HASH_MASK;
    for (uint32_t probe = 0u; probe < BLOOD_ATLAS_HASH_CAP; ++probe) {
        AtlasEntry *e = &a->entries[(idx + probe) & BLOOD_ATLAS_HASH_MASK];
        if (!e->used) return e;
        if (e->hash == h && e->face == face && e->size_milli == size_milli
            && e->key_len == byte_len && memcmp(a->key_arena + e->key_off, text, byte_len) == 0
            && (!ink || memcmp(a->key_arena + e->key_off + byte_len, &ink, sizeof(ink)) == 0)) {
            return e;
        }
    }
    return NULL;
}

static LookupStatus atlas_get_or_insert(BloodAndroidTextAtlas *a, uint8_t face, uint16_t size_milli,
                                        const uint8_t *text, uint32_t byte_len, const uint8_t rgba[4],
                                        AtlasEntry **out_entry, BloodAndroidTextAtlas **plane) {
    uint64_t h = hash_run_key(face, size_milli, a->scale_bits, text, byte_len);
    uint32_t ink = 0xff000000u | ((uint32_t)rgba[0] << 16) | ((uint32_t)rgba[1] << 8) | rgba[2];
    AtlasEntry *empty = find_slot(a, h, face, size_milli, text, byte_len, 0);
    if (empty && empty->used) {
        a->seen[empty->y] = a->frame;
        *out_entry = empty;
        return LOOKUP_OK;
    }
    AtlasEntry *colored = NULL;
    if (a->color) {
        colored = find_slot(a->color, h, face, size_milli, text, byte_len, ink);
        if (colored && colored->used) {
            a->color->seen[colored->y] = a->color->frame;
            *out_entry = colored;
            *plane = a->color;
            return LOOKUP_OK;
        }
    }

    // (this frame's own lines fill it already: no other fits, so none is drawn to find that out)
    if (a->full == a->frame) return LOOKUP_SKIP;
    BloodAndroidTextBitmap bmp = {0};
    float size_pt = (float)size_milli / 64.0f;
    uint64_t since = mark_now();
    bool drawn = a->src.rasterize(a->src.ctx, text, byte_len, size_pt, face, a->scale, UINT32_MAX, &bmp);
    blood_frame_marks[MARK_DRAWN] += 1u;
    blood_frame_marks[MARK_DRAWING] += mark_now() - since;
    if (!drawn) return LOOKUP_SKIP;
    // Keep Android's clusters intact. Only a line with intrinsic color needs
    // a second pass to apply the requested foreground to its ordinary letters.
    float probe_scale = a->scale;
    bool color = bmp.argb != NULL;
    if (color) {
        if (!a->color) {
            a->color = create_atlas(a->dim, 0u, a->scale, &a->src, true);
            if (!a->color) {
                a->src.free_bitmap(&bmp);
                return LOOKUP_SKIP;
            }
        }
        a = a->color;
        *plane = a;
        if (ink != UINT32_MAX || a->scale != probe_scale) {
            a->src.free_bitmap(&bmp);
            if (!a->src.rasterize(a->src.ctx, text, byte_len, size_pt, face, a->scale, ink, &bmp)) {
                return LOOKUP_SKIP;
            }
        }
    }

    uint32_t max_item = a->dim - 2u;
    if (bmp.width == 0u || bmp.height == 0u || (color ? !bmp.argb : !bmp.alpha)
        || !isfinite(bmp.advance_dp) || bmp.advance_dp < 0.0f
        || bmp.width > max_item || bmp.height > a->height - 2u) {
        a->src.free_bitmap(&bmp);
        return LOOKUP_SKIP;
    }

    // Only color keys store the foreground. Keep the ordinary cache entry layout.
    uint32_t key_size = byte_len + (color ? sizeof(ink) : 0u);
    // Room in the table and for its key first, at the cost of what was drawn longest ago.
    while (a->entry_count >= BLOOD_ATLAS_MAX_LOAD) {
        if (!drop_one(a)) { a->src.free_bitmap(&bmp); return LOOKUP_FULL; }
    }
    if (key_size > a->key_cap - a->key_used) (void)pack_keys(a);
    while (key_size > a->key_cap - a->key_used) {
        if (!drop_one(a) || !pack_keys(a)) { a->src.free_bitmap(&bmp); return LOOKUP_FULL; }
    }

    uint32_t ax = 0u;
    uint32_t ay = 0u;
    if (!shelf_alloc(a, bmp.width, bmp.height, &ax, &ay)) {
        a->src.free_bitmap(&bmp);
        return LOOKUP_FULL;
    }
    // (what made room moved others in the table)
    empty = find_slot(a, h, face, size_milli, text, byte_len, color ? ink : 0);
    if (empty == NULL || empty->used) {
        a->src.free_bitmap(&bmp);
        return LOOKUP_SKIP;
    }

    for (uint32_t row = 0u; row < bmp.height; ++row) {
        uint8_t *dst = a->pixels + a->stride * ((size_t)(ay + row) * a->dim + ax);
        if (!color) {
            memcpy(dst, bmp.alpha + (size_t)row * bmp.width, bmp.width);
            continue;
        }
        const uint32_t *src = bmp.argb + (size_t)row * bmp.width;
        for (uint32_t x = 0; x < bmp.width; ++x, dst += 4) {
            uint32_t p = src[x];
            uint8_t alpha = (uint8_t)(p >> 24);
            dst[3] = alpha;
            // Premultiply before bilinear sampling, including translucent edges.
            dst[0] = (uint8_t)(a->linear[(p >> 16) & 255] * alpha + 0.5f);
            dst[1] = (uint8_t)(a->linear[(p >> 8) & 255] * alpha + 0.5f);
            dst[2] = (uint8_t)(a->linear[p & 255] * alpha + 0.5f);
        }
    }

    uint32_t key_off = a->key_used;
    memcpy(a->key_arena + key_off, text, (size_t)byte_len);
    if (color) memcpy(a->key_arena + key_off + byte_len, &ink, sizeof(ink));
    a->key_used = key_off + key_size;

    *empty = (AtlasEntry){
        .hash = h, .key_off = key_off, .key_len = byte_len,
        .offset_x = bmp.offset_x, .baseline_y = bmp.baseline_y, .advance_dp = bmp.advance_dp,
        .size_milli = size_milli,
        .x = (uint16_t)ax, .y = (uint16_t)ay, .w = (uint16_t)bmp.width, .h = (uint16_t)bmp.height,
        .face = face, .used = true,
    };
    a->entry_count++;

    a->src.free_bitmap(&bmp);
    *out_entry = empty;
    return LOOKUP_OK;
}

static bool atlas_font_metrics(BloodAndroidTextAtlas *a, uint8_t face, uint16_t size_milli,
                               float out[4]) {
    if (a->src.font_metrics == NULL) return false;
    uint32_t slot = (((uint32_t)face * 31u) ^ (uint32_t)size_milli) & (BLOOD_ATLAS_METRICS_CAP - 1u);
    MetricsSlot *ms = &a->metrics[slot];
    if (ms->valid && ms->face == face && ms->size_milli == size_milli) {
        if (!ms->ok) return false;
        memcpy(out, ms->metrics, sizeof(ms->metrics));
        return true;
    }

    float m[4] = { 0.0f, 0.0f, 0.0f, 0.0f };
    float size_pt = (float)size_milli / 64.0f;
    bool ok = a->src.font_metrics(a->src.ctx, size_pt, (uint32_t)face, m)
        && isfinite(m[0]) && m[0] > 0.0f
        && isfinite(m[1]) && m[1] >= 0.0f
        && isfinite(m[2]) && m[2] >= 0.0f
        && isfinite(m[3]) && m[3] >= 0.0f;

    ms->size_milli = size_milli;
    ms->face = face;
    ms->valid = true;
    ms->ok = ok;
    if (ok) {
        memcpy(ms->metrics, m, sizeof(m));
        memcpy(out, m, sizeof(m));
    } else {
        memset(ms->metrics, 0, sizeof(ms->metrics));
    }
    return ok;
}

static bool ensure_order_cap(BloodAndroidTextAtlas *a, uint32_t need) {
    if (need <= a->order_cap) return true;
    uint32_t cap = a->order_cap == 0u ? 256u : a->order_cap;
    while (cap < need) {
        cap = (cap >= BLOOD_ANDROID_ATLAS_MAX_RUNS / 2u) ? BLOOD_ANDROID_ATLAS_MAX_RUNS : (cap * 2u);
    }
    uint32_t *buf = (uint32_t *)realloc(a->order, (size_t)cap * sizeof(uint32_t));
    if (buf == NULL) return false;
    a->order = buf;
    a->order_cap = cap;
    return true;
}

static void sort_runs_by_layer_band(const TextRun *runs, uint32_t scan_n, uint32_t *order) {
    uint32_t counts[BLOOD_ATLAS_BUCKETS];
    memset(counts, 0, sizeof(counts));
    for (uint32_t i = 0u; i < scan_n; ++i) {
        uint32_t ov = (runs[i].align & UI_RUN_OVERLAY) != 0u ? 1u : 0u;
        counts[(ov << 8u) | ui_run_band(&runs[i])]++;
    }
    uint32_t acc = 0u;
    for (uint32_t b = 0u; b < BLOOD_ATLAS_BUCKETS; ++b) {
        uint32_t c = counts[b];
        counts[b] = acc;
        acc += c;
    }
    for (uint32_t i = 0u; i < scan_n; ++i) {
        uint32_t ov = (runs[i].align & UI_RUN_OVERLAY) != 0u ? 1u : 0u;
        order[counts[(ov << 8u) | ui_run_band(&runs[i])]++] = i;
    }
}

static bool resolve_run_clip(const TextRun *tr, const ClipRect *clips, uint32_t fb_cn,
                             float rx, float ry, float rw, float rh,
                             float out_clip[4], float out_radii[4],
                             float *out_fade_y, float out_fade_y_bounds[2]) {
    *out_fade_y = 0.0f;
    out_fade_y_bounds[0] = 0.0f;
    out_fade_y_bounds[1] = 0.0f;

    bool clip_indexed = (tr->align & UI_RUN_CLIP_INDEX) != 0u;
    bool banded = (tr->align & (UI_RUN_BANDED | UI_RUN_CLIP_INDEX))
        == (UI_RUN_BANDED | UI_RUN_CLIP_INDEX);

    ClipRect resolved;
    resolved.rect = (blood_f32x4){ rx, ry, rw, rh };
    resolved.radii = (blood_f32x4){ 0.0f, 0.0f, 0.0f, 0.0f };
    ClipRect parent = resolved;
    bool has_parent = false;
    float parent_y = 0.0f;
    float parent_h = 0.0f;

    if (clip_indexed) {
        uint32_t ref_ix = 0u;
        memcpy(&ref_ix, &tr->clip, sizeof(ref_ix));
        if (!(banded && ref_ix == UI_NO_CLIP)) {
            if (clips == NULL || ref_ix >= fb_cn) return false;
            float rrect[4];
            memcpy(rrect, &clips[ref_ix].rect, sizeof(rrect));
            if (!rect4_finite(rrect[0], rrect[1], rrect[2], rrect[3])) return false;
            parent = clips[ref_ix];
            if (rrect[0] != 0.0f || rrect[1] != 0.0f || rrect[2] != 0.0f || rrect[3] != 0.0f) {
                has_parent = rrect[2] > 0.0f && rrect[3] > 0.0f;
                parent_y = rrect[1];
                parent_h = rrect[3];
            }
            resolved = ui_clip_intersect_aabb(parent, rx, ry, rw, rh);
        }
    } else {
        float ic[4];
        memcpy(ic, &tr->clip, sizeof(ic));
        if (ic[0] != 0.0f || ic[1] != 0.0f || ic[2] != 0.0f || ic[3] != 0.0f) {
            if (!rect4_finite(ic[0], ic[1], ic[2], ic[3])) return false;
            parent.rect = (blood_f32x4){ ic[0], ic[1], ic[2], ic[3] };
            parent.radii = (blood_f32x4){ 0.0f, 0.0f, 0.0f, 0.0f };
            has_parent = ic[2] > 0.0f && ic[3] > 0.0f;
            parent_y = ic[1];
            parent_h = ic[3];
            resolved = ui_clip_intersect_aabb(parent, rx, ry, rw, rh);
        }
    }

    memcpy(out_clip, &resolved.rect, sizeof(float) * 4u);
    memcpy(out_radii, &resolved.radii, sizeof(float) * 4u);
    if (!rect4_finite(out_clip[0], out_clip[1], out_clip[2], out_clip[3])
        || !(out_clip[2] > 0.0f) || !(out_clip[3] > 0.0f)) {
        return false;
    }

    // Matches text_linux.c:591-604: preserve original parent vertical clip bounds for feathering.
    if (isfinite(tr->fade_y) && tr->fade_y > 0.0f && has_parent) {
        *out_fade_y = fminf(tr->fade_y, 255.0f);
        out_fade_y_bounds[0] = parent_y;
        out_fade_y_bounds[1] = parent_h;
        ClipRect faded = clip_indexed
            ? ui_clip_intersect_aabb(parent, out_clip[0], parent_y, out_clip[2], parent_h)
            : (ClipRect){
                .rect = { out_clip[0], parent_y, out_clip[2], parent_h },
                .radii = { 0.0f, 0.0f, 0.0f, 0.0f },
            };
        memcpy(out_clip, &faded.rect, sizeof(float) * 4u);
        memcpy(out_radii, &faded.radii, sizeof(float) * 4u);
    }
    return true;
}

BloodAndroidTextAtlas *blood_android_text_atlas_create(uint32_t dim, uint32_t height, float scale,
                                                       const BloodAndroidTextSource *src) {
    if (height != 0u && (height < dim || height > BLOOD_ANDROID_ATLAS_MAX_DIM)) return NULL;
    return create_atlas(dim, height, scale, src, false);
}

BloodAndroidTextAtlas *blood_android_text_atlas_color(BloodAndroidTextAtlas *a, uint32_t *height) {
    BloodAndroidTextAtlas *color = a ? a->color : NULL;
    if (height) *height = color ? color->height : 0;
    return color;
}

static BloodAndroidTextAtlas *create_atlas(uint32_t dim, uint32_t rows, float scale,
                                           const BloodAndroidTextSource *src, bool color) {
    if (dim == 0u) dim = BLOOD_ANDROID_ATLAS_DEFAULT_DIM;
    if (!dim_valid(dim) || !scale_valid(scale)
        || src == NULL || src->rasterize == NULL || src->free_bitmap == NULL) {
        return NULL;
    }

    BloodAndroidTextAtlas *a = (BloodAndroidTextAtlas *)calloc(1u, sizeof(*a));
    if (a == NULL) return NULL;

    // Preserve the maximum shaped line width, even on wide displays.
    a->height = color ? (dim > 1024u ? 1024u : dim) : (rows != 0u ? rows : dim);
    a->stride = color ? 4u : 1u;
    a->pixels = calloc((size_t)dim * a->height, a->stride);
    for (unsigned c = 0; c < 256; ++c) a->linear[c] = srgb_u8_to_lin((uint8_t)c);
    a->key_arena = (uint8_t *)malloc(BLOOD_ATLAS_KEY_ARENA_CAP);
    a->tall = (uint16_t *)calloc(a->height, sizeof(uint16_t));
    a->seen = (uint64_t *)calloc(a->height, sizeof(uint64_t));
    if (a->pixels == NULL || a->key_arena == NULL || a->tall == NULL || a->seen == NULL) {
        blood_android_text_atlas_destroy(a);
        return NULL;
    }

    a->dim = dim;
    a->scale = scale;
    memcpy(&a->scale_bits, &scale, sizeof(a->scale_bits));
    a->src = *src;
    a->cursor_x = 1u;
    a->shelf_y = 1u;
    a->hand = 1u;
    a->frame = 2uLL;
    a->hold = 1uLL;
    a->key_cap = BLOOD_ATLAS_KEY_ARENA_CAP;
    a->generation = 1uLL;
    return a;
}

void blood_android_text_atlas_destroy(BloodAndroidTextAtlas *a) {
    if (a == NULL) return;
    blood_android_text_atlas_destroy(a->color);
    free(a->pixels);
    free(a->key_arena);
    free(a->tall);
    free(a->seen);
    free(a->order);
    free(a);
}

static void clear_plane(BloodAndroidTextAtlas *a) {
    if (a == NULL) return;
    memset(a->pixels, 0, (size_t)a->dim * a->height * a->stride);
    a->cursor_x = 1u;
    a->shelf_y = 1u;
    a->shelf_h = 0u;
    a->hand = 1u;
    memset(a->tall, 0, (size_t)a->height * sizeof(uint16_t));
    memset(a->seen, 0, (size_t)a->height * sizeof(uint64_t));
    a->span_n = 0u;
    memset(a->entries, 0, sizeof(a->entries));
    a->entry_count = 0u;
    a->key_used = 0u;
    memset(a->metrics, 0, sizeof(a->metrics));
    if (a->generation < UINT64_MAX) a->generation++;
}

void blood_android_text_atlas_clear(BloodAndroidTextAtlas *a) {
    if (!a) return;
    clear_plane(a);
    clear_plane(a->color);
}

bool blood_android_text_atlas_set_scale(BloodAndroidTextAtlas *a, float scale) {
    if (a == NULL || !scale_valid(scale) || a->scale == scale) return false;
    a->scale = scale;
    memcpy(&a->scale_bits, &scale, sizeof(a->scale_bits));
    clear_plane(a);
    if (a->color) blood_android_text_atlas_set_scale(a->color, scale);
    return true;
}

bool blood_android_text_atlas_shape(
    BloodAndroidTextAtlas *a,
    const TextRun *runs,
    uint32_t run_count,
    const uint8_t *text_bytes,
    uint64_t text_len,
    const ClipRect *clips,
    uint32_t clip_count,
    BloodAndroidTextQuad *out,
    uint32_t out_cap,
    uint32_t *out_base_count,
    uint32_t *out_overlay_count
) {
    if (out_base_count != NULL) *out_base_count = 0u;
    if (out_overlay_count != NULL) *out_overlay_count = 0u;
    if (a == NULL || out_base_count == NULL || out_overlay_count == NULL) return false;
    if (run_count > BLOOD_ANDROID_ATLAS_MAX_RUNS) return false;
    if (run_count == 0u || out_cap == 0u) return true;
    if (runs == NULL || (text_len > 0u && text_bytes == NULL) || out == NULL
        || (clip_count > 0u && clips == NULL)) {
        return false;
    }

    uint32_t scan_n = run_count;
    if (!ensure_order_cap(a, scan_n)) return false;
    sort_runs_by_layer_band(runs, scan_n, a->order);

    uint32_t fb_cn = (clips == NULL) ? 0u : (clip_count > UI_CLIP_CAP ? UI_CLIP_CAP : clip_count);
    float sc = a->scale;
    float inv_dim = 1.0f / (float)a->dim;
    a->frame++;
    if (a->color) a->color->frame++;

    uint32_t emitted = 0u;
    uint32_t base_n = 0u;
    uint32_t ov_n = 0u;

restart:
    for (uint32_t k = 0u; k < scan_n; ++k) {
        if (emitted >= out_cap) break;
        const TextRun *tr = &runs[a->order[k]];

        uint16_t size_milli = tr->size_milli;
        uint32_t byte_off = tr->byte_off;
        uint32_t byte_len = tr->byte_len;
        if (size_milli == 0u || byte_len == 0u || byte_len > BLOOD_ANDROID_ATLAS_MAX_KEY_BYTES) continue;
        if ((uint64_t)byte_off > text_len || (uint64_t)byte_len > text_len - (uint64_t)byte_off) {
            continue;
        }
        if (tr->rgba[3] == 0u) continue;

        float rect[4];
        float shift[2];
        memcpy(rect, &tr->rect, sizeof(rect));
        memcpy(shift, &tr->shift, sizeof(shift));
        if (!rect4_finite(rect[0], rect[1], rect[2], rect[3])) continue;
        if (!(rect[2] > 1.0f && rect[3] > 1.0f)) continue;

        float shift_x = isfinite(shift[0]) ? shift[0] : 0.0f;
        float shift_y = isfinite(shift[1]) ? shift[1] : 0.0f;
        float rx = rect[0] + shift_x;
        float ry = rect[1] + shift_y;
        float rw = rect[2];
        float rh = rect[3];
        if (!isfinite(rx) || !isfinite(ry)) continue;

        float clip_box[4];
        float clip_radii[4];
        float fade_y = 0.0f;
        float fade_clip_y[2] = { 0.0f, 0.0f };
        if (!resolve_run_clip(tr, clips, fb_cn, rx, ry, rw, rh,
                              clip_box, clip_radii, &fade_y, fade_clip_y)) continue;

        uint8_t face_slot = tr->face;
        AtlasEntry *entry = NULL;
        BloodAndroidTextAtlas *plane = a;
        LookupStatus st = atlas_get_or_insert(
            a, face_slot, size_milli, text_bytes + byte_off, byte_len, tr->rgba, &entry, &plane);
        if (st == LOOKUP_FULL) {
            // This frame's own lines fill the plane. If they fill the color plane, repack it at
            // half density. Keep the mask and the original layout untouched: its other new lines are left out.
            if (plane != a && plane->scale == sc) {
                plane->scale = sc * 0.5f;
                clear_plane(plane);
                blood_frame_marks[MARK_WIPED] += 1u;
                emitted = 0u;
                base_n = 0u;
                ov_n = 0u;
                goto restart;
            }
            if (plane == a) a->full = a->frame;
            continue;
        }
        if (st != LOOKUP_OK) continue;

        float density = plane->scale;
        float fm[4];
        float asc_dp;
        float desc_dp;
        float cap_dp;
        if (atlas_font_metrics(a, face_slot, size_milli, fm)) {
            asc_dp = fm[0];
            desc_dp = fm[1];
            cap_dp = fm[3];
        } else {
            asc_dp = (float)entry->baseline_y / density;
            desc_dp = (float)((int64_t)entry->h - (int64_t)entry->baseline_y) / density;
            cap_dp = 0.0f;
        }

        // A trimmed label can be all lowercase, numbers or capitals. Measure the
        // actual mask once, even when an untrimmed run warmed the same entry.
        if ((tr->align & UI_RUN_TRIM_CAP) && plane->stride == 1) {
            if (!entry->ink_edges) {
                const uint8_t *mask = plane->pixels + (size_t)entry->y * plane->dim + entry->x;
                uint32_t top = 0, bottom = entry->h;
                while (top < bottom) {
                    const uint8_t *p = mask + (size_t)top * plane->dim;
                    uint32_t x = 0;
                    while (x < entry->w && !p[x]) ++x;
                    if (x < entry->w) break;
                    ++top;
                }
                while (bottom > top) {
                    const uint8_t *p = mask + (size_t)(bottom - 1) * plane->dim;
                    uint32_t x = 0;
                    while (x < entry->w && !p[x]) ++x;
                    if (x < entry->w) break;
                    --bottom;
                }
                entry->ink_edges = top + bottom;
            }
            cap_dp = (2.0f * entry->baseline_y - entry->ink_edges) / density;
        }

        // Snap resting baseline/origin in device pixels before applying shift, blending the
        // rounding residual by TextRun.loose (matching pkg/ui/linux/text_linux.c:416-423).
        float loose = isfinite(tr->loose) ? fminf(fmaxf(tr->loose, 0.0f), 1.0f) : 0.0f;
        float rest_base_px = ((tr->align & UI_RUN_TRIM_CAP) != 0u && cap_dp > 0.0f)
            ? (rect[1] * sc + (rh * sc + cap_dp * sc) * 0.5f)
            : (rect[1] * sc + (rh * sc + (asc_dp - desc_dp) * sc) * 0.5f);
        float snap_base_px = roundf(rest_base_px);
        float base_px = snap_base_px + shift_y * sc + loose * (rest_base_px - snap_base_px);

        float rest_ox_dp = rect[0];
        uint8_t al = tr->align & 3u;
        if (al == 1u && entry->advance_dp < rw) {
            rest_ox_dp += (rw - entry->advance_dp) * 0.5f;
        } else if (al == 2u && entry->advance_dp < rw) {
            rest_ox_dp += rw - entry->advance_dp;
        }
        float rest_ox_px = rest_ox_dp * sc;
        float snap_ox_px = floorf(rest_ox_px);
        float ox_px = snap_ox_px + shift_x * sc + loose * (rest_ox_px - snap_ox_px);

        float ratio = sc / density;
        float qx = (ox_px + (float)entry->offset_x * ratio) / sc;
        float qy = (base_px - (float)entry->baseline_y * ratio) / sc;
        float qw = (float)entry->w / density;
        float qh = (float)entry->h / density;
        if (!rect4_finite(qx, qy, qw, qh)) continue;

        float alpha_f = (float)tr->rgba[3] / 255.0f;
        bool is_ov = (tr->align & UI_RUN_OVERLAY) != 0u;
        float inv_height = 1.0f / (float)plane->height;
        out[emitted++] = (BloodAndroidTextQuad){
            .rect = { qx, qy, qw, qh },
            .uv = {
                (float)entry->x * inv_dim,
                (float)entry->y * inv_height,
                (float)((uint32_t)entry->x + (uint32_t)entry->w) * inv_dim,
                (float)((uint32_t)entry->y + (uint32_t)entry->h) * inv_height,
            },
            .color = {
                plane != a ? 0.0f : a->linear[tr->rgba[0]] * alpha_f,
                plane != a ? 0.0f : a->linear[tr->rgba[1]] * alpha_f,
                plane != a ? 0.0f : a->linear[tr->rgba[2]] * alpha_f,
                alpha_f,
            },
            .clip = { clip_box[0], clip_box[1], clip_box[2], clip_box[3] },
            .clip_radii = { clip_radii[0], clip_radii[1], clip_radii[2], clip_radii[3] },
            .fade_y = fade_y,
            .fade_clip_y = { fade_clip_y[0], fade_clip_y[1] },
            .overlay = is_ov ? 1u : 0u,
            .band = (uint8_t)ui_run_band(tr),
            .colored = plane != a,
        };
        if (is_ov) ov_n++;
        else base_n++;
    }

    *out_base_count = base_n;
    *out_overlay_count = ov_n;
    return true;
}

uint32_t blood_android_text_atlas_take_dirty(BloodAndroidTextAtlas *a,
                                             uint32_t out[BLOOD_ANDROID_ATLAS_SPANS][2]) {
    if (a == NULL || out == NULL) return 0u;
    uint32_t n = a->span_n;
    memcpy(out, a->spans, sizeof(a->spans));
    a->span_n = 0u;
    return n;
}

uint32_t blood_android_text_atlas_height(const BloodAndroidTextAtlas *a) {
    return (a != NULL) ? a->height : 0u;
}

const uint8_t *blood_android_text_atlas_pixels(const BloodAndroidTextAtlas *a, uint32_t *out_dim) {
    if (out_dim != NULL) *out_dim = (a != NULL) ? a->dim : 0u;
    return (a != NULL) ? a->pixels : NULL;
}

uint64_t blood_android_text_atlas_generation(const BloodAndroidTextAtlas *a) {
    return (a != NULL) ? a->generation : 0uLL;
}
