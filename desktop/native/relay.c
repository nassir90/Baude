// The way back of a sign-in on another machine (Codex's), for both shells: its page sends the browser to http://localhost:<port>/auth/callback, which is this
// computer's here. Listens on 127.0.0.1 alone while that sign-in waits, hands each address asked for to the app (relay_asked) and gives the browser the page
// it's answered with (relay_page). As the Rust app's codex_relay.rs: one Host line, its own; a GET of that one address; nothing else is passed on.
#if defined(__linux__) && !defined(_DEFAULT_SOURCE)
#define _DEFAULT_SOURCE
#endif
#include "relay.h"
#include <arpa/inet.h>
#include <errno.h>
#include <fcntl.h>
#include <netinet/in.h>
#include <poll.h>
#include <pthread.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <strings.h>
#include <sys/socket.h>
#include <sys/time.h>
#include <time.h>
#include <unistd.h>

typedef struct Peer { int s; uint16_t port; uint64_t id; bool said; char *page; size_t n; struct Peer *next; } Peer;

static pthread_mutex_t g_lock = PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t g_come = PTHREAD_COND_INITIALIZER;
static Peer *g_peers;
static uint64_t g_ids;
static int g_many;
// The one that listens now, and what ends it.
static pthread_t g_thread;
static int g_listens = -1, g_ends[2] = { -1, -1 };
static uint16_t g_port;

static int bound(uint16_t port) {
    struct sockaddr_in a = { .sin_family = AF_INET, .sin_port = htons(port), .sin_addr.s_addr = htonl(INADDR_LOOPBACK) };
    // (one let go of a moment ago is still the system's for a while: taken again if nobody answers at it, never from under somebody)
    int c = socket(AF_INET, SOCK_STREAM, 0), on = 1;
    bool there = c >= 0 && !connect(c, (struct sockaddr *)&a, sizeof a);
    if (c >= 0) close(c);
    if (there) return -1;
    int s = socket(AF_INET, SOCK_STREAM, 0);
    if (s < 0) return -1;
    fcntl(s, F_SETFD, FD_CLOEXEC);
    fcntl(s, F_SETFL, O_NONBLOCK);
    setsockopt(s, SOL_SOCKET, SO_REUSEADDR, &on, sizeof on);
    if (bind(s, (struct sockaddr *)&a, sizeof a) || listen(s, 16)) { close(s); return -1; }
    return s;
}

static void gives(int s, const char *p, size_t n) {
    while (n) {
#ifdef MSG_NOSIGNAL
        ssize_t k = send(s, p, n, MSG_NOSIGNAL);
#else
        ssize_t k = send(s, p, n, 0);
#endif
        if (k < 0 && errno == EINTR) continue;
        if (k <= 0) return;
        p += k;
        n -= (size_t)k;
    }
}

// (a line of a head has no line's end in it)
static bool one_line(const char *t) { return !strpbrk(t, "\r\n"); }
static char *page_of(int status, const char *type, const char *body, size_t n, const char *location, size_t *all) {
    bool on = location && *location && one_line(location);
    if (!type || !*type || !one_line(type)) type = "text/html; charset=utf-8";
    size_t room = n + strlen(type) + (on ? strlen(location) : 0) + 400;
    char *p = malloc(room);
    if (!p) return NULL;
    int k = snprintf(p, room, "HTTP/1.1 %d %s\r\nContent-Type: %s\r\nContent-Length: %zu\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nContent-Security-Policy: default-src 'none'; style-src 'unsafe-inline'; frame-ancestors 'none'\r\nConnection: close\r\n%s%s%s\r\n", status, status == 200 ? "OK" : on ? "Found" : "Error", type, n,
                     on ? "Location: " : "", on ? location : "", on ? "\r\n" : "");
    memcpy(p + k, body, n);
    *all = (size_t)k + n;
    return p;
}
static void plain(int s, int status, const char *why) {
    size_t n = 0;
    char *p = page_of(status, "text/plain; charset=utf-8", why, strlen(why), NULL, &n);
    if (p) gives(s, p, n);
    free(p);
}

// Its whole head, within half a minute; NULL if none came.
static char *head_of(int s) {
    char *b = malloc(65537);
    size_t n = 0;
    time_t till = time(NULL) + 30;
    while (b && n < 65536) {
        long left = (long)(till - time(NULL));
        struct pollfd f = { .fd = s, .events = POLLIN };
        if (left <= 0 || poll(&f, 1, (int)left * 1000) <= 0) break;
        ssize_t k = read(s, b + n, 65536 - n);
        if (k < 0 && errno == EINTR) continue;
        if (k <= 0) break;
        n += (size_t)k;
        b[n] = 0;
        if (strstr(b, "\r\n\r\n")) return b;
    }
    free(b);
    return NULL;
}
// The address asked for, in the head's own memory; NULL with why not in `status`.
static char *wanted(char *head, uint16_t port, int *status) {
    char ours[2][32];
    snprintf(ours[0], 32, "127.0.0.1:%d", port);
    snprintf(ours[1], 32, "localhost:%d", port);
    *strstr(head, "\r\n\r\n") = 0;
    int hosts = 0;
    bool own = false;
    char *end = strstr(head, "\r\n");
    for (char *l = end; l;) {
        l += 2;
        char *e = strstr(l, "\r\n");
        if (e) *e = 0;
        if (!strncasecmp(l, "host:", 5)) {
            char *v = l + 5;
            v += strspn(v, " \t");
            size_t n = strlen(v);
            while (n && (v[n - 1] == ' ' || v[n - 1] == '\t')) v[--n] = 0;
            hosts++;
            own = !strcmp(v, ours[0]) || !strcmp(v, ours[1]);
        }
        l = e;
    }
    *status = 400;
    if (hosts != 1 || !own) return NULL;
    *status = 404;
    if (end) *end = 0;
    if (strncmp(head, "GET /auth/callback?", 19)) return NULL;
    char *path = head + 4, *gap = strchr(path, ' ');
    if (!gap || strchr(gap + 1, ' ')) return NULL;
    *gap = 0;
    return path;
}

static void *serves(void *arg) {
    Peer *p = arg;
    struct timeval t = { .tv_sec = 30 };
    setsockopt(p->s, SOL_SOCKET, SO_SNDTIMEO, &t, sizeof t);
    int status = 0;
    char *head = head_of(p->s), *path = head ? wanted(head, p->port, &status) : NULL;
    if (head && !path) plain(p->s, status, status == 400 ? "Bad Request" : "Not Found");
    pthread_mutex_lock(&g_lock);
    if (path) {
        p->id = ++g_ids;
        p->next = g_peers;
        g_peers = p;
        uint64_t id = p->id;
        pthread_mutex_unlock(&g_lock);
        relay_asked(p->port, id, path);
        pthread_mutex_lock(&g_lock);
        struct timespec till;
        clock_gettime(CLOCK_REALTIME, &till);
        till.tv_sec += 150;
        while (!p->said && !pthread_cond_timedwait(&g_come, &g_lock, &till)) { }
        for (Peer **q = &g_peers; *q; q = &(*q)->next) if (*q == p) { *q = p->next; break; }
    }
    pthread_mutex_unlock(&g_lock);
    if (path) { if (p->page) gives(p->s, p->page, p->n); else plain(p->s, 504, relay_silent()); }
    // (what it still says is read, or the page could be lost with the connection)
    shutdown(p->s, SHUT_WR);
    char rest[512];
    struct pollfd f = { .fd = p->s, .events = POLLIN };
    for (int i = 0; i < 8 && poll(&f, 1, 1000) > 0 && read(p->s, rest, sizeof rest) > 0; i++) { }
    close(p->s);
    pthread_mutex_lock(&g_lock);
    g_many--;
    pthread_mutex_unlock(&g_lock);
    free(head);
    free(p->page);
    free(p);
    return NULL;
}

typedef struct { int s, end; uint16_t port; } Listening;
static void *listens(void *arg) {
    Listening l = *(Listening *)arg;
    free(arg);
    for (;;) {
        struct pollfd f[2] = { { .fd = l.s, .events = POLLIN }, { .fd = l.end, .events = POLLIN } };
        if (poll(f, 2, -1) < 0 && errno != EINTR) break;
        if (f[1].revents) break;
        if (!(f[0].revents & POLLIN)) continue;
        int c = accept(l.s, NULL, NULL);
        // (one that went before it was taken, no files free just now: the next may do)
        if (c < 0) { usleep(100000); continue; }
        fcntl(c, F_SETFD, FD_CLOEXEC);
        fcntl(c, F_SETFL, 0);
#ifdef SO_NOSIGPIPE
        int on = 1;
        setsockopt(c, SOL_SOCKET, SO_NOSIGPIPE, &on, sizeof on);
#endif
        pthread_mutex_lock(&g_lock);
        bool room = g_many < 32;
        if (room) g_many++;
        pthread_mutex_unlock(&g_lock);
        Peer *p = room ? calloc(1, sizeof *p) : NULL;
        pthread_t t;
        if (p) { p->s = c; p->port = l.port; }
        if (p && !pthread_create(&t, NULL, serves, p)) { pthread_detach(t); continue; }
        if (room) { pthread_mutex_lock(&g_lock); g_many--; pthread_mutex_unlock(&g_lock); }
        free(p);
        close(c);
    }
    return NULL;
}

void relay_shut(void) {
    if (g_listens < 0) return;
    (void)!write(g_ends[1], "x", 1);
    pthread_join(g_thread, NULL);
    close(g_listens);
    close(g_ends[0]);
    close(g_ends[1]);
    g_listens = -1;
    g_port = 0;
}

bool relay_open(uint16_t port) {
    if (g_listens >= 0 && g_port == port) return true;
    relay_shut();
    if (!port) return false;
    int s = bound(port);
    if (s < 0) return false;
    Listening *l = malloc(sizeof *l);
    if (!l || pipe(g_ends)) { free(l); close(s); return false; }
    for (int i = 0; i < 2; i++) fcntl(g_ends[i], F_SETFD, FD_CLOEXEC);
    *l = (Listening) { s, g_ends[0], port };
    if (pthread_create(&g_thread, NULL, listens, l)) { free(l); close(s); close(g_ends[0]); close(g_ends[1]); return false; }
    g_listens = s;
    g_port = port;
    return true;
}

void relay_page(uint64_t id, int status, const char *type, const char *body, size_t n, const char *location) {
    size_t all = 0;
    char *page = page_of(status < 100 || status > 999 ? 200 : status, type, body, n, location, &all);
    pthread_mutex_lock(&g_lock);
    Peer *p = g_peers;
    while (p && p->id != id) p = p->next;
    if (p && !p->said) { p->said = true; p->page = page; p->n = all; page = NULL; pthread_cond_broadcast(&g_come); }
    pthread_mutex_unlock(&g_lock);
    free(page);
}
