// The clipboard: words, a page's HTML, pictures and files, both ways, by X here and by Wayland's data control in clip_wl.c. (Blood's own takes and gives text only.)
// All of it on a thread and a connection of its own, which also has what was copied till another app copies something.
#include "native.h"
#include <errno.h>
#include <fcntl.h>
#include <poll.h>
#include <pthread.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>
#include <xcb/xcb.h>

typedef struct { const char *kind; uint8_t *p; size_t n; } Has;
typedef struct Job { struct Job *next; Has has[4]; int count; bool gives, done; uint32_t window; char *key; } Job;   // gives: it's copied; else it's a paste
// A large one is given a piece at a time (ICCCM's INCR).
typedef struct Giving { struct Giving *next; xcb_window_t to; xcb_atom_t in, kind; uint8_t *p; size_t n, at; int64_t until; } Giving;

static pthread_mutex_t g_mu = PTHREAD_MUTEX_INITIALIZER;
static Job *g_jobs;
static int g_pipe[2] = { -1, -1 };
static bool g_on, g_wl;

static xcb_connection_t *x;
static xcb_window_t own;
static Job *g_mine;
static Giving *g_giving;
static size_t g_piece;
enum { CLIPBOARD, TARGETS, UTF8, PLAIN, TEXT, INCR, HTML, PNG, JPEG, GIF, WEBP, URIS, GNOME, INTO, STAMP, ATOMS };
static const char *const NAMES[ATOMS] = { "CLIPBOARD", "TARGETS", "UTF8_STRING", "text/plain;charset=utf-8", "TEXT", "INCR", "text/html", "image/png", "image/jpeg", "image/gif", "image/webp",
    "text/uri-list", "x-special/gnome-copied-files", "BAUDE_CLIP", "TIMESTAMP" };
static xcb_atom_t A[ATOMS];

static int64_t ms(void) { struct timespec t; clock_gettime(CLOCK_MONOTONIC, &t); return (int64_t)t.tv_sec * 1000 + t.tv_nsec / 1000000; }
static void job_free(Job *j) { if (!j) return; for (int i = 0; i < j->count; i++) free(j->has[i].p); free(j->key); free(j); }
static const Has *has(const Job *j, const char *kind) { for (int i = 0; j && i < j->count; i++) if (!strcmp(j->has[i].kind, kind)) return &j->has[i]; return NULL; }

// ---- Giving

static const char *kind_of(xcb_atom_t t) { return t == A[UTF8] || t == A[PLAIN] || t == A[TEXT] || t == XCB_ATOM_STRING ? "text" : t == A[HTML] ? "html" : t == A[PNG] ? "png" : t == A[URIS] ? "uris" : t == A[GNOME] ? "gnome" : ""; }
static void gives(const xcb_selection_request_event_t *e) {
    xcb_atom_t in = e->property ? e->property : e->target;
    const Has *h = NULL;
    if (e->target == A[TARGETS]) {
        xcb_atom_t all[12];
        uint32_t n = 0;
        all[n++] = A[TARGETS];
        if (has(g_mine, "text")) { all[n++] = A[UTF8]; all[n++] = A[PLAIN]; all[n++] = A[TEXT]; all[n++] = XCB_ATOM_STRING; }
        if (has(g_mine, "html")) all[n++] = A[HTML];
        if (has(g_mine, "png")) all[n++] = A[PNG];
        if (has(g_mine, "uris")) { all[n++] = A[URIS]; all[n++] = A[GNOME]; }
        xcb_change_property(x, XCB_PROP_MODE_REPLACE, e->requestor, in, XCB_ATOM_ATOM, 32, n, all);
    } else if ((h = has(g_mine, kind_of(e->target)))) {
        xcb_atom_t kind = e->target == A[TEXT] ? A[UTF8] : e->target;
        if (h->n <= g_piece) xcb_change_property(x, XCB_PROP_MODE_REPLACE, e->requestor, in, kind, 8, (uint32_t)h->n, h->p);
        else {
            Giving *g = malloc(sizeof *g);
            *g = (Giving){ g_giving, e->requestor, in, kind, malloc(h->n), h->n, 0, ms() + 10000 };
            memcpy(g->p, h->p, h->n);
            g_giving = g;
            uint32_t want = XCB_EVENT_MASK_PROPERTY_CHANGE, size = (uint32_t)h->n;
            xcb_change_window_attributes(x, e->requestor, XCB_CW_EVENT_MASK, &want);
            xcb_change_property(x, XCB_PROP_MODE_REPLACE, e->requestor, in, A[INCR], 32, 1, &size);
        }
    } else in = XCB_ATOM_NONE;
    xcb_selection_notify_event_t say = { .response_type = XCB_SELECTION_NOTIFY, .time = e->time, .requestor = e->requestor, .selection = e->selection, .target = e->target, .property = in };
    char whole[32] = { 0 };
    memcpy(whole, &say, sizeof say);
    xcb_send_event(x, 0, e->requestor, 0, whole);
    xcb_flush(x);
}
static void gives_on(const xcb_property_notify_event_t *e) {
    for (Giving **at = &g_giving, *g; (g = *at);) {
        bool over = ms() > g->until;
        if (!over && e && e->state == XCB_PROPERTY_DELETE && g->to == e->window && g->in == e->atom) {
            size_t n = g->n - g->at < g_piece ? g->n - g->at : g_piece;
            xcb_change_property(x, XCB_PROP_MODE_REPLACE, g->to, g->in, g->kind, 8, (uint32_t)n, g->p + g->at);
            xcb_flush(x);
            over = !n;
            g->at += n;
            g->until = ms() + 10000;
        }
        if (!over) { at = &g->next; continue; }
        *at = g->next;
        free(g->p);
        free(g);
    }
}
static void hears(xcb_generic_event_t *e) {
    switch (e->response_type & 127) {
        case XCB_SELECTION_REQUEST: gives((xcb_selection_request_event_t *)e); break;
        case XCB_SELECTION_CLEAR: job_free(g_mine); g_mine = NULL; break;
        case XCB_PROPERTY_NOTIFY: gives_on((xcb_property_notify_event_t *)e); break;
    }
}

// ---- Asking

// The next of what's waited for, within the time; what else comes meanwhile is seen to.
static xcb_generic_event_t *waits(int type, int64_t until) {
    for (;;) {
        xcb_generic_event_t *e = xcb_poll_for_event(x);
        if (e) {
            int is = e->response_type & 127;
            if (is == type && (type != XCB_PROPERTY_NOTIFY || (((xcb_property_notify_event_t *)e)->window == own && ((xcb_property_notify_event_t *)e)->state == XCB_PROPERTY_NEW_VALUE))) return e;
            hears(e);
            free(e);
            continue;
        }
        int64_t left = until - ms();
        struct pollfd p = { xcb_get_file_descriptor(x), POLLIN, 0 };
        if (left <= 0 || xcb_connection_has_error(x) || poll(&p, 1, (int)left) < 0) return NULL;
    }
}
static void reads(Text *t, xcb_atom_t *kind) {
    for (uint32_t at = 0;;) {
        xcb_get_property_reply_t *r = xcb_get_property_reply(x, xcb_get_property(x, 0, own, A[INTO], XCB_ATOM_ANY, at, 1 << 18), NULL);
        if (!r) return;
        *kind = r->type;
        put(t, xcb_get_property_value(r), (size_t)xcb_get_property_value_length(r));
        at += (uint32_t)xcb_get_property_value_length(r) / 4;
        bool more = r->bytes_after && t->n < (size_t)96 << 20;
        free(r);
        if (!more) break;
    }
    xcb_delete_property(x, own, A[INTO]);
    xcb_flush(x);
}
// What the clipboard's owner gives for it; false for nothing.
static bool asks(xcb_atom_t target, Text *t) {
    int64_t until = ms() + 3000;
    *t = (Text){ 0 };
    xcb_delete_property(x, own, A[INTO]);
    xcb_convert_selection(x, own, A[CLIPBOARD], target, A[INTO], XCB_CURRENT_TIME);
    xcb_flush(x);
    for (;;) {
        xcb_selection_notify_event_t *e = (void *)waits(XCB_SELECTION_NOTIFY, until);
        if (!e) return false;
        bool its = e->target == target, none = !e->property;
        free(e);
        if (!its) continue;
        if (none) return false;
        break;
    }
    // (what told of its being put there is behind us)
    for (xcb_generic_event_t *e; (e = xcb_poll_for_event(x)); free(e)) hears(e);
    xcb_atom_t kind = 0;
    reads(t, &kind);
    if (kind != A[INCR]) return t->n > 0;
    t->n = 0;
    for (;;) {
        xcb_generic_event_t *e = waits(XCB_PROPERTY_NOTIFY, ms() + 3000);
        size_t was = t->n;
        if (!e) return false;
        free(e);
        reads(t, &kind);
        if (t->n == was) return t->n > 0;
        if (t->n > (size_t)96 << 20) return false;
    }
}

static int hex(char c) { return c >= '0' && c <= '9' ? c - '0' : (c | 32) >= 'a' && (c | 32) <= 'f' ? (c | 32) - 'a' + 10 : -1; }
// `file://` lines as a list of paths.
static int paths_of(Text *out, const Text *t) {
    int n = 0;
    for (size_t i = 0; i < t->n;) {
        size_t end = i;
        while (end < t->n && t->p[end] != '\n' && t->p[end] != '\r' && t->p[end]) end++;
        if (end - i > 7 && !memcmp(t->p + i, "file://", 7)) {
            size_t k = i + 7;
            while (k < end && t->p[k] != '/') k++;
            Text p = { 0 };
            for (; k < end; k++) {
                char c = t->p[k];
                if (c == '%' && k + 2 < end && hex(t->p[k + 1]) >= 0 && hex(t->p[k + 2]) >= 0) { c = (char)(hex(t->p[k + 1]) * 16 + hex(t->p[k + 2])); k += 2; }
                put(&p, &c, 1);
            }
            if (p.n) { if (n++) puts_(out, ","); quote_n(out, p.p, p.n); }
            free(p.p);
        }
        i = end + 1;
    }
    return n;
}
static bool given(const char *kind, Text *t, int from) {
    free(t->p);
    *t = (Text){ 0 };
    if (!g_mine) return g_wl ? wl_clip_ask(NAMES[from], t) : asks(A[from], t);
    const Has *h = has(g_mine, kind);
    if (h) put(t, h->p, h->n);
    return h != NULL;
}
static void pastes(Job *j) {
    // (what another program has just put there is said by now)
    if (g_wl) wl_clip_all();
    Text out = { 0 }, all = { 0 }, t = { 0 };
    bool can[ATOMS] = { 0 };
    int files = 0;
    size_t words = 0;
    if (g_mine) {
        can[UTF8] = has(g_mine, "text") != NULL;
        can[HTML] = has(g_mine, "html") != NULL;
        can[PNG] = has(g_mine, "png") != NULL;
        can[URIS] = has(g_mine, "uris") != NULL;
    } else if (g_wl) {
        for (int k = 0; k < ATOMS; k++) can[k] = wl_clip_has(NAMES[k]);
    } else if (asks(A[TARGETS], &all)) {
        for (size_t i = 0; i + 4 <= all.n; i += 4) { xcb_atom_t a; memcpy(&a, all.p + i, 4); for (int k = 0; k < ATOMS; k++) if (A[k] == a) can[k] = true; if (a == XCB_ATOM_STRING) can[TEXT] = true; }
    } else can[UTF8] = true;
    free(all.p);
    puts_(&out, "{\"text\":");
    if ((can[UTF8] || can[PLAIN] || can[TEXT]) && given("text", &t, can[UTF8] ? UTF8 : can[PLAIN] ? PLAIN : TEXT)) { quote_n(&out, t.p, t.n); words = t.n; }
    else puts_(&out, "\"\"");
    if (can[HTML] && given("html", &t, HTML)) {
        puts_(&out, ",\"html\":");
        // (Firefox writes it in two bytes a letter)
        if (t.n > 2 && (uint8_t)t.p[0] == 0xFF && (uint8_t)t.p[1] == 0xFE) {
            Text u = { 0 };
            for (size_t i = 2; i + 1 < t.n; i += 2) {
                uint32_t c = (uint8_t)t.p[i] | (uint32_t)(uint8_t)t.p[i + 1] << 8;
                if (c >= 0xD800 && c < 0xDC00 && i + 3 < t.n) { c = 0x10000 + ((c - 0xD800) << 10) + (((uint8_t)t.p[i + 2] | (uint32_t)(uint8_t)t.p[i + 3] << 8) - 0xDC00); i += 2; }
                char b[4];
                size_t n = c < 0x80 ? (b[0] = (char)c, 1) : c < 0x800 ? (b[0] = (char)(0xC0 | c >> 6), b[1] = (char)(0x80 | (c & 63)), 2)
                    : c < 0x10000 ? (b[0] = (char)(0xE0 | c >> 12), b[1] = (char)(0x80 | (c >> 6 & 63)), b[2] = (char)(0x80 | (c & 63)), 3)
                    : (b[0] = (char)(0xF0 | (c >> 18 & 7)), b[1] = (char)(0x80 | (c >> 12 & 63)), b[2] = (char)(0x80 | (c >> 6 & 63)), b[3] = (char)(0x80 | (c & 63)), 4);
                put(&u, b, n);
            }
            quote_n(&out, u.p ? u.p : "", u.n);
            free(u.p);
        } else quote_n(&out, t.p, t.n);
    }
    puts_(&out, ",\"files\":[");
    if (can[URIS] && given("uris", &t, URIS)) files = paths_of(&out, &t);
    puts_(&out, "]");
    static const int pictures[] = { PNG, JPEG, GIF, WEBP };
    for (int i = 0; i < 4 && !files && !words; i++) {
        if (!can[pictures[i]] || !given("png", &t, pictures[i])) continue;
        char *ready = picture_ready((uint8_t *)t.p, t.n), *data = ready ? strstr(ready, "\"data\":") : NULL;
        // (its bytes are the answer's `picture`)
        if (data) { putf(&out, ",%.*s\"picture\":", (int)(data - ready), ready); puts_(&out, data + 7); }
        free(ready);
        if (data) break;
    }
    free(t.p);
    puts_(&out, "}");
    answer(j->window, j->key, out.p);
    free(out.p);
}

// ---- Under Wayland

// Another program wants it: written as fast as it reads, for as long as it does.
void clip_asked(const char *kind, int fd) {
    const Has *h = has(g_mine, !strcmp(kind, NAMES[HTML]) ? "html" : !strcmp(kind, NAMES[PNG]) ? "png" : !strcmp(kind, NAMES[URIS]) ? "uris" : !strcmp(kind, NAMES[GNOME]) ? "gnome" : "text");
    fcntl(fd, F_SETFL, O_NONBLOCK);
    for (size_t at = 0; h && at < h->n;) {
        ssize_t n = write(fd, h->p + at, h->n - at);
        if (n > 0) { at += (size_t)n; continue; }
        struct pollfd p = { fd, POLLOUT, 0 };
        if (n < 0 && errno != EAGAIN && errno != EINTR) return;
        if (poll(&p, 1, 3000) <= 0) return;
    }
}
void clip_lost(void) { job_free(g_mine); g_mine = NULL; }
static bool sets(Job *j) {
    const char *all[8];
    int n = 0;
    if (has(j, "text")) { all[n++] = NAMES[PLAIN]; all[n++] = NAMES[UTF8]; all[n++] = "text/plain"; }
    if (has(j, "html")) all[n++] = NAMES[HTML];
    if (has(j, "png")) all[n++] = NAMES[PNG];
    if (has(j, "uris")) { all[n++] = NAMES[URIS]; all[n++] = NAMES[GNOME]; }
    // (its own from here: it may be asked for before the call is back)
    job_free(g_mine);
    g_mine = j;
    if (n && wl_clip_set(all, n)) return true;
    g_mine = NULL;
    return false;
}

// ---- The thread

static void does(Job *j) {
    if (!j->gives) { pastes(j); job_free(j); return; }
    if (g_wl) {
        uint32_t window = j->window;
        char *key = strdup(j->key);
        if (sets(j)) answer(window, key, NULL); else { refuse(window, key, "it couldn't be copied"); job_free(j); }
        free(key);
        return;
    }
    job_free(g_mine);
    g_mine = NULL;
    xcb_set_selection_owner(x, own, A[CLIPBOARD], XCB_CURRENT_TIME);
    xcb_get_selection_owner_reply_t *r = xcb_get_selection_owner_reply(x, xcb_get_selection_owner(x, A[CLIPBOARD]), NULL);
    bool ok = r && r->owner == own;
    free(r);
    if (ok) answer(j->window, j->key, NULL); else refuse(j->window, j->key, "it couldn't be copied");
    if (ok) g_mine = j; else job_free(j);
}
static void *serves(void *none) {
    (void)none;
    for (;;) {
        bool lost;
        if (g_wl) lost = !wl_clip_turn();
        else {
            for (xcb_generic_event_t *e; (e = xcb_poll_for_event(x)); free(e)) hears(e);
            lost = xcb_connection_has_error(x) != 0;
        }
        pthread_mutex_lock(&g_mu);
        Job *j = g_jobs;
        if (lost) g_on = false;
        if (j) g_jobs = j->next;
        pthread_mutex_unlock(&g_mu);
        if (j && lost) { refuse(j->window, j->key, "the screen is gone"); job_free(j); continue; }
        if (lost) return NULL;
        if (j) { does(j); continue; }
        if (!g_wl) { gives_on(NULL); xcb_flush(x); }
        struct pollfd p[2] = { { g_wl ? wl_clip_fd() : xcb_get_file_descriptor(x), POLLIN, 0 }, { g_pipe[0], POLLIN, 0 } };
        poll(p, 2, g_giving ? 1000 : -1);
        char b[64];
        while (read(g_pipe[0], b, sizeof b) > 0) {}
    }
}
bool on_x(void) {
    const char *w = getenv("WAYLAND_DISPLAY"), *s = getenv("WAYLAND_SOCKET"), *d = getenv("DISPLAY");
    return !(w && *w) && !(s && *s) && d && *d;
}
static bool x_begins(void) {
    int screen = 0;
    x = xcb_connect(NULL, &screen);
    if (xcb_connection_has_error(x)) { xcb_disconnect(x); return false; }
    xcb_screen_iterator_t it = xcb_setup_roots_iterator(xcb_get_setup(x));
    while (screen-- > 0 && it.rem > 1) xcb_screen_next(&it);
    own = xcb_generate_id(x);
    uint32_t want = XCB_EVENT_MASK_PROPERTY_CHANGE;
    xcb_create_window(x, 0, own, it.data->root, 0, 0, 1, 1, 0, XCB_WINDOW_CLASS_INPUT_ONLY, it.data->root_visual, XCB_CW_EVENT_MASK, &want);
    xcb_intern_atom_cookie_t c[ATOMS];
    for (int i = 0; i < ATOMS; i++) c[i] = xcb_intern_atom(x, 0, (uint16_t)strlen(NAMES[i]), NAMES[i]);
    for (int i = 0; i < ATOMS; i++) { xcb_intern_atom_reply_t *r = xcb_intern_atom_reply(x, c[i], NULL); if (r) A[i] = r->atom; free(r); }
    g_piece = (size_t)xcb_get_maximum_request_length(x) * 4 - 1024;
    if (g_piece > 1 << 20) g_piece = 1 << 20;
    return true;
}
static void begins(void) {
    if (g_headless || g_quiet || pipe2(g_pipe, O_CLOEXEC | O_NONBLOCK)) return;
    g_wl = !on_x();
    own_display(true);
    bool on = g_wl ? wl_clip_begins() : x_begins();
    if (on) own_display_is(g_wl ? wl_clip_fd() : xcb_get_file_descriptor(x), true);
    own_display(false);
    if (!on) return;
    pthread_t t;
    if (pthread_create(&t, NULL, serves, NULL)) return;
    pthread_detach(t);
    g_on = true;
}
static bool takes(Job *j) {
    static pthread_once_t once = PTHREAD_ONCE_INIT;
    pthread_once(&once, begins);
    pthread_mutex_lock(&g_mu);
    bool on = g_on;
    Job **at = &g_jobs;
    while (*at) at = &(*at)->next;
    if (on) *at = j;
    pthread_mutex_unlock(&g_mu);
    if (on) (void)!write(g_pipe[1], "x", 1); else job_free(j);
    return on;
}

static void holds(Job *j, const char *kind, void *p, size_t n) { if (n && j->count < 4) j->has[j->count++] = (Has){ kind, p, n }; else free(p); }
// {text?, html?, png? (base64, or its path), files?}, or `words` alone. False where it's Blood's to do.
bool clip_give(uint32_t window, const char *key, const J *d, const char *words) {
    Job *j = calloc(1, sizeof *j);
    j->gives = true; j->window = window; j->key = strdup(key);
    const char *text = words ? words : j_str(d, "text"), *html = j_str(d, "html"), *png = j_str(d, "png");
    J *files = j_at(d, "files");
    size_t n = 0;
    holds(j, "text", strdup(text), strlen(text));
    holds(j, "html", strdup(html), strlen(html));
    if (*png) { uint8_t *p = *png == '/' && !access(png, F_OK) ? read_all(png, 0, &n) : unbase64(png, strlen(png), &n); if (p) holds(j, "png", p, n); }
    else if (files && files->kind == J_LIST && files->kids) {
        Text u = { 0 };
        for (J *f = files->kids; f; f = f->next) {
            if (f->kind != J_STR) continue;
            char *at = full(f->s);
            puts_(&u, "file://");
            for (const char *c = at; *c; c++) if (strchr("/-_.~", *c) || (*c >= '0' && *c <= '9') || ((*c | 32) >= 'a' && (*c | 32) <= 'z')) put(&u, c, 1); else putf(&u, "%%%02X", (uint8_t)*c);
            puts_(&u, "\r\n");
            free(at);
        }
        if (u.n) {
            Text g = { 0 };
            puts_(&g, "copy");
            for (size_t i = 0; i < u.n; i++) if (u.p[i] == '\r') { if (i + 2 < u.n) puts_(&g, "\n"); i++; } else { if (!i) puts_(&g, "\n"); put(&g, u.p + i, 1); }
            holds(j, "uris", u.p, u.n);
            holds(j, "gnome", g.p, g.n);
        }
    }
    return takes(j);
}
bool clip_take(uint32_t window, const char *key) {
    Job *j = calloc(1, sizeof *j);
    j->window = window; j->key = strdup(key);
    return takes(j);
}
