// The folders the Files page shows, followed for what changes in them, by anything. (../native/folders.m)
#include "native.h"
#include <errno.h>
#include <fcntl.h>
#include <poll.h>
#include <pthread.h>
#include <stdlib.h>
#include <string.h>
#include <sys/inotify.h>
#include <unistd.h>

enum { CHANGES = IN_CREATE | IN_DELETE | IN_MOVED_TO | IN_MOVED_FROM | IN_CLOSE_WRITE | IN_DELETE_SELF | IN_MOVE_SELF | IN_ONLYDIR };
typedef struct { char *path; int at; bool changed; } Followed;
typedef struct { int stop, n; Followed *all; } Folders;
static pthread_mutex_t g_mu = PTHREAD_MUTEX_INITIALIZER;
static int g_stop = -1;      // its end closed: the thread's over

static void *follows(void *arg) {
    Folders *f = arg;
    int fd = inotify_init1(IN_CLOEXEC | IN_NONBLOCK);
    for (int i = 0; i < f->n; i++) f->all[i].at = fd < 0 ? -1 : inotify_add_watch(fd, f->all[i].path, CHANGES);
    for (bool changed = false; fd >= 0;) {
        struct pollfd p[2] = { { fd, POLLIN, 0 }, { f->stop, POLLIN, 0 } };
        bool lost = false;
        for (int i = 0; i < f->n; i++) lost |= f->all[i].at < 0;
        // (one that isn't there is looked for again)
        int n = poll(p, 2, changed ? 0 : lost ? 5000 : -1);
        if (n < 0 && errno != EINTR) break;
        if (p[1].revents) break;
        if (n <= 0 && !changed) {
            for (int i = 0; i < f->n; i++) if (f->all[i].at < 0 && (f->all[i].at = inotify_add_watch(fd, f->all[i].path, CHANGES)) >= 0) f->all[i].changed = changed = true;
        }
        _Alignas(struct inotify_event) char b[8192];
        for (ssize_t got; (got = read(fd, b, sizeof b)) > 0;) {
            for (char *c = b; c < b + got;) {
                struct inotify_event *e = (struct inotify_event *)c;
                c += sizeof *e + e->len;
                // (git's own work isn't the folder's)
                if (e->len && !strcmp(e->name, ".git")) continue;
                for (int i = 0; i < f->n; i++) {
                    if (!(e->mask & IN_Q_OVERFLOW) && f->all[i].at != e->wd) continue;
                    if (e->mask & (IN_IGNORED | IN_MOVE_SELF)) f->all[i].at = -1;
                    f->all[i].changed = changed = true;
                }
            }
        }
        if (!changed) continue;
        Text t = { 0 };
        puts_(&t, "{\"folders\":[");
        for (int i = 0, said = 0; i < f->n; i++) {
            if (!f->all[i].changed) continue;
            f->all[i].changed = false;
            if (said++) puts_(&t, ",");
            quote(&t, f->all[i].path);
        }
        puts_(&t, "]}");
        tell(EVERY, "folders", t.p);
        free(t.p);
        changed = false;
        // (a file being written says so twice a second at most)
        struct pollfd end = { f->stop, POLLIN, 0 };
        if (poll(&end, 1, 500) > 0) break;
    }
    if (fd >= 0) close(fd);
    close(f->stop);
    for (int i = 0; i < f->n; i++) free(f->all[i].path);
    free(f->all);
    free(f);
    return NULL;
}

// {folders}: these from now on, and no others.
void follow_folders(uint32_t window, const char *key, const J *d) {
    const J *all = j_at(d, "folders");
    int n = 0, ends[2];
    for (J *k = all && all->kind == J_LIST ? all->kids : NULL; k; k = k->next) n += k->kind == J_STR;
    pthread_mutex_lock(&g_mu);
    if (g_stop >= 0) close(g_stop);
    g_stop = -1;
    if (n && !pipe2(ends, O_CLOEXEC)) {
        Folders *f = calloc(1, sizeof *f);
        f->stop = ends[0];
        f->n = n;
        f->all = calloc((size_t)n, sizeof *f->all);
        n = 0;
        for (J *k = all->kids; k; k = k->next) if (k->kind == J_STR) f->all[n++].path = strdup(k->s);
        pthread_t t;
        pthread_create(&t, NULL, follows, f);
        pthread_detach(t);
        g_stop = ends[1];
    }
    pthread_mutex_unlock(&g_mu);
    answer(window, key, NULL);
}
