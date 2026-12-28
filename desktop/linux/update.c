// This app's own updates (client/update.blood decides; the release feed is used unless settings override it).
// A package is a .tar.gz of one folder, as packaging makes it: `bin`, `share` and `release.json`, which says whose it is and which. It's fetched into a folder of
// the app's own, unpacked beside it, looked over, and put in this app's place by one swap: the app that was goes where the new one lay, and is kept there.
#include "native.h"
#include <dirent.h>
#include <dlfcn.h>
#include <errno.h>
#include <fcntl.h>
#include <pthread.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>

#define TARGET "x86_64-unknown-linux-gnu"

static char *folder(void) {
    const char *given = getenv("BAUDE_APPS_DIR");
    char *at = given && *given ? strf("%s/%s", given, app_id()) : strf("%s/apps", g_folder);
    make_folder(at);
    return at;
}
static char *in(const char *name) { char *f = folder(), *at = strf("%s/%s", f, name); free(f); return at; }

static J *read_json(const char *path) {
    size_t n;
    uint8_t *p = read_all(path, 1 << 20, &n);
    J *d = p ? json_read(p, n) : NULL;
    free(p);
    if (d && d->kind != J_MAP) { json_free(d); d = NULL; }
    return d;
}
static bool only(const char *path, const char *const *names) {
    DIR *f = opendir(path);
    if (!f) return false;
    bool is = true;
    for (struct dirent *e; is && (e = readdir(f));) {
        bool known = !strcmp(e->d_name, ".") || !strcmp(e->d_name, "..");
        for (int i = 0; names[i] && !known; i++) known = !strcmp(names[i], e->d_name);
        is = known;
    }
    closedir(f);
    return is;
}
// Whether a folder is a package of ours and nothing else. (One poured into ~/.local or /usr is among others' files: a folder like that is never swapped.)
static bool is_package(const char *root) {
    static const char *const TOP[] = { "bin", "share", "lib", "release.json", "README.md", ".suite-owned", NULL }, *const BIN[] = { "baude-blood", "record-blood", "emission-blood", "multiplex-blood", "baude-speech", NULL },
                      *const SHARE[] = { "baude-blood", NULL };
    char *bin = strf("%s/bin", root), *share = strf("%s/share", root), *program = strf("%s/%s", bin, app_id());
    struct stat s;
    bool is = !lstat(root, &s) && S_ISDIR(s.st_mode) && only(root, TOP) && only(bin, BIN) && only(share, SHARE) && !access(program, X_OK);
    free(bin); free(share); free(program);
    return is;
}
static J *info_of(const char *root) { char *at = strf("%s/release.json", root); J *d = read_json(at); free(at); return d; }
// Where this one is: the folder above its program's; NULL if it isn't in a package.
static char *here(void) {
    char *bin = program_folder(), *end = strrchr(bin, '/');
    if (!end || end == bin || strcmp(end, "/bin")) { free(bin); return NULL; }
    *end = 0;
    if (!is_package(bin)) { free(bin); return NULL; }
    return bin;
}
static char *member(const J *d, const char *name) { Text t = { 0 }; quote(&t, j_str(d, name)); return t.p; }

static char *mine(void) {
    char *root = here(), *pending = in("pending.json");
    J *info = root ? info_of(root) : NULL, *went = read_json(pending);
    unlink(pending);
    const char *idle = getenv("BAUDE_IDLE_S");
    char *name = member(info, "release"), *commit = member(info, "commit"), *made_in = member(info, "checkout");
    Text t = { 0 };
    putf(&t, "{\"code\":%.0f,\"release\":%s,\"name\":%s,\"commit\":%s,\"made\":%.0f,\"folder\":%s,\"bundled\":%s,\"app\":\"%s\",\"target\":\"" TARGET "\",\"idle\":%lld", j_num(info, "code"),
         *j_str(info, "release") ? "true" : "false", name, commit, j_num(info, "made"), made_in, root ? "true" : "false", app_id(), idle ? atoll(idle) * 1000 : 0);
    if (root && *j_str(info, "release")) puts_(&t, ",\"given\":true");
    const char *test = getenv("BAUDE_SUITE_TEST"), *base = getenv("HOME");
    if (base && *base == '/' && *j_str(info, "release") && ((!g_quiet && !g_headless) || (test && !strcmp(test, "1")))) {
        char *engine = strf("%s/.local/share/baude-blood/suite-engine", base);
        if (!access(engine, X_OK)) puts_(&t, ",\"suite\":true");
        free(engine);
    }
    // (what the start before this one went for, said once, within a day)
    double ago = went ? (double)time(NULL) - j_num(went, "at") : 1e9;
    if (ago > -86400 && ago < 86400) { puts_(&t, ",\"went\":"); put_json(&t, went); }
    puts_(&t, "}");
    free(root); free(pending); free(name); free(commit); free(made_in);
    json_free(info); json_free(went);
    return t.p;
}

// ---- Fetching, by libcurl, found when it's first wanted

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
enum { URL_ = 10002, WRITES = 20011, TO = 10001, SECONDS = 13, CONNECT_S = 78, QUIET = 99, AGENT = 10018, SLOW_BYTES = 19, SLOW_S = 20, PROXY_NONE = 10177, CODE = 0x200002, NEXT = 0x10001F };

// https, or this computer itself; wherever it's sent on to, too.
static bool may_ask(const char *u) {
    if (!strncasecmp(u, "https://", 8)) return u[8] && u[8] != '/';
    if (strncasecmp(u, "http://", 7)) return false;
    size_t n = strcspn(u + 7, ":/?#");
    // (nobody's name before it: http://localhost:x@elsewhere/)
    if (memchr(u + 7, '@', strcspn(u + 7, "/?#"))) return false;
    return (n == 9 && (!strncmp(u + 7, "127.0.0.1", 9) || !strncasecmp(u + 7, "localhost", 9)));
}
typedef struct { FILE *f; int64_t most, n; Hash h; bool over; } Sink;
static size_t takes(char *p, size_t one, size_t n, void *of) {
    Sink *s = of;
    n *= one;
    s->n += (int64_t)n;
    if (s->n > s->most) { s->over = true; return 0; }
    hash_more(&s->h, p, n);
    return fwrite(p, 1, n, s->f);
}
// Into a file; why not (to be freed), or NULL. `sum`: its SHA-256.
static char *fetch(const char *url, const char *to, int64_t most, long seconds, int64_t *size, char sum[65]) {
    static pthread_once_t once = PTHREAD_ONCE_INIT;
    pthread_once(&once, finds);
    if (!c.begin || !c.set || !c.go || !c.ask || !c.end) return strdup("there's nothing here to fetch it with (libcurl)");
    if (!may_ask(url)) return strdup("not an address");
    note("! fetch %s", url);
    char *at = strdup(url), *why = NULL;
    Sink s = { 0 };
    for (int turn = 0;; turn++) {
        void *h = c.begin();
        s = (Sink){ .f = fopen(to, "wbe"), .most = most };
        if (!h || !s.f) { why = strdup(strerror(errno)); if (h) c.end(h); if (s.f) fclose(s.f); break; }
        hash_begin(&s.h, true);
        c.set(h, URL_, at); c.set(h, WRITES, takes); c.set(h, TO, &s); c.set(h, SECONDS, seconds); c.set(h, CONNECT_S, 30L); c.set(h, QUIET, 1L);
        c.set(h, SLOW_BYTES, 1L); c.set(h, SLOW_S, 30L); c.set(h, AGENT, "baude-app"); c.set(h, PROXY_NONE, "127.0.0.1,localhost");
        int bad = c.go(h);
        long code = 0;
        char *next = NULL;
        c.ask(h, CODE, &code);
        c.ask(h, NEXT, &next);
        next = !bad && code >= 300 && code < 400 && next ? strdup(next) : NULL;
        // (a full disk shows only as it's closed)
        bool wrote = !ferror(s.f);
        wrote = !fclose(s.f) && wrote;
        if (next && turn < 10 && may_ask(next)) { c.end(h); free(at); at = next; continue; }
        if (s.over) why = strdup("it's larger than was said");
        else if (bad) why = strdup(c.why ? c.why(bad) : "no answer");
        else if (code != 200) { const char *host = strstr(at, "://") + 3; why = strf("%.*s: %ld", (int)strcspn(host, ":/?#"), host, code); }
        else if (!wrote) why = strdup("it couldn't be written");
        free(next);
        c.end(h);
        break;
    }
    free(at);
    if (why) { unlink(to); return why; }
    uint8_t out[32];
    hash_end(&s.h, out);
    for (int i = 0; i < 32; i++) snprintf(sum + i * 2, 3, "%02x", out[i]);
    *size = s.n;
    return NULL;
}
static bool same_sum(const char *path, const char *sum) {
    FILE *f = fopen(path, "rbe");
    if (!f) return false;
    Hash h;
    hash_begin(&h, true);
    char b[1 << 16], hex[65];
    for (size_t n; (n = fread(b, 1, sizeof b, f)) > 0;) hash_more(&h, b, n);
    bool ok = !ferror(f);
    fclose(f);
    uint8_t out[32];
    hash_end(&h, out);
    for (int i = 0; i < 32; i++) snprintf(hex + i * 2, 3, "%02x", out[i]);
    return ok && !strcmp(hex, sum);
}

// ---- Unpacking, and putting it in place

static int runs(char *const *argv) {
    int none = open("/dev/null", O_RDWR | O_CLOEXEC), st = -1;
    pid_t pid = spawn(argv, NULL, NULL, none, none, none);
    close(none);
    while (pid && waitpid(pid, &st, 0) < 0 && errno == EINTR) {}
    return pid ? st : -1;
}
// Only what this app put in its own folder of packages.
static void removes(const char *path) {
    char *f = folder();
    if (!strncmp(path, f, strlen(f)) && path[strlen(f)] == '/' && path[strlen(f) + 1]) { char *argv[] = { "rm", "-rf", "--", (char *)path, NULL }; runs(argv); }
    free(f);
}
// The one folder an archive had.
static char *app_in(const char *at) {
    DIR *f = opendir(at);
    char *found = NULL;
    int many = 0;
    for (struct dirent *e; f && (e = readdir(f));) if (strcmp(e->d_name, ".") && strcmp(e->d_name, "..")) { many++; free(found); found = strf("%s/%s", at, e->d_name); }
    if (f) closedir(f);
    if (many != 1) { free(found); return NULL; }
    return found;
}
static bool is_ours(const char *root, double code, bool *other) {
    J *d = info_of(root);
    // (the package of all four is Baude Blood's: any of them may put it in place)
    *other = d && ((strcmp(j_str(d, "app"), app_id()) && strcmp(j_str(d, "app"), "baude-blood")) || strcmp(j_str(d, "target"), TARGET) || j_num(d, "code") != code);
    bool is = d && !*other && is_package(root);
    json_free(d);
    return is;
}
static const char *unpack(double code, const char *sum) {
    char *zip_name = strf("new-%.0f.zip", code), *new_name = strf("new-%.0f", code), *name = strf("%.0f", code), *zip = in(zip_name), *at = in(new_name), *to = in(name), *app = NULL;
    const char *why = NULL;
    bool other = false;
    removes(at);
    // (as it was when it came: looked at again here, where it's used)
    if (!same_sum(zip, sum)) why = "unreadable";
    else if (mkdir(at, 0700)) why = "unwritable";
    else {
        char *argv[] = { "tar", "-xzf", zip, "-C", at, "--no-same-owner", "--no-same-permissions", NULL };
        if (runs(argv) || !(app = app_in(at)) || !is_ours(app, code, &other)) why = other ? "other app" : "unreadable";
    }
    if (!why) { removes(to); if (rename(at, to)) why = "unwritable"; }
    removes(zip);
    removes(at);
    // (one that was got before and never put in place)
    if (!why) {
        char *f = folder();
        DIR *all = opendir(f);
        for (struct dirent *e; all && (e = readdir(all));)
            if (strspn(e->d_name, "0123456789") == strlen(e->d_name) && strcmp(e->d_name, name)) { char *old = strf("%s/%s", f, e->d_name); removes(old); free(old); }
        if (all) closedir(all);
        free(f);
    }
    free(zip_name); free(new_name); free(name); free(zip); free(at); free(to); free(app);
    return why;
}
// Only a version already owned by the suite passes its marker to the
// replacement. The suite uses it to distinguish versions it may retire.
static bool carry_marker(const char *root, const char *app) {
    char *old = strf("%s/.suite-owned", root), *next = strf("%s/.suite-owned", app);
    struct stat st;
    bool ok = lstat(old, &st) ? errno == ENOENT : S_ISREG(st.st_mode) && !write_whole(next, "", 0, 0600);
    free(old);
    free(next);
    return ok;
}

// Only on an explicit app placement, on the update worker. Never start a host.
static bool refresh_suite_engine(void) {
    const char *home = getenv("HOME");
    if (!home || home[0] != '/' || g_headless || g_quiet) return true;
    char *path = strf("%s/.local/share/baude-blood/suite-engine", home);
    char *argv[] = { path, "suite", "_engine", NULL };
    bool ok = access(path, F_OK) ? errno == ENOENT : runs(argv) == 0;
    free(path);
    return ok;
}

// The two folders change places in one step: at no moment is there none.
static const char *place(double code, const char *to) {
    char *name = strf("%.0f", code), *at = in(name), *app = app_in(at), *root = here(), *before = in("before"), *pending = in("pending.json");
    const char *why = NULL;
    bool other = false;
    if (!root) why = "it isn't in a package";
    else if (!app || !is_ours(app, code, &other)) why = "the new version isn't whole";
    else if (!carry_marker(root, app)) why = "unwritable";
    else {
        Text t = { 0 };
        putf(&t, "{\"code\":%.0f,\"at\":%lld,\"to\":", code, (long long)time(NULL));
        quote(&t, to);
        puts_(&t, "}");
        write_whole(pending, t.p, t.n, 0600);
        free(t.p);
        if (renameat2(AT_FDCWD, app, AT_FDCWD, root, RENAME_EXCHANGE)) { why = strerror(errno); unlink(pending); }
        else { removes(before); if (rename(at, before)) note("! the app before is left at %s", at); note("! placed %.0f in %s", code, root); }
    }
    free(name); free(at); free(app); free(root); free(before); free(pending);
    return why;
}

typedef struct { uint32_t window; char *key; J *d; } Ask;
static void does(void *arg) {
    Ask *a = arg;
    const J *d = a->d;
    const char *what = j_str(d, "do"), *no = NULL;
    char *why = NULL, *say = NULL, sum[65] = "";
    int64_t size = 0;
    double code = j_num(d, "code");
    if (!strcmp(what, "launcher")) { launcher(a->window, a->key, d); goto end; }
    if (!strcmp(what, "mine")) say = mine();
    else if (!strcmp(what, "stamp")) {
        struct stat s;
        char *program = program_path();
        say = stat(program, &s) ? strdup("{\"stamp\":\"\"}") : strf("{\"stamp\":\"%llu %lld %lld\"}", (unsigned long long)s.st_ino, (long long)s.st_mtime, (long long)s.st_size);
        free(program);
    } else if (!strcmp(what, "feed")) {
        char *to = in("feed.json");
        why = fetch(j_str(d, "url"), to, 4 << 20, 60, &size, sum);
        size_t n = 0;
        char *text = why ? NULL : (char *)read_all(to, 4 << 20, &n);
        if (!why) {
            Text all = { 0 };
            put(&all, text ? text : "", text ? n : 0);
            put(&all, "", 0);
            if (memchr(all.p, 0, all.n) || !is_text(all.p)) no = "it isn't text"; else { Text t = { 0 }; puts_(&t, "{\"text\":"); quote(&t, all.p); puts_(&t, "}"); say = t.p; }
            free(all.p);
        }
        unlink(to);
        free(text); free(to);
    } else if (code < 1) no = "this shell can't do that";
    else if (!strcmp(what, "get")) {
        char *name = strf("new-%.0f.zip", code), *to = in(name);
        why = fetch(j_str(d, "url"), to, (int64_t)j_num(d, "size"), 1800, &size, sum);
        if (!why) say = strf("{\"size\":%lld,\"sha256\":\"%s\"}", (long long)size, sum);
        free(name); free(to);
    } else if (!strcmp(what, "unpack")) no = unpack(code, j_str(d, "sha256"));
    else if (!strcmp(what, "place")) {
        bool refreshed = refresh_suite_engine();
        no = place(code, j_str(d, "to"));
        if (!no && !refreshed) say = strdup("{\"engine_failed\":true}");
    }
    else no = "this shell can't do that";
    if (why || no) refuse(a->window, a->key, why ? why : no); else answer(a->window, a->key, say);
end:
    free(why); free(say); free(a->key); json_free(a->d); free(a);
}
// {do: mine | stamp | feed {url} | get {url, code, size} | unpack {code, sha256} | place {code, to} | launcher {on?}}. It keeps d.
void update(uint32_t window, const char *key, J *d) {
    Ask *a = malloc(sizeof *a);
    *a = (Ask){ window, strdup(key), d };
    away(does, a);
}
