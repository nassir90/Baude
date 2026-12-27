// The Android host's pictures, with two frame slots' packed copies as the renderer keeps them: after any run of pictures put, replaced and
// let go, each slot's copy has every picture's own pixels where its quads look for them, no two pictures share a byte, and a slot copies
// only what it didn't have.
#include <assert.h>
#include <stdio.h>
#include "image_store.h"

typedef struct Slot { uint64_t generation; uint64_t stamps[ANDROID_IMAGE_SLOTS]; uint8_t *bytes; uint64_t copied; } Slot;

static uint32_t rnd_state = 12345;
static uint32_t rnd(void) { rnd_state = rnd_state * 1664525u + 1013904223u; return rnd_state >> 8; }

static AndroidImages images;
static uint8_t scratch[4096 * 1024];

static uint32_t put(uint64_t id, uint32_t w, uint32_t h, uint8_t tone) {
    for (uint32_t i = 0; i < w * h * 4; i++) scratch[i] = (uint8_t)(tone + i * 7u);
    return android_image_put(&images, id, scratch, (uint64_t)w * h * 4, w, h);
}

static void whole(void) {
    uint32_t bytes = 0, at = 0;
    for (uint32_t i = 0; i < images.count; i++) {
        AndroidImage m = images.slots[images.placed[i]];
        assert(m.rgba && m.at >= at && m.at % 4 == 0 && m.stamp != 0);
        at = m.at + android_image_bytes(m);
        bytes += android_image_bytes(m);
    }
    assert(bytes == images.bytes && at == images.end && images.end <= ANDROID_IMAGE_BYTES);
    uint32_t there = 0;
    for (uint32_t i = 0; i < ANDROID_IMAGE_SLOTS; i++) there += images.slots[i].rgba != NULL;
    assert(there == images.count);
}

static uint32_t draw(Slot *s) {
    uint32_t copied = android_images_copy(&images, &s->generation, s->stamps, s->bytes);
    s->copied += copied;
    for (uint32_t i = 0; i < images.count; i++) {
        AndroidImage m = images.slots[images.placed[i]];
        assert(memcmp(s->bytes + m.at, m.rgba, android_image_bytes(m)) == 0);
    }
    return copied;
}

int main(void) {
    Slot slots[2] = {0};
    for (int i = 0; i < 2; i++) slots[i].bytes = malloc(ANDROID_IMAGE_BYTES);
    // One picture among many costs each slot that picture's bytes, once.
    uint32_t ids[64];
    for (uint32_t i = 0; i < 40; i++) { ids[i] = put(0, 100 + i, 80, (uint8_t)i); assert(ids[i]); }
    whole();
    uint32_t all = images.bytes;
    assert(draw(&slots[0]) == all && draw(&slots[1]) == all && draw(&slots[0]) == 0);
    uint32_t one = put(0, 300, 200, 99);
    assert(one);
    assert(draw(&slots[0]) == 300 * 200 * 4 && draw(&slots[1]) == 300 * 200 * 4 && draw(&slots[0]) == 0 && draw(&slots[1]) == 0);
    // One let go costs nothing, and its room is the next one's that fits.
    uint32_t was = images.slots[ids[7] - 1].at;
    assert(android_image_release(&images, ids[7]));
    whole();
    assert(draw(&slots[0]) == 0);
    uint32_t in_gap = put(0, 50, 80, 3);
    assert(in_gap && images.slots[in_gap - 1].at == was);
    assert(draw(&slots[0]) == 50 * 80 * 4 && draw(&slots[1]) == 50 * 80 * 4);
    // Replaced under its own number: that one alone again.
    assert(put(one, 310, 200, 5) == one);
    whole();
    assert(draw(&slots[0]) == 310 * 200 * 4 && draw(&slots[1]) == 310 * 200 * 4);
    // A long run of comings and goings, a slot drawing now and then.
    uint32_t live[ANDROID_IMAGE_SLOTS], n = 0;
    for (uint32_t i = 1; i <= ANDROID_IMAGE_SLOTS; i++) if (images.slots[i - 1].rgba) live[n++] = i;
    uint64_t put_bytes = 0;
    for (uint32_t step = 0; step < 6000; step++) {
        uint32_t what = rnd() % 10;
        if (what < 5 || n < 4) {
            uint32_t w = 16 + rnd() % 700, h = 16 + rnd() % 700;
            uint32_t id = put(0, w, h, (uint8_t)step);
            if (id) { live[n++] = id; put_bytes += (uint64_t)w * h * 4; }
            else {
                // Full: by count or by bytes, and nothing changed.
                assert(n >= ANDROID_IMAGE_SLOTS || images.bytes + (uint64_t)w * h * 4 > ANDROID_IMAGE_BYTES);
            }
        } else {
            uint32_t k = rnd() % n;
            assert(android_image_release(&images, live[k]));
            live[k] = live[--n];
        }
        whole();
        if (rnd() % 3 == 0) (void)draw(&slots[rnd() % 2]);
    }
    (void)draw(&slots[0]); (void)draw(&slots[1]);
    // Filled to the brim with small ones, every other let go: a large one still goes in (they're moved together), and all are right after.
    while (n) { assert(android_image_release(&images, live[--n])); }
    whole();
    assert(images.count == 0 && images.bytes == 0 && images.end == 0);
    for (uint32_t i = 0; i < 1000; i++) { uint32_t id = put(0, 64, 64, (uint8_t)i); assert(id); live[n++] = id; }
    for (uint32_t i = 0; i < 1000; i += 2) { assert(android_image_release(&images, live[i])); live[i] = 0; }
    whole();
    (void)draw(&slots[0]); (void)draw(&slots[1]);
    uint32_t large = put(0, 1024, 1024, 77);
    assert(large);
    whole();
    (void)draw(&slots[0]); (void)draw(&slots[1]);
    printf("pictures: %u live, %u bytes, end %u; in the long run %llu bytes put, slots copied %llu and %llu\n", images.count, images.bytes, images.end,
        (unsigned long long)put_bytes, (unsigned long long)slots[0].copied, (unsigned long long)slots[1].copied);
    return 0;
}
