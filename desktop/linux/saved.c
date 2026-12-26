// The feedback notes Baude has saved on this computer (its data folder's baude/feedback, a folder a note), read, and followed while the page is open. (../native/saved.m)
#include "native.h"
#include <dirent.h>
#include <pthread.h>
#include <errno.h>
#include <poll.h>
#include <stdlib.h>
#include <string.h>
#include <sys/inotify.h>
#include <sys/stat.h>
#include <unistd.h>
#include <fcntl.h>

// Where they are. A test's app has no business in the person's own.
static char *saved_folder(void) {
    const char *data = getenv("XDG_DATA_HOME");
    if (data && *data == '/') return strf("%s/baude/feedback", data);
    return g_headless || g_quiet ? NULL : full("~/.local/share/baude/feedback");
}
static double changed_at(const char *path) { struct stat s; return stat(path, &s) ? 0 : (double)s.st_mtim.tv_sec + (double)s.st_mtim.tv_nsec / 1e9; }

static int newest(const struct dirent **a, const struct dirent **b) { return strcmp((*b)->d_name, (*a)->d_name); }
static int counted(const struct dirent **a, const struct dirent **b) { return strverscmp((*a)->d_name, (*b)->d_name); }
static int seen(const struct dirent *d) { return d->d_name[0] != '.'; }
static int capture(const struct dirent *d) {
    const char *n = d->d_name;
    if (strncmp(n, "capture-", 8)) return 0;
    size_t k = strspn(n + 8, "0123456789");
    return k && !strcmp(n + 8 + k, ".png");
}

static bool one(Text *t, const char *root, const char *name) {
    char *folder = strf("%s/%s", root, name), *at = strf("%s/feedback.md", folder);
    size_t n = 0;
    uint8_t *md = read_all(at, 0, &n);
    free(at);
    if (!md) { free(folder); return false; }
    puts_(t, "{\"folder\":");
    quote(t, folder);
    puts_(t, ",\"text\":");
    quote_n(t, (char *)md, n);
    free(md);
    putf(t, ",\"at\":%.3f,\"captures\":[", changed_at(folder));
    struct dirent **all;
    int count = scandir(folder, &all, capture, counted);
    for (int i = 0; i < count; i++) {
        char *p = strf("%s/%s", folder, all[i]->d_name);
        if (i) puts_(t, ",");
        quote(t, p);
        free(p);
        free(all[i]);
    }
    if (count >= 0) free(all);
    puts_(t, "]");
    at = strf("%s/issue.json", folder);
    uint8_t *issue = read_all(at, 0, &n);
    J *filed = issue ? json_read(issue, n) : NULL;
    if (filed && filed->kind == J_MAP) { puts_(t, ",\"issue\":"); put_json(t, filed); }
    json_free(filed);
    free(issue);
    free(at);
    at = strf("%s/resolution.md", folder);
    uint8_t *done = read_all(at, 0, &n);
    if (done) { puts_(t, ",\"resolution\":"); quote_n(t, (char *)done, n); putf(t, ",\"resolved\":%.3f", changed_at(at)); }
    free(done);
    free(at);
    free(folder);
    puts_(t, "}");
    return true;
}

// ---- Followed by a thread of its own, while it's asked for

static pthread_mutex_t g_mu = PTHREAD_MUTEX_INITIALIZER;
static int g_stop = -1;      // its end closed: the thread's over
typedef struct { int stop; char *root; } Following;
enum { CHANGES = IN_CREATE | IN_DELETE | IN_MOVED_TO | IN_MOVED_FROM | IN_CLOSE_WRITE | IN_DELETE_SELF | IN_MOVE_SELF };
static void each(int fd, const char *root) {
    inotify_add_watch(fd, root, CHANGES | IN_ONLYDIR);
    struct dirent **all;
    int n = scandir(root, &all, seen, newest);
    for (int i = 0; i < n; i++) {
        char *p = strf("%s/%s", root, all[i]->d_name);
        inotify_add_watch(fd, p, CHANGES | IN_ONLYDIR);
        free(p);
        free(all[i]);
    }
    if (n >= 0) free(all);
}
static void *follows(void *arg) {
    Following *f = arg;
    int fd = inotify_init1(IN_CLOEXEC | IN_NONBLOCK);
    // (its folder may not be there yet: made, as Baude makes it, so the first note is seen too)
    make_folder(f->root);
    if (fd >= 0) each(fd, f->root);
    for (bool changed = false; fd >= 0;) {
        struct pollfd p[2] = { { fd, POLLIN, 0 }, { f->stop, POLLIN, 0 } };
        // (a note is several files: what comes within a moment is said once)
        int n = poll(p, 2, changed ? 100 : -1);
        if (n < 0 && errno != EINTR) break;
        if (p[1].revents) break;
        if (n == 0 && changed) { changed = false; each(fd, f->root); tell(EVERY, "saved", NULL); continue; }
        char b[8192];
        while (read(fd, b, sizeof b) > 0) if (!changed) { changed = true; each(fd, f->root); }
    }
    if (fd >= 0) close(fd);
    close(f->stop);
    free(f->root);
    free(f);
    return NULL;
}
static void follow(const char *root, bool on) {
    pthread_mutex_lock(&g_mu);
    int ends[2];
    if (!on || !root) { if (g_stop >= 0) close(g_stop); g_stop = -1; }
    else if (g_stop < 0 && !pipe2(ends, O_CLOEXEC)) {
        Following *f = malloc(sizeof *f);
        *f = (Following){ ends[0], strdup(root) };
        pthread_t t;
        if (pthread_create(&t, NULL, follows, f)) { close(ends[0]); close(ends[1]); free(f->root); free(f); }
        else { pthread_detach(t); g_stop = ends[1]; }
    }
    pthread_mutex_unlock(&g_mu);
}

typedef struct { uint32_t window; char *key, *root; } Asked;
static void lists(void *arg) {
    Asked *a = arg;
    Text t = { 0 };
    puts_(&t, "{\"notes\":[");
    struct dirent **all;
    int n = scandir(a->root, &all, seen, newest), said = 0;
    for (int i = 0; i < n; i++) {
        size_t was = t.n;
        if (said) puts_(&t, ",");
        if (one(&t, a->root, all[i]->d_name)) said++; else t.n = was;
        free(all[i]);
    }
    if (n >= 0) free(all);
    puts_(&t, "]}");
    answer(a->window, a->key, t.p);
    free(t.p); free(a->key); free(a->root); free(a);
}
// {on}: → {notes}, the newest folder first; followed from then on, and not any more with on false.
void saved_notes(uint32_t window, const char *key, const J *d) {
    char *root = saved_folder();
    bool on = j_on(d, "on");
    follow(root, on);
    if (!on || !root) { answer(window, key, "{\"notes\":[]}"); free(root); return; }
    Asked *a = malloc(sizeof *a);
    *a = (Asked){ window, strdup(key), root };
    away(lists, a);
}
