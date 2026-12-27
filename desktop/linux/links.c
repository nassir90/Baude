// This process's own sockets. A Bot's way to its terminals (rust/client-core/src/terminal/link.rs): named by the process in `<run>/multiplex-blood`, a line of JSON
// asked and one answered. A start of Multiplex with one running already is a tab of that one's. And ☰ → Quit Baude, which ends each Emission here too
// (restart.rs, `quit_emissions`): a Bot's browser takes `quit` on its profile's socket in `<run>/emission-blood` (the Rust apps' is `emission`), the person's own window on `window-PID.sock`.
// (These folders are ours alone: the Rust apps' are `multiplex` and `emission`, which nothing here looks in. Only what answers as ours is handed anything.)
#include "native.h"
#include "../native/relay.h"
#include <dirent.h>
#include <errno.h>
#include <fcntl.h>
#include <pthread.h>
#include <signal.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/un.h>
#include <unistd.h>

static char *g_terms, *g_quits;

static bool named(void) { const char *d = getenv("BAUDE_RUNTIME_DIR"); return d && *d; }
// (asked before the app has begun, too)
static bool testing(void) {
    const char *q = getenv("BAUDE_QUIET");
    return g_headless || g_quiet || (q && *q) || started_headless();
}
static bool own_dir(const char *path) {
    make_folder(path);
    struct stat st;
    if (lstat(path, &st) || !S_ISDIR(st.st_mode) || st.st_uid != getuid()) return false;
    return !(st.st_mode & 077) || !chmod(path, 0700);
}
// (a test that names no folder never reaches the person's, nor the one in /tmp)
static char *terms_folder(const uint8_t *run, size_t n) {
    char *up = strndup((const char *)run, n), *at = strf("%s/multiplex-blood", up);
    bool ok = !testing() || named();
    if (ok && strlen(at) + 13 > 100) {
        ok = !testing();
        free(at);
        at = strf("/tmp/multiplex-blood-%u", getuid());
    } else if (ok) ok = own_dir(up);
    if (ok) ok = own_dir(at);
    free(up);
    if (!ok) { free(at); at = NULL; }
    return at;
}
static char *quits_folder(const uint8_t *run, size_t n) { return testing() && !named() ? NULL : strf("%.*s/emission-blood", (int)n, (const char *)run); }

static int sock(const char *path, struct sockaddr_un *a) {
    memset(a, 0, sizeof *a);
    a->sun_family = AF_UNIX;
    if (strlen(path) >= sizeof a->sun_path) return -1;
    strcpy(a->sun_path, path);
    return socket(AF_UNIX, SOCK_STREAM | SOCK_CLOEXEC, 0);
}
static void within(int s, int secs) {
    struct timeval t = { .tv_sec = secs };
    setsockopt(s, SOL_SOCKET, SO_RCVTIMEO, &t, sizeof t);
    setsockopt(s, SOL_SOCKET, SO_SNDTIMEO, &t, sizeof t);
}
static bool says(int s, const char *p, size_t left) {
    while (left) {
        ssize_t n = send(s, p, left, MSG_NOSIGNAL);
        if (n < 0 && errno == EINTR) continue;
        if (n <= 0) return false;
        p += n;
        left -= (size_t)n;
    }
    return send(s, "\n", 1, MSG_NOSIGNAL) == 1;
}
// A line, without its end; NULL if none came whole.
static char *line_of(int s) {
    Text all = { 0 };
    char b[8192];
    while (all.n < 16 << 20) {
        ssize_t n = read(s, b, sizeof b);
        if (n < 0 && errno == EINTR) continue;
        if (n <= 0) break;
        char *end = memchr(b, '\n', (size_t)n);
        put(&all, b, end ? (size_t)(end - b) : (size_t)n);
        if (end) { put(&all, "", 0); return all.p; }
    }
    free(all.p);
    return NULL;
}
static int listens(const char *path, int many) {
    struct sockaddr_un a;
    int s = sock(path, &a);
    if (s < 0) return -1;
    unlink(path);
    // (its folder is this person's alone, so there's no moment at which another could reach it)
    if (bind(s, (struct sockaddr *)&a, sizeof a) || chmod(path, 0600) || listen(s, many)) { close(s); return -1; }
    return s;
}

// ---- A Bot's way to the terminals

static pthread_mutex_t g_mu = PTHREAD_MUTEX_INITIALIZER;
typedef struct Asked { struct Asked *next; uint64_t n; int s; } Asked;
static Asked *g_asked;
static uint64_t g_next;

static void asks(void *arg) {
    int c = (int)(intptr_t)arg;
    char *line = line_of(c);
    if (!line) { close(c); return; }
    Asked *a = malloc(sizeof *a);
    pthread_mutex_lock(&g_mu);
    *a = (Asked){ g_asked, ++g_next, c };
    g_asked = a;
    Text t = { 0 };
    putf(&t, "{\"n\":%llu,\"line\":", (unsigned long long)a->n);
    pthread_mutex_unlock(&g_mu);
    quote(&t, line);
    puts_(&t, "}");
    tell(0, "link", t.p);
    free(t.p); free(line);
}
static void hears(void *arg) {
    int s = (int)(intptr_t)arg;
    for (;;) {
        int c = accept4(s, NULL, NULL, SOCK_CLOEXEC);
        if (c < 0) { if (errno == EINTR || errno == ECONNABORTED) continue; return; }
        within(c, 10);
        away(asks, (void *)(intptr_t)c);
    }
}
void native_link_listens(const uint8_t *run, size_t n) {
    if (g_terms) return;
    char *at = terms_folder(run, n), *path = at ? strf("%s/%d.sock", at, getpid()) : NULL;
    int s = path ? listens(path, 16) : -1;
    free(at);
    if (s < 0) { free(path); return; }
    g_terms = path;
    away(hears, (void *)(intptr_t)s);
}
typedef struct { int s; size_t n; char p[]; } Said;
static void answers(void *arg) { Said *a = arg; says(a->s, a->p, a->n); close(a->s); free(a); }
void native_link_answer(uint64_t call, const uint8_t *p, size_t n) {
    int s = -1;
    pthread_mutex_lock(&g_mu);
    for (Asked **at = &g_asked; *at; at = &(*at)->next) if ((*at)->n == call) { Asked *a = *at; s = a->s; *at = a->next; free(a); break; }
    pthread_mutex_unlock(&g_mu);
    if (s < 0) return;
    Said *a = malloc(sizeof *a + n);
    a->s = s;
    a->n = n;
    memcpy(a->p, p, n);
    away(answers, a);
}

static J *ask(const char *path, const char *line, size_t n, int secs) {
    struct sockaddr_un a;
    int s = sock(path, &a);
    if (s < 0) return NULL;
    within(s, secs);
    J *d = NULL;
    // (left by one that was killed)
    if (connect(s, (struct sockaddr *)&a, sizeof a)) { if (errno == ECONNREFUSED) unlink(path); }
    else if (says(s, line, n)) { char *got = line_of(s); if (got) d = json_read(got, strlen(got)); free(got); }
    close(s);
    if (d && (d->kind != J_MAP || j_at(d, "error"))) { json_free(d); d = NULL; }
    return d;
}
static int is_sock(const struct dirent *e) { size_t n = strlen(e->d_name); return n > 5 && !strcmp(e->d_name + n - 5, ".sock"); }
// Whether a Multiplex that runs here took it.
uint32_t native_hand_over(const uint8_t *run, size_t rn, const uint8_t *p, size_t n) {
    static const char INFO[] = "{\"op\":\"info\"}";
    char *at = terms_folder(run, rn);
    struct dirent **all = NULL;
    int count = at ? scandir(at, &all, is_sock, alphasort) : 0;
    uint32_t took = 0;
    for (int i = 0; i < count; i++) {
        if (!took && atoi(all[i]->d_name) != getpid()) {
            char *path = strf("%s/%s", at, all[i]->d_name);
            J *info = ask(path, INFO, sizeof INFO - 1, 3), *done = j_on(info, "opens") ? ask(path, (const char *)p, n, 10) : NULL;
            took = done != NULL;
            json_free(info); json_free(done);
            free(path);
        }
        free(all[i]);
    }
    if (count >= 0) free(all);
    free(at);
    return took;
}

// ---- Quitting, with every Emission

// Baude's own pages' profile, whose browser isn't one to end.
static char *home_socket(void) {
    const char *data = getenv("XDG_DATA_HOME"), *home = getenv("HOME");
    char *at = data && *data ? strf("%s/baude/emission-blood", data) : strf("%s/.local/share/baude/emission-blood", home ? home : "");
    Text key = { 0 };
    puts_(&key, at);
    put(&key, "\0home", 5);
    uint8_t h[20];
    sha1(key.p, key.n, h);
    Text name = { 0 };
    for (int i = 0; i < 10; i++) putf(&name, "%02x", h[i]);
    puts_(&name, ".sock");
    free(at); free(key.p);
    return name.p;
}
void native_quit_emissions(const uint8_t *run, size_t n) {
    char *at = quits_folder(run, n), *home = home_socket();
    struct dirent **all = NULL;
    int count = at ? scandir(at, &all, is_sock, alphasort) : 0;
    for (int i = 0; i < count; i++) {
        char *path = strf("%s/%s", at, all[i]->d_name);
        struct sockaddr_un a;
        int s = strcmp(all[i]->d_name, home) ? sock(path, &a) : -1;
        if (s >= 0) {
            within(s, 3);
            if (!connect(s, (struct sockaddr *)&a, sizeof a) && says(s, "{\"op\": \"quit\"}", 14)) note("! quits %s", all[i]->d_name);
            close(s);
        }
        free(path); free(all[i]);
    }
    if (count >= 0) free(all);
    free(at); free(home);
}
static void told_to_quit(void *arg) {
    int s = (int)(intptr_t)arg;
    for (;;) {
        int c = accept4(s, NULL, NULL, SOCK_CLOEXEC);
        if (c < 0) { if (errno == EINTR || errno == ECONNABORTED) continue; return; }
        within(c, 3);
        char b[256];
        ssize_t got = read(c, b, sizeof b);
        close(c);
        J *d = got > 0 ? json_read(b, (size_t)got) : NULL;
        if (!strcmp(j_str(d, "op"), "quit")) app_quits();
        json_free(d);
    }
}
// (a Bot's browser is in the panel itself on a Mac alone)
void native_home_listens(const uint8_t *run, size_t n) { (void)run; (void)n; }
// The person's own window can be told to go.
void native_quit_listens(const uint8_t *run, size_t n) {
    char *at = quits_folder(run, n);
    if (g_quits || !at) { free(at); return; }
    make_folder(at);
    chmod(at, 0700);
    struct dirent **all = NULL;
    int count = scandir(at, &all, is_sock, alphasort);
    for (int i = 0; i < count; i++) {
        // (left by one that was killed)
        int pid = !strncmp(all[i]->d_name, "window-", 7) ? atoi(all[i]->d_name + 7) : 0;
        if (pid > 0 && kill(pid, 0) && errno == ESRCH) { char *old = strf("%s/%s", at, all[i]->d_name); unlink(old); free(old); }
        free(all[i]);
    }
    if (count >= 0) free(all);
    char *path = strf("%s/window-%d.sock", at, getpid());
    int s = listens(path, 4);
    free(at);
    if (s < 0) { free(path); return; }
    g_quits = path;
    away(told_to_quit, (void *)(intptr_t)s);
}
void own_sockets_end(void) { if (g_terms) unlink(g_terms); if (g_quits) unlink(g_quits); }

// ---- A sign-in's way back to this computer (../native/relay.c)

void relay_asked(uint16_t port, uint64_t id, const char *path) {
    Text t = { 0 };
    putf(&t, "{\"port\":%d,\"id\":\"%llu\",\"path\":", port, (unsigned long long)id);
    quote(&t, path);
    puts_(&t, "}");
    tell(EVERY, "relay", t.p);
    free(t.p);
}
const char *relay_silent(void) { return "it didn't answer"; }
void relay(uint32_t window, const char *key, const J *d) {
    if (j_at(d, "id")) {
        const char *body = j_str(d, "body");
        relay_page(strtoull(j_str(d, "id"), NULL, 10), (int)j_num(d, "status"), j_str(d, "type"), body, strlen(body), j_str(d, "location"));
        return answer(window, key, NULL);
    }
    int port = atoi(j_str(d, "port"));
    // (a test never takes the person's own sign-in's)
    if (testing() && port == 1455) return answer(window, key, "{\"taken\":true}");
    if (port <= 0 || port > 65535) { relay_shut(); return answer(window, key, NULL); }
    answer(window, key, relay_open((uint16_t)port) ? "{\"taken\":false}" : "{\"taken\":true}");
}
