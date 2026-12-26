// What ended a run, kept for the next one to tell of (client.Reports): ../native/core.m has the same for the Mac.
#include "native.h"
#include <errno.h>
#include <execinfo.h>
#include <fcntl.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <time.h>
#include <unistd.h>

// What it says as it ends: a trap of Blood's is said on stderr and the program ends there, by no signal. In the app's own folder with what was on
// screen; only where stderr is nobody's to read, as it is for an app opened from the desktop (or a test asks).
static int g_said = -1;
static void keep_said(void) {
    char *now = strf("%s/said.txt", g_folder), *before = strf("%s/said-before.txt", g_folder);
    struct stat s;
    // (when it ended is when that was last written to)
    long ended = stat(now, &s) == 0 ? (long)s.st_mtime : 0;
    unlink(before);
    if (ended && rename(now, before) == 0) { FILE *f = fopen(before, "ae"); if (f) { fprintf(f, "\nended %ld\n", ended); fclose(f); } }
    g_said = open(now, O_WRONLY | O_CREAT | O_TRUNC | O_APPEND | O_CLOEXEC, 0600);
    free(now); free(before);
    if (g_said < 0) return;
    const char *asked = getenv("BAUDE_KEEP_SAID");
    // (a desktop gives what it starts /dev/null, or the journal's socket)
    if ((asked && *asked) || fstat(2, &s) || S_ISSOCK(s.st_mode) || (S_ISCHR(s.st_mode) && !isatty(2))) dup2(g_said, 2);
}
void native_on_screen(const uint8_t *p, size_t n) {
    if (g_said < 0) return;
    char *line = strf("screen %.*s\n", (int)n, n ? (const char *)p : "");
    (void)!write(g_said, line, strlen(line));
    free(line);
}

// What ended it by a fault: "SIGNAL SECONDS", then where it was, a line a frame, the innermost first. Only what a signal's handler may call.
static const int FAULTS[] = { SIGILL, SIGTRAP, SIGABRT, SIGFPE, SIGBUS, SIGSEGV };
static struct sigaction g_were[NSIG];
static char g_fault[1024];
static void put_number(int fd, unsigned long long n, char after) {
    char s[24];
    int i = sizeof s;
    s[--i] = after;
    do s[--i] = (char)('0' + n % 10); while (n /= 10);
    (void)!write(fd, s + i, sizeof s - (size_t)i);
}
static void faulted(int sig) {
    int fd = open(g_fault, O_WRONLY | O_CREAT | O_TRUNC | O_CLOEXEC, 0600);
    if (fd >= 0) {
        void *at[48];
        put_number(fd, (unsigned long long)sig, ' ');
        put_number(fd, (unsigned long long)time(NULL), '\n');
        backtrace_symbols_fd(at, backtrace(at, 48), fd);
        close(fd);
    }
    // (then as it would have gone: the system's own report of it too)
    sigaction(sig, &g_were[sig], NULL);
    raise(sig);
}
void fell_begin(void) {
    make_folder(g_folder);
    keep_said();
    char *path = strf("%s/fault.txt", g_folder);
    bool fits = strlen(path) < sizeof g_fault;
    if (fits) strcpy(g_fault, path);
    free(path);
    if (!fits) return;
    // (the first call loads what it reads the stack with, which a handler may not)
    void *one[1];
    (void)backtrace(one, 1);
    static char room[65536];       // (one that ran out of stack has none to say so on)
    sigaltstack(&(stack_t){ .ss_sp = room, .ss_size = sizeof room }, NULL);
    struct sigaction a = { .sa_handler = faulted, .sa_flags = SA_ONSTACK };
    for (size_t i = 0; i < sizeof FAULTS / sizeof *FAULTS; i++) sigaction(FAULTS[i], &a, &g_were[FAULTS[i]]);
}
