// The desktop, by D-Bus: notifications, choosing files, showing one in its folder, whether it's dark, its font, waking up; and by the kernel: the network,
// settings.json changed by another app, a signal to end. One thread has it all, and nobody waits for it.
#include "native.h"
#include <dbus/dbus.h>
#include <errno.h>
#include <fcntl.h>
#include <linux/netlink.h>
#include <linux/rtnetlink.h>
#include <poll.h>
#include <pthread.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <strings.h>
#include <sys/inotify.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <time.h>
#include <unistd.h>

#define NOTES "org.freedesktop.Notifications"
#define PORTAL "org.freedesktop.portal.Desktop"
#define PORTAL_AT "/org/freedesktop/portal/desktop"
#define UNITY "com.canonical.Unity.LauncherEntry"

static DBusConnection *g_bus, *g_system;
static int g_wake[2] = { -1, -1 }, g_signals[2] = { -1, -1 };
static pthread_t g_thread;
static bool g_running, g_quitting;

typedef struct Job { struct Job *next; void (*f)(void *); void *arg; } Job;
static pthread_mutex_t g_mu = PTHREAD_MUTEX_INITIALIZER;
static Job *g_first, **g_last = &g_first;
static bool g_ending;

static void on_desk(void (*f)(void *), void *arg) {
    Job *j = malloc(sizeof *j);
    *j = (Job){ NULL, f, arg };
    pthread_mutex_lock(&g_mu);
    *g_last = j;
    g_last = &j->next;
    pthread_mutex_unlock(&g_mu);
    if (g_wake[1] >= 0) (void)!write(g_wake[1], "", 1);
}

// ---- What's said over the bus

static void entry(DBusMessageIter *map, const char *key, const char *type, const void *value) {
    DBusMessageIter e, v;
    dbus_message_iter_open_container(map, DBUS_TYPE_DICT_ENTRY, NULL, &e);
    dbus_message_iter_append_basic(&e, DBUS_TYPE_STRING, &key);
    dbus_message_iter_open_container(&e, DBUS_TYPE_VARIANT, type, &v);
    if (!strcmp(type, "ay")) {
        // (a path, with its end)
        DBusMessageIter a;
        const char *s = value;
        dbus_message_iter_open_container(&v, DBUS_TYPE_ARRAY, "y", &a);
        dbus_message_iter_append_fixed_array(&a, DBUS_TYPE_BYTE, &s, (int)strlen(s) + 1);
        dbus_message_iter_close_container(&v, &a);
    } else dbus_message_iter_append_basic(&v, type[0], value);
    dbus_message_iter_close_container(&e, &v);
    dbus_message_iter_close_container(map, &e);
}
static void entry_s(DBusMessageIter *map, const char *key, const char *s) { entry(map, key, "s", &s); }
static void entry_b(DBusMessageIter *map, const char *key, bool on) { dbus_bool_t b = on; entry(map, key, "b", &b); }

// Only text D-Bus takes: valid UTF-8 without a NUL. (What isn't would have it end the connection.)
static char *clean(const char *s) {
    char *out = strdup(s);
    if (dbus_validate_utf8(out, NULL)) return out;
    Text t = { 0 };
    quote(&t, s);
    J *j = json_read(t.p, t.n);
    free(out);
    out = strdup(j && j->kind == J_STR ? j->s : "");
    json_free(j);
    free(t.p);
    return out;
}

static bool ask(DBusConnection *c, DBusMessage *m, DBusPendingCallNotifyFunction then, void *data) {
    DBusPendingCall *p = NULL;
    bool ok = c && dbus_connection_send_with_reply(c, m, &p, DBUS_TIMEOUT_INFINITE) && p && dbus_pending_call_set_notify(p, then, data, NULL);
    if (p) dbus_pending_call_unref(p);
    dbus_message_unref(m);
    if (ok) dbus_connection_flush(c);
    return ok;
}
// What came back; NULL and why not.
static DBusMessage *reply_of(DBusPendingCall *p, char **why) {
    DBusMessage *m = dbus_pending_call_steal_reply(p);
    DBusError e = DBUS_ERROR_INIT;
    *why = NULL;
    if (m && dbus_set_error_from_message(&e, m)) { *why = strdup(e.message ? e.message : e.name); dbus_error_free(&e); dbus_message_unref(m); return NULL; }
    return m;
}

// ---- Notifications

typedef struct Told { struct Told *next; char *id, *open; uint32_t n; bool gone; } Told;
static Told *g_told;
typedef struct { uint32_t window; char *key; J *d; Told *t; } Notice;

static Told *told(const char *id) { for (Told *t = g_told; t; t = t->next) if (!strcmp(t->id, id)) return t; return NULL; }
static void forget(Told *t) {
    for (Told **at = &g_told; *at; at = &(*at)->next) if (*at == t) { *at = t->next; free(t->id); free(t->open); free(t); return; }
}
static void take_back(uint32_t n) {
    DBusMessage *m = dbus_message_new_method_call(NOTES, "/org/freedesktop/Notifications", NOTES, "CloseNotification");
    dbus_message_append_args(m, DBUS_TYPE_UINT32, &n, DBUS_TYPE_INVALID);
    dbus_message_set_no_reply(m, TRUE);
    dbus_connection_send(g_bus, m, NULL);
    dbus_message_unref(m);
    dbus_connection_flush(g_bus);
}
static void notified(DBusPendingCall *p, void *arg) {
    Notice *x = arg;
    char *why;
    DBusMessage *m = reply_of(p, &why);
    if (m && dbus_message_get_args(m, NULL, DBUS_TYPE_UINT32, &x->t->n, DBUS_TYPE_INVALID)) {
        answer(x->window, x->key, NULL);
        // (taken back before it had a number)
        if (x->t->gone) { take_back(x->t->n); forget(x->t); }
    } else { refuse(x->window, x->key, why ? why : "notifications aren't answered here"); forget(x->t); }
    if (m) dbus_message_unref(m);
    free(why); free(x->key); json_free(x->d); free(x);
}

static void posts(void *arg) {
    Notice *x = arg;
    if (!g_bus) { refuse(x->window, x->key, "there's no desktop here to notify"); free(x->key); json_free(x->d); free(x); return; }
    // (the desktop finds it by its name once it's in the application menu; until then it's given as a file)
    char *logo = logo_file();
    const char *id = j_str(x->d, "id"), *app = !strcmp(app_name(), "record") ? "Record" : !strcmp(app_name(), "multiplex") ? "Multiplex" : !strcmp(app_name(), "emission") ? "Emission" : "Baude", *picture = j_str(x->d, "picture");
    char *title = clean(j_str(x->d, "title")), *said = clean(j_str(x->d, "body")), *icon = strdup(!logo || logo_known() ? app_id() : logo);
    // (a body may be read as markup: what's in it is said as it is)
    Text body = { 0 };
    put(&body, "", 0);
    for (const char *c = said; *c; c++) if (*c == '&') puts_(&body, "&amp;"); else if (*c == '<') puts_(&body, "&lt;"); else if (*c == '>') puts_(&body, "&gt;"); else put(&body, c, 1);
    if (*picture) {
        size_t n;
        uint8_t *p = unbase64(picture, strlen(picture), &n);
        uint64_t h = 1469598103934665603u;
        for (size_t i = 0; i < n; i++) h = (h ^ p[i]) * 1099511628211u;
        for (const char *c = logo; c && *c; c++) h = (h ^ (uint8_t)*c) * 1099511628211u;
        char *in = strf("%s/pictures", g_folder), *at = strf("%s/from-%016llx.png", in, (unsigned long long)h);
        make_folder(in);
        if (!access(at, R_OK) || picture_round(p, n, logo, at)) { free(icon); icon = strdup(at); }
        free(in); free(at); free(p);
    }
    Told *t = *id ? told(id) : NULL;
    if (!t) { t = calloc(1, sizeof *t); t->id = strdup(id); t->next = g_told; g_told = t; }
    Text open = { 0 };
    J *o = j_at(x->d, "open");
    if (o) put_json(&open, o); else puts_(&open, "{}");
    free(t->open);
    t->open = open.p;
    t->gone = false;
    x->t = t;
    DBusMessage *m = dbus_message_new_method_call(NOTES, "/org/freedesktop/Notifications", NOTES, "Notify");
    DBusMessageIter i, a;
    const char *entry_id = app_id(), *label = *j_str(x->d, "button") ? j_str(x->d, "button") : "", *by = "default", *text = body.p;
    int32_t ms = -1;
    dbus_message_iter_init_append(m, &i);
    dbus_message_iter_append_basic(&i, DBUS_TYPE_STRING, &app);
    dbus_message_iter_append_basic(&i, DBUS_TYPE_UINT32, &t->n);
    dbus_message_iter_append_basic(&i, DBUS_TYPE_STRING, &icon);
    dbus_message_iter_append_basic(&i, DBUS_TYPE_STRING, &title);
    dbus_message_iter_append_basic(&i, DBUS_TYPE_STRING, &text);
    dbus_message_iter_open_container(&i, DBUS_TYPE_ARRAY, "s", &a);
    // (a press on the notification itself, and its button)
    dbus_message_iter_append_basic(&a, DBUS_TYPE_STRING, &by);
    dbus_message_iter_append_basic(&a, DBUS_TYPE_STRING, &label);
    if (*label) { by = "open"; dbus_message_iter_append_basic(&a, DBUS_TYPE_STRING, &by); dbus_message_iter_append_basic(&a, DBUS_TYPE_STRING, &label); }
    dbus_message_iter_close_container(&i, &a);
    dbus_message_iter_open_container(&i, DBUS_TYPE_ARRAY, "{sv}", &a);
    entry_s(&a, "desktop-entry", entry_id);
    if (*icon == '/') entry_s(&a, "image-path", icon);
    dbus_message_iter_close_container(&i, &a);
    dbus_message_iter_append_basic(&i, DBUS_TYPE_INT32, &ms);
    if (!ask(g_bus, m, notified, x)) { refuse(x->window, x->key, "notifications aren't answered here"); forget(t); free(x->key); json_free(x->d); free(x); }
    free(title); free(said); free(icon); free(body.p); free(logo);
}
static void takes_back(void *arg) {
    Told *t = told(arg);
    if (t && g_bus) { if (t->n) { take_back(t->n); forget(t); } else t->gone = true; }
    free(arg);
}
// (in a test nothing's posted, unless it brings a desktop of its own)
static bool mute(void) { return g_headless || (g_quiet && !getenv("BAUDE_NOTIFY")); }
void notify(uint32_t window, const char *key, J *d) {
    note("! notify %s | %s%s", j_str(d, "title"), j_str(d, "body"), *j_str(d, "picture") ? " | with a picture" : "");
    if (mute()) { answer(window, key, NULL); json_free(d); return; }
    Notice *x = malloc(sizeof *x);
    *x = (Notice){ window, strdup(key), d, NULL };
    on_desk(posts, x);
}
void unnotify(const char *id) {
    note("! unnotify %s", id);
    if (!mute()) on_desk(takes_back, strdup(id));
}

// ---- Choosing files, and where to save

typedef struct Choice { struct Choice *next; uint32_t window, n; char *key, *handle; J *d; bool saves; } Choice;
static Choice *g_choices;
static void choice_free(Choice *c) {
    for (Choice **at = &g_choices; *at; at = &(*at)->next) if (*at == c) { *at = c->next; break; }
    free(c->key); free(c->handle); json_free(c->d); free(c);
}
// An address of a file as its path; NULL for another's.
static char *path_of(const char *uri) {
    if (strncmp(uri, "file://", 7)) return NULL;
    const char *at = strchr(uri + 7, '/');
    if (!at) return NULL;
    char *out = malloc(strlen(at) + 1), *to = out;
    for (; *at; at++) {
        char hex[3] = { at[0] == '%' && at[1] ? at[1] : 0, at[0] == '%' && at[1] ? at[2] : 0, 0 }, *end = hex;
        long v = hex[0] && hex[1] ? strtol(hex, &end, 16) : 0;
        if (v > 0 && end == hex + 2) { *to++ = (char)v; at += 2; } else *to++ = *at;
    }
    *to = 0;
    return out;
}
static void saves_to(uint32_t window, const char *key, const J *d, const char *to) {
    // (`path`: a file of ours that's saved elsewhere, as a page's PDF)
    size_t n = 0;
    uint8_t *p = NULL;
    const char *from = j_str(d, "path"), *data = j_str(d, "data"), *text = j_str(d, "text"), *why = NULL;
    if (*from) { p = read_all(from, 0, &n); if (!p) why = strerror(errno); }
    else if (*data) p = unbase64(data, strlen(data), &n);
    if (!why) why = p ? write_whole(to, p, n, 0644) : write_whole(to, text, strlen(text), 0644);
    if (why) refuse(window, key, why);
    else { Text t = { 0 }; puts_(&t, "{\"path\":"); quote(&t, to); puts_(&t, "}"); answer(window, key, t.p); free(t.p); }
    free(p);
}
static void says_files(uint32_t window, const char *key, char **paths, int count) {
    Text t = { 0 };
    puts_(&t, "{\"files\":[");
    for (int i = 0; i < count; i++) { puts_(&t, i ? ",{" : "{"); about_file(&t, paths[i]); puts_(&t, "}"); }
    puts_(&t, "]}");
    answer(window, key, t.p);
    free(t.p);
}
// (a big one is written elsewhere than on this thread)
typedef struct { Choice *c; char *to; } Saving;
static void saving(void *arg) {
    Saving *s = arg;
    saves_to(s->c->window, s->c->key, s->c->d, s->to);
    free(s->to); free(s->c->key); free(s->c->handle); json_free(s->c->d); free(s->c); free(s);
}
static void chosen(Choice *c, DBusMessage *m) {
    DBusMessageIter i, map;
    char *paths[256];
    int count = 0;
    uint32_t code = 2;
    if (dbus_message_iter_init(m, &i) && dbus_message_iter_get_arg_type(&i) == DBUS_TYPE_UINT32) {
        dbus_message_iter_get_basic(&i, &code);
        if (!code && dbus_message_iter_next(&i) && dbus_message_iter_get_arg_type(&i) == DBUS_TYPE_ARRAY)
            for (dbus_message_iter_recurse(&i, &map); dbus_message_iter_get_arg_type(&map) == DBUS_TYPE_DICT_ENTRY; dbus_message_iter_next(&map)) {
                DBusMessageIter e, v, a;
                const char *name;
                dbus_message_iter_recurse(&map, &e);
                dbus_message_iter_get_basic(&e, &name);
                dbus_message_iter_next(&e);
                dbus_message_iter_recurse(&e, &v);
                if (strcmp(name, "uris") || dbus_message_iter_get_arg_type(&v) != DBUS_TYPE_ARRAY) continue;
                for (dbus_message_iter_recurse(&v, &a); dbus_message_iter_get_arg_type(&a) == DBUS_TYPE_STRING && count < 256; dbus_message_iter_next(&a)) {
                    const char *uri;
                    dbus_message_iter_get_basic(&a, &uri);
                    char *p = path_of(uri);
                    if (p) paths[count++] = p;
                }
            }
    }
    if (!c->saves) says_files(c->window, c->key, paths, count);
    else if (!count) answer(c->window, c->key, "{\"path\":\"\"}");
    else {
        for (Choice **at = &g_choices; *at; at = &(*at)->next) if (*at == c) { *at = c->next; break; }
        Saving *s = malloc(sizeof *s);
        *s = (Saving){ c, strdup(paths[0]) };
        away(saving, s);
        c = NULL;
    }
    while (count) free(paths[--count]);
    if (c) choice_free(c);
}
static void choosing(DBusPendingCall *p, void *arg) {
    // (what was chosen can come before this does, and the choice is gone then)
    Choice *c = g_choices;
    while (c && c->n != (uint32_t)(uintptr_t)arg) c = c->next;
    char *why;
    DBusMessage *m = reply_of(p, &why);
    const char *handle;
    if (!c) {}
    else if (!m) { refuse(c->window, c->key, why ? why : "there's nothing here to choose files with"); choice_free(c); }
    else if (dbus_message_get_args(m, NULL, DBUS_TYPE_OBJECT_PATH, &handle, DBUS_TYPE_INVALID)) { free(c->handle); c->handle = strdup(handle); }
    if (m) dbus_message_unref(m);
    free(why);
}
static void asks_files(void *arg) {
    Choice *c = arg;
    if (!g_bus) { refuse(c->window, c->key, "there's nothing here to choose files with"); choice_free(c); return; }
    static uint32_t count;
    c->n = ++count;
    c->next = g_choices;
    g_choices = c;
    char *token = strf("baude%u", c->n), *me = strdup(dbus_bus_get_unique_name(g_bus) + 1);
    for (char *x = me; *x; x++) if (*x == '.') *x = '_';
    // (the answer can come before the call's own does: where it will be is known)
    c->handle = strf(PORTAL_AT "/request/%s/%s", me, token);
    DBusMessage *m = dbus_message_new_method_call(PORTAL, PORTAL_AT, "org.freedesktop.portal.FileChooser", c->saves ? "SaveFile" : "OpenFile");
    DBusMessageIter i, a;
    const char *parent = "";
    char *title = clean(j_str(c->d, "title")), *at = full(j_str(c->d, "at")), *name = clean(j_str(c->d, "name"));
    char *last = strrchr(name, '/');
    if (c->saves && !*(last ? last + 1 : name)) { free(name); name = strdup("Untitled"); last = NULL; }
    dbus_message_iter_init_append(m, &i);
    dbus_message_iter_append_basic(&i, DBUS_TYPE_STRING, &parent);
    dbus_message_iter_append_basic(&i, DBUS_TYPE_STRING, &title);
    dbus_message_iter_open_container(&i, DBUS_TYPE_ARRAY, "{sv}", &a);
    entry_s(&a, "handle_token", token);
    if (c->saves) entry_s(&a, "current_name", last ? last + 1 : name);
    else {
        entry_b(&a, "multiple", j_on(c->d, "many"));
        entry_b(&a, "directory", j_on(c->d, "folders"));
        J *types = j_at(c->d, "types");
        if (types && types->kids && !j_on(c->d, "folders")) {
            // [("*.a *.b", [(0, "*.a"), (0, "*.b")])]
            Text all = { 0 };
            for (J *t = types->kids; t; t = t->next) if (t->kind == J_STR) putf(&all, "%s*.%s", all.n ? " " : "", t->s);
            char *shown = clean(all.p ? all.p : "");
            const char *key = "filters";
            DBusMessageIter e, v, list, one, globs;
            dbus_message_iter_open_container(&a, DBUS_TYPE_DICT_ENTRY, NULL, &e);
            dbus_message_iter_append_basic(&e, DBUS_TYPE_STRING, &key);
            dbus_message_iter_open_container(&e, DBUS_TYPE_VARIANT, "a(sa(us))", &v);
            dbus_message_iter_open_container(&v, DBUS_TYPE_ARRAY, "(sa(us))", &list);
            dbus_message_iter_open_container(&list, DBUS_TYPE_STRUCT, NULL, &one);
            dbus_message_iter_append_basic(&one, DBUS_TYPE_STRING, &shown);
            dbus_message_iter_open_container(&one, DBUS_TYPE_ARRAY, "(us)", &globs);
            for (J *t = types->kids; t; t = t->next) if (t->kind == J_STR) {
                DBusMessageIter g;
                uint32_t zero = 0;
                // (whichever way its letters are written)
                Text glob = { 0 };
                puts_(&glob, "*.");
                for (const char *x = t->s; *x; x++) { char l = *x | 32; if (l >= 'a' && l <= 'z') putf(&glob, "[%c%c]", l, l - 32); else put(&glob, x, 1); }
                char *g_text = clean(glob.p);
                dbus_message_iter_open_container(&globs, DBUS_TYPE_STRUCT, NULL, &g);
                dbus_message_iter_append_basic(&g, DBUS_TYPE_UINT32, &zero);
                dbus_message_iter_append_basic(&g, DBUS_TYPE_STRING, &g_text);
                dbus_message_iter_close_container(&globs, &g);
                free(g_text); free(glob.p);
            }
            dbus_message_iter_close_container(&one, &globs);
            dbus_message_iter_close_container(&list, &one);
            dbus_message_iter_close_container(&v, &list);
            dbus_message_iter_close_container(&e, &v);
            dbus_message_iter_close_container(&a, &e);
            free(shown); free(all.p);
        }
    }
    if (*at) entry(&a, "current_folder", "ay", at);
    dbus_message_iter_close_container(&i, &a);
    if (!ask(g_bus, m, choosing, (void *)(uintptr_t)c->n)) { refuse(c->window, c->key, "there's nothing here to choose files with"); choice_free(c); }
    free(token); free(me); free(title); free(at); free(name);
}
static void choose(uint32_t window, const char *key, J *d, bool saves) {
    Choice *c = calloc(1, sizeof *c);
    *c = (Choice){ .window = window, .key = strdup(key), .d = d, .saves = saves };
    on_desk(asks_files, c);
}
void pick(uint32_t window, const char *key, J *d) {
    if (!g_headless && !g_quiet) return choose(window, key, d, false);
    // (a test says what's chosen)
    const char *said = getenv("BAUDE_PICK");
    char *all = strdup(said ? said : ""), *paths[64], *rest = all, *one;
    int n = 0;
    while (n < 64 && (one = strsep(&rest, "|"))) if (*one) paths[n++] = one;
    says_files(window, key, paths, n);
    free(all);
    json_free(d);
}
void save(uint32_t window, const char *key, J *d) {
    if (!g_headless && !g_quiet) return choose(window, key, d, true);
    const char *at = getenv("BAUDE_SAVE"), *name = j_str(d, "name"), *last = strrchr(name, '/');
    if (last) name = last + 1;
    char *to = at && *at ? strf("%s/%s", at, *name ? name : "Untitled") : NULL;
    if (to) saves_to(window, key, d, to); else answer(window, key, "{\"path\":\"\"}");
    free(to);
    json_free(d);
}

// ---- A file shown in its folder

static char *uri_of(const char *path) {
    Text t = { 0 };
    puts_(&t, "file://");
    for (const char *c = path; *c; c++) if ((*c >= 'a' && *c <= 'z') || (*c >= 'A' && *c <= 'Z') || (*c >= '0' && *c <= '9') || strchr("/-_.~", *c)) put(&t, c, 1); else putf(&t, "%%%02X", (uint8_t)*c);
    return t.p;
}
typedef struct { uint32_t window; char *key, *path; } Show;
static void show_free(Show *s) { free(s->key); free(s->path); free(s); }
static void in_folder(void *arg) {
    Show *s = arg;
    char *in = strdup(s->path), *last = strrchr(in, '/');
    if (last && last != in) *last = 0;
    char *argv[] = { "xdg-open", in, NULL };
    int none = open("/dev/null", O_RDWR | O_CLOEXEC);
    if (spawn(argv, NULL, NULL, none, none, none)) answer(s->window, s->key, NULL); else refuse(s->window, s->key, strerror(errno));
    if (none >= 0) close(none);
    free(in);
    show_free(s);
}
static void showed(DBusPendingCall *p, void *arg) {
    Show *s = arg;
    char *why;
    DBusMessage *m = reply_of(p, &why);
    // (no file manager says it can: the folder's opened)
    if (m) { answer(s->window, s->key, NULL); dbus_message_unref(m); show_free(s); } else in_folder(s);
    free(why);
}
static void shows(void *arg) {
    Show *s = arg;
    if (!g_bus) return in_folder(s);
    DBusMessage *m = dbus_message_new_method_call("org.freedesktop.FileManager1", "/org/freedesktop/FileManager1", "org.freedesktop.FileManager1", "ShowItems");
    char *uri = uri_of(s->path), **uris = &uri;
    const char *none = "";
    dbus_message_append_args(m, DBUS_TYPE_ARRAY, DBUS_TYPE_STRING, &uris, 1, DBUS_TYPE_STRING, &none, DBUS_TYPE_INVALID);
    free(uri);
    if (!ask(g_bus, m, showed, s)) in_folder(s);
}
void reveal(uint32_t window, const char *key, const char *path) {
    char *at = full(path);
    note("! reveal %s", at);
    if (access(at, F_OK)) refuse(window, key, "it isn't there");
    else if (g_headless || g_quiet) answer(window, key, NULL);
    else { Show *s = malloc(sizeof *s); *s = (Show){ window, strdup(key), at }; on_desk(shows, s); return; }
    free(at);
}

// ---- The number on its icon, where the desktop's dock shows one

static void badges(void *arg) {
    char *text = arg, *end = text;
    long long n = strtoll(text, &end, 10);
    bool on = end != text && n > 0;
    if (g_bus) {
        DBusMessage *m = dbus_message_new_signal("/dev/baude/Blood", UNITY, "Update");
        DBusMessageIter i, a;
        char *app = strf("application://%s.desktop", app_id());
        int64_t v = on ? n : 0;
        dbus_message_iter_init_append(m, &i);
        dbus_message_iter_append_basic(&i, DBUS_TYPE_STRING, &app);
        dbus_message_iter_open_container(&i, DBUS_TYPE_ARRAY, "{sv}", &a);
        entry(&a, "count", "x", &v);
        entry_b(&a, "count-visible", on);
        dbus_message_iter_close_container(&i, &a);
        dbus_connection_send(g_bus, m, NULL);
        dbus_message_unref(m);
        dbus_connection_flush(g_bus);
        free(app);
    }
    free(text);
}
void badge(const char *text) { if (!mute()) on_desk(badges, strdup(text)); }

// ---- What the desktop looks like

static struct { bool dark, still, contrast; } g_looks = { true, false, false };
static char *g_font;
static pthread_mutex_t g_font_mu = PTHREAD_MUTEX_INITIALIZER;
char *desk_font(void) {
    pthread_mutex_lock(&g_font_mu);
    char *s = g_font ? strdup(g_font) : NULL;
    pthread_mutex_unlock(&g_font_mu);
    return s;
}
static void says_looks(void) {
    char *t = strf("{\"dark\":%s,\"still\":%s,\"contrast\":%s,\"clear\":true}", g_looks.dark ? "true" : "false", g_looks.still ? "true" : "false", g_looks.contrast ? "true" : "false");
    tell(EVERY, "looks", t);
    free(t);
}
// 'Adwaita Sans 11' is Adwaita Sans.
static void font_said(const char *s) {
    char *f = strdup(s), *comma = strchr(f, ',');
    if (comma) *comma = 0;
    char *last = strrchr(f, ' '), *end = last;
    if (last) { (void)strtod(last + 1, &end); if (end != last + 1 && !*end) *last = 0; }
    pthread_mutex_lock(&g_font_mu);
    bool other = *f && (!g_font || strcmp(g_font, f));
    if (other) { free(g_font); g_font = f; } else free(f);
    pthread_mutex_unlock(&g_font_mu);
    if (other) tell(EVERY, "fonts", NULL);
}
static void setting(const char *of, const char *key, DBusMessageIter *v) {
    while (dbus_message_iter_get_arg_type(v) == DBUS_TYPE_VARIANT) { DBusMessageIter in; dbus_message_iter_recurse(v, &in); *v = in; }
    int type = dbus_message_iter_get_arg_type(v);
    uint32_t n = 0;
    if (type == DBUS_TYPE_UINT32) dbus_message_iter_get_basic(v, &n);
    if (!strcmp(of, "org.freedesktop.appearance") && type == DBUS_TYPE_UINT32) {
        // (1: dark, 2: light, 0: it doesn't say, which is light everywhere)
        if (!strcmp(key, "color-scheme")) g_looks.dark = n == 1;
        else if (!strcmp(key, "contrast")) g_looks.contrast = n == 1;
        else if (!strcmp(key, "reduced-motion")) g_looks.still = n == 1;
        else return;
        says_looks();
    } else if (!strcmp(of, "org.gnome.desktop.interface")) {
        if (!strcmp(key, "font-name") && type == DBUS_TYPE_STRING) { const char *s; dbus_message_iter_get_basic(v, &s); font_said(s); }
        if (!strcmp(key, "enable-animations") && type == DBUS_TYPE_BOOLEAN) { dbus_bool_t b; dbus_message_iter_get_basic(v, &b); g_looks.still = !b; says_looks(); }
    }
}
static void setting_read(DBusPendingCall *p, void *arg) {
    const char *const *which = arg;
    char *why;
    DBusMessage *m = reply_of(p, &why);
    DBusMessageIter i;
    if (m && dbus_message_iter_init(m, &i)) setting(which[0], which[1], &i);
    if (m) dbus_message_unref(m);
    free(why);
}
static void ask_settings(void) {
    static const char *const WHICH[][2] = { { "org.freedesktop.appearance", "color-scheme" }, { "org.freedesktop.appearance", "contrast" }, { "org.gnome.desktop.interface", "font-name" }, { "org.gnome.desktop.interface", "enable-animations" }, { "org.freedesktop.appearance", "reduced-motion" } };
    for (int k = 0; k < 5; k++) {
        DBusMessage *m = dbus_message_new_method_call(PORTAL, PORTAL_AT, "org.freedesktop.portal.Settings", "Read");
        dbus_message_append_args(m, DBUS_TYPE_STRING, &WHICH[k][0], DBUS_TYPE_STRING, &WHICH[k][1], DBUS_TYPE_INVALID);
        ask(g_bus, m, setting_read, (void *)WHICH[k]);
    }
}

// ---- What's heard

static void opened(uint32_t n) {
    for (Told *t = g_told; t; t = t->next) if (t->n == n) { tell(0, "opened", t->open); return; }
}
static DBusHandlerResult hears(DBusConnection *c, DBusMessage *m, void *none) {
    (void)c; (void)none;
    uint32_t n, why;
    const char *s, *k;
    if (dbus_message_is_signal(m, NOTES, "ActionInvoked") && dbus_message_get_args(m, NULL, DBUS_TYPE_UINT32, &n, DBUS_TYPE_STRING, &s, DBUS_TYPE_INVALID)) { if (!strcmp(s, "default") || !strcmp(s, "open")) opened(n); }
    else if (dbus_message_is_signal(m, NOTES, "NotificationClosed") && dbus_message_get_args(m, NULL, DBUS_TYPE_UINT32, &n, DBUS_TYPE_UINT32, &why, DBUS_TYPE_INVALID)) {
        // (one whose time is up may still be pressed in the desktop's list)
        if (why != 1) for (Told *t = g_told; t; t = t->next) if (t->n == n) { forget(t); break; }
    } else if (dbus_message_is_signal(m, "org.freedesktop.portal.Request", "Response")) {
        for (Choice *x = g_choices; x; x = x->next) if (dbus_message_has_path(m, x->handle)) { chosen(x, m); break; }
    } else if (dbus_message_is_signal(m, "org.freedesktop.portal.Settings", "SettingChanged")) {
        DBusMessageIter i;
        if (dbus_message_iter_init(m, &i) && dbus_message_iter_get_arg_type(&i) == DBUS_TYPE_STRING) {
            dbus_message_iter_get_basic(&i, &s);
            if (dbus_message_iter_next(&i) && dbus_message_iter_get_arg_type(&i) == DBUS_TYPE_STRING) { dbus_message_iter_get_basic(&i, &k); dbus_message_iter_next(&i); setting(s, k, &i); }
        }
    } else if (dbus_message_is_signal(m, "org.freedesktop.login1.Manager", "PrepareForSleep")) {
        dbus_bool_t going;
        if (dbus_message_get_args(m, NULL, DBUS_TYPE_BOOLEAN, &going, DBUS_TYPE_INVALID) && !going) tell(EVERY, "woke", NULL);
    } else if (dbus_message_is_signal(m, "org.freedesktop.DBus.Properties", "PropertiesChanged") && dbus_message_has_path(m, "/org/freedesktop/timedate1")) zone();
    else return DBUS_HANDLER_RESULT_NOT_YET_HANDLED;
    return DBUS_HANDLER_RESULT_HANDLED;
}

static DBusConnection *join(DBusBusType which) {
    DBusError e = DBUS_ERROR_INIT;
    DBusConnection *c = dbus_bus_get_private(which, &e);
    if (!c) { note("! no %s bus: %s", which == DBUS_BUS_SESSION ? "session" : "system", e.message ? e.message : ""); dbus_error_free(&e); return NULL; }
    dbus_connection_set_exit_on_disconnect(c, FALSE);
    dbus_connection_add_filter(c, hears, NULL, NULL);
    return c;
}
static DBusConnection *leave(DBusConnection *c) { if (c) { dbus_connection_close(c); dbus_connection_unref(c); } return NULL; }

// Which way out there is, and whether there's one: another network is news, though it was up before and after.
static char *g_way;
static void look_out(bool say) {
    FILE *f = fopen("/proc/net/route", "re");
    char line[256], name[64];
    unsigned long to, by, flags;
    Text t = { 0 };
    put(&t, "", 0);
    while (f && fgets(line, sizeof line, f)) if (sscanf(line, "%63s %lx %lx %lx", name, &to, &by, &flags) == 4 && !to && (flags & 1)) putf(&t, "%s %lx;", name, by);
    if (f) fclose(f);
    // (and by IPv6 alone)
    f = fopen("/proc/net/ipv6_route", "re");
    while (!t.n && f && fgets(line, sizeof line, f)) if (!strncmp(line, "00000000000000000000000000000000 00 ", 36) && !strstr(line, " lo\n")) putf(&t, "6");
    if (f) fclose(f);
    if (say && g_way && strcmp(g_way, t.p)) tell(EVERY, "net", t.n ? "{\"up\":true}" : "{\"up\":false}");
    free(g_way);
    g_way = t.p;
}

static void signalled(int which) { char c = (char)which; int e = errno; (void)!write(g_signals[1], &c, 1); errno = e; }

// Told to the loop, which may be asleep: it writes down what's to be, then ends. Should it not come to that, it's ended all the same.
static void *ends(void *none) { (void)none; sleep(5); note("! ended where it stood"); _exit(1); }
void app_quits(void) {
    if (g_quitting) return;
    g_quitting = true;
    note("! quits");
    wake();
    pthread_t t;
    if (!pthread_create(&t, NULL, ends, NULL)) pthread_detach(t);
}
uint32_t native_quitting(void) { return g_quitting; }

static void *desk(void *none) {
    (void)none;
    bool bus = !mute();
    dbus_threads_init_default();
    if (bus && (g_bus = join(DBUS_BUS_SESSION))) {
        dbus_bus_add_match(g_bus, "type='signal',interface='" NOTES "'", NULL);
        dbus_bus_add_match(g_bus, "type='signal',interface='org.freedesktop.portal.Request',member='Response'", NULL);
        dbus_bus_add_match(g_bus, "type='signal',interface='org.freedesktop.portal.Settings',member='SettingChanged'", NULL);
        ask_settings();
    }
    if (!g_headless && !g_quiet && (g_system = join(DBUS_BUS_SYSTEM))) {
        dbus_bus_add_match(g_system, "type='signal',interface='org.freedesktop.login1.Manager',member='PrepareForSleep'", NULL);
        dbus_bus_add_match(g_system, "type='signal',path='/org/freedesktop/timedate1',interface='org.freedesktop.DBus.Properties'", NULL);
        dbus_connection_flush(g_system);
    }
    int net = g_headless ? -1 : socket(AF_NETLINK, SOCK_RAW | SOCK_CLOEXEC | SOCK_NONBLOCK, NETLINK_ROUTE);
    struct sockaddr_nl nl = { .nl_family = AF_NETLINK, .nl_groups = RTMGRP_LINK | RTMGRP_IPV4_ROUTE | RTMGRP_IPV6_ROUTE };
    if (net >= 0 && bind(net, (struct sockaddr *)&nl, sizeof nl)) { close(net); net = -1; }
    if (net >= 0) look_out(false);
    // (each write puts a new file in the old one's place)
    int files = inotify_init1(IN_CLOEXEC | IN_NONBLOCK);
    if (files >= 0) inotify_add_watch(files, shared_folder(), IN_MOVED_TO | IN_CLOSE_WRITE);
    for (;;) {
        for (;;) {
            pthread_mutex_lock(&g_mu);
            Job *j = g_first;
            if (j && !(g_first = j->next)) g_last = &g_first;
            bool over = !j && g_ending;
            pthread_mutex_unlock(&g_mu);
            if (over) goto over;
            if (!j) break;
            j->f(j->arg);
            free(j);
        }
        struct pollfd p[6] = { { g_wake[0], POLLIN, 0 }, { g_signals[0], POLLIN, 0 }, { net, POLLIN, 0 }, { files, POLLIN, 0 }, { -1, POLLIN, 0 }, { -1, POLLIN, 0 } };
        DBusConnection **c[2] = { &g_bus, &g_system };
        for (int k = 0; k < 2; k++) if (*c[k]) {
            while (dbus_connection_dispatch(*c[k]) == DBUS_DISPATCH_DATA_REMAINS) {}
            if (!dbus_connection_get_is_connected(*c[k])) { *c[k] = leave(*c[k]); continue; }
            dbus_connection_get_unix_fd(*c[k], &p[4 + k].fd);
            if (dbus_connection_has_messages_to_send(*c[k])) p[4 + k].events |= POLLOUT;
        }
        // (what the buses had said may have put more to do)
        pthread_mutex_lock(&g_mu);
        bool more = g_first != NULL;
        pthread_mutex_unlock(&g_mu);
        if (poll(p, 6, more ? 0 : -1) < 0 && errno != EINTR) break;
        char b[8192];
        if (p[0].revents) while (read(g_wake[0], b, sizeof b) > 0) {}
        if (p[1].revents && read(g_signals[0], b, 1) == 1) app_quits();
        if (p[2].revents) { while (recv(net, b, sizeof b, 0) > 0) {} look_out(true); }
        if (p[3].revents) {
            bool ours = false;
            for (ssize_t n; (n = read(files, b, sizeof b)) > 0;)
                for (char *at = b; at < b + n;) { struct inotify_event e; memcpy(&e, at, sizeof e); if (e.len && !strcmp(at + sizeof e, "settings.json")) ours = true; at += sizeof e + e.len; }
            if (ours) settings_changed();
        }
        for (int k = 0; k < 2; k++) if (*c[k] && p[4 + k].revents) dbus_connection_read_write(*c[k], 0);
    }
over:
    if (net >= 0) close(net);
    if (files >= 0) close(files);
    g_bus = leave(g_bus);
    g_system = leave(g_system);
    return NULL;
}

void desk_begin(void) {
    if (pipe2(g_wake, O_CLOEXEC | O_NONBLOCK) || pipe2(g_signals, O_CLOEXEC | O_NONBLOCK)) return;
    // A signal to end is a Quit too. (Caught, not ignored: what this app starts would be born ignoring it.)
    struct sigaction a = { .sa_handler = signalled, .sa_flags = SA_RESTART };
    static const int WHICH[] = { SIGTERM, SIGINT, SIGHUP };
    for (int s = 0; s < 3; s++) sigaction(WHICH[s], &a, NULL);
    if (!mute()) says_looks();
    g_running = !pthread_create(&g_thread, NULL, desk, NULL);
}
void desk_end(void) {
    if (!g_running) return;
    pthread_mutex_lock(&g_mu);
    g_ending = true;
    pthread_mutex_unlock(&g_mu);
    (void)!write(g_wake[1], "", 1);
    pthread_join(g_thread, NULL);
    g_running = false;
}
