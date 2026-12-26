// What soak.py does to a host's machine, loaded before it (LD_PRELOAD): its clock moved, its disk full or slow. $ROUGH names 24 bytes that say
// how: seconds its clock is ahead (a double), ms each write to its disk takes (an int64), whether its disk is full (an int64). Only files under $ROUGH's folder's data/.
#define _GNU_SOURCE
#include <dlfcn.h>
#include <errno.h>
#include <fcntl.h>
#include <math.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/stat.h>
#include <sys/time.h>
#include <time.h>
#include <stdio.h>
#include <unistd.h>
#include <sys/syscall.h>

struct how { double ahead; long slow; long full; };
static struct how none, *how = &none;
static char under[4096];
static int loops = -1;
#define REAL(name) static __typeof__(&name) real; if (!real) real = (__typeof__(&name))dlsym(RTLD_NEXT, #name)

__attribute__((constructor)) static void begin(void) {
    const char *at = getenv("ROUGH");
    if (!at) return;
    int fd = open(at, O_RDWR | O_CREAT | O_CLOEXEC, 0600);
    if (fd < 0) return;
    if (!ftruncate(fd, sizeof *how)) {
        void *p = mmap(0, sizeof *how, PROT_READ, MAP_SHARED, fd, 0);
        if (p != MAP_FAILED) how = p;
    }
    close(fd);
    const char *end = strrchr(at, '/');
    if (end && end - at < 4000) { memcpy(under, at, end - at); strcpy(under + (end - at), "/data/"); }
    char on[4200]; snprintf(on, sizeof on, "%s.loop", at);
    loops = open(on, O_WRONLY | O_CREAT | O_APPEND | O_CLOEXEC, 0600);
}

static int its(int fd) {
    if (!how->slow && !how->full && loops < 0) return 0;
    struct stat st;
    if (fstat(fd, &st) || !S_ISREG(st.st_mode)) return 0;
    char link[64], to[4096];
    char *p = link + sizeof link;
    *--p = 0;
    do *--p = '0' + fd % 10; while (fd /= 10);
    p -= 14; memcpy(p, "/proc/self/fd/", 14);
    ssize_t n = readlink(p, to, sizeof to - 1);
    if (n <= 0 || (to[n] = 0, !under[0]) || strncmp(to, under, strlen(under))) return 0;
    // (a host's loop is its first thread, and may touch no file: what it writes to is told of)
    if (syscall(SYS_gettid) == getpid() && loops >= 0) { to[n] = '\n'; (void)!syscall(SYS_write, loops, to, n + 1); }
    return how->slow || how->full;
}

static void wait_ms(long ms) { struct timespec t = {ms / 1000, ms % 1000 * 1000000}; if (ms > 0) nanosleep(&t, 0); }

int clock_gettime(clockid_t id, struct timespec *t) {
    REAL(clock_gettime);
    int r = real(id, t);
    if (!r && (id == CLOCK_REALTIME || id == CLOCK_REALTIME_COARSE) && how->ahead) {
        double whole = floor(how->ahead);
        t->tv_sec += (time_t)whole; t->tv_nsec += (long)((how->ahead - whole) * 1e9);
        if (t->tv_nsec >= 1000000000) { t->tv_nsec -= 1000000000; t->tv_sec++; }
    }
    return r;
}
time_t time(time_t *into) { struct timespec t; clock_gettime(CLOCK_REALTIME, &t); if (into) *into = t.tv_sec; return t.tv_sec; }
int gettimeofday(struct timeval *restrict v, void *restrict z) { struct timespec t; (void)z; clock_gettime(CLOCK_REALTIME, &t); v->tv_sec = t.tv_sec; v->tv_usec = t.tv_nsec / 1000; return 0; }

// (a full disk takes what still fits of a write, then none)
static int halved;
ssize_t write(int fd, const void *b, size_t n) {
    REAL(write);
    if (its(fd)) { wait_ms(how->slow); if (how->full) { if (n > 64 && __atomic_exchange_n(&halved, !halved, __ATOMIC_RELAXED) == 0) return real(fd, b, n / 2); errno = ENOSPC; return -1; } }
    return real(fd, b, n);
}
ssize_t pwrite(int fd, const void *b, size_t n, off_t o) {
    REAL(pwrite);
    if (its(fd)) { wait_ms(how->slow); if (how->full) { if (n > 64 && __atomic_exchange_n(&halved, !halved, __ATOMIC_RELAXED) == 0) return real(fd, b, n / 2, o); errno = ENOSPC; return -1; } }
    return real(fd, b, n, o);
}
ssize_t pwrite64(int fd, const void *b, size_t n, off64_t o) { return pwrite(fd, b, n, o); }
int fsync(int fd) { REAL(fsync); if (its(fd)) wait_ms(how->slow); return real(fd); }
int fdatasync(int fd) { REAL(fdatasync); if (its(fd)) wait_ms(how->slow); return real(fd); }
