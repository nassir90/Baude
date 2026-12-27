// The queue of what's said to the app, the small services, and what Blood calls. (../native/core.m, for Linux.)
#include "native.h"
#include <errno.h>
#include <fcntl.h>
#include <langinfo.h>
#include <locale.h>
#include <poll.h>
#include <pthread.h>
#include <signal.h>
#include <spawn.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <strings.h>
#include <sys/stat.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>

bool g_headless, g_quiet;
char *g_folder;
static char *g_shared, *g_program;
static FILE *g_log;
static bool g_own;
static pthread_mutex_t g_log_mu = PTHREAD_MUTEX_INITIALIZER;

typedef struct Said { struct Said *next; Link *from; uint32_t window, what; uint64_t split, len; uint8_t bytes[]; } Said;
static pthread_mutex_t g_mu = PTHREAD_MUTEX_INITIALIZER;
static Said *g_first, *g_last;

void say_bytes(uint32_t window, uint32_t what, const char *key, const void *bytes, size_t len, Link *from) {
    size_t kn = strlen(key);
    Said *s = malloc(sizeof *s + kn + len);
    if (!s) return;
    if (from) link_hold(from);
    *s = (Said){ .from = from, .window = window, .what = what, .split = kn, .len = kn + len };
    memcpy(s->bytes, key, kn);
    if (len) memcpy(s->bytes + kn, bytes, len);
    pthread_mutex_lock(&g_mu);
    bool first = !g_first;
    if (g_last) g_last->next = s; else g_first = s;
    g_last = s;
    pthread_mutex_unlock(&g_mu);
    if (first) wake();
}
void answer(uint32_t window, const char *key, const char *json) { if (*key) { if (!json) json = "{}"; say_bytes(window, SAY_ANSWER, key, json, strlen(json), NULL); } }
void refuse(uint32_t window, const char *key, const char *why) { if (*key) say_bytes(window, SAY_ERROR, key, why, strlen(why), NULL); }
void tell(uint32_t window, const char *op, const char *json) {
    if (!json) json = "{}";
    // (one app hears for all its windows: which of them it was goes with it)
    if (window && window != EVERY && *json == '{') {
        char *all = strf("{\"window\":%u%s%s", window, json[1] == '}' ? "" : ",", json + 1);
        say_bytes(window, SAY_SHELL, op, all, strlen(all), NULL);
        free(all);
    } else say_bytes(window, SAY_SHELL, op, json, strlen(json), NULL);
}

void note(const char *f, ...) {
    if (!g_log) return;
    struct timespec t;
    clock_gettime(CLOCK_REALTIME, &t);
    va_list a;
    va_start(a, f);
    pthread_mutex_lock(&g_log_mu);
    fprintf(g_log, "%lld.%03ld ", (long long)t.tv_sec, t.tv_nsec / 1000000);
    vfprintf(g_log, f, a);
    fputc('\n', g_log);
    fflush(g_log);
    pthread_mutex_unlock(&g_log_mu);
    va_end(a);
}

// ---- Threads

typedef struct { void (*f)(void *); void *arg; } Go;
static void *going(void *p) { Go g = *(Go *)p; free(p); g.f(g.arg); return NULL; }
static bool thread(void *(*f)(void *), void *arg) {
    pthread_attr_t at;
    pthread_attr_init(&at);
    pthread_attr_setdetachstate(&at, PTHREAD_CREATE_DETACHED);
    pthread_attr_setstacksize(&at, 1 << 20);
    pthread_t t;
    bool ok = !pthread_create(&t, &at, f, arg);
    pthread_attr_destroy(&at);
    return ok;
}
void away(void (*f)(void *), void *arg) {
    Go *g = malloc(sizeof *g);
    *g = (Go){ f, arg };
    if (!thread(going, g)) going(g);
}

typedef struct Job { struct Job *next; void (*f)(void *); void *arg; } Job;
struct Queue { pthread_mutex_t mu; pthread_cond_t more, less; Job *first, **last; bool busy, ended, over, orphan; };
static void queue_gone(Queue *q) { pthread_mutex_destroy(&q->mu); pthread_cond_destroy(&q->more); pthread_cond_destroy(&q->less); free(q); }
static void *works(void *arg) {
    Queue *q = arg;
    pthread_mutex_lock(&q->mu);
    for (;;) {
        while (!q->first && !q->ended) pthread_cond_wait(&q->more, &q->mu);
        Job *j = q->first;
        if (!j) break;
        if (!(q->first = j->next)) q->last = &q->first;
        q->busy = true;
        pthread_mutex_unlock(&q->mu);
        j->f(j->arg);
        free(j);
        pthread_mutex_lock(&q->mu);
        q->busy = false;
        if (!q->first) pthread_cond_broadcast(&q->less);
    }
    q->over = true;
    bool mine = q->orphan;
    pthread_mutex_unlock(&q->mu);
    if (mine) queue_gone(q);
    return NULL;
}
Queue *queue_new(void) {
    Queue *q = calloc(1, sizeof *q);
    pthread_mutex_init(&q->mu, NULL);
    pthread_cond_init(&q->more, NULL);
    pthread_condattr_t at;
    pthread_condattr_init(&at);
    pthread_condattr_setclock(&at, CLOCK_MONOTONIC);
    pthread_cond_init(&q->less, &at);
    pthread_condattr_destroy(&at);
    q->last = &q->first;
    if (!thread(works, q)) q->ended = q->over = true;
    return q;
}
void queue_put(Queue *q, void (*f)(void *), void *arg) {
    pthread_mutex_lock(&q->mu);
    if (q->ended) { pthread_mutex_unlock(&q->mu); f(arg); return; }
    Job *j = malloc(sizeof *j);
    *j = (Job){ NULL, f, arg };
    *q->last = j;
    q->last = &j->next;
    pthread_cond_signal(&q->more);
    pthread_mutex_unlock(&q->mu);
}
bool queue_wait(Queue *q, int ms) {
    struct timespec t;
    clock_gettime(CLOCK_MONOTONIC, &t);
    t.tv_sec += ms / 1000;
    if ((t.tv_nsec += (long)(ms % 1000) * 1000000) >= 1000000000) { t.tv_nsec -= 1000000000; t.tv_sec++; }
    pthread_mutex_lock(&q->mu);
    while ((q->first || q->busy) && !q->over)
        if (ms < 0) pthread_cond_wait(&q->less, &q->mu); else if (pthread_cond_timedwait(&q->less, &q->mu, &t)) break;
    bool done = !q->first && !q->busy;
    pthread_mutex_unlock(&q->mu);
    return done;
}
void queue_end(Queue *q) {
    pthread_mutex_lock(&q->mu);
    q->ended = true;
    pthread_cond_signal(&q->more);
    pthread_mutex_unlock(&q->mu);
}
void queue_free(Queue *q) {
    pthread_mutex_lock(&q->mu);
    q->orphan = q->ended = true;
    pthread_cond_signal(&q->more);
    bool over = q->over;
    pthread_mutex_unlock(&q->mu);
    if (over) queue_gone(q);
}

// ---- Files

static Queue *files(void) {
    static Queue *q;
    if (!q) q = queue_new();   // (first asked for at the start, by the one thread there is)
    return q;
}
static const char *home(void) { const char *h = getenv("HOME"); return h && *h ? h : "/"; }
char *full(const char *path) { return *path == '~' && (!path[1] || path[1] == '/') ? strf("%s%s", home(), path + 1) : strdup(path); }
static const char *last_of(const char *path) { const char *at = strrchr(path, '/'); return at ? at + 1 : path; }

void about_file(Text *t, const char *path) {
    struct stat st;
    bool there = !stat(path, &st);
    puts_(t, "\"path\":");
    quote(t, path);
    puts_(t, ",\"name\":");
    quote(t, last_of(path));
    putf(t, ",\"size\":%lld,\"folder\":%s", there ? (long long)st.st_size : 0, there && S_ISDIR(st.st_mode) ? "true" : "false");
}
bool make_folder(const char *path) {
    char *p = strdup(path);
    for (char *at = p + 1; *at; at++) if (*at == '/') { *at = 0; mkdir(p, 0700); *at = '/'; }
    bool ok = !mkdir(p, 0700) || errno == EEXIST;
    free(p);
    return ok;
}
uint8_t *read_all(const char *path, size_t most, size_t *n) { return read_from(path, 0, most, n); }
uint8_t *read_from(const char *path, off_t from, size_t most, size_t *n) {
    *n = 0;
    int fd = open(path, O_RDONLY | O_CLOEXEC);
    if (fd < 0) return NULL;
    struct stat st;
    if (fstat(fd, &st) || S_ISDIR(st.st_mode)) { close(fd); errno = EISDIR; return NULL; }
    if (from && lseek(fd, from, SEEK_SET) < 0) { int e = errno; close(fd); errno = e; return NULL; }
    size_t room = (size_t)st.st_size + 1;
    if (most && room > most) room = most;
    if (room < 4096) room = 4096;
    uint8_t *p = malloc(room);
    for (;;) {
        size_t want = most && most < room ? most - *n : room - *n;
        if (!want) { if (most && *n >= most) break; room *= 2; p = realloc(p, room); continue; }
        ssize_t k = read(fd, p + *n, want);
        if (k < 0 && errno == EINTR) continue;
        if (k < 0) { int e = errno; free(p); close(fd); errno = e; *n = 0; return NULL; }
        if (!k) break;
        *n += (size_t)k;
    }
    close(fd);
    return p;
}
// Its old text stays whole until the new one is.
const char *write_whole(const char *path, const void *p, size_t n, int mode) {
    bool synced = mode & SYNCED;
    mode &= ~SYNCED;
    // (a full disk is said in the same words each time: client.DISK_FULL)
    static const char DISK_FULL[] = "the disk is full";
    char *at = strf("%s.new-%d", path, getpid());
    int fd = open(at, O_WRONLY | O_CREAT | O_TRUNC | O_CLOEXEC, mode);
    int bad = fd < 0 ? errno : 0;
    for (size_t done = 0; !bad && done < n;) {
        ssize_t k = write(fd, (const char *)p + done, n - done);
        if (k < 0) { if (errno != EINTR) bad = errno; } else done += (size_t)k;
    }
    if (fd >= 0) { fchmod(fd, (mode_t)mode); if (synced && !bad && fsync(fd)) bad = errno; if (close(fd) && !bad) bad = errno; }
    if (!bad && rename(at, path)) bad = errno;
    if (bad) unlink(at);
    free(at);
    return !bad ? NULL : bad == ENOSPC || bad == EDQUOT ? DISK_FULL : strerror(bad);
}

// One of the app's own files: a name, or a name in a folder of its own; never out of the app's folder.
char *own_file(const char *name) {
    if (!*name || *name == '/') return NULL;
    for (const char *at = name; at; at = strchr(at, '/')) { if (*at == '/') at++; if (!strncmp(at, "..", 2) && (!at[2] || at[2] == '/')) return NULL; }
    return strf("%s/%s", !strcmp(name, "settings.json") ? g_shared : g_folder, name);
}

// settings.json is one for Baude and Record. What this app last wrote or read there: anything else is another's. (Touched on the files' thread only.)
static char *g_settings;
static void look_at_settings(void *none) {
    (void)none;
    char *path = own_file("settings.json");
    size_t n;
    char *now = (char *)read_all(path, 0, &n);
    free(path);
    if (now) now = realloc(now, n + 1), now[n] = 0;
    if (!now || !g_settings || !strcmp(now, g_settings)) { free(now); return; }
    free(g_settings);
    g_settings = now;
    Text t = { 0 };
    puts_(&t, "{\"text\":");
    quote(&t, now);
    puts_(&t, "}");
    tell(EVERY, "kept", t.p);
    free(t.p);
}
void settings_changed(void) { queue_put(files(), look_at_settings, NULL); }

// What was asked, taken elsewhere.
typedef struct { uint32_t window, what; char *key; J *d; } Ask;
static Ask *ask_new(uint32_t window, uint32_t what, const char *key, J *d) { Ask *a = malloc(sizeof *a); *a = (Ask){ window, what, strdup(key), d }; return a; }
static void ask_free(Ask *a) { free(a->key); json_free(a->d); free(a); }

static void keep(void *arg) {
    Ask *a = arg;
    char *path = own_file(j_str(a->d, "name"));
    const char *why = "no such name", *text = j_str(a->d, "text");
    if (path) {
        char *in = strndup(path, (size_t)(last_of(path) - path - 1));
        make_folder(in);
        free(in);
        // (BAUDE_FAKE_DISK_FULL has it so for a check, as in today's Baude)
        why = getenv("BAUDE_FAKE_DISK_FULL") ? "the disk is full" : write_whole(path, text, strlen(text), 0600);
        if (!why && !strcmp(j_str(a->d, "name"), "settings.json")) { free(g_settings); g_settings = strdup(text); }
    }
    if (why) refuse(a->window, a->key, why); else answer(a->window, a->key, NULL);
    free(path);
    ask_free(a);
}
// A file of the Baude this one follows, only read, till there's one of its own (see desktop/native/core.m). A test says which (`by`), or there is none.
static uint8_t *of_before(const char *by, const char *base, const char *in_home, const char *name, size_t *n) {
    const char *said = getenv(by), *dir = getenv(base), *home = getenv("HOME");
    bool given = said && *said;
    if (!given && (g_headless || g_quiet || !home || !*home)) return NULL;
    char *path = given ? full(said) : dir && *dir == '/' ? strf("%s/%s", dir, name) : strf("%s/%s/%s", home, in_home, name);
    uint8_t *p = read_all(path, 0, n);
    free(path);
    return p;
}
static void kept(void *arg) {
    Ask *a = arg;
    // (the commits it was made of aren't its own to keep: they came with it)
    const char *made = getenv("BAUDE_COMMITS");
    char *path = strcmp(j_str(a->d, "name"), "+commits") ? own_file(j_str(a->d, "name")) : made && *made ? strdup(made) : came_with("commits");
    if (!path) refuse(a->window, a->key, "no such name");
    else {
        size_t n;
        uint8_t *p = read_all(path, 0, &n);
        if (!strcmp(j_str(a->d, "name"), "settings.json")) {
            // (Record's, from when it had one of its own)
            if (!p) { char *old = strf("%s/settings.json", g_folder); p = read_all(old, 0, &n); free(old); }
            if (!p) p = of_before("BAUDE_BEFORE", "XDG_CONFIG_HOME", ".config", "baude/settings.json", &n);
            free(g_settings);
            g_settings = strndup(p ? (char *)p : "", n);
        }
        if (!p && !strcmp(j_str(a->d, "name"), "hosts.json")) p = of_before("BAUDE_BEFORE_HOSTS", "XDG_DATA_HOME", ".local/share", "baude/network/servers.json", &n);
        Text t = { 0 };
        puts_(&t, "{\"text\":");
        quote_n(&t, p ? (char *)p : "", n);
        puts_(&t, "}");
        answer(a->window, a->key, t.p);
        free(t.p);
        free(p);
    }
    free(path);
    ask_free(a);
}

static void read_file(void *arg) {
    Ask *a = arg;
    Text t = { 0 };
    size_t n = 0;
    if (j_at(a->d, "url")) {
        fetch_picture(a->window, a->key, j_str(a->d, "url"));
        ask_free(a);
        return;
    }
    char *path = full(j_str(a->d, "path"));
    if (j_on(a->d, "attach")) {
        char *ready = access(path, R_OK) ? NULL : file_ready(path);
        if (ready) answer(a->window, a->key, ready); else refuse(a->window, a->key, "it can't be read");
        free(ready);
    } else if (j_on(a->d, "look")) {
        puts_(&t, "{");
        about_file(&t, path);
        putf(&t, ",\"there\":%s}", access(path, F_OK) ? "false" : "true");
        answer(a->window, a->key, t.p);
    } else {
        struct stat st = { 0 };
        double most = j_num(a->d, "most");
        if (!stat(path, &st) && S_ISDIR(st.st_mode)) refuse(a->window, a->key, "it's a folder");
        else {
            uint8_t *p = read_from(path, (off_t)j_num(a->d, "at"), most > 0 ? (size_t)most : 0, &n);
            if (!p) refuse(a->window, a->key, strerror(errno));
            else { char *b = base64(p, n); putf(&t, "{\"data\":\"%s\",\"size\":%lld}", b, (long long)st.st_size); answer(a->window, a->key, t.p); free(b); }
            free(p);
        }
    }
    free(t.p);
    free(path);
    ask_free(a);
}

// ---- The clipboard. A test's is its own, whoever asks for it: never the person's.

static char *g_board;
static char *board(void) {
    if (g_headless || g_quiet) return strdup(g_board ? g_board : "");
    size_t room = 4 << 20;
    char *p = malloc(room + 1);
    uint64_t n = blood_ui_clipboard_read(shell_of(app_front()), (uint8_t *)p, room);
    p[n < room ? n : room] = 0;
    return realloc(p, n + 1);
}
static bool set_board(const char *p, size_t n) {
    if (g_headless || g_quiet) { free(g_board); g_board = strndup(p, n); return true; }
    return blood_ui_clipboard_write(shell_of(app_front()), (const uint8_t *)p, n) != 0;
}
static void paste(uint32_t window, const char *key) {
    if (clip_take(window, key)) return;
    char *s = board();
    Text t = { 0 };
    puts_(&t, "{\"text\":");
    quote(&t, s);
    puts_(&t, ",\"files\":[]}");
    answer(window, key, t.p);
    free(t.p);
    free(s);
}

// ---- Programs

int spawn(char *const *argv, const char *cwd, char *const *env, int in, int out, int err) {
    posix_spawn_file_actions_t fa;
    posix_spawn_file_actions_init(&fa);
    posix_spawn_file_actions_adddup2(&fa, in, 0);
    posix_spawn_file_actions_adddup2(&fa, out, 1);
    posix_spawn_file_actions_adddup2(&fa, err, 2);
    if (cwd && *cwd) posix_spawn_file_actions_addchdir_np(&fa, cwd);
    // (nothing of ours left open in it, whatever library opened it)
    posix_spawn_file_actions_addclosefrom_np(&fa, 3);
    posix_spawnattr_t at;
    posix_spawnattr_init(&at);
    sigset_t none, usual;
    sigemptyset(&none);
    sigemptyset(&usual);
    sigaddset(&usual, SIGPIPE);
    posix_spawnattr_setsigmask(&at, &none);
    posix_spawnattr_setsigdefault(&at, &usual);
    // (a group of its own: a ^C where the app was started isn't its)
    posix_spawnattr_setflags(&at, POSIX_SPAWN_SETPGROUP | POSIX_SPAWN_SETSIGMASK | POSIX_SPAWN_SETSIGDEF);
    pid_t pid = 0;
    int bad = posix_spawnp(&pid, argv[0], &fa, &at, argv, env ? env : environ);
    posix_spawn_file_actions_destroy(&fa);
    posix_spawnattr_destroy(&at);
    errno = bad;
    return bad ? 0 : pid;
}

static bool in_path(const char *path, const char *dir) {
    size_t n = strlen(dir);
    for (const char *at = path; at; at = strchr(at, ':'), at = at ? at + 1 : NULL) if (!strncmp(at, dir, n) && (!at[n] || at[n] == ':')) return true;
    return false;
}

static void run(void *arg) {
    Ask *a = arg;
    J *list = j_at(a->d, "argv");
    size_t count = 0;
    if (list && list->kind == J_LIST) for (J *k = list->kids; k; k = k->next) count++;
    if (!count) { refuse(a->window, a->key, "nothing to run"); ask_free(a); return; }
    char **argv = calloc(count + 1, sizeof *argv);
    Text said = { 0 };
    count = 0;
    for (J *k = list->kids; k; k = k->next) { argv[count++] = k->kind == J_STR ? k->s : ""; putf(&said, " %s", argv[count - 1]); }
    note("! run%s", said.p);
    // (an app started from the desktop may be given only the system's own folders; in a test only what the test gives is found)
    const char *had = getenv("PATH");
    char *path = strdup(had && *had ? had : "/usr/bin:/bin:/usr/sbin:/sbin");
    if (!g_headless && !g_quiet) {
        char *local = strf("%s/.local/bin", home());
        const char *more[] = { "/usr/local/bin", local };
        for (int i = 0; i < 2; i++) if (!in_path(path, more[i])) { char *p = strf("%s:%s", path, more[i]); free(path); path = p; }
        free(local);
    }
    size_t n = 0;
    while (environ[n]) n++;
    char **env = calloc(n + 3, sizeof *env);
    n = 0;
    for (char **e = environ; *e; e++) if (strncmp(*e, "PATH=", 5) && strncmp(*e, "BAUDE_PROGRAM=", 14)) env[n++] = *e;
    // (what starts this app again needs to know which it is: one program is all four, by the name it's started by)
    char *beside = program_folder(), *named = strf("%s/%s", beside, app_id());
    char *path_env = env[n++] = strf("PATH=%s", path), *program_env = env[n++] = strf("BAUDE_PROGRAM=%s", access(named, X_OK) ? g_program : named);
    free(beside); free(named);
    char *program = full(argv[0]), *found = strchr(program, '/') ? strdup(program) : NULL;
    for (char *at = path, *end; !found && at; at = end ? end + 1 : NULL) {
        end = strchr(at, ':');
        char *p = strf("%.*s/%s", (int)(end ? end - at : (long)strlen(at)), at, program);
        struct stat st;
        if (!access(p, X_OK) && !stat(p, &st) && S_ISREG(st.st_mode)) found = p; else free(p);
    }
    if (!found) { char *why = strf("%s: not found", program); refuse(a->window, a->key, why); free(why); goto done; }
    argv[0] = found;
    int in[2] = { -1, -1 }, out[2] = { -1, -1 }, err[2] = { -1, -1 };
    char *cwd = full(j_str(a->d, "cwd"));
    pid_t pid = pipe2(in, O_CLOEXEC) || pipe2(out, O_CLOEXEC) || pipe2(err, O_CLOEXEC) ? 0 : spawn(argv, cwd, env, in[0], out[1], err[1]);
    int bad = errno;
    free(cwd);
    if (in[0] >= 0) close(in[0]);
    if (out[1] >= 0) close(out[1]);
    if (err[1] >= 0) close(err[1]);
    if (!pid) {
        refuse(a->window, a->key, strerror(bad));
        if (in[1] >= 0) close(in[1]);
        if (out[0] >= 0) close(out[0]);
        if (err[0] >= 0) close(err[0]);
        goto done;
    }
    const char *give = j_str(a->d, "stdin");
    size_t left = strlen(give);
    fcntl(in[1], F_SETFL, O_NONBLOCK);
    if (!left) { close(in[1]); in[1] = -1; }
    Text got[2] = { 0 };
    struct pollfd p[3] = { { out[0], POLLIN, 0 }, { err[0], POLLIN, 0 }, { in[1], POLLOUT, 0 } };
    while (p[0].fd >= 0 || p[1].fd >= 0) {
        if (poll(p, 3, -1) < 0 && errno != EINTR) break;
        for (int i = 0; i < 2; i++) if (p[i].fd >= 0 && p[i].revents) {
            char b[16384];
            ssize_t k = read(p[i].fd, b, sizeof b);
            if (k > 0) put(&got[i], b, (size_t)k); else if (k == 0 || errno != EINTR) { close(p[i].fd); p[i].fd = -1; }
        }
        if (p[2].fd >= 0 && p[2].revents) {
            ssize_t k = write(p[2].fd, give, left);
            if (k > 0) { give += k; left -= (size_t)k; }
            if (!left || (k < 0 && errno != EAGAIN && errno != EINTR)) { close(p[2].fd); p[2].fd = -1; }
        }
    }
    if (p[2].fd >= 0) close(p[2].fd);
    int st = 0;
    while (waitpid(pid, &st, 0) < 0 && errno == EINTR) {}
    Text t = { 0 };
    putf(&t, "{\"code\":%d,\"out\":", WIFEXITED(st) ? WEXITSTATUS(st) : 128 + WTERMSIG(st));
    quote_n(&t, got[0].p ? got[0].p : "", got[0].n);
    puts_(&t, ",\"err\":");
    quote_n(&t, got[1].p ? got[1].p : "", got[1].n);
    puts_(&t, "}");
    answer(a->window, a->key, t.p);
    free(t.p); free(got[0].p); free(got[1].p);
done:
    free(program); free(found); free(path); free(path_env); free(program_env); free(env); free(argv); free(said.p);
    ask_free(a);
}

// ---- Opening

// A picture with no file here, as one of the app's own: named by what's in it, so one asked for twice is one file; NULL if it's no picture.
static char *picture_kept(const char *text) {
    size_t n;
    uint8_t *p = unbase64(text, strlen(text), &n);
    const char *ends = picture_kind(p, n);
    char *path = NULL;
    if (ends) {
        uint64_t h = 1469598103934665603u;
        for (size_t i = 0; i < n; i++) h = (h ^ p[i]) * 1099511628211u;
        char *in = strf("%s/pictures", g_folder);
        make_folder(in);
        path = strf("%s/baude-%016llx.%s", in, (unsigned long long)h, ends);
        free(in);
        if (write_whole(path, p, n, 0600)) { free(path); path = NULL; }
    }
    free(p);
    return path;
}

typedef struct { uint32_t window; char *key, *what; } Opening;
static void opens(void *arg) {
    Opening *o = arg;
    char *argv[] = { "xdg-open", o->what, NULL };
    int none = open("/dev/null", O_RDWR | O_CLOEXEC), st = 0;
    pid_t pid = spawn(argv, NULL, NULL, none, none, none);
    int bad = errno;
    if (none >= 0) close(none);
    if (!pid) refuse(o->window, o->key, strerror(bad));
    else {
        // (with some desktops it stays for as long as what it opened does: said to be done after a moment)
        int i = 0;
        while (i < 40 && waitpid(pid, &st, WNOHANG) == 0) { usleep(50000); i++; }
        if (i < 40 && !(WIFEXITED(st) && !WEXITSTATUS(st))) refuse(o->window, o->key, "nothing here opens it"); else answer(o->window, o->key, NULL);
        if (i == 40) waitpid(pid, &st, 0);
    }
    free(o->key); free(o->what); free(o);
}

static void open_url(uint32_t window, const char *key, const char *text) {
    char *own = NULL;
    if (*text == '{') {
        J *d = json_read(text, strlen(text));
        own = picture_kept(j_str(d, "picture"));
        bool folder = j_on(d, "folder");
        json_free(d);
        if (!own) return refuse(window, key, "not a picture");
        if (folder) { reveal(window, key, own); free(own); return; }
        text = own;
    }
    // (nothing that would run something: an address, a file, or an app's own scheme with a page behind it)
    char *what = *text == '/' || *text == '~' ? full(text) : strdup(text);
    size_t n = strspn(what, "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789+-.");
    if (*what != '/' && (!n || what[n] != ':' || !strncasecmp(what, "javascript:", 11) || *what == '-')) { free(what); free(own); return refuse(window, key, "not an address"); }
    note("! url %s%s", *what == '/' ? "file://" : "", what);
    free(own);
    if (g_headless || g_quiet) { free(what); return answer(window, key, NULL); }
    Opening *o = malloc(sizeof *o);
    *o = (Opening){ window, strdup(key), what };
    away(opens, o);
}

// ---- What came with it: beside the program, or in the package's share folder.
// (asked before the app has begun, too)
static void program_found(void) {
    if (g_program) return;
    char b[4096];
    ssize_t n = readlink("/proc/self/exe", b, sizeof b - 1);
    b[n > 0 ? n : 0] = 0;
    g_program = strdup(b);
}
char *program_path(void) { program_found(); return strdup(g_program); }
bool started_headless(void) {
    size_t n;
    char *b = (char *)read_all("/proc/self/cmdline", 1 << 16, &n);
    bool is = false;
    for (size_t i = 0; b && i < n; i += strnlen(b + i, n - i) + 1) is |= n - i >= 10 && !memcmp(b + i, "--headless", 10);
    free(b);
    return is;
}
// What this app was made of, as it was bundled: its commit, when that was made, how many came before it.
char *own_build(void) {
    const char *said = getenv("BAUDE_BUILD_STAMP");
    char *at = said && *said ? strdup(said) : came_with("build");
    size_t n;
    char *p = (char *)read_all(at, 1 << 16, &n), *text = strndup(p ? p : "", p ? n : 0);
    free(at); free(p);
    return text;
}
char *program_folder(void) {
    program_found();
    return strndup(g_program, (size_t)(last_of(g_program) - g_program - 1)); }
char *came_with(const char *name) {
    char *at = strndup(g_program, (size_t)(last_of(g_program) - g_program - 1)), *up = strndup(at, (size_t)(last_of(at) - at > 0 ? last_of(at) - at - 1 : 0));
    char *tries[] = { strf("%s/share/baude-blood/%s", up, name), !strcmp(name, "icons.ttf") ? strf("%s/look/icons.ttf", up) : !strncmp(name, "ruler-", 6) ? strf("%s/.tmp/%s", up, name) : strf("%s/%s", at, name) };
    // (measured widths are kept where they can be written: not beside an installed program)
    int which = !access(tries[0], F_OK) ? 0 : 1;
    free(tries[1 - which]);
    free(at);
    free(up);
    return tries[which];
}

static void waited(void *arg) { int st; while (waitpid((pid_t)(intptr_t)arg, &st, 0) < 0 && errno == EINTR) {} }
void reaps(int pid) { away(waited, (void *)(intptr_t)pid); }

// ---- What Blood calls

// The person's clock, as client.Zone.read has it: every change of its offset over twenty years back and five on, and whether it says 14:00.
static long offset_at(time_t t) { struct tm m; return localtime_r(&t, &m) ? m.tm_gmtoff : 0; }
void zone(void) {
    tzset();
    time_t now = time(NULL), at = now - (time_t)(20 * 31557600.0), last = now + (time_t)(5 * 31557600.0);
    long is = offset_at(at);
    Text t = { 0 };
    putf(&t, "{\"shifts\":[[%lld,%ld]", (long long)at, is);
    int count = 1;
    for (time_t to; at < last && count < 200; at = to) {
        to = at + 7 * 86400;
        if (offset_at(to) == is) continue;
        time_t low = at, high = to;
        while (high - low > 1) { time_t mid = low + (high - low) / 2; if (offset_at(mid) == is) low = mid; else high = mid; }
        is = offset_at(high);
        putf(&t, ",[%lld,%ld]", (long long)high, is);
        to = high;
        count++;
    }
    locale_t l = newlocale(LC_TIME_MASK, "", (locale_t)0);
    const char *f = l ? nl_langinfo_l(T_FMT, l) : "%H";
    bool half = strstr(f, "%r") || strstr(f, "%I") || strstr(f, "%l") || strstr(f, "%p");
    putf(&t, "],\"h24\":%s}", half ? "false" : "true");
    if (l) freelocale(l);
    tell(EVERY, "zone", t.p);
    free(t.p);
}

static bool is_app(const char *name) {
    const char *said = getenv("BAUDE_APP");
    if (said && *said) return !strcmp(said, name);
    // (one program is all four: a link to it named for one of them starts that one)
    const char *own = program_invocation_short_name;
    return !strncmp(own, name, strlen(name));
}
uint32_t native_is_record(void) { return is_app("record"); }
uint32_t native_is_multiplex(void) { return is_app("multiplex"); }
uint32_t native_is_emission(void) { return is_app("emission"); }
// A theme's scene isn't drawn here yet: it's told so the first time, and the theme is its colours and skin.
static int g_scene;
void native_scene(uint32_t window, const uint8_t *list, size_t n) { (void)window; (void)list; g_scene = n > 0; }
uint64_t native_scene_drawn(uint32_t window, uint64_t *out, size_t n) { (void)window; if (n > 1) out[1] = g_scene ? 2 : 0; return 0; }

uint32_t native_is_linux(void) { return 1; }
const char *app_name(void) { return native_is_record() ? "record" : native_is_multiplex() ? "multiplex" : native_is_emission() ? "emission" : "baude"; }
// (Blood names a window for the desktop by the title it's opened with, in small letters with dashes: its desktop entry is called the same, or it has no icon)
const char *app_id(void) { return native_is_record() ? "record-blood" : native_is_multiplex() ? "multiplex-blood" : native_is_emission() ? "emission-blood" : "baude-blood"; }

uint32_t native_begin(void) {
    program_found();
    g_headless = started_headless();
    const char *quiet = getenv("BAUDE_QUIET"), *own = getenv("BAUDE_BLOOD_HOME"), *config = getenv("XDG_CONFIG_HOME");
    g_quiet = quiet && *quiet;
    if (!g_headless && !g_quiet && !(own && *own) && on_x()) {
        size_t n = 0;
        char *args = (char *)read_all("/proc/self/cmdline", 1 << 16, &n);
        bool bare = args && n && strnlen(args, n) + 1 == n;
        free(args);
        if (bare && activate_existing()) return 2;
    }
    // (a test that names no folder has one of its own, gone with it: never the person's)
    g_own = !(own && *own) && (g_headless || g_quiet);
    char *in = config && *config == '/' ? strdup(config) : strf("%s/.config", home());
    if (g_own) {
        const char *tmp = getenv("TMPDIR");
        g_folder = strf("%s/baude-blood-%d", tmp && *tmp ? tmp : "/tmp", getpid());
        mkdir(g_folder, 0700);
    } else g_folder = own && *own ? full(own) : strf("%s/%s-blood", in, app_name());
    g_shared = g_own || (own && *own) ? strdup(g_folder) : strf("%s/baude-blood", in);
    free(in);
    make_folder(g_shared);
    const char *log = getenv("BAUDE_WIRE_LOG");
    if (log && *log) { g_log = fopen(log, "ae"); if (g_log) chmod(log, 0600); }
    signal(SIGPIPE, SIG_IGN);
    fell_begin();
    (void)files();
    zone();
    desk_begin();
    return g_headless ? 1 : 0;
}
const char *shared_folder(void) { return g_shared; }

static char *text_of(const uint8_t *p, size_t n) { return strndup(n ? (const char *)p : "", n); }

typedef struct { uint32_t window, what; char *key; size_t n; char p[]; } Raw;
static void act(uint32_t asked, uint32_t what, const char *key, const char *p, size_t n) {
    J *d = n ? json_read(p, n) : NULL;
    uint32_t window = (uint32_t)j_num(d, "window");
    if (!window) window = asked;
    Ask *a = NULL;
    switch (what) {
        case DO_CLIP: {
            if (clip_give(window, key, d, NULL)) break;
            if (set_board(j_str(d, "text"), strlen(j_str(d, "text")))) answer(window, key, NULL); else refuse(window, key, "it couldn't be copied");
            break;
        }
        case DO_KEEP: a = ask_new(window, what, key, d); queue_put(files(), keep, a); return;
        case DO_KEPT: a = ask_new(window, what, key, d); queue_put(files(), kept, a); return;
        case DO_READ: a = ask_new(window, what, key, d); away(read_file, a); return;
        case DO_RUN: a = ask_new(window, what, key, d); away(run, a); return;
        case DO_PICK: return pick(window, key, d);
        case DO_SAVE: return save(window, key, d);
        case DO_NOTIFY: return notify(window, key, d);
        case DO_UNNOTIFY: unnotify(j_str(d, "id")); answer(window, key, NULL); break;
        case DO_LOOK: app_look(window, key, d); break;
        case DO_FONT: answer(window, key, NULL); break;
        case DO_SAVED: saved_notes(window, key, d); break;
        case DO_FOLDERS: return follow_folders(window, key, d);
        case DO_NOTES: return notes(window, key, d);
        case DO_UPDATE: return update(window, key, d);
        case DO_RELAY: relay(window, key, d); break;
        case DO_PLAY: return play(window, key, d);
        case DO_SPEECH: return speak(window, key, d);
        case DO_MIC: microphone(window, key, d); break;
        default: refuse(window, key, "this shell can't do that"); break;
    }
    json_free(d);
}
static void parsed(void *arg) { Raw *r = arg; act(r->window, r->what, r->key, r->p, r->n); free(r->key); free(r); }

void native_ask(uint32_t asked, uint32_t what, const uint8_t *k, size_t kn, const uint8_t *p, size_t n) {
    char *key = text_of(k, kn);
    uint32_t window = asked ? asked : app_front();
    if (what == DO_SEND) link_send(key, p, n);
    else if (what == DO_OPEN || what == DO_CLOSE || what == DO_URL || what == DO_REVEAL || what == DO_COPY || what == DO_BADGE) {
        char *text = text_of(p, n);
        if (what == DO_OPEN) link_open(key, text);
        else if (what == DO_CLOSE) link_close(key, n > 0);
        else if (what == DO_URL) open_url(window, key, text);
        else if (what == DO_REVEAL) reveal(window, key, text);
        else if (what == DO_BADGE) { badge(text); answer(window, key, NULL); }
        else if (clip_give(window, key, NULL, text)) {}
        else if (set_board(text, strlen(text))) answer(window, key, NULL);
        else refuse(window, key, "it couldn't be copied");
        free(text);
    } else if (what == DO_PASTE) paste(window, key);
    else if (n > 262144 && what != DO_CLIP) {
        // (reading a big one, a file to save, would hold up the drawing)
        Raw *r = malloc(sizeof *r + n);
        *r = (Raw){ window, what, strdup(key), n };
        memcpy(r->p, p, n);
        away(parsed, r);
    } else act(window, what, key, (const char *)p, n);
    free(key);
}

// The oldest thing said: what, for which window, where its key ends, how long it is. False when there's none.
uint32_t native_peek(uint64_t *head, size_t n) {
    if (n < 4) return 0;
    for (;;) {
        pthread_mutex_lock(&g_mu);
        Said *s = g_first;
        bool stale = s && link_stale(s->from);
        if (stale && !(g_first = s->next)) g_last = NULL;
        if (s && !stale) { head[0] = s->what; head[1] = s->window; head[2] = s->split; head[3] = s->len; }
        pthread_mutex_unlock(&g_mu);
        if (!stale) return s != NULL;
        link_drop(s->from);
        free(s);
    }
}
// Takes it, into room for all of it.
void native_take(uint8_t *out, size_t n) {
    pthread_mutex_lock(&g_mu);
    Said *s = g_first;
    if (s && !(g_first = s->next)) g_last = NULL;
    pthread_mutex_unlock(&g_mu);
    if (!s) return;
    memcpy(out, s->bytes, s->len < n ? s->len : n);
    if (s->from) link_drop(s->from);
    free(s);
}

// For the tests: what the shell would hear.
void native_pretend(uint32_t window, const uint8_t *k, size_t kn, const uint8_t *p, size_t n) {
    char *op = text_of(k, kn), *json = text_of(p, n);
    J *d = json_read(json, strlen(json));
    if (!strcmp(op, "files")) {
        Text t = { 0 };
        puts_(&t, "{");
        J *paths = j_at(d, "paths");
        for (J *x = d ? d->kids : NULL; x; x = x->next) if (x != paths) { quote(&t, x->key); puts_(&t, ":"); put_json(&t, x); puts_(&t, ","); }
        puts_(&t, "\"files\":[");
        for (J *x = paths ? paths->kids : NULL; x; x = x->next) { puts_(&t, x == paths->kids ? "{" : ",{"); about_file(&t, x->kind == J_STR ? x->s : ""); puts_(&t, "}"); }
        puts_(&t, "]}");
        tell(window, op, t.p);
        free(t.p);
    } else tell(window, op, d ? json : NULL);
    json_free(d);
    free(op);
    free(json);
}

void native_set_clip(const uint8_t *p, size_t n) { set_board(n ? (const char *)p : "", n); }
uint64_t native_clip(uint8_t *out, size_t n) {
    char *s = board();
    size_t k = strlen(s);
    if (k > n) k = n;
    memcpy(out, s, k);
    free(s);
    return k;
}
void native_note(const uint8_t *p, size_t n) { note("%.*s", (int)n, (const char *)p); }

// ---- At the start and the end, when waiting is right

static uint64_t fill(uint8_t *out, size_t room, const void *p, size_t n) { if (p) memcpy(out, p, n < room ? n : room); return p ? n : 0; }
// One of the app's own files, or one that came with it (a "+" before its name); how long it is, whatever the room.
uint64_t native_file(const uint8_t *k, size_t kn, uint8_t *out, size_t room) {
    char *name = text_of(k, kn), *path = *name == '+' ? came_with(name + 1) : own_file(name);
    size_t n = 0;
    uint8_t *p = path ? read_all(path, 0, &n) : NULL;
    uint64_t is = fill(out, room, p, n);
    free(p); free(path); free(name);
    return is;
}
// Where something that came with the app is.
uint64_t native_came_with(const uint8_t *k, size_t kn, uint8_t *out, size_t room) {
    char *name = text_of(k, kn), *path = came_with(name);
    size_t n = strlen(path);
    uint64_t is = n > room ? 0 : fill(out, room, path, n);
    free(path); free(name);
    return is;
}
typedef struct { char *path; size_t n; uint8_t p[]; } Whole;
static void keeps(void *arg) {
    Whole *w = arg;
    char *in = strndup(w->path, (size_t)(last_of(w->path) - w->path - 1));
    make_folder(in);
    write_whole(w->path, w->p, w->n, 0600);
    free(in); free(w->path); free(w);
}
void native_keep(const uint8_t *k, size_t kn, const uint8_t *p, size_t n) {
    char *name = text_of(k, kn), *path = *name == '+' ? came_with(name + 1) : own_file(name);
    free(name);
    if (!path) return;
    Whole *w = malloc(sizeof *w + n);
    w->path = path;
    w->n = n;
    if (n) memcpy(w->p, p, n);
    queue_put(files(), keeps, w);
}

typedef struct { uint32_t window, w, h; char *key, *path; uint8_t p[]; } Shot;
static void shoots(void *arg) {
    Shot *s = arg;
    // (it comes with blue first)
    for (size_t i = 0, n = (size_t)s->w * s->h; i < n; i++) { uint8_t b = s->p[i * 4]; s->p[i * 4] = s->p[i * 4 + 2]; s->p[i * 4 + 2] = b; s->p[i * 4 + 3] = 255; }
    if (!write_png(s->path, s->p, s->w, s->h)) refuse(s->window, s->key, strerror(errno));
    else { Text t = { 0 }; puts_(&t, "{\"path\":"); quote(&t, s->path); puts_(&t, "}"); answer(s->window, s->key, t.p); free(t.p); }
    free(s->key); free(s->path); free(s);
}
void native_shot(uint32_t window, const uint8_t *k, size_t kn, const uint8_t *to, size_t tn, const uint8_t *pixels, size_t n, uint32_t w, uint32_t h) {
    char *key = text_of(k, kn), *path = text_of(to, tn);
    if (!w || !h || n < (size_t)w * h * 4) { refuse(window, key, "no picture"); free(key); free(path); return; }
    static atomic_int count;
    char *at = *path ? full(path) : strf("%s/pictures/window-%d-%d.png", g_folder, getpid(), atomic_fetch_add(&count, 1));
    if (!*path) { char *in = strf("%s/pictures", g_folder); make_folder(in); free(in); }
    free(path);
    Shot *s = malloc(sizeof *s + (size_t)w * h * 4);
    *s = (Shot){ window, w, h, key, at };
    memcpy(s->p, pixels, (size_t)w * h * 4);
    away(shoots, s);
}

// What was still to be written, and sent, is.
void native_end(void) {
    links_end();
    proof_end();
    speech_end();
    sound_end();
    notes_end();
    own_sockets_end();
    desk_end();
    queue_wait(files(), -1);
    if (g_own) {
        // (only what this app itself put there)
        char *argv[] = { "rm", "-rf", "--", g_folder, NULL };
        int none = open("/dev/null", O_RDWR | O_CLOEXEC), st;
        pid_t pid = strstr(g_folder, "/baude-blood-") ? spawn(argv, NULL, NULL, none, none, none) : 0;
        if (pid) waitpid(pid, &st, 0);
    }
}

// The clocks dump.blood reads, by the Mac's numbers. (The Mac's own call for it, asked for by its name, is a trap in what Blood makes here.)
uint64_t native_clock(int32_t which) {
    struct timespec t;
    clock_gettime(which == 12 ? CLOCK_PROCESS_CPUTIME_ID : CLOCK_MONOTONIC, &t);
    return (uint64_t)t.tv_sec * 1000000000u + (uint64_t)t.tv_nsec;
}

// ---- Not on Linux: a menu bar (there's none), and yet web pages in the window.
void native_menus(const uint8_t *p, size_t n) { (void)p; (void)n; }
void native_places(uint32_t window, const int32_t *n, size_t count) { (void)window; (void)n; (void)count; }

// Blood's `Window.bind_external` calls this wherever it's built, and has it for the Mac alone. No scene is ever drawn here to be bound.
uint64_t blood_mac_set_external_texture(uint64_t host, uint64_t slot, uint64_t kind, uint64_t object, uint64_t flags);
uint64_t blood_mac_set_external_texture(uint64_t host, uint64_t slot, uint64_t kind, uint64_t object, uint64_t flags) {
    (void)host; (void)slot; (void)kind; (void)object; (void)flags;
    return 0;
}
