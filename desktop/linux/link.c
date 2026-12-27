// The connections: each has a thread that reads and one that writes, so no size of message holds up the drawing. (../native/link.m, for Linux.)
#include "native.h"
#include <errno.h>
#include <fcntl.h>
#include <poll.h>
#include <pthread.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/un.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>

struct Link {
    struct Link *next;
    char *key, *path;
    atomic_int held, fd;
    // The connection's over; and the app let go of it, so what it still had to say is nobody's.
    atomic_bool gone, dropped, open;
    // The ssh it goes by, and where what that says of itself comes; none for a socket.
    pid_t ssh;
    int errs;
    Queue *writes;
    // What was sent before it was open waits here.
    pthread_mutex_t mu;
    pthread_cond_t ready;
};
static Link *g_links;
static pthread_mutex_t g_mu = PTHREAD_MUTEX_INITIALIZER;

void link_hold(Link *l) { atomic_fetch_add(&l->held, 1); }
void link_drop(Link *l) {
    if (atomic_fetch_sub(&l->held, 1) != 1) return;
    free(l->key);
    free(l->path);
    pthread_mutex_destroy(&l->mu);
    pthread_cond_destroy(&l->ready);
    queue_free(l->writes);
    free(l);
}
bool link_stale(Link *l) { return l && atomic_load(&l->dropped); }

static void logged(Link *l, const char *way, const void *p, size_t n) {
    // Dedicated connections can carry sign-in codes and callback pages.
    if (!getenv("BAUDE_WIRE_LOG") || strchr(l->key, ' ')) return;
    int most = n > 4096 ? 4096 : (int)n;
    if (n > 4096) note("%s %s %.*s… (%zu bytes)", way, l->key, most, (const char *)p, n);
    else note("%s %s %.*s", way, l->key, most, (const char *)p);
}

// It's open, or never will be: what waits to be written goes on.
static void settled(Link *l) {
    pthread_mutex_lock(&l->mu);
    atomic_store(&l->open, true);
    pthread_cond_broadcast(&l->ready);
    pthread_mutex_unlock(&l->mu);
}
static void lost(Link *l, const char *why) {
    if (!atomic_exchange(&l->gone, true)) {
        note("- %s %s", l->key, why);
        say_bytes(0, SAY_CLOSED, l->key, why, strlen(why), l);
    }
    settled(l);
}

static const char NOT_HERE[] = "Baude isn't running on this computer";

// ---- by ssh, which runs Baude's command there and carries its lines. Its shared connection is kept beside the socket.

static const char *ssh_program(void) { const char *own = getenv("BAUDE_SSH"); return own && *own ? own : "/usr/bin/ssh"; }

static bool own_folder(const char *at) {
    mkdir(at, 0700);
    struct stat st;
    return lstat(at, &st) == 0 && S_ISDIR(st.st_mode) && st.st_uid == getuid() && (st.st_mode & 077) == 0;
}

// The start of SHA-256: only for a name that's the same one each time.
static void sha256(const uint8_t *p, size_t n, uint8_t out[32]) {
    static const uint32_t K[64] = {
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
        0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
        0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
        0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3, 0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2 };
    uint32_t h[8] = { 0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19 };
    size_t all = (n + 9 + 63) / 64 * 64;
    uint8_t *m = calloc(1, all);
    if (n) memcpy(m, p, n);
    m[n] = 0x80;
    for (int i = 0; i < 8; i++) m[all - 1 - (size_t)i] = (uint8_t)((uint64_t)n * 8 >> (8 * i));
#define R(x, k) ((x) >> (k) | (x) << (32 - (k)))
    for (size_t b = 0; b < all; b += 64) {
        uint32_t w[64], v[8];
        for (int i = 0; i < 16; i++) w[i] = (uint32_t)m[b + (size_t)i * 4] << 24 | (uint32_t)m[b + (size_t)i * 4 + 1] << 16 | (uint32_t)m[b + (size_t)i * 4 + 2] << 8 | m[b + (size_t)i * 4 + 3];
        for (int i = 16; i < 64; i++) w[i] = w[i - 16] + (R(w[i - 15], 7) ^ R(w[i - 15], 18) ^ w[i - 15] >> 3) + w[i - 7] + (R(w[i - 2], 17) ^ R(w[i - 2], 19) ^ w[i - 2] >> 10);
        memcpy(v, h, sizeof v);
        for (int i = 0; i < 64; i++) {
            uint32_t a = v[7] + (R(v[4], 6) ^ R(v[4], 11) ^ R(v[4], 25)) + ((v[4] & v[5]) ^ (~v[4] & v[6])) + K[i] + w[i];
            uint32_t c = (R(v[0], 2) ^ R(v[0], 13) ^ R(v[0], 22)) + ((v[0] & v[1]) ^ (v[0] & v[2]) ^ (v[1] & v[2]));
            memmove(v + 1, v, 28);
            v[4] += a;
            v[0] = a + c;
        }
        for (int i = 0; i < 8; i++) h[i] += v[i];
    }
#undef R
    free(m);
    for (int i = 0; i < 32; i++) out[i] = (uint8_t)(h[i / 4] >> (24 - 8 * (i % 4)));
}

// Short enough for the socket ssh makes beside it, in a folder only this user can use; NULL where there's none.
static char *shared_way(const char *run, const char *dest) {
    uint8_t h[32];
    sha256((const uint8_t *)dest, strlen(dest), h);
    char *mine = strf("/tmp/baude-blood-%u", getuid());
    const char *in[] = { run, mine };
    char *found = NULL;
    for (int i = 0; i < 2 && !found; i++) {
        char *path = strf("%s/b-%02x%02x%02x%02x%02x%02x", in[i], h[0], h[1], h[2], h[3], h[4], h[5]);
        if (strlen(path) + 17 < 104 && own_folder(in[i])) found = path; else free(path);
    }
    free(mine);
    return found;
}

static int ssh_to(Link *l, const char *dest, bool strict, const char *folder) {
    int two[2], errs[2];
    if (socketpair(AF_UNIX, SOCK_STREAM | SOCK_CLOEXEC, 0, two)) return -1;
    if (pipe2(errs, O_CLOEXEC)) { close(two[0]); close(two[1]); return -1; }
    fcntl(errs[0], F_SETFL, O_NONBLOCK);
    char *way = shared_way(folder, dest), *control = way ? strf("ControlPath=%s", way) : strdup("ControlPath=none");
    char *a[32] = { (char *)ssh_program(), "-T", "-o", "BatchMode=yes", "-o", "ConnectTimeout=10", "-o", "ServerAliveInterval=15", "-o", "ServerAliveCountMax=3", "-o", way ? "ControlMaster=auto" : "ControlMaster=no", "-o", control };
    int n = 14;
    if (way) { a[n++] = "-o"; a[n++] = "ControlPersist=60"; }
    if (strict) { a[n++] = "-o"; a[n++] = "StrictHostKeyChecking=yes"; }
    a[n++] = "--"; a[n++] = (char *)dest; a[n++] = "~/.local/bin/baude-headless connect"; a[n] = NULL;
    l->ssh = spawn(a, NULL, NULL, two[1], two[1], errs[1]);
    free(way);
    free(control);
    close(two[1]);
    close(errs[1]);
    if (!l->ssh) { close(two[0]); close(errs[0]); return -1; }
    l->errs = errs[0];
    return two[0];
}

// ssh ended, with the last of what it said. (Its shared connection may hold the pipe on: only what's there is read.)
static char *ssh_ended(Link *l, const char *why) {
    int st = 0;
    for (int i = 0; i < 20 && waitpid(l->ssh, &st, WNOHANG) == 0; i++) {
        if (i == 10) kill(l->ssh, SIGTERM);
        if (i == 19) { kill(l->ssh, SIGKILL); waitpid(l->ssh, &st, 0); }
        usleep(50000);
    }
    Text said = { 0 };
    char part[1024];
    for (ssize_t n; (n = read(l->errs, part, sizeof part)) > 0;) {
        put(&said, part, (size_t)n);
        if (said.n > 4096) { memmove(said.p, said.p + said.n - 4096, 4097); said.n = 4096; }
    }
    close(l->errs);
    char *from = said.p ? said.p : "";
    while (*from == ' ' || *from == '\n' || *from == '\r') from++;
    size_t n = strlen(from);
    while (n && strchr(" \r\n", from[n - 1])) n--;
    char *out = n ? strndup(from, n) : strdup(why);
    free(said.p);
    return out;
}

static char *folder_of(const char *path, size_t n) {
    while (n && path[n - 1] != '/') n--;
    return n > 1 ? strndup(path, n - 1) : strdup("/");
}

// A connection that's gone silent isn't gone by again: its shared one takes no more, and what still goes over it is left.
static void retire(void *arg) {
    char *path = arg, *line = strchr(path, '\n');
    J *d = line ? json_read(line + 1, strlen(line + 1)) : NULL;
    if (!strcmp(j_str(d, "via"), "ssh") && *j_str(d, "dest") && *j_str(d, "dest") != '-') {
        char *in = folder_of(path, (size_t)(line - path)), *way = shared_way(in, j_str(d, "dest"));
        if (way && !access(way, F_OK)) {
            char *control = strf("ControlPath=%s", way);
            char *a[] = { (char *)ssh_program(), "-O", "stop", "-o", control, "--", (char *)j_str(d, "dest"), NULL };
            int none = open("/dev/null", O_RDWR | O_CLOEXEC), st;
            pid_t p = spawn(a, NULL, NULL, none, none, none);
            if (none >= 0) close(none);
            for (int i = 0; p && i < 100 && waitpid(p, &st, WNOHANG) == 0; i++) { if (i == 99) { kill(p, SIGKILL); waitpid(p, &st, 0); } usleep(50000); }
            free(control);
        }
        free(way);
        free(in);
    }
    json_free(d);
    free(path);
}

static int unix_to(const char *path) {
    struct sockaddr_un a = { .sun_family = AF_UNIX };
    if (!*path || strlen(path) >= sizeof a.sun_path) return -1;
    int fd = socket(AF_UNIX, SOCK_STREAM | SOCK_CLOEXEC, 0);
    if (fd < 0) return -1;
    strcpy(a.sun_path, path);
    if (connect(fd, (struct sockaddr *)&a, sizeof a)) { close(fd); return -1; }
    return fd;
}

static uint64_t ns(void) { struct timespec t; clock_gettime(CLOCK_MONOTONIC, &t); return (uint64_t)t.tv_sec * 1000000000u + (uint64_t)t.tv_nsec; }

typedef struct { Link *l; int fd; } Shut;
static void shut_after(void *arg) { Shut *s = arg; close(s->fd); link_drop(s->l); free(s); }

static void reads(void *arg) {
    Link *l = arg;
    // (this computer's socket; then, for one elsewhere, a line saying where)
    const char *line = strchr(l->path, '\n'), *why = NOT_HERE;
    int fd = -1;
    if (!line) fd = unix_to(l->path);
    else {
        J *d = json_read(line + 1, strlen(line + 1));
        const char *via = j_str(d, "via"), *dest = j_str(d, "dest");
        if (!strcmp(via, "unix")) fd = unix_to(j_str(d, "path"));
        else if (!strcmp(via, "ssh") && *dest && *dest != '-') {
            char *in = folder_of(l->path, (size_t)(line - l->path));
            fd = ssh_to(l, dest, j_on(d, "strict"), in);
            free(in);
            why = "ssh couldn't be started";
        }
        json_free(d);
    }
    if (fd < 0) { lost(l, why); queue_end(l->writes); link_drop(l); return; }
    int big = 1 << 20;
    setsockopt(fd, SOL_SOCKET, SO_RCVBUF, &big, sizeof big);
    pthread_mutex_lock(&g_mu);
    bool gone = atomic_load(&l->gone);
    if (!gone) atomic_store(&l->fd, fd);
    pthread_mutex_unlock(&g_mu);
    if (gone) {
        close(fd);
        if (l->ssh) free(ssh_ended(l, ""));
        lost(l, NOT_HERE);
        queue_end(l->writes);
        link_drop(l);
        return;
    }
    note("+ %s", l->key);
    say_bytes(0, SAY_OPENED, l->key, NULL, 0, l);
    settled(l);
    size_t room = 1 << 18, held = 0, looked = 0;
    uint64_t told = ns();
    char *buf = malloc(room);
    for (;;) {
        if (room - held < 1 << 16) { room *= 2; buf = realloc(buf, room); }
        ssize_t n = read(fd, buf + held, room - held);
        if (n < 0 && errno == EINTR) continue;
        if (n <= 0) break;
        held += (size_t)n;
        // (a line that takes long to come isn't silence)
        uint64_t now = ns();
        if (now - told > 2000000000) { told = now; say_bytes(0, SAY_HEARING, l->key, NULL, 0, l); }
        size_t from = 0;
        for (;;) {
            char *end = memchr(buf + looked, '\n', held - looked);
            if (!end) { looked = held; break; }
            size_t at = (size_t)(end - buf);
            if (at > from) { logged(l, "<", buf + from, at - from); say_bytes(0, SAY_LINE, l->key, buf + from, at - from, l); }
            from = looked = at + 1;
        }
        if (from) { memmove(buf, buf + from, held - from); held -= from; looked -= from; }
        // (a big message's room is let go of after it)
        if (room > 1 << 22 && held < 1 << 18) { room = 1 << 18; buf = realloc(buf, room); }
    }
    free(buf);
    char *last = l->ssh ? ssh_ended(l, "the connection ended") : strdup("the connection ended");
    lost(l, last);
    free(last);
    // (closed only once nothing's still being written, so its number isn't another's by then; this thread's hold goes with it)
    Shut *s = malloc(sizeof *s);
    *s = (Shut){ l, fd };
    Queue *q = l->writes;
    queue_put(q, shut_after, s);
    queue_end(q);
}

static void let_go(Link *l) {
    atomic_store(&l->dropped, true);
    atomic_store(&l->gone, true);
    int fd = atomic_load(&l->fd);
    if (fd >= 0) shutdown(fd, SHUT_RDWR);
    settled(l);
}

// The one of that key, held for whoever asked; `out`: and taken from the list.
static Link *find(const char *key, bool out) {
    pthread_mutex_lock(&g_mu);
    Link **at = &g_links, *l;
    while ((l = *at) && strcmp(l->key, key)) at = &l->next;
    if (l && out) *at = l->next; else if (l) link_hold(l);
    pthread_mutex_unlock(&g_mu);
    return l;
}

void link_open(const char *key, const char *path) {
    link_close(key, false);
    Link *l = calloc(1, sizeof *l);
    l->key = strdup(key);
    l->path = strdup(path);
    atomic_init(&l->fd, -1);
    atomic_init(&l->held, 2);   // the list's, and the thread that reads
    pthread_mutex_init(&l->mu, NULL);
    pthread_cond_init(&l->ready, NULL);
    l->writes = queue_new();
    pthread_mutex_lock(&g_mu);
    l->next = g_links;
    g_links = l;
    pthread_mutex_unlock(&g_mu);
    away(reads, l);
}

void link_close(const char *key, bool silent) {
    Link *l = find(key, true);
    if (!l) return;
    let_go(l);
    if (silent) away(retire, strdup(l->path));
    link_drop(l);
}

typedef struct { Link *l; size_t n; char p[]; } Line;
static void writes(void *arg) {
    Line *x = arg;
    Link *l = x->l;
    pthread_mutex_lock(&l->mu);
    while (!atomic_load(&l->open)) pthread_cond_wait(&l->ready, &l->mu);
    pthread_mutex_unlock(&l->mu);
    const char *p = x->p;
    size_t left = atomic_load(&l->gone) ? 0 : x->n;
    while (left) {
        ssize_t n = send(atomic_load(&l->fd), p, left, MSG_NOSIGNAL);
        if (n < 0 && errno == EINTR) continue;
        if (n <= 0) { shutdown(atomic_load(&l->fd), SHUT_RDWR); break; }
        p += n;
        left -= (size_t)n;
    }
    link_drop(l);
    free(x);
}

void link_send(const char *key, const void *bytes, size_t len) {
    Link *l = find(key, false);
    if (!l) return;
    if (atomic_load(&l->gone)) { link_drop(l); return; }
    logged(l, ">", bytes, len);
    Line *x = malloc(sizeof *x + len + 1);
    x->l = l;
    x->n = len + 1;
    memcpy(x->p, bytes, len);
    x->p[len] = '\n';
    // (a queue that's ending takes no more, and says so by doing it at once: `gone` is set by then)
    queue_put(l->writes, writes, x);
}

// The app's going: what it said last is given a moment to go out.
void links_end(void) {
    pthread_mutex_lock(&g_mu);
    Link *all = g_links;
    g_links = NULL;
    pthread_mutex_unlock(&g_mu);
    int ms = 300;
    for (Link *l = all; l; l = l->next) if (atomic_load(&l->open) && !atomic_load(&l->gone)) { uint64_t t = ns(); queue_wait(l->writes, ms); int took = (int)((ns() - t) / 1000000); ms = took < ms ? ms - took : 0; }
    while (all) { Link *l = all; all = l->next; let_go(l); link_drop(l); }
}
