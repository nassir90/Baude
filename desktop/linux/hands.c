// What a hand does that Blood's window passes over on Linux: the right and the middle button, Back and Forward, a wheel to the side, and Shift with a
// wheel. Blood asks its two libraries for a window's events; the two calls it does that by are answered here first, looked at, and passed on as they came.
#define _GNU_SOURCE
#include "native.h"
#include <dlfcn.h>
#include <linux/input-event-codes.h>
#include <pthread.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <wayland-client.h>
#include <xcb/xcb.h>

enum { EV_MOVE = 3, EV_DOWN, EV_UP, EV_SCROLL, EV_CHORD };   // (Linux has an EV_KEY of its own)
enum { CMD = 1, SHIFT = 2, ALT = 4, SUPER = 8, NOTCH = 24 * 16 };

// (an address taken out of a library, as C lets one be made a function)
static void real(const char *name, void *to) { void *p = dlsym(RTLD_NEXT, name); memcpy(to, &p, sizeof p); }

static void used(bool pressed) {
    struct timespec t;
    clock_gettime(CLOCK_REALTIME, &t);
    uint64_t now = (uint64_t)t.tv_sec * 1000 + (uint64_t)t.tv_nsec / 1000000;
    native_used(now);
    if (pressed) native_pressed(now);
}

// Which button is down, as Blood numbers those after the first: 1 the right one, 2 the middle one.
static uint32_t g_button;
static void press(uint64_t shell, uint32_t button, bool down, uint32_t mods, double x, double y) {
    if (!shell || (!down && g_button != button)) return;
    g_button = down ? button : 0;
    int64_t a = (int64_t)(x * 16), b = (int64_t)(y * 16);
    if (down) blood_ui_post_event(shell, EV_MOVE, mods, a, b);
    blood_ui_post_event(shell, down ? EV_DOWN : EV_UP, mods | button << 16, a, b);
}
// (Ctrl with a bracket works even when an editor has the arrows)
static void turn(uint64_t shell, bool back) { if (shell) blood_ui_post_event(shell, EV_CHORD, CMD, back ? '[' : ']', 0); }
static void aside(uint64_t shell, uint32_t mods, double by) { if (shell) blood_ui_post_event(shell, EV_SCROLL, mods, (int64_t)by, 0); }

// ---- X ----
static uint32_t x_mods(uint16_t s) {
    return (s & XCB_MOD_MASK_CONTROL ? CMD : 0u) | (s & XCB_MOD_MASK_SHIFT ? SHIFT : 0u) | (s & XCB_MOD_MASK_1 ? ALT : 0u) | (s & XCB_MOD_MASK_4 ? SUPER : 0u);
}
static void x_button(xcb_connection_t *c, xcb_button_press_event_t *e, bool down) {
    uint32_t wide = 0, mods = x_mods(e->state);
    uint64_t shell = shell_at(xcb_get_file_descriptor(c), &wide);
    if (!shell) return;
    if (down) used(e->detail < 4 || e->detail > 7);
    switch (e->detail) {
        case 2:
        case 3: {
            // (it's in pixels here; how many a point has, the window's own width says)
            xcb_get_geometry_reply_t *g = down || g_button ? xcb_get_geometry_reply(c, xcb_get_geometry(c, e->event), NULL) : NULL;
            double k = g && g->width && wide ? (double)g->width / wide : 1;
            free(g);
            press(shell, e->detail == 3 ? 1 : 2, down, mods, e->event_x / k, e->event_y / k);
            return;
        }
        case 4:
        case 5:
            if (!(mods & SHIFT)) return;
            if (down) aside(shell, mods & ~(uint32_t)SHIFT, e->detail == 4 ? NOTCH : -NOTCH);
            e->detail = 7;   // (one Blood passes over)
            return;
        case 6:
        case 7: if (down) aside(shell, mods, e->detail == 6 ? NOTCH : -NOTCH); return;
        case 8:
        case 9: if (down) turn(shell, e->detail == 8); return;
        default: return;
    }
}
xcb_generic_event_t *xcb_poll_for_event(xcb_connection_t *c) {
    static xcb_generic_event_t *(*_Atomic theirs)(xcb_connection_t *);
    if (!theirs) { xcb_generic_event_t *(*f)(xcb_connection_t *); real("xcb_poll_for_event", &f); theirs = f; }
    xcb_generic_event_t *e = theirs(c);
    if (!e) return NULL;
    uint8_t kind = e->response_type & 0x7f;
    if (kind == XCB_BUTTON_PRESS || kind == XCB_BUTTON_RELEASE) x_button(c, (xcb_button_press_event_t *)e, kind == XCB_BUTTON_PRESS);
    else if (kind == XCB_KEY_PRESS && shell_at(xcb_get_file_descriptor(c), NULL)) used(false);
    else if (kind == XCB_MAP_NOTIFY) {
        app_x_frame(xcb_get_file_descriptor(c), c, ((xcb_map_notify_event_t *)e)->window, true, 0, 0);
    } else if (kind == XCB_CONFIGURE_NOTIFY && (e->response_type & 0x80)) {
        xcb_configure_notify_event_t *q = (xcb_configure_notify_event_t *)e;
        app_x_frame(xcb_get_file_descriptor(c), c, q->window, false, q->x, q->y);
    }
    return e;
}

// ---- Wayland ----
// A window's pointer and keys are told to what Blood calls its shell (`of`); which connection that is, is seen as it's made.
static pthread_mutex_t g_mu = PTHREAD_MUTEX_INITIALIZER;
static struct { void *of; int fd; } g_of[32];
static int g_next;
static _Thread_local int t_fd = -1;
static const struct wl_pointer_listener *g_pointer;
static const struct wl_keyboard_listener *g_keys;
static double g_x, g_y;
static uint32_t g_mods;
static bool g_fine;

static uint64_t shell_for(void *of) {
    int fd = -1;
    pthread_mutex_lock(&g_mu);
    for (int i = 0; i < 32; i++) if (g_of[i].of == of) fd = g_of[i].fd;
    pthread_mutex_unlock(&g_mu);
    return fd < 0 ? 0 : shell_at(fd, NULL);
}
static void entered(void *of, struct wl_pointer *p, uint32_t n, struct wl_surface *s, wl_fixed_t x, wl_fixed_t y) {
    g_x = wl_fixed_to_double(x);
    g_y = wl_fixed_to_double(y);
    g_pointer->enter(of, p, n, s, x, y);
}
static void moved(void *of, struct wl_pointer *p, uint32_t t, wl_fixed_t x, wl_fixed_t y) {
    g_x = wl_fixed_to_double(x);
    g_y = wl_fixed_to_double(y);
    g_pointer->motion(of, p, t, x, y);
}
static void button(void *of, struct wl_pointer *p, uint32_t n, uint32_t t, uint32_t which, uint32_t state) {
    bool down = state == WL_POINTER_BUTTON_STATE_PRESSED;
    if (down) used(true);
    if (which == BTN_RIGHT || which == BTN_MIDDLE) press(shell_for(of), which == BTN_RIGHT ? 1 : 2, down, g_mods, g_x, g_y);
    else if (which == BTN_SIDE || which == BTN_BACK || which == BTN_EXTRA || which == BTN_FORWARD) { if (down) turn(shell_for(of), which == BTN_SIDE || which == BTN_BACK); }
    g_pointer->button(of, p, n, t, which, state);
}
static void wheel(void *of, struct wl_pointer *p, uint32_t t, uint32_t axis, wl_fixed_t v) {
    used(false);
    bool across = axis == WL_POINTER_AXIS_HORIZONTAL_SCROLL;
    if (!across && !(g_mods & SHIFT)) { g_pointer->axis(of, p, t, axis, v); return; }
    aside(shell_for(of), across ? g_mods : g_mods & ~(uint32_t)SHIFT, -wl_fixed_to_double(v) * (g_fine ? 16 : 16 * 2.4));   // (a notch of a wheel is 24 points, as Blood has it)
}
static void from(void *of, struct wl_pointer *p, uint32_t source) {
    g_fine = source == WL_POINTER_AXIS_SOURCE_FINGER || source == WL_POINTER_AXIS_SOURCE_CONTINUOUS;
    g_pointer->axis_source(of, p, source);
}
static void held(void *of, struct wl_keyboard *k, uint32_t n, uint32_t down, uint32_t latched, uint32_t locked, uint32_t group) {
    // (the first eight are the same in every layout; X names them)
    g_mods = x_mods((uint16_t)((down | latched) & 0xff));
    g_keys->modifiers(of, k, n, down, latched, locked, group);
}
static void key(void *of, struct wl_keyboard *k, uint32_t n, uint32_t t, uint32_t which, uint32_t state) {
    if (state == WL_KEYBOARD_KEY_STATE_PRESSED) used(false);
    g_keys->key(of, k, n, t, which, state);
}

struct wl_display *wl_display_connect(const char *name) {
    struct wl_display *(*theirs)(const char *);
    real("wl_display_connect", &theirs);
    struct wl_display *d = theirs(name);
    t_fd = d ? wl_display_get_fd(d) : -1;
    return d;
}
int wl_proxy_add_listener(struct wl_proxy *p, void (**calls)(void), void *of) {
    static int (*_Atomic theirs)(struct wl_proxy *, void (**)(void), void *);
    if (!theirs) { int (*f)(struct wl_proxy *, void (**)(void), void *); real("wl_proxy_add_listener", &f); theirs = f; }
    // (the clipboard's connection has a seat too, but hears no pointer: it's never asked for)
    const char *kind = wl_proxy_get_class(p);
    if (!strcmp(kind, "wl_seat")) {
        pthread_mutex_lock(&g_mu);
        int at = -1;
        for (int i = 0; i < 32; i++) if (g_of[i].of == of) at = i;
        if (at < 0) { at = g_next; g_next = (g_next + 1) % 32; }
        g_of[at].of = of;
        g_of[at].fd = t_fd;
        pthread_mutex_unlock(&g_mu);
    } else if (!strcmp(kind, "wl_pointer")) {
        static struct wl_pointer_listener mine;
        if (!g_pointer) {
            g_pointer = (const struct wl_pointer_listener *)(const void *)calls;
            mine = *g_pointer;
            mine.enter = entered;
            mine.motion = moved;
            mine.button = button;
            mine.axis = wheel;
            mine.axis_source = from;
        }
        if ((const void *)calls == (const void *)g_pointer) calls = (void (**)(void))(void *)&mine;
    } else if (!strcmp(kind, "wl_keyboard")) {
        static struct wl_keyboard_listener mine;
        if (!g_keys) {
            g_keys = (const struct wl_keyboard_listener *)(const void *)calls;
            mine = *g_keys;
            mine.modifiers = held;
            mine.key = key;
        }
        if ((const void *)calls == (const void *)g_keys) calls = (void (**)(void))(void *)&mine;
    }
    return theirs(p, calls, of);
}
