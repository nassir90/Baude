// Under X each window says which app of the suite it's of, for the desktop to know its entry (Blood says the program's name, one for them all), and has its icon with it: this app's logo, in the accent (rust/frontend-gpui/src/accent.rs). Under Wayland the desktop finds it by the entry's name.
#include "native.h"
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
#include <xcb/xcb.h>

enum { EDGE = 128 };
static xcb_atom_t atom(xcb_connection_t *x, const char *name) {
    xcb_intern_atom_reply_t *r = xcb_intern_atom_reply(x, xcb_intern_atom(x, 0, (uint16_t)strlen(name), name), NULL);
    xcb_atom_t a = r ? r->atom : XCB_ATOM_NONE;
    free(r);
    return a;
}
// Our windows are found by their process: Blood doesn't say which they are. (A window manager puts each in one of its own.)
static void each(xcb_connection_t *x, xcb_window_t in, int deep, xcb_atom_t pid, xcb_atom_t icon, const uint32_t *points) {
    xcb_query_tree_reply_t *t = xcb_query_tree_reply(x, xcb_query_tree(x, in), NULL);
    if (!t) return;
    int n = xcb_query_tree_children_length(t);
    xcb_window_t *w = xcb_query_tree_children(t);
    xcb_get_property_cookie_t *c = malloc(sizeof *c * (size_t)(n + 1));
    for (int i = 0; i < n; i++) c[i] = xcb_get_property(x, 0, w[i], pid, XCB_ATOM_CARDINAL, 0, 1);
    for (int i = 0; i < n; i++) {
        xcb_get_property_reply_t *r = xcb_get_property_reply(x, c[i], NULL);
        bool ours = r && xcb_get_property_value_length(r) == 4 && *(uint32_t *)xcb_get_property_value(r) == (uint32_t)getpid();
        free(r);
        if (ours) {
            // (the name, and again with a capital)
            size_t k = strlen(app_id()) + 1;
            char *said = malloc(k * 2);
            memcpy(said, app_id(), k);
            memcpy(said + k, app_id(), k);
            said[k] = (char)(said[k] - 32);
            xcb_change_property(x, XCB_PROP_MODE_REPLACE, w[i], XCB_ATOM_WM_CLASS, XCB_ATOM_STRING, 8, (uint32_t)(k * 2), said);
            free(said);
        }
        if (ours && points) xcb_change_property(x, XCB_PROP_MODE_REPLACE, w[i], icon, XCB_ATOM_CARDINAL, 32, 2 + EDGE * EDGE, points);
        else if (!ours && deep) each(x, w[i], deep - 1, pid, icon, points);
    }
    free(c);
    free(t);
}
static void sets(void *none) {
    (void)none;
    size_t n = 0;
    char *at = logo_file();
    uint8_t *p = at ? read_all(at, 0, &n) : NULL, *rgba = p ? picture_points(p, n, EDGE) : NULL;
    free(at);
    free(p);
    uint32_t *points = rgba ? malloc((2 + EDGE * EDGE) * 4) : NULL;
    if (points) points[0] = points[1] = EDGE;
    for (size_t i = 0; points && i < EDGE * EDGE; i++) { const uint8_t *c = rgba + i * 4; points[2 + i] = (uint32_t)c[3] << 24 | (uint32_t)c[0] << 16 | (uint32_t)c[1] << 8 | c[2]; }
    free(rgba);
    int screen = 0;
    own_display(true);
    xcb_connection_t *x = xcb_connect(NULL, &screen);
    int fd = xcb_get_file_descriptor(x);
    own_display_is(fd, true);
    own_display(false);
    if (!xcb_connection_has_error(x)) {
        xcb_screen_iterator_t it = xcb_setup_roots_iterator(xcb_get_setup(x));
        while (screen-- > 0 && it.rem > 1) xcb_screen_next(&it);
        each(x, it.data->root, 2, atom(x, "_NET_WM_PID"), atom(x, "_NET_WM_ICON"), points);
        xcb_flush(x);
        // (all of it is there before this goes)
        free(xcb_get_input_focus_reply(x, xcb_get_input_focus(x), NULL));
    }
    own_display(true);
    xcb_disconnect(x);
    own_display_is(fd, false);
    own_display(false);
    free(points);
}
void window_icons(void) { if (!g_headless && on_x()) away(sets, NULL); }

/// Ask an EWMH window manager to raise the topmost existing instance.
bool activate_existing(void) {
    int screen = 0;
    xcb_connection_t *x = xcb_connect(NULL, &screen);
    bool sent = false;
    if (xcb_connection_has_error(x)) goto done;
    xcb_screen_iterator_t it = xcb_setup_roots_iterator(xcb_get_setup(x));
    while (screen-- > 0 && it.rem > 1) xcb_screen_next(&it);
    xcb_window_t root = it.data->root;
    xcb_atom_t active = atom(x, "_NET_ACTIVE_WINDOW");
    xcb_atom_t stacking = atom(x, "_NET_CLIENT_LIST_STACKING");
    xcb_get_property_reply_t *r = xcb_get_property_reply(x,
        xcb_get_property(x, 0, root, stacking, XCB_ATOM_WINDOW, 0, 16384), NULL);
    if (!r || r->format != 32 || !active) { free(r); goto done; }
    const xcb_window_t *list = xcb_get_property_value(r);
    const char *name = app_id();
    const size_t len = strlen(name) + 1;
    for (uint32_t i = r->value_len; i > 0; --i) {
        xcb_window_t win = list[i-1];
        xcb_get_property_reply_t *wm = xcb_get_property_reply(x,
            xcb_get_property(x, 0, win, XCB_ATOM_WM_CLASS, XCB_ATOM_STRING, 0, 128), NULL);
        bool match = wm && xcb_get_property_value_length(wm) >= (int)len &&
                     !memcmp(xcb_get_property_value(wm), name, len);
        free(wm);
        if (!match) continue;
        xcb_client_message_event_t request = {
            .response_type = XCB_CLIENT_MESSAGE, .format = 32, .window = win,
            .type = active, .data.data32 = {2, XCB_CURRENT_TIME, 0, 0, 0}
        };
        xcb_generic_error_t *error = xcb_request_check(x, xcb_send_event_checked(x, 0, root,
            XCB_EVENT_MASK_SUBSTRUCTURE_REDIRECT | XCB_EVENT_MASK_SUBSTRUCTURE_NOTIFY, (const char *)&request));
        sent = !error && !xcb_connection_has_error(x);
        free(error);
        break;
    }
    free(r);
done:
    xcb_disconnect(x);
    return sent;
}
