// Where the time of the frame being made went, for whoever asks after it (`blood_frame_mark`): nanoseconds, or counts.
// The drawing thread alone writes them.
#pragma once

#include <stdint.h>
#include <time.h>

enum {
    MARK_FENCE,       // waiting for the frame before last to leave the GPU
    MARK_PACK,        // quads sorted and written out for the GPU
    MARK_TEXT,        // runs looked up, drawn where they're new, their quads written out
    MARK_ACQUIRE,     // waiting for an image of the swapchain
    MARK_RECORD,      // the commands
    MARK_SUBMIT,
    MARK_PRESENT,
    MARK_DRAWN,       // runs the system drew anew (a count)
    MARK_DRAWING,     // and how long it took over them
    MARK_WIPED,       // times the atlas was full and emptied (a count)
    MARK_ROWS,        // rows of the atlas sent to the GPU (a count)
    MARK_QUADS,       // (counts)
    MARK_RUNS,
    MARK_TEXT_QUADS,
    MARK_MEASURED,    // widths asked of the system (a count)
    MARK_MEASURING,   // and how long that took
    MARKS
};

extern uint64_t blood_frame_marks[MARKS];

static inline uint64_t mark_now(void) {
    struct timespec t = { 0 };
    clock_gettime(CLOCK_MONOTONIC, &t);
    return (uint64_t)t.tv_sec * 1000000000ull + (uint64_t)t.tv_nsec;
}
