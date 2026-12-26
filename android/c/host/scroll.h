// One renderer per worker. Indices shared with Scroll.java. Never retain a
// Java pointer or take a lock across a frame.
#pragma once
#include <stdint.h>
#include <time.h>

extern _Thread_local int64_t scroll_frame[15];
extern _Thread_local bool scroll_active;
static inline int64_t scroll_clock(clockid_t id) {
    struct timespec t = {0};
    clock_gettime(id, &t);
    return t.tv_sec * INT64_C(1000000000) + t.tv_nsec;
}
static inline void scroll_wait(int sign) {
    if (!scroll_active) return;
    int64_t start = scroll_clock(CLOCK_MONOTONIC);
    scroll_frame[4] += sign * start;
    scroll_frame[5] += sign * scroll_clock(CLOCK_THREAD_CPUTIME_ID);
    scroll_frame[14] += scroll_clock(CLOCK_MONOTONIC) - start;
}
