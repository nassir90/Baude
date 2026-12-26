// A stack of its own for what AppKit does. While an edge of a window's dragged, a menu's open or a window grows to the whole screen, AppKit runs a loop
// of its own inside the call that began it, and whoever called stands still till it's over. Here it's our loop that's called back: AppKit stops where it
// is, at each new size of a window or when there's something to draw, our loop takes its turn as at any other time, then AppKit goes on. To AppKit it's a
// call that took a moment, so a frame drawn meanwhile reaches the screen together with the window's new edge.
#import "side.h"
#include <pthread.h>

#ifdef __arm64__
// Keeps what a call has to keep, takes up the other stack where it was left.
void side_switch(void **from, void *to);
__asm__(".text\n.p2align 2\n.globl _side_switch\n_side_switch:\n"
        "sub sp, sp, #160\nstp x19, x20, [sp, #0]\nstp x21, x22, [sp, #16]\nstp x23, x24, [sp, #32]\nstp x25, x26, [sp, #48]\nstp x27, x28, [sp, #64]\nstp x29, x30, [sp, #80]\n"
        "stp d8, d9, [sp, #96]\nstp d10, d11, [sp, #112]\nstp d12, d13, [sp, #128]\nstp d14, d15, [sp, #144]\n"
        "mov x9, sp\nstr x9, [x0]\nmov sp, x1\n"
        "ldp x19, x20, [sp, #0]\nldp x21, x22, [sp, #16]\nldp x23, x24, [sp, #32]\nldp x25, x26, [sp, #48]\nldp x27, x28, [sp, #64]\nldp x29, x30, [sp, #80]\n"
        "ldp d8, d9, [sp, #96]\nldp d10, d11, [sp, #112]\nldp d12, d13, [sp, #128]\nldp d14, d15, [sp, #144]\nadd sp, sp, #160\nret\n");
#endif

extern void *objc_autoreleasePoolPush(void);
extern void objc_autoreleasePoolPop(void *);

static void *g_ours, *g_its;
static void *g_pools;
static void (^g_job)(void);
static bool g_there, g_busy;
static int g_able = -1;

// Where this thread keeps the pool objects are let go into (libobjc's key of the thread's own store: 43). Each stack has pools of its own: one's emptied
// while calls on the other still use what's in theirs.
static void **pools(void) {
#ifdef __arm64__
    uintptr_t base;
    __asm__("mrs %0, tpidrro_el0" : "=r"(base));
    return (void **)(base & ~7ul) + 43;
#else
    return NULL;
#endif
}

static void swap_pools(void) {
    void **at = pools(), *was = *at;
    *at = g_pools;
    g_pools = was;
}

static void body(void) {
    for (;;) {
        @autoreleasepool { g_job(); }
        g_job = nil;
        g_busy = false;
        g_there = false;
        swap_pools();
#ifdef __arm64__
        side_switch(&g_its, g_ours);
#endif
    }
}

static void across(void) {
    g_there = true;
    swap_pools();
#ifdef __arm64__
    side_switch(&g_ours, g_its);
#endif
}

// Its stack is the lower part of the thread's own: what asks how much is left of the thread's gets a true answer there.
static bool able(void) {
    if (g_able >= 0) return g_able;
    g_able = 0;
#ifdef __arm64__
    if (getenv("BAUDE_NO_SIDE") || !pthread_main_np()) return false;
    void *pool = objc_autoreleasePoolPush();
    uintptr_t page = (uintptr_t)*pools(), at = (uintptr_t)pool;
    bool known = page > 4096 && at > page && at - page < 65536;
    if (!known) {
        // (with none open yet it's only marked: one object makes it real)
        void *inner = objc_autoreleasePoolPush();
        page = (uintptr_t)*pools(), at = (uintptr_t)inner;
        known = page > 4096 && at > page && at - page < 65536;
        objc_autoreleasePoolPop(inner);
    }
    objc_autoreleasePoolPop(pool);
    size_t size = pthread_get_stacksize_np(pthread_self());
    char *top = pthread_get_stackaddr_np(pthread_self());
    if (!known || size < 7 << 20) { note(@"! no stack of AppKit's own"); return false; }
    uintptr_t its = ((uintptr_t)(top - size) + (size * 3 / 7)) & ~15ul;
    void **frame = (void **)(its - 160);
    memset(frame, 0, 160);
    frame[11] = (void *)body;
    g_its = frame;
    g_able = 1;
#endif
    return g_able;
}

bool side_there(void) { return g_there; }
bool side_busy(void) { return g_busy; }
bool side_run(void (^job)(void)) {
    if (g_there || g_busy || !able()) { job(); return true; }
    g_job = [job copy];
    g_busy = true;
    across();
    return !g_busy;
}
bool side_resume(void) {
    if (g_busy && !g_there) across();
    return !g_busy;
}
void side_yield(void) {
    if (!g_there) return;
    g_there = false;
    swap_pools();
#ifdef __arm64__
    side_switch(&g_its, g_ours);
#endif
}
