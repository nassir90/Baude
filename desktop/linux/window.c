// The windows as the desktop has them. Each is a connection of its own to the display, and Blood's loop waits for the first one's alone: with more than
// one, a thread here looks at the others and wakes it.
#include "native.h"
#include <dirent.h>
#include <errno.h>
#include <fcntl.h>
#include <poll.h>
#include <pthread.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <sys/un.h>
#include <time.h>
#include <unistd.h>
#include <xcb/xcb.h>

typedef struct { uint32_t n; uint64_t shell; int fd; uint32_t w, h; bool focus, told, full, restore; int x, y; } Seat;
#define MOST 32
static Seat g_seats[MOST];
static int g_count;
static uint32_t g_front;
static pthread_mutex_t g_mu = PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t g_more = PTHREAD_COND_INITIALIZER;
static _Atomic uint64_t g_first_shell, g_turns;
static int g_poke[2] = { -1, -1 };
static bool g_asleep, g_still;
static uint64_t g_drew;

static uint64_t ms(void) { struct timespec t; clock_gettime(CLOCK_MONOTONIC, &t); return (uint64_t)t.tv_sec * 1000 + (uint64_t)t.tv_nsec / 1000000; }

void wake(void) { uint64_t s = atomic_load(&g_first_shell); if (s) blood_ui_post_event(s, EV_WOKEN, 0, 0, 0); }

static Seat *seat(uint32_t n) { for (int i = 0; i < g_count; i++) if (g_seats[i].n == n) return &g_seats[i]; return NULL; }
uint64_t shell_of(uint32_t n) { Seat *s = seat(n); return s ? s->shell : atomic_load(&g_first_shell); }
// The one whose own connection to the display this is; how many points wide it was last drawn.
uint64_t shell_at(int fd, uint32_t *wide) {
    pthread_mutex_lock(&g_mu);
    uint64_t shell = 0;
    for (int i = 0; i < g_count && fd >= 0; i++) if (g_seats[i].fd == fd) { shell = g_seats[i].shell; if (wide) *wide = g_seats[i].w; }
    pthread_mutex_unlock(&g_mu);
    return shell;
}
uint32_t app_front(void) { return g_front ? g_front : g_count ? g_seats[0].n : 0; }

static uint32_t g_early;

// Whether this socket goes to the display.
static bool to_display(int fd) {
    struct sockaddr_un a;
    socklen_t n = sizeof a;
    memset(&a, 0, sizeof a);
    if (getpeername(fd, (struct sockaddr *)&a, &n) || a.sun_family != AF_UNIX || n <= offsetof(struct sockaddr_un, sun_path)) return false;
    const char *p = a.sun_path[0] ? a.sun_path : a.sun_path + 1, *wl = getenv("WAYLAND_DISPLAY");
    char path[sizeof a.sun_path + 1] = { 0 };
    memcpy(path, p, sizeof a.sun_path - (size_t)(p - a.sun_path));
    if (strstr(path, ".X11-unix/X")) return true;
    if (!wl || !*wl) return false;
    size_t k = strlen(path), w = strlen(wl);
    return k >= w && !strcmp(path + k - w, wl);
}
// The clipboard's connection and the icons' are none of a window's: made and ended under this, and known.
static pthread_mutex_t g_own_mu = PTHREAD_MUTEX_INITIALIZER;
static int g_own[4] = { -1, -1, -1, -1 };
void own_display(bool begins) { if (begins) pthread_mutex_lock(&g_own_mu); else pthread_mutex_unlock(&g_own_mu); }
void own_display_is(int fd, bool on) { for (int i = 0; i < 4; i++) if (g_own[i] == (on ? -1 : fd)) { g_own[i] = on ? fd : -1; return; } }
// The one that wasn't there before: a window's own, just opened. (Blood doesn't say which it is.)
static int new_display(void) {
    own_display(true);
    DIR *d = opendir("/proc/self/fd");
    int found = -1;
    for (struct dirent *e; d && (e = readdir(d));) {
        int fd = atoi(e->d_name);
        bool known = fd <= 2 || fd == dirfd(d);
        for (int i = 0; i < g_count; i++) if (g_seats[i].fd == fd) known = true;
        for (int i = 0; i < 4; i++) if (g_own[i] == fd) known = true;
        if (!known && fd > found && to_display(fd)) found = fd;
    }
    if (d) closedir(d);
    own_display(false);
    return found;
}

static void poke(void) { if (g_poke[1] >= 0) (void)!write(g_poke[1], "", 1); }

static void *eyes(void *none) {
    (void)none;
    for (;;) {
        struct pollfd p[MOST + 1];
        int n = 0, wait = -1;
        pthread_mutex_lock(&g_mu);
        // (only while the loop sleeps: awake, it looks at each itself)
        while (!g_asleep || g_count < 2) pthread_cond_wait(&g_more, &g_mu);
        for (int i = 1; i < g_count; i++) if (g_seats[i].fd >= 0) p[n++] = (struct pollfd){ g_seats[i].fd, POLLIN, 0 };
        // (what moves in one of them is given its frames from here; and what drawing took in from its display while it waited for something else isn't seen by
        // looking: for a while after a frame it's asked for all the same)
        if (!g_still) wait = 8; else if (ms() - g_drew < 1000) wait = 100;
        pthread_mutex_unlock(&g_mu);
        p[n++] = (struct pollfd){ g_poke[0], POLLIN, 0 };
        poll(p, (nfds_t)n, wait);
        if (p[n - 1].revents) { char b[64]; while (read(g_poke[0], b, sizeof b) > 0) {} }
        pthread_mutex_lock(&g_mu);
        bool go = g_asleep && !p[n - 1].revents;
        if (go) g_asleep = false;
        pthread_mutex_unlock(&g_mu);
        if (go) wake();
    }
    return NULL;
}

void native_focus(uint32_t window, uint32_t on);
void app_window(uint64_t shell, uint32_t n) {
    pthread_mutex_lock(&g_mu);
    if (!seat(n) && g_count < MOST) {
        g_seats[g_count] = (Seat){ .n = n, .shell = shell, .fd = -1 };
        if (!g_headless) g_seats[g_count].fd = new_display();
        g_count++;
    }
    if (g_count) atomic_store(&g_first_shell, g_seats[0].shell);
    bool begin = g_count == 2 && g_poke[0] < 0 && !g_headless && !pipe2(g_poke, O_CLOEXEC | O_NONBLOCK);
    pthread_mutex_unlock(&g_mu);
    pthread_t t;
    if (begin && !pthread_create(&t, NULL, eyes, NULL)) pthread_detach(t);
    poke();
    window_icons();
    if (g_early == n) { g_early = 0; native_focus(n, 1); }
}
void app_forget(uint32_t n) {
    pthread_mutex_lock(&g_mu);
    Seat *s = seat(n);
    if (s) {
        memmove(s, s + 1, (size_t)(g_seats + g_count - s - 1) * sizeof *s);
        g_count--;
        if (g_front == n) g_front = 0;
        atomic_store(&g_first_shell, g_count ? g_seats[0].shell : 0);
    }
    pthread_mutex_unlock(&g_mu);
    poke();
}
void native_window(uint64_t shell, uint32_t n) { if (shell) app_window(shell, n); else app_forget(n); }
void native_place(uint32_t n, int32_t x, int32_t y, int32_t w, int32_t h, uint32_t how) {
    Seat *s = seat(n);
    if (s && w > 0 && h > 0 && (x || y)) { s->x = x; s->y = y; s->restore = true; }
    if (s && (how & 1) && !g_headless && !g_quiet && blood_ui_toggle_fullscreen(s->shell)) s->full = true;
}

static void framed(Seat *s) {
    char *t = strf("{\"x\":%d,\"y\":%d,\"w\":%u,\"h\":%u,\"full\":%s,\"zoomed\":false}", s->x, s->y, s->w, s->h, s->full ? "true" : "false");
    tell(s->n, "frame", t);
    free(t);
}
// X11 synthetic ConfigureNotify coordinates are relative to the root, unlike
// the real events relative to the window manager's decoration.
void app_x_frame(int fd, void *display, uint32_t window, bool mapped, int x, int y) {
    uint64_t shell = shell_at(fd, NULL);
    if (!shell || g_headless || g_quiet) return;
    Seat *s = NULL;
    for (int i = 0; i < g_count; i++) if (g_seats[i].shell == shell) s = &g_seats[i];
    if (!s || s->full) return;
    if (mapped) {
        if (!s->restore) return;
        s->restore = false;
        xcb_connection_t *c = display;
        xcb_screen_t *screen = xcb_setup_roots_iterator(xcb_get_setup(c)).data;
        if (!screen || s->x < 0 || s->y < 0 || s->x > screen->width_in_pixels - 80 || s->y > screen->height_in_pixels - 60) return;
        const char atom[] = "_NET_MOVERESIZE_WINDOW";
        xcb_intern_atom_reply_t *r = xcb_intern_atom_reply(c, xcb_intern_atom(c, 1, sizeof atom - 1, atom), NULL);
        if (r && r->atom) {
            xcb_client_message_event_t m = { .response_type = XCB_CLIENT_MESSAGE, .format = 32, .window = window, .type = r->atom };
            m.data.data32[0] = XCB_GRAVITY_STATIC | (3u << 8) | (1u << 12);
            m.data.data32[1] = (uint32_t)s->x;
            m.data.data32[2] = (uint32_t)s->y;
            xcb_send_event(c, 0, screen->root, XCB_EVENT_MASK_SUBSTRUCTURE_REDIRECT | XCB_EVENT_MASK_SUBSTRUCTURE_NOTIFY, (const char *)&m);
            xcb_flush(c);
        }
        free(r);
    } else if (!s->restore && (x != s->x || y != s->y)) {
        s->x = x;
        s->y = y;
        if (s->w && s->h) framed(s);
    }
}

void native_drawn(uint32_t window, uint32_t w, uint32_t h) {
    g_drew = ms();
    Seat *s = seat(window);
    w /= 16;
    h /= 16;
    if (!s || g_headless || (s->w == w && s->h == h)) return;
    s->w = w;
    s->h = h;
    framed(s);
}
// The display says which window the keys are in.
void native_focus(uint32_t window, uint32_t on) {
    Seat *s = seat(window);
    // (a new window may have the keys before it's one of ours: told once it is)
    if (!s) { g_early = on ? window : g_early == window ? 0 : g_early; return; }
    if (s->told && s->focus == (on != 0)) return;
    s->told = true;
    s->focus = on != 0;
    if (on) g_front = window;
    tell(window, "looked", on ? "{\"on\":true}" : "{\"on\":false}");
}

void app_look(uint32_t window, const char *key, const J *d) {
    Seat *s = seat(window);
    // (the title is the window's own; a scale is the drawing's; bringing one forward isn't an app's to do on Wayland)
    if (s && j_at(d, "full") && j_on(d, "full") != s->full && !g_quiet && !g_headless && blood_ui_toggle_fullscreen(s->shell)) { s->full = !s->full; framed(s); }
    answer(window, key, NULL);
}

// Before the loop waits: how long it may, and whether nothing's moving.
void native_bench_wait(uint64_t ns) {
    struct timespec delay = { .tv_sec = ns / 1000000000, .tv_nsec = ns % 1000000000 };
    while (nanosleep(&delay, &delay) && errno == EINTR) {}
}

void native_sleep(uint64_t wait, uint32_t still) {
    atomic_fetch_add(&g_turns, 1);
    static bool was;
    bool any = false;
    for (int i = 0; i < g_count; i++) any = any || g_seats[i].focus;
    if (any != was && !g_headless) { was = any; tell(EVERY, "front", any ? "{\"on\":true}" : "{\"on\":false}"); }
    pthread_mutex_lock(&g_mu);
    g_still = still != 0;
    g_asleep = wait > 0;
    if (g_asleep && g_count > 1) pthread_cond_signal(&g_more);
    pthread_mutex_unlock(&g_mu);
}
uint64_t native_turns(void) { return atomic_load(&g_turns); }
uint64_t native_longest(uint32_t work) { (void)work; return 0; }
uint64_t native_sizes(uint32_t which) { (void)which; return 0; }
static _Atomic uint64_t g_pressed, g_used;
// When a button last went down, in milliseconds since 1970: `set` where that's not 0 (a test's hand says it itself).
uint64_t native_pressed(uint64_t set) { if (set) atomic_store(&g_pressed, set); return atomic_load(&g_pressed); }
uint64_t native_used(uint64_t set) { if (set) atomic_store(&g_used, set); return atomic_load(&g_used); }

// (the window is moved by its own title bar)
uint32_t native_strip(int32_t *out, size_t n) { (void)out; (void)n; return 0; }
void native_strip_free(uint32_t yes) { (void)yes; }
