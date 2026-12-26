// Record's notebooks (../native/notes.m; rust/client-core/src/record/{store,listen}.rs keep the same files by the same rules): the folder they're in, saved so
// that whatever stops it leaves a whole file; being the one Record of ours that runs here (record.sock); and Baude's Open in Record, which hands over to it.
// It keeps notebooks of its own, begun as a copy of the other Record's, which it reads once and never writes.
#include "native.h"
#include <dirent.h>
#include <errno.h>
#include <fcntl.h>
#include <limits.h>
#include <pthread.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/un.h>
#include <time.h>
#include <unistd.h>

static Queue *queue(void) {
    static Queue *q;
    static pthread_mutex_t mu = PTHREAD_MUTEX_INITIALIZER;
    pthread_mutex_lock(&mu);
    if (!q) q = queue_new();
    pthread_mutex_unlock(&mu);
    return q;
}
static atomic_int g_listens = -1;

static char *data_in(const char *name) {
    const char *data = getenv("XDG_DATA_HOME"), *home = getenv("HOME");
    return data && *data == '/' ? strf("%s/%s", data, name) : strf("%s/.local/share/%s", home ? home : "", name);
}
// The other Record's folder: RECORD_DATA, or the person's. NULL in a test that doesn't say one.
static char *theirs(void) {
    const char *said = getenv("RECORD_DATA");
    return said && *said ? full(said) : g_headless || g_quiet ? NULL : data_in("record");
}
// The folder this one writes in, and nowhere else.
static const char *folder(void) {
    static char *at;
    static pthread_mutex_t mu = PTHREAD_MUTEX_INITIALIZER;
    pthread_mutex_lock(&mu);
    if (!at) {
        const char *said = getenv("RECORD_BLOOD_DATA");
        at = said && *said ? full(said) : g_headless || g_quiet ? strf("%s/record", g_folder) : data_in("record-blood");
    }
    pthread_mutex_unlock(&mu);
    return at;
}
static char *in(const char *name) { return strf("%s/%s", folder(), name); }

static const char *writes(const char *path, const void *p, size_t n, int mode) {
    char *dir = strndup(path, (size_t)(strrchr(path, '/') - path));
    const char *why = make_folder(dir) ? write_whole(path, p, n, mode | SYNCED) : strerror(errno);
    free(dir);
    return why;
}

// ---- Kept beside

static int is_old(const struct dirent *e) { size_t n = strlen(e->d_name); return !strncmp(e->d_name, "records-", 8) && n > 13 && !strcmp(e->d_name + n - 5, ".json"); }
// The file as it is, kept, unless one was in the last 10 minutes; the last 50 of them.
static void back_up(void) {
    char *from = in("records.json"), *dir = in("backups");
    size_t n;
    uint8_t *was = read_all(from, 0, &n);
    struct dirent **all = NULL;
    int count = was && make_folder(dir) ? scandir(dir, &all, is_old, alphasort) : 0;
    if (count < 0) count = 0;
    bool fresh = false;
    if (count) {
        char *last = strf("%s/%s", dir, all[count - 1]->d_name);
        struct stat s;
        fresh = !stat(last, &s) && time(NULL) - s.st_mtime < 600;
        free(last);
    }
    if (was && !fresh) {
        char stamp[32];
        time_t t = time(NULL);
        struct tm m;
        strftime(stamp, sizeof stamp, "%Y%m%d-%H%M%S", localtime_r(&t, &m));
        char *to = strf("%s/records-%s.json", dir, stamp);
        if (!writes(to, was, n, 0600)) for (int i = 0; i + 49 < count; i++) { char *old = strf("%s/%s", dir, all[i]->d_name); unlink(old); free(old); }
        free(to);
    }
    for (int i = 0; i < count; i++) free(all[i]);
    free(all); free(was); free(from); free(dir);
}

// Each page a read-only file under pages/. Nothing's removed but what was written here.
typedef struct Page { struct Page *next; char *path, *text; bool wanted; } Page;
static Page *g_pages;
static bool climbs(const char *path) {
    if (*path == '/' || !*path) return true;
    for (const char *p = path; p; p = strchr(p, '/')) { if (*p == '/') p++; if (!strncmp(p, "..", 2) && (!p[2] || p[2] == '/')) return true; }
    return false;
}
static void mirror(const J *pages) {
    char *root = in("pages");
    for (Page *p = g_pages; p; p = p->next) p->wanted = false;
    for (J *x = pages && pages->kind == J_LIST ? pages->kids : NULL; x; x = x->next) {
        J *path = x->kind == J_LIST ? x->kids : NULL, *text = path ? path->next : NULL;
        if (!path || !text || path->kind != J_STR || text->kind != J_STR || climbs(path->s)) continue;
        Page *p = g_pages;
        while (p && strcmp(p->path, path->s)) p = p->next;
        if (p && p->wanted) continue;
        if (p) p->wanted = true;
        if (p && p->text && !strcmp(p->text, text->s)) continue;
        if (!p) { p = calloc(1, sizeof *p); *p = (Page){ g_pages, strdup(path->s), NULL, true }; g_pages = p; }
        free(p->text);
        char *at = strf("%s/%s", root, p->path);
        p->text = writes(at, text->s, text->len, 0444) ? NULL : strdup(text->s);
        free(at);
    }
    for (Page **at = &g_pages; *at;) {
        Page *p = *at;
        char *file = strf("%s/%s", root, p->path);
        if (p->wanted || (unlink(file) && errno != ENOENT)) at = &p->next;
        else {
            // (and the folders that leaves with nothing in them)
            for (char *end = strrchr(file, '/'); end && (size_t)(end - file) > strlen(root); end = strrchr(file, '/')) { *end = 0; if (rmdir(file)) break; }
            *at = p->next;
            free(p->path); free(p->text); free(p);
        }
        free(file);
    }
    free(root);
}

// ---- The one Record that runs here

static int dial(struct sockaddr_un *a) {
    char *p = in("record.sock");
    memset(a, 0, sizeof *a);
    a->sun_family = AF_UNIX;
    bool fits = strlen(p) < sizeof a->sun_path;
    if (fits) strcpy(a->sun_path, p);
    free(p);
    return fits ? socket(AF_UNIX, SOCK_STREAM | SOCK_CLOEXEC, 0) : -1;
}
static char *line_of(int s) {
    struct timeval t = { .tv_sec = 5 };
    setsockopt(s, SOL_SOCKET, SO_RCVTIMEO, &t, sizeof t);
    Text all = { 0 };
    char b[4096];
    while (all.n < 64 << 20) {
        ssize_t n = read(s, b, sizeof b);
        if (n < 0 && errno == EINTR) continue;
        if (n <= 0) break;
        char *end = memchr(b, '\n', (size_t)n);
        put(&all, b, end ? (size_t)(end - b) : (size_t)n);
        if (end) break;
    }
    if (all.n) put(&all, "", 0);
    return all.p;
}

static pthread_mutex_t g_mu = PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t g_said = PTHREAD_COND_INITIALIZER;
typedef struct Wait { struct Wait *next; int n, said; } Wait;   // said: 0 not yet, 1 taken, 2 not
static Wait *g_waits;
static int g_n;

static void heard(void *arg) {
    int s = (int)(intptr_t)arg;
    char *line = line_of(s);
    J *d = line ? json_read(line, strlen(line)) : NULL, *changes = j_at(d, "notes");
    if (!d || d->kind != J_MAP) {}
    else if (changes && changes->kind == J_LIST) {
        // Said to be taken in only once it's in the file.
        Wait w = { 0 };
        pthread_mutex_lock(&g_mu);
        w.n = ++g_n;
        w.next = g_waits;
        g_waits = &w;
        pthread_mutex_unlock(&g_mu);
        Text t = { 0 };
        putf(&t, "{\"n\":%d,\"changes\":", w.n);
        put_json(&t, changes);
        puts_(&t, "}");
        tell(0, "notes", t.p);
        free(t.p);
        struct timespec until;
        clock_gettime(CLOCK_REALTIME, &until);
        until.tv_sec += 4;
        pthread_mutex_lock(&g_mu);
        while (!w.said && !pthread_cond_timedwait(&g_said, &g_mu, &until)) {}
        for (Wait **at = &g_waits; *at; at = &(*at)->next) if (*at == &w) { *at = w.next; break; }
        pthread_mutex_unlock(&g_mu);
        const char *say = w.said == 1 ? "notes\n" : "no\n";
        (void)!send(s, say, strlen(say), MSG_NOSIGNAL);
    } else {
        char say[32];
        snprintf(say, sizeof say, "ok %d\n", getpid());
        (void)!send(s, say, strlen(say), MSG_NOSIGNAL);
        Text t = { 0 };
        put_json(&t, d);
        tell(0, "asked", t.p);
        free(t.p);
    }
    close(s);
    json_free(d);
    free(line);
}
static void accepts(void *arg) {
    int s = (int)(intptr_t)arg;
    for (;;) {
        int c = accept4(s, NULL, NULL, SOCK_CLOEXEC);
        if (c < 0) { if (errno == EINTR || errno == ECONNABORTED) continue; return; }
        away(heard, (void *)(intptr_t)c);
    }
}
static const char *listens(void) {
    struct sockaddr_un a;
    int s = dial(&a);
    if (s < 0) return "its folder's path is too long for a socket";
    unlink(a.sun_path);
    if (bind(s, (struct sockaddr *)&a, sizeof a) || chmod(a.sun_path, 0600) || listen(s, 8)) { int bad = errno; close(s); return strerror(bad); }
    g_listens = s;
    away(accepts, (void *)(intptr_t)s);
    return NULL;
}
// Another Record answered there: it's asked to show what this one was. 0 with none, -1 for one that doesn't answer.
static int other(const char *ask) {
    struct sockaddr_un a;
    int s = dial(&a), pid = 0;
    if (s < 0) return 0;
    if (!connect(s, (struct sockaddr *)&a, sizeof a)) {
        char *line = strf("%s\n", ask), *said = NULL;
        pid = -1;
        if (send(s, line, strlen(line), MSG_NOSIGNAL) == (ssize_t)strlen(line) && (said = line_of(s)) && !strncmp(said, "ok ", 3)) pid = atoi(said + 3);
        free(line); free(said);
    }
    close(s);
    return pid;
}

// ---- A copy of the other's

// Where a path truly is, links followed, whether there's anything there yet or not. Ends in /.
static char *real(const char *path) {
    char at[PATH_MAX], *up = strdup(path), *rest = strdup("");
    while (!realpath(up, at)) {
        char *end = strrchr(up, '/');
        if (!end || end == up) { free(up); free(rest); return NULL; }
        char *more = strf("%s%s", end, rest);
        free(rest);
        rest = more;
        *end = 0;
    }
    char *out = strf("%s%s/", at, rest);
    free(up); free(rest);
    return out;
}
// Whether this one's folder is apart from the other's: asked before anything's made there.
static bool apart(void) {
    char *t = theirs();
    if (!t) return true;
    char *own = real(folder()), *its = real(t);
    bool is = own && its && strncmp(own, its, strlen(its)) && strncmp(its, own, strlen(own));
    free(t); free(own); free(its);
    return is;
}
// With no notebooks here yet, the other's are copied. Why they can't be (to be freed), or NULL.
static char *copy_theirs(void) {
    char *from = theirs(), *to = in("records.json"), *of = in("copy-of.json"), *file = from ? strf("%s/records.json", from) : NULL, *why = NULL;
    if (from && access(to, F_OK)) {
        // (read without a trace: not even when it was last read changes)
        int f = open(file, O_RDONLY | O_CLOEXEC | O_NOATIME), bad = 0;
        if (f < 0 && errno == EPERM) f = open(file, O_RDONLY | O_CLOEXEC);
        if (f < 0) bad = errno;
        Text t = { 0 }, is = { 0 };
        static char b[1 << 16];
        for (ssize_t n; f >= 0 && !bad && (n = read(f, b, sizeof b)) != 0;) { if (n > 0) put(&t, b, (size_t)n); else if (errno != EINTR) bad = errno; }
        if (f >= 0) close(f);
        if (bad && bad != ENOENT) why = strf("Record's own can't be read: %s", strerror(bad));
        else if (!bad) {
            // (what it's a copy of is written first: notebooks with no word of that would look like the person's own)
            putf(&is, "{\"at\":%lld,\"from\":", (long long)time(NULL));
            quote(&is, from);
            puts_(&is, "}");
            const char *no = writes(of, is.p, is.n, 0600);
            if (!no) no = writes(to, t.p ? t.p : "", t.n, 0600);
            if (no) why = strdup(no);
        }
        free(t.p); free(is.p);
    }
    free(from); free(to); free(of); free(file);
    return why;
}

// What this was started to show, if anything: {chat?, host?, notebook?}, as Baude's Open in Record says it, or on the command line as
// --host HOST --notebook NAME_OR_ID and --chat ID.
static char *wanted(void) {
    const char *said = getenv("BAUDE_RECORD_ASK");
    J *d = said && *said ? json_read(said, strlen(said)) : NULL;
    Text t = { 0 };
    if (d && d->kind == J_MAP) put_json(&t, d);
    else {
        size_t n;
        char *all = (char *)read_all("/proc/self/cmdline", 1 << 16, &n);
        puts_(&t, "{");
        for (size_t i = 0; all && i < n;) {
            const char *a = all + i;
            i += strnlen(a, n - i) + 1;
            if (i >= n || (strcmp(a, "--chat") && strcmp(a, "--host") && strcmp(a, "--notebook"))) continue;
            char *v = strndup(all + i, n - i);
            putf(&t, "%s\"%s\":", t.n > 1 ? "," : "", a + 2);
            quote(&t, v);
            i += strlen(v) + 1;
            free(v);
        }
        puts_(&t, "}");
        free(all);
    }
    json_free(d);
    return t.p;
}

// ---- What the app asks

static void adds(Text *t, const char *name, const char *s) { putf(t, "%s\"%s\":", t->n > 1 ? "," : "", name); quote(t, s ? s : ""); }

static void opens(uint32_t window, const char *key) {
    if (!apart()) return refuse(window, key, "its folder is the other Record's");
    // (Meta starts in its pages, also before there's one)
    char *pages = in("pages");
    if (!make_folder(folder()) || chmod(folder(), 0700) || !make_folder(pages)) { free(pages); return refuse(window, key, strerror(errno)); }
    free(pages);
    if (g_listens < 0) {
        char *bad = copy_theirs();
        if (bad) { refuse(window, key, bad); free(bad); return; }
        char *ask = wanted();
        int pid = other(ask);
        free(ask);
        if (pid < 0) return refuse(window, key, "another Record is running and doesn't answer");
        if (pid) {
            // That one shows what this was to, and is the only one there is.
            char *t = strf("{\"running\":%d}", pid);
            answer(window, key, t);
            free(t);
            return app_quits();
        }
        // (two that would each write over the other's notes: this one isn't to write)
        const char *why = listens();
        if (why) return refuse(window, key, why);
    }
    char *path = in("records.json"), *of = in("copy-of.json");
    size_t n = 0, cn;
    uint8_t *was = read_all(path, 0, &n), *said = read_all(of, 1 << 20, &cn);
    if (!was && !access(path, F_OK)) { int bad = errno; free(path); free(of); free(said); return refuse(window, key, strerror(bad)); }
    J *copy = said ? json_read(said, cn) : NULL;
    // (what isn't text isn't notebooks: told apart from none, so it's never written over)
    char *text = strndup(was ? (char *)was : "", n);
    bool broken = was && (memchr(was, 0, n) || !is_text(text));
    static bool shown;
    char *ask = shown ? strdup("") : wanted(), *stamp = own_build(), *program = program_path();
    shown = true;
    Text t = { 0 };
    puts_(&t, "{");
    adds(&t, "ask", ask); adds(&t, "program", program); adds(&t, "build", stamp); adds(&t, "folder", folder()); adds(&t, "text", broken ? "" : text); adds(&t, "copy", j_str(copy, "from"));
    putf(&t, ",\"broken\":%s}", broken ? "true" : "false");
    answer(window, key, t.p);
    free(t.p); free(ask); free(stamp); free(program); free(text); free(was); free(said); free(path); free(of);
    json_free(copy);
}

// Baude's: Record brought what's to be shown in it, the one that runs, else the app that came with this one is started with it. Never the `record` command, and
// in a test nothing's started but what that named itself (BAUDE_RECORD_APP).
static void shows(uint32_t window, const char *key, const J *d) {
    static const char *const KEYS[] = { "chat", "host", "notebook" };
    Text t = { 0 };
    puts_(&t, "{");
    for (int i = 0; i < 3; i++) if (*j_str(d, KEYS[i])) adds(&t, KEYS[i], j_str(d, KEYS[i]));
    puts_(&t, "}");
    note("! record %s", t.p);
    const char *own = getenv("BAUDE_RECORD_APP");
    if ((g_headless || g_quiet) && !(own && *own)) { free(t.p); return answer(window, key, NULL); }
    int pid = other(t.p);
    if (pid > 0) { free(t.p); return answer(window, key, NULL); }
    char *here = program_folder(), *app = own && *own ? strdup(own) : strf("%s/record-blood", here);
    if (access(app, X_OK)) refuse(window, key, "record-blood isn't beside this app");
    else {
        // (by the same environment as this one's, with what it's to show, and not what says who this one is)
        extern char **environ;
        size_t n = 0, k = 0;
        while (environ[n]) n++;
        char **env = calloc(n + 2, sizeof *env), *ask = strf("BAUDE_RECORD_ASK=%s", t.p), *argv[] = { app, NULL };
        for (size_t i = 0; i < n; i++) if (strncmp(environ[i], "BAUDE_RECORD_ASK=", 17) && strncmp(environ[i], "BAUDE_APP=", 10)) env[k++] = environ[i];
        env[k] = ask;
        int none = open("/dev/null", O_RDWR | O_CLOEXEC);
        pid_t it = spawn(argv, NULL, env, none, none, none);
        if (it) { answer(window, key, NULL); reaps(it); } else refuse(window, key, strerror(errno));
        close(none);
        free(env); free(ask);
    }
    free(here); free(app); free(t.p);
}

typedef struct { uint32_t window; char *key; J *d; } Note;
static void does(void *arg) {
    Note *a = arg;
    const char *what = j_str(a->d, "do"), *why = NULL;
    if (!strcmp(what, "open")) opens(a->window, a->key);
    else if (!strcmp(what, "show")) shows(a->window, a->key, a->d);
    else if (g_listens < 0) refuse(a->window, a->key, "its notebooks aren't open");
    else if (!strcmp(what, "aside")) {
        char *name = strf("records.unreadable-%lld.json", (long long)time(NULL)), *from = in("records.json"), *to = in(name);
        if (rename(from, to)) refuse(a->window, a->key, strerror(errno));
        else { Text t = { 0 }; puts_(&t, "{"); adds(&t, "path", to); puts_(&t, "}"); answer(a->window, a->key, t.p); free(t.p); }
        free(name); free(from); free(to);
    } else if (!strcmp(what, "save")) {
        J *text = j_at(a->d, "text");
        char *to = in("records.json");
        if (!text || text->kind != J_STR) why = "nothing to keep";
        else { back_up(); why = writes(to, text->s, text->len, 0600); }
        if (!why) mirror(j_at(a->d, "pages"));
        if (why) refuse(a->window, a->key, why); else answer(a->window, a->key, NULL);
        free(to);
    } else if (!strcmp(what, "zip")) {
        const char *data = j_str(a->d, "data");
        size_t n = 0;
        uint8_t *zip = unbase64(data, strlen(data), &n);
        char *to = in("notebooks-backup.zip");
        why = zip && n ? writes(to, zip, n, 0600) : "nothing to keep";
        if (why) refuse(a->window, a->key, why); else answer(a->window, a->key, NULL);
        free(zip); free(to);
    } else refuse(a->window, a->key, "no such thing to do");
    free(a->key); json_free(a->d); free(a);
}
// {do: show, chat?, host?, notebook?}: from Baude, any time. {do: open} → {folder, text, broken} or {running}. {do: save, text, pages: [[path, text]]}. {do: aside}.
// {do: zip, data}. {do: spell, text}, {do: learn, word}: proof.c. {do: took, n, yes}: the answer to `notes`. It keeps d.
void notes(uint32_t window, const char *key, J *d) {
    const char *what = j_str(d, "do");
    if (!strcmp(what, "spell") || !strcmp(what, "learn")) return proof(window, key, d);
    if (!strcmp(what, "took")) {
        pthread_mutex_lock(&g_mu);
        for (Wait *w = g_waits; w; w = w->next) if (w->n == (int)j_num(d, "n")) w->said = j_on(d, "yes") ? 1 : 2;
        pthread_cond_broadcast(&g_said);
        pthread_mutex_unlock(&g_mu);
        answer(window, key, NULL);
        json_free(d);
        return;
    }
    Note *a = malloc(sizeof *a);
    *a = (Note){ window, strdup(key), d };
    queue_put(queue(), does, a);
}
// What was still to be written is, and the socket goes.
void notes_end(void) {
    queue_wait(queue(), -1);
    if (g_listens < 0) return;
    char *at = in("record.sock");
    unlink(at);
    free(at);
}
