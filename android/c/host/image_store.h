#pragma once

#include <stdint.h>
#include <stdlib.h>
#include <string.h>

// The activity owns the pixels, not the swapchain. Only its event thread accesses
// this table. Bound both the number of IDs and the packed copy per frame slot.
#define ANDROID_IMAGE_SLOTS 1024u
#define ANDROID_IMAGE_BYTES (16u * 1024u * 1024u)

// `at` is where an image's pixels lie in every frame slot's packed copy, and
// `stamp` says which pixels: a slot whose copy has another stamp copies that
// image alone. An image keeps its place until it is released or replaced.
typedef struct AndroidImage {
    uint8_t *rgba;
    uint32_t width, height;
    uint32_t at;
    uint64_t stamp;
} AndroidImage;

typedef struct AndroidImages {
    AndroidImage slots[ANDROID_IMAGE_SLOTS];
    // Slot indices of the images there are, by `at`.
    uint16_t placed[ANDROID_IMAGE_SLOTS];
    uint32_t count;
    uint32_t bytes;
    // One past the last byte any image has: what a packed copy needs room for.
    uint32_t end;
    uint64_t generation;
} AndroidImages;

static inline uint32_t android_image_bytes(AndroidImage image) {
    return image.width * image.height * 4u;
}

static inline void android_image_unplace(AndroidImages *images, uint32_t ix) {
    uint32_t n = 0;
    for (uint32_t i = 0; i < images->count; i++) {
        if (images->placed[i] != ix) images->placed[n++] = images->placed[i];
    }
    images->count = n;
    images->end = n ? images->slots[images->placed[n - 1]].at + android_image_bytes(images->slots[images->placed[n - 1]]) : 0;
}

// The first gap that fits. With none, though the bytes fit, every image is moved
// up against the one before it (each a new stamp, so each is copied once more).
static inline void android_image_place(AndroidImages *images, uint32_t ix, uint32_t len) {
    uint32_t at = 0, pos = 0;
    for (; pos < images->count; pos++) {
        const AndroidImage *other = &images->slots[images->placed[pos]];
        if (other->at - at >= len) break;
        at = other->at + android_image_bytes(*other);
    }
    if (pos == images->count && len > ANDROID_IMAGE_BYTES - at) {
        at = 0;
        for (uint32_t i = 0; i < images->count; i++) {
            AndroidImage *other = &images->slots[images->placed[i]];
            if (other->at != at) { other->at = at; other->stamp = ++images->generation; }
            at += android_image_bytes(*other);
        }
        images->end = at;
    }
    for (uint32_t i = images->count; i > pos; i--) images->placed[i] = images->placed[i - 1];
    images->placed[pos] = (uint16_t)ix;
    images->count++;
    images->slots[ix].at = at;
    if (at + len > images->end) images->end = at + len;
}

static inline uint32_t android_image_put(AndroidImages *images, uint64_t id,
    const uint8_t *rgba, uint64_t len, uint64_t w, uint64_t h) {
    if (!rgba || !w || !h || w > 16384 || h > 16384 || len != w * h * 4 || id > ANDROID_IMAGE_SLOTS) return 0;
    if (!id) {
        for (id = 1; id <= ANDROID_IMAGE_SLOTS; id++) {
            if (!images->slots[id - 1].rgba) break;
        }
        if (id > ANDROID_IMAGE_SLOTS) return 0;
    } else if (!images->slots[id - 1].rgba) return 0;
    AndroidImage *slot = &images->slots[id - 1];
    uint32_t other = images->bytes - android_image_bytes(*slot);
    if (len > ANDROID_IMAGE_BYTES - other) return 0;
    uint8_t *copy = malloc(len);
    if (!copy) return 0;
    memcpy(copy, rgba, len);
    if (slot->rgba) android_image_unplace(images, (uint32_t)id - 1);
    free(slot->rgba);
    *slot = (AndroidImage){ .rgba = copy, .width = (uint32_t)w, .height = (uint32_t)h };
    images->bytes = other + (uint32_t)len;
    android_image_place(images, (uint32_t)id - 1, (uint32_t)len);
    slot->stamp = ++images->generation;
    return (uint32_t)id;
}

static inline uint64_t android_image_release(AndroidImages *images, uint64_t id) {
    if (!id || id > ANDROID_IMAGE_SLOTS) return 0;
    AndroidImage *slot = &images->slots[id - 1];
    if (!slot->rgba) return 0;
    images->bytes -= android_image_bytes(*slot);
    android_image_unplace(images, (uint32_t)id - 1);
    free(slot->rgba);
    *slot = (AndroidImage){0};
    images->generation++;
    return 1;
}

// Brings one frame slot's packed copy up to date: `stamps` and `generation` are
// that slot's own, `into` has room for `images->end` bytes. Only the images it
// does not have yet are copied. Returns the bytes copied.
static inline uint32_t android_images_copy(const AndroidImages *images, uint64_t *generation, uint64_t *stamps, uint8_t *into) {
    if (*generation == images->generation) return 0;
    uint32_t copied = 0;
    for (uint32_t i = 0; i < images->count; i++) {
        uint32_t ix = images->placed[i];
        AndroidImage image = images->slots[ix];
        if (stamps[ix] == image.stamp) continue;
        memcpy(into + image.at, image.rgba, android_image_bytes(image));
        stamps[ix] = image.stamp;
        copied += android_image_bytes(image);
    }
    *generation = images->generation;
    return copied;
}

