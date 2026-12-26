// A picture a reply names on the web, fetched: from the web only. An address of this computer's or its network's isn't asked, whether it's written so, a name
// leads there, or a redirect does. (../native/fetch.m; by libcurl, looked for when it's first wanted)
#include "native.h"
#include <arpa/inet.h>
#include <dlfcn.h>
#include <netdb.h>
#include <pthread.h>
#include <stdlib.h>
#include <string.h>
#include <strings.h>
#include <sys/socket.h>
#include <unistd.h>

enum { MOST = 32 * 1024 * 1024 };

static bool four_on_the_web(uint32_t ip) {
    uint8_t a = (uint8_t)(ip >> 24), b = ip >> 16 & 255;
    return !(a == 0 || a == 10 || a == 127 || (a == 100 && b >= 64 && b < 128) || (a == 169 && b == 254) || (a == 172 && b >= 16 && b < 32) || (a == 192 && b == 168) || a >= 224);
}
static bool on_the_web(const struct sockaddr *at) {
    if (at->sa_family == AF_INET) return four_on_the_web(ntohl(((const struct sockaddr_in *)at)->sin_addr.s_addr));
    if (at->sa_family != AF_INET6) return false;
    const struct in6_addr *ip = &((const struct sockaddr_in6 *)at)->sin6_addr;
    const uint8_t *b = ip->s6_addr;
    if (IN6_IS_ADDR_V4MAPPED(ip)) return four_on_the_web((uint32_t)b[12] << 24 | (uint32_t)b[13] << 16 | (uint32_t)b[14] << 8 | b[15]);
    return !(IN6_IS_ADDR_LOOPBACK(ip) || IN6_IS_ADDR_UNSPECIFIED(ip) || (b[0] & 0xfe) == 0xfc || (b[0] == 0xfe && (b[1] & 0xc0) == 0x80) || b[0] == 0xff);
}

// Only what's written is judged here, and nothing is asked: where a name leads is judged as it's connected to.
static bool web_address(const char *u) {
    const char *h = !strncasecmp(u, "https://", 8) ? u + 8 : !strncasecmp(u, "http://", 7) ? u + 7 : NULL;
    if (!h) return false;
    size_t n = strcspn(h, "/?#\\");
    if (!n || n > 300 || memchr(h, '@', n)) return false;
    char host[301];
    if (*h == '[') {
        const char *end = memchr(h, ']', n);
        if (!end) return false;
        n = (size_t)(end - h) - 1;
        memcpy(host, h + 1, n);
    } else { n = strcspn(h, ":/?#\\"); memcpy(host, h, n); }
    while (n && host[n - 1] == '.') n--;
    host[n] = 0;
    if (!n) return false;
    static const char *const ends[] = { ".localhost", ".local", ".lan", ".internal", ".home.arpa" };
    for (int i = 0; i < 5; i++) { size_t k = strlen(ends[i]); if (n > k && !strcasecmp(host + n - k, ends[i])) return false; }
    // (a bare name is the local network's; one of digits alone is an address)
    struct addrinfo ask = { .ai_socktype = SOCK_STREAM, .ai_flags = AI_NUMERICHOST }, *all = NULL;
    if (getaddrinfo(host, NULL, &ask, &all)) return strchr(host, '.') != NULL;
    bool good = true;
    for (struct addrinfo *a = all; a; a = a->ai_next) good = good && on_the_web(a->ai_addr);
    freeaddrinfo(all);
    return good;
}

static struct {
    void *(*begin)(void);
    int (*set)(void *, int, ...), (*go)(void *), (*ask)(void *, int, ...);
    void (*end)(void *);
    const char *(*why)(int);
} c;
static void finds(void) {
    void *l = dlopen("libcurl.so.4", RTLD_NOW | RTLD_LOCAL);
    if (!l) return;
    int (*all)(long) = (int (*)(long))dlsym(l, "curl_global_init");
    if (all) all(3);
#define GET(f, name) *(void **)&c.f = dlsym(l, "curl_easy_" name)
    GET(begin, "init"); GET(set, "setopt"); GET(go, "perform"); GET(ask, "getinfo"); GET(end, "cleanup"); GET(why, "strerror");
}
enum { URL_ = 10002, WRITES = 20011, TO = 10001, SECONDS = 13, CONNECT_S = 78, QUIET = 99, AGENT = 10018, PROXY = 10004, OPENS = 20163, OPENS_FOR = 10164, CODE = 0x200002, NEXT = 0x10001F };

typedef struct { Text t; bool over, home; } Got;
static size_t takes(char *p, size_t one, size_t n, void *of) {
    Got *g = of;
    n *= one;
    if (g->t.n + n > MOST) { g->over = true; return 0; }
    put(&g->t, p, n);
    return n;
}
// (libcurl's own shape of where it's about to connect)
struct where { int family, type, protocol; unsigned int len; struct sockaddr at; };
static int opens(void *of, int purpose, struct where *w) {
    (void)purpose;
    if (!on_the_web(&w->at)) { ((Got *)of)->home = true; return -1; }
    return socket(w->family, w->type | SOCK_CLOEXEC, w->protocol);
}

// (off the drawing's thread) The answer's {data, size}.
void fetch_picture(uint32_t window, const char *key, const char *url) {
    note("! fetch %s", url);
    if (!web_address(url)) return refuse(window, key, "not an address on the web");
    Got g = { 0 };
    char *why = NULL;
    // A test asks nothing of the web: its pictures are the files of a folder of its own, by the end of their address.
    if (g_headless || g_quiet) {
        const char *web = getenv("BAUDE_TEST_WEB"), *name = strrchr(url, '/') + 1;
        char *at = web && *name && strcmp(name, "..") ? strf("%s/%.*s", web, (int)strcspn(name, "?#"), name) : NULL;
        g.t.p = at ? (char *)read_all(at, 0, &g.t.n) : NULL;
        free(at);
        if (!g.t.p) why = strdup("nothing's fetched in a test");
    } else {
        static pthread_once_t once = PTHREAD_ONCE_INIT;
        pthread_once(&once, finds);
        if (!c.begin || !c.set || !c.go || !c.ask || !c.end) return refuse(window, key, "there's nothing here to fetch it with (libcurl)");
        char *at = strdup(url);
        for (int turn = 0;; turn++) {
            void *h = c.begin();
            if (!h) { why = strdup("no memory"); break; }
            g.t.n = 0;
            c.set(h, URL_, at); c.set(h, WRITES, takes); c.set(h, TO, &g); c.set(h, SECONDS, 60L); c.set(h, CONNECT_S, 20L); c.set(h, QUIET, 1L); c.set(h, AGENT, "baude-app");
            c.set(h, PROXY, ""); c.set(h, OPENS, opens); c.set(h, OPENS_FOR, &g);
            int bad = c.go(h);
            long code = 0;
            char *next = NULL;
            c.ask(h, CODE, &code);
            c.ask(h, NEXT, &next);
            next = !bad && code >= 300 && code < 400 && next ? strdup(next) : NULL;
            bool on = next && turn < 5 && web_address(next);
            if (on) { c.end(h); free(at); at = next; continue; }
            if (next || g.home) why = strdup(next || turn ? "it leads off the web" : "not an address on the web");
            else if (g.over) why = strdup("it's too large");
            else if (bad) why = strdup(c.why ? c.why(bad) : "no answer");
            else if (code < 200 || code > 299) why = strf("%s: %ld", at, code);
            free(next);
            c.end(h);
            break;
        }
        free(at);
    }
    if (why) refuse(window, key, why);
    else {
        char *b = base64(g.t.p, g.t.n);
        Text t = { 0 };
        putf(&t, "{\"data\":\"%s\",\"size\":%zu}", b, g.t.n);
        answer(window, key, t.p);
        free(b);
        free(t.p);
    }
    free(why);
    free(g.t.p);
}
