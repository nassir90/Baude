// The clipboard where the screen is Wayland's: by the compositor's data control (ext_data_control_v1, or wlroots' and KDE's older one of the same shape), on a
// connection of its own. Only clip.c's thread is in here. GNOME has neither: Blood's own clipboard it is there, words only.
#include "native.h"
#include <errno.h>
#include <fcntl.h>
#include <poll.h>
#include <signal.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>
#include <wayland-client.h>

typedef struct { struct wl_proxy *offer; char *kinds[64]; int n; } Offer;
static struct wl_display *d;
static struct wl_seat *seat;
static struct wl_proxy *manager, *device, *source;
static Offer *now;             // what's on the clipboard

static struct wl_interface manager_i, device_i, source_i, offer_i;
static const struct wl_interface *one_source[] = { &source_i }, *one_device[] = { &device_i, &wl_seat_interface }, *one_offer[] = { &offer_i }, *none[] = { NULL, NULL };
static const struct wl_message manager_asks[] = { { "create_data_source", "n", one_source }, { "get_data_device", "no", one_device }, { "destroy", "", none } };
static const struct wl_message device_asks[] = { { "set_selection", "?o", one_source }, { "destroy", "", none }, { "set_primary_selection", "?o", one_source } };
static const struct wl_message device_says[] = { { "data_offer", "n", one_offer }, { "selection", "?o", one_offer }, { "finished", "", none }, { "primary_selection", "?o", one_offer } };
static const struct wl_message source_asks[] = { { "offer", "s", none }, { "destroy", "", none } }, source_says[] = { { "send", "sh", none }, { "cancelled", "", none } };
static const struct wl_message offer_asks[] = { { "receive", "sh", none }, { "destroy", "", none } }, offer_says[] = { { "offer", "s", none } };
static void shaped(const char *manager_name, const char *device_name, const char *source_name, const char *offer_name) {
    manager_i = (struct wl_interface){ manager_name, 1, 3, manager_asks, 0, NULL };
    device_i = (struct wl_interface){ device_name, 1, 3, device_asks, 4, device_says };
    source_i = (struct wl_interface){ source_name, 1, 2, source_asks, 2, source_says };
    offer_i = (struct wl_interface){ offer_name, 1, 2, offer_asks, 1, offer_says };
}

static void offers(void *of, struct wl_proxy *p, const char *kind) { (void)p; Offer *o = of; if (o->n < 64) o->kinds[o->n++] = strdup(kind); }
static void (*const offer_hears[])(void) = { (void (*)(void))offers };
static void offer_free(Offer *o) {
    if (!o) return;
    for (int i = 0; i < o->n; i++) free(o->kinds[i]);
    wl_proxy_marshal_flags(o->offer, 1, NULL, 1, WL_MARSHAL_FLAG_DESTROY);
    free(o);
}
static void offered(void *of, struct wl_proxy *p, struct wl_proxy *offer) {
    (void)of; (void)p;
    Offer *o = calloc(1, sizeof *o);
    o->offer = offer;
    wl_proxy_add_listener(offer, (void (**)(void))offer_hears, o);
}
static void selected(void *of, struct wl_proxy *p, struct wl_proxy *offer) {
    (void)of; (void)p;
    Offer *o = offer ? wl_proxy_get_user_data(offer) : NULL;
    if (o == now) return;
    offer_free(now);
    now = o;
}
static void finished(void *of, struct wl_proxy *p) { (void)of; (void)p; wl_proxy_marshal_flags(device, 1, NULL, 1, WL_MARSHAL_FLAG_DESTROY); device = NULL; }
// (what's picked with the pointer isn't looked at; the same offer is never both)
static void picked(void *of, struct wl_proxy *p, struct wl_proxy *offer) { (void)of; (void)p; if (offer && wl_proxy_get_user_data(offer) != now) offer_free(wl_proxy_get_user_data(offer)); }
static void (*const device_hears[])(void) = { (void (*)(void))offered, (void (*)(void))selected, (void (*)(void))finished, (void (*)(void))picked };

static void sends(void *of, struct wl_proxy *p, const char *kind, int32_t fd) { (void)of; if (p == source) clip_asked(kind, fd); close(fd); }
static void cancelled(void *of, struct wl_proxy *p) {
    (void)of;
    if (p == source) { source = NULL; clip_lost(); }
    wl_proxy_marshal_flags(p, 1, NULL, 1, WL_MARSHAL_FLAG_DESTROY);
}
static void (*const source_hears[])(void) = { (void (*)(void))sends, (void (*)(void))cancelled };

static uint32_t g_names[2];
static void there(void *of, struct wl_registry *r, uint32_t name, const char *what, uint32_t version) {
    (void)of; (void)version;
    if (!strcmp(what, "wl_seat") && !seat) seat = wl_registry_bind(r, name, &wl_seat_interface, 1);
    else if (!strcmp(what, "ext_data_control_manager_v1")) g_names[0] = name;
    else if (!strcmp(what, "zwlr_data_control_manager_v1")) g_names[1] = name;
}
static void gone(void *of, struct wl_registry *r, uint32_t name) { (void)of; (void)r; (void)name; }
static const struct wl_registry_listener registry_hears = { there, gone };

bool wl_clip_begins(void) {
    if (!(d = wl_display_connect(NULL))) return false;
    struct wl_registry *r = wl_display_get_registry(d);
    wl_registry_add_listener(r, &registry_hears, NULL);
    wl_display_roundtrip(d);
    if (g_names[0]) shaped("ext_data_control_manager_v1", "ext_data_control_device_v1", "ext_data_control_source_v1", "ext_data_control_offer_v1");
    else shaped("zwlr_data_control_manager_v1", "zwlr_data_control_device_v1", "zwlr_data_control_source_v1", "zwlr_data_control_offer_v1");
    uint32_t name = g_names[0] ? g_names[0] : g_names[1];
    if (!name || !seat) { wl_display_disconnect(d); d = NULL; return false; }
    manager = wl_registry_bind(r, name, &manager_i, 1);
    device = wl_proxy_marshal_flags(manager, 1, &device_i, 1, 0, NULL, seat);
    wl_proxy_add_listener(device, (void (**)(void))device_hears, NULL);
    // (what's on it now is said at once)
    wl_display_roundtrip(d);
    return device != NULL;
}
void wl_clip_all(void) { wl_display_roundtrip(d); }
int wl_clip_fd(void) { return wl_display_get_fd(d); }
// Hears what's come, and sends what's to be sent. False once the compositor is gone.
bool wl_clip_turn(void) {
    while (wl_display_prepare_read(d)) if (wl_display_dispatch_pending(d) < 0) return false;
    wl_display_flush(d);
    struct pollfd p = { wl_display_get_fd(d), POLLIN, 0 };
    if (poll(&p, 1, 0) > 0) { if (wl_display_read_events(d) < 0) return false; } else wl_display_cancel_read(d);
    return wl_display_dispatch_pending(d) >= 0 && device;
}
bool wl_clip_has(const char *kind) { for (int i = 0; now && i < now->n; i++) if (!strcmp(now->kinds[i], kind)) return true; return false; }
bool wl_clip_ask(const char *kind, Text *t) {
    int ends[2];
    if (!now || pipe2(ends, O_CLOEXEC)) return false;
    wl_proxy_marshal_flags(now->offer, 0, NULL, 1, 0, kind, ends[1]);
    wl_display_flush(d);
    close(ends[1]);
    for (char b[1 << 16];;) {
        struct pollfd p = { ends[0], POLLIN, 0 };
        int is = poll(&p, 1, 3000);
        if (is < 0 && errno == EINTR) continue;
        ssize_t n = is > 0 ? read(ends[0], b, sizeof b) : -1;
        if (n > 0 && t->n < (size_t)96 << 20) { put(t, b, (size_t)n); continue; }
        close(ends[0]);
        return n == 0 && t->n > 0;
    }
}
bool wl_clip_set(const char *const *kinds, int n) {
    // (the one before is told that it's over, and goes then)
    struct wl_proxy *s = wl_proxy_marshal_flags(manager, 0, &source_i, 1, 0, NULL);
    if (!s) return false;
    wl_proxy_add_listener(s, (void (**)(void))source_hears, NULL);
    for (int i = 0; i < n; i++) wl_proxy_marshal_flags(s, 0, NULL, 1, 0, kinds[i]);
    source = s;
    wl_proxy_marshal_flags(device, 0, NULL, 1, 0, s);
    return wl_display_roundtrip(d) >= 0 && device;
}
