// The same tickets as agent.m. Only the page driver runs out of process.
// A private full-duplex channel carries ticket + space + JSON + newline.
#define _GNU_SOURCE
#include <errno.h>
#include <linux/limits.h>
#include <pthread.h>
#include <spawn.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <sys/wait.h>
#include <unistd.h>

typedef struct Reply {
    uint64_t id;
    char *text;
    struct Reply *next;
} Reply;
static pthread_mutex_t lock = PTHREAD_MUTEX_INITIALIZER, output = PTHREAD_MUTEX_INITIALIZER;
static Reply *pending;
static uint64_t last;
static int channel = -1;
static pid_t driver;
static bool ended;

static bool send_all(const void *p, size_t n) {
    while (n) {
        ssize_t k = send(channel, p, n, MSG_NOSIGNAL);
        if (k < 0 && errno == EINTR) continue;
        if (k <= 0) return false;
        p = (const char *)p + k;
        n -= k;
    }
    return true;
}
static void finish(void) {
    pthread_mutex_lock(&lock);
    ended = true;
    for (Reply *r = pending; r; r = r->next)
        if (!r->text) r->text = strdup("{\"error\":\"The browser closed.\"}");
    pthread_mutex_unlock(&lock);
}
static void line(uint64_t id, const uint8_t *p, size_t n) {
    char key[32];
    int len = snprintf(key, sizeof key, "%llu ", (unsigned long long)id);
    pthread_mutex_lock(&output);
    if (!send_all(key, len) || !send_all(p, n) || !send_all("\n", 1)) finish();
    pthread_mutex_unlock(&output);
}
void emission_begin(const uint8_t *p, size_t n) {
    char path[PATH_MAX];
    ssize_t m = readlink("/proc/self/exe", path, sizeof path - 1);
    if (m <= 0) return finish();
    path[m] = 0;
    char *file = strrchr(path, '/') + 1;
    if (file - path + sizeof "chromium.py" > sizeof path) return finish();
    strcpy(file, "chromium.py");
    int pair[2];
    if (socketpair(AF_UNIX, SOCK_STREAM | SOCK_CLOEXEC, 0, pair)) return finish();
    posix_spawn_file_actions_t actions;
    posix_spawn_file_actions_init(&actions);
    posix_spawn_file_actions_adddup2(&actions, pair[1], 0);
    posix_spawn_file_actions_adddup2(&actions, pair[1], 1);
    posix_spawn_file_actions_addclosefrom_np(&actions, 3);
    char *argv[] = {"/usr/bin/python3", "-I", path, NULL};
    int bad = posix_spawn(&driver, argv[0], &actions, NULL, argv, environ);
    posix_spawn_file_actions_destroy(&actions);
    close(pair[1]);
    channel = pair[0];
    if (bad) { fprintf(stderr, "Emission needs Python 3.\n"); return finish(); }
    line(0, p, n);
}
void emission_run(void) {
    FILE *f = fdopen(channel, "r");
    char *s = NULL;
    size_t cap = 0;
    while (f && getline(&s, &cap, f) > 0) {
        char *end;
        uint64_t id = strtoull(s, &end, 10);
        if (*end != ' ') continue;
        pthread_mutex_lock(&lock);
        for (Reply *r = pending; r; r = r->next)
            if (r->id == id && !r->text) { r->text = strdup(end + 1); break; }
        pthread_mutex_unlock(&lock);
    }
    finish();
    free(s);
    pthread_mutex_lock(&output);
    if (f) fclose(f);
    channel = -1;
    pthread_mutex_unlock(&output);
    if (driver > 0) while (waitpid(driver, NULL, 0) < 0 && errno == EINTR) {}
}
void emission_stop(void) {
    pthread_mutex_lock(&output);
    shutdown(channel, SHUT_WR);
    pthread_mutex_unlock(&output);
}
bool emission_over(void) {
    pthread_mutex_lock(&lock);
    bool over = ended;
    pthread_mutex_unlock(&lock);
    return over;
}
void emission_tells(const uint8_t *p, size_t n) { (void)p; (void)n; }
uint64_t emission_ask(const uint8_t *p, size_t n) {
    Reply *r = calloc(1, sizeof *r);
    pthread_mutex_lock(&lock);
    uint64_t id = r->id = ++last;
    r->next = pending;
    pending = r;
    pthread_mutex_unlock(&lock);
    line(id, p, n);
    return id;
}
uint64_t emission_took(uint64_t id) {
    pthread_mutex_lock(&lock);
    size_t n = 0;
    for (Reply *r = pending; r; r = r->next)
        if (r->id == id && r->text) { n = strlen(r->text); break; }
    pthread_mutex_unlock(&lock);
    return n;
}
void emission_take(uint64_t id, uint8_t *out, size_t room) {
    pthread_mutex_lock(&lock);
    for (Reply **at = &pending; *at; at = &(*at)->next) {
        Reply *r = *at;
        if (r->id != id) continue;
        *at = r->next;
        if (r->text && strlen(r->text) <= room) memcpy(out, r->text, strlen(r->text));
        free(r->text);
        free(r);
        break;
    }
    pthread_mutex_unlock(&lock);
}
