// What the host needs of the system that Blood's library hasn't: programs in groups of their own (or in a terminal) whose
// pipes the loop polls itself, their ends, signals as bytes on a pipe, sockets and the lock. Everything here returns at
// once. Numbers below 0 are an errno. A path is bytes that end in a 0, their count after them.
#define _GNU_SOURCE
#define _DARWIN_C_SOURCE
#include <arpa/inet.h>
#include <dirent.h>
#include <errno.h>
#include <fcntl.h>
#include <ifaddrs.h>
#include <net/if.h>
#include <limits.h>
#include <netinet/in.h>
#include <netinet/tcp.h>
#include <poll.h>
#include <pthread.h>
#include <pwd.h>
#include <signal.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/file.h>
#include <sys/ioctl.h>
#include <sys/resource.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/un.h>
#include <sys/wait.h>
#include <termios.h>
#include <unistd.h>
#ifdef __GLIBC__
#include <malloc.h>
#endif
#ifdef __APPLE__
#include <crt_externs.h>
#include <libproc.h>
#include <mach-o/dyld.h>
#endif

enum { NEW_SESSION = 1, INPUT = 2, ERR_DROP = 4, ERR_MERGED = 8, ERR_FILE = 16, TERMINAL = 32, INPUT_FD = 64 };

static int err(void) { return errno ? -errno : -EIO; }

static void ours(int fd) {
    fcntl(fd, F_SETFD, FD_CLOEXEC);
    fcntl(fd, F_SETFL, fcntl(fd, F_GETFL) | O_NONBLOCK);
}

// (both ends close as a program starts: a child's own is put in its place after the fork)
static int pipe_of(int p[2]) {
#ifdef __linux__
    return pipe2(p, O_CLOEXEC);
#else
    if (pipe(p)) return -1;
    fcntl(p[0], F_SETFD, FD_CLOEXEC);
    fcntl(p[1], F_SETFD, FD_CLOEXEC);
    return 0;
#endif
}

static void shut(int *fd) {
    if (*fd >= 0) close(*fd);
    *fd = -1;
}

uint32_t host_uid(void) { return getuid(); }

int32_t host_chmod(const char *path, size_t path_len, uint32_t mode) {
    (void)path_len; return chmod(path, (mode_t)mode) ? errno : 0; }

int64_t host_owner(const char *path, size_t path_len) {
    (void)path_len;
    struct stat st;
    return lstat(path, &st) ? -1 : (int64_t)st.st_uid;
}

// The paths a full disk refused, a line of them; jobs write files too.
struct refused { struct refused *next; char path[]; };

int32_t host_refused(const char *path, size_t path_len, int32_t refused) {
    static pthread_mutex_t one = PTHREAD_MUTEX_INITIALIZER;
    static struct refused *all;
    (void)path_len;
    pthread_mutex_lock(&one);
    struct refused **at = &all;
    while (*at && strcmp((*at)->path, path)) at = &(*at)->next;
    int32_t first = 0;
    if (*at && !refused) {
        struct refused *gone = *at;
        *at = gone->next;
        free(gone);
    } else if (!*at && refused) {
        size_t n = strlen(path) + 1;
        struct refused *new = malloc(sizeof *new + n);
        first = 1;
        if (new) { memcpy(new->path, path, n); new->next = all; all = new; }
    }
    pthread_mutex_unlock(&one);
    return first;
}

uint64_t host_inode(const char *path, size_t path_len) {
    (void)path_len;
    struct stat st;
    return stat(path, &st) ? 0 : (uint64_t)st.st_ino;
}

// "a\0b\0" as {"a", "b", 0}, its strings in one block with it.
static char **strings(const uint8_t *text, size_t len) {
    size_t n = 0;
    for (size_t i = 0; i < len; i++) n += text[i] == 0;
    char **all = malloc((n + 1) * sizeof *all + len + 1);
    if (!all) return 0;
    char *at = (char *)(all + n + 1);
    memcpy(at, text, len);
    at[len] = 0;
    for (size_t i = 0; i < n; i++) {
        all[i] = at;
        at += strlen(at) + 1;
    }
    all[n] = 0;
    return all;
}

// Every path a program's name could be, in PATH's order.
static char **places(const char *name, char **env) {
    const char *path = "/usr/local/bin:/bin:/usr/bin";
    for (char **e = env; *e; e++)
        if (!strncmp(*e, "PATH=", 5)) path = *e + 5;
    if (strchr(name, '/')) path = "";
    size_t n = 1;
    for (const char *p = path; *p; p++) n += *p == ':';
    size_t each = strlen(path) + strlen(name) + 2;
    char **all = malloc((n + 1) * sizeof *all + n * each);
    if (!all) return 0;
    char *to = (char *)(all + n + 1);
    if (!*path) {
        strcpy(to, name);
        all[0] = to;
        all[1] = 0;
        return all;
    }
    size_t i = 0;
    for (const char *p = path;; p++) {
        const char *end = strchr(p, ':');
        size_t len = end ? (size_t)(end - p) : strlen(p);
        all[i++] = to;
        if (len) {
            memcpy(to, p, len);
            to += len;
            *to++ = '/';
        }
        strcpy(to, name);
        to += strlen(name) + 1;
        if (!end) break;
        p = end;
    }
    all[i] = 0;
    return all;
}

// As many files open as the system lets it have: an app a Mac starts itself has 256, and a host with eighty agents and their
// pipes has more. What it runs has what it was given: a program may go through all it might have.
static struct rlimit few;
static int more;

static void many_files(void) {
    if (more || getrlimit(RLIMIT_NOFILE, &few)) return;
    struct rlimit many = few;
    many.rlim_cur = few.rlim_max == RLIM_INFINITY || few.rlim_max > 10240 ? 10240 : few.rlim_max;
    more = many.rlim_cur > few.rlim_cur && !setrlimit(RLIMIT_NOFILE, &many);
}

// What's big is given back as it's let go of. glibc takes more and more for small after each big thing that's freed (up to 32 MB), and
// then each thread keeps what it had the most of: a host that had read a few long chats held 200 MB for good.
static void gives_back(void) {
#ifdef __GLIBC__
    mallopt(M_MMAP_THRESHOLD, 1 << 20);
    mallopt(M_TRIM_THRESHOLD, 4 << 20);
#endif
}

// In the child, between fork and exec: only what's safe there.
static void child(char **argv, char **env, char **at, const char *cwd, const char *other, int flags, int in, int out, int e, int secret, const char *tty, int say) {
    int none, why;
    signal(SIGPIPE, SIG_DFL);
    signal(SIGCHLD, SIG_DFL);
    signal(SIGTERM, SIG_DFL);
    signal(SIGINT, SIG_DFL);
    signal(SIGUSR1, SIG_DFL);
    sigset_t all;
    sigemptyset(&all);
    sigprocmask(SIG_SETMASK, &all, 0);
    if (more) setrlimit(RLIMIT_NOFILE, &few);
    if (flags & (NEW_SESSION | TERMINAL)) setsid();
    else setpgid(0, 0);
    if (flags & TERMINAL) {
        in = open(tty, O_RDWR);
        if (in < 0) goto failed;
        ioctl(in, TIOCSCTTY, 0);
        out = e = in;
    }
    // (what's to be 0 to 3 taken above them first, so that putting one in its place never closes another)
    none = open("/dev/null", O_RDWR);
    in = fcntl(in < 0 ? none : in, F_DUPFD_CLOEXEC, 10);
    out = fcntl(out < 0 ? none : out, F_DUPFD_CLOEXEC, 10);
    e = fcntl(e < 0 ? none : e, F_DUPFD_CLOEXEC, 10);
    say = fcntl(say, F_DUPFD_CLOEXEC, 10);
    if (secret >= 0) secret = fcntl(secret, F_DUPFD_CLOEXEC, 10);
    if (dup2(in, 0) < 0 || dup2(out, 1) < 0 || dup2(e, 2) < 0) goto failed;
    if (secret >= 0 && dup2(secret, 3) < 0) goto failed;
    if (*cwd && chdir(cwd) && (!other || chdir(other))) goto failed;
    why = ENOENT;
    for (; *at; at++) {
        execve(*at, argv, env);
        if (errno == ENOEXEC) {
            // (a script with no first line to say whose it is: the shell's, as execvp has it)
            char *sh[64] = {"/bin/sh", *at};
            for (int i = 1; argv[i] && i < 62; i++) sh[i + 1] = argv[i];
            execve("/bin/sh", sh, env);
        }
        if (errno != ENOENT && errno != ENOTDIR) why = errno;
    }
    errno = why;
failed:
    why = errno;
    while (write(say, &why, sizeof why) < 0 && errno == EINTR) {}
    _exit(127);
}

static pthread_mutex_t starting = PTHREAD_MUTEX_INITIALIZER;

// Starts a program: its pid, and our ends of its pipes (-1 for one it hasn't; a terminal's one is *in and *out).
// A secret is what it reads from its descriptor 3. A second folder after the first in `cwd` is where it is when the first can't be.
int32_t host_spawn(const uint8_t *args, size_t args_len, const uint8_t *envs, size_t envs_len, const char *cwd, size_t cwd_len, const char *file, size_t file_len,
                   const uint8_t *secret, size_t secret_len, int32_t flags, uint32_t rows, uint32_t cols, int32_t *in, int32_t *out, int32_t *e) {
    (void)file_len;
    int i[2] = {-1, -1}, o[2] = {-1, -1}, x[2] = {-1, -1}, s[2] = {-1, -1}, say[2] = {-1, -1}, master = -1, once = -1, why = 0, pid = -1, held = 0;
    char tty[128] = "";
    // INPUT_FD borrows the caller's descriptor as stdin. The caller closes its copy after spawn.
    int borrowed = flags & INPUT_FD ? *in : -1;
    *in = *out = *e = -1;
    // (a disk may hold this up, and the lock isn't held meanwhile)
    if (flags & ERR_FILE && !(flags & TERMINAL)) x[1] = open(file, O_WRONLY | O_APPEND | O_CREAT | O_CLOEXEC, 0600);
    char **argv = strings(args, args_len), **env = strings(envs, envs_len), **at = 0;
    if (!argv || !env || !argv[0]) { why = argv && env ? EINVAL : ENOMEM; goto done; }
    if (!(at = places(argv[0], env))) { why = ENOMEM; goto done; }
    // (several threads start programs: none's forked between another's descriptor and its close-on-exec)
    pthread_mutex_lock(&starting);
    held = 1;
    if (pipe_of(say)) goto failed;
    if (flags & TERMINAL) {
        struct winsize size = {.ws_row = (unsigned short)rows, .ws_col = (unsigned short)cols};
        if ((master = posix_openpt(O_RDWR | O_NOCTTY)) < 0 || fcntl(master, F_SETFD, FD_CLOEXEC) || grantpt(master) || unlockpt(master)) goto failed;
        const char *name = ptsname(master);
        if (!name || strlen(name) >= sizeof tty) goto failed;
        strcpy(tty, name);
#ifdef __APPLE__
        // (its size can't be set before its other end's been opened, and is lost once nobody has that open: held till the program has it)
        once = open(tty, O_RDWR | O_NOCTTY | O_CLOEXEC);
        ioctl(master, TIOCSWINSZ, &size);
#else
        ioctl(master, TIOCSWINSZ, &size);
#endif
    } else {
        if ((flags & INPUT) && pipe_of(i)) goto failed;
        if (pipe_of(o)) goto failed;
        if (flags & ERR_FILE) {}
        else if (flags & ERR_MERGED) x[1] = fcntl(o[1], F_DUPFD_CLOEXEC, 3);
        else if (!(flags & ERR_DROP) && pipe_of(x)) goto failed;
    }
    if (secret_len) {
        // (it fits in the pipe: a token)
        if (pipe_of(s)) goto failed;
        if (write(s[1], secret, secret_len) != (ssize_t)secret_len) goto failed;
        shut(&s[1]);
    }
    pid = fork();
    if (pid < 0) goto failed;
    if (pid) { pthread_mutex_unlock(&starting); held = 0; }
    else child(argv, env, at, cwd, strlen(cwd) + 1 < cwd_len ? cwd + strlen(cwd) + 1 : 0, flags, borrowed >= 0 ? borrowed : i[0], o[1], x[1], s[0], tty, say[1]);
    // (its group here too: a signal to it now mustn't miss)
    if (!(flags & (NEW_SESSION | TERMINAL))) setpgid(pid, pid);
    shut(&say[1]);
    ssize_t n;
    while ((n = read(say[0], &why, sizeof why)) < 0 && errno == EINTR) {}
    if (n != sizeof why) why = 0;
    if (why) { while (waitpid(pid, 0, 0) < 0 && errno == EINTR) {} goto done; }
    if (master >= 0) { *in = *out = master; ours(master); master = -1; }
    else {
        *in = i[1]; i[1] = -1;
        *out = o[0]; o[0] = -1;
        *e = x[0]; x[0] = -1;
        if (*in >= 0) ours(*in);
        ours(*out);
        if (*e >= 0) ours(*e);
    }
    goto done;
failed:
    why = errno ? errno : EIO;
done:
    if (held) pthread_mutex_unlock(&starting);
    shut(&i[0]); shut(&i[1]); shut(&o[0]); shut(&o[1]); shut(&x[0]); shut(&x[1]); shut(&s[0]); shut(&s[1]); shut(&say[0]); shut(&say[1]);
    shut(&master); shut(&once);
    free(argv); free(env); free(at);
    return why ? -why : pid;
}

// 1 and how it ended (its code, or minus its signal) once it has; 0 while it runs; it's asked for once more never.
int32_t host_ended(int32_t pid, int32_t *code) {
    int st, got;
    while ((got = waitpid(pid, &st, WNOHANG)) < 0 && errno == EINTR) {}
    if (!got) return 0;
    *code = got < 0 ? -1 : WIFEXITED(st) ? WEXITSTATUS(st) : -WTERMSIG(st);
    return 1;
}

// What this process has started and knows nothing of, as one that took an earlier image's place (host_become) does: those that
// have ended collected, the others' pids written, a space after each. How much was written.
int32_t host_inherited(uint8_t *into, size_t len) {
    size_t n = 0;
    int got;
    while ((got = waitpid(-1, 0, WNOHANG)) > 0 || (got < 0 && errno == EINTR)) {}
    if (got < 0) return 0;
#ifdef __APPLE__
    pid_t all[1024];
    int many = proc_listchildpids(getpid(), all, sizeof all);
    for (int i = 0; i < many && i < 1024; i++) if (all[i] > 0 && n + 16 < len) n += (size_t)snprintf((char *)into + n, len - n, "%d ", all[i]);
#else
    DIR *d = opendir("/proc");
    for (struct dirent *e; d && (e = readdir(d));) {
        char at[64], line[512];
        int pid = atoi(e->d_name), of = 0;
        if (pid <= 0) continue;
        snprintf(at, sizeof at, "/proc/%d/stat", pid);
        int fd = open(at, O_RDONLY | O_CLOEXEC);
        if (fd < 0) continue;
        ssize_t r = read(fd, line, sizeof line - 1);
        close(fd);
        line[r > 0 ? r : 0] = 0;
        // (pid (name) state parent …: a name may have a bracket in it)
        char *p = strrchr(line, ')');
        if (p && sscanf(p + 1, " %*c %d", &of) == 1 && of == getpid() && n + 16 < len) n += (size_t)snprintf((char *)into + n, len - n, "%d ", pid);
    }
    if (d) closedir(d);
#endif
    return (int32_t)n;
}

int32_t host_signal(int32_t pid, int32_t sig) { return pid > 1 && !killpg(pid, sig) ? 0 : err(); }
int32_t host_signal_one(int32_t pid, int32_t sig) { return pid > 1 && !kill(pid, sig) ? 0 : err(); }

int32_t host_resize(int32_t fd, uint32_t rows, uint32_t cols) {
    struct winsize size = {.ws_row = (unsigned short)rows, .ws_col = (unsigned short)cols};
    return ioctl(fd, TIOCSWINSZ, &size) ? err() : 0;
}

static int told[2] = {-1, -1};

static void on_signal(int sig) {
    int was = errno;
    uint8_t b = (uint8_t)sig;
    if (write(told[1], &b, 1) < 0) {}
    errno = was;
}

// Signals as bytes on a pipe: a program's end, being told to end, and to listen again. Its reading end.
int32_t host_signals(void) {
    if (pipe_of(told)) return err();
    many_files();
    gives_back();
    ours(told[0]);
    ours(told[1]);
    struct sigaction a;
    memset(&a, 0, sizeof a);
    a.sa_handler = on_signal;
    a.sa_flags = SA_RESTART;
    const int all[] = {SIGCHLD, SIGTERM, SIGINT, SIGUSR1};
    for (size_t i = 0; i < sizeof all / sizeof *all; i++) sigaction(all[i], &a, 0);
    signal(SIGPIPE, SIG_IGN);
    return told[0];
}

// Bytes read: 0 at its end, -EAGAIN when there are none now. (A terminal whose program's gone says EIO: its end.)
int64_t host_read(int32_t fd, uint8_t *into, size_t len) {
    ssize_t n;
    while ((n = read(fd, into, len)) < 0 && errno == EINTR) {}
    if (n < 0 && errno == EIO) return 0;
    return n < 0 ? (errno == EWOULDBLOCK ? -EAGAIN : err()) : n;
}

// How much of what a network socket's given waits in the system unsent (quick, below).
#define UNSENT 65536
int64_t host_write(int32_t fd, const uint8_t *from, size_t len) {
    ssize_t n;
    // (a network's: write takes megabytes past UNSENT, but it isn't writable then. Elsewhere it has no such option)
    int most = 0;
    socklen_t is = sizeof most;
    if (!getsockopt(fd, IPPROTO_TCP, TCP_NOTSENT_LOWAT, &most, &is) && most == UNSENT) {
        struct pollfd p = {fd, POLLOUT, 0};
        if (!poll(&p, 1, 0)) return -EAGAIN;
        if (len > UNSENT) len = UNSENT;
    }
    while ((n = write(fd, from, len)) < 0 && errno == EINTR) {}
    return n < 0 ? (errno == EWOULDBLOCK ? -EAGAIN : err()) : n;
}

int32_t host_again(void) { return -EAGAIN; }

// Writing to what nobody reads any more is an error, not this program's end.
void host_no_pipe_signal(void) { signal(SIGPIPE, SIG_IGN); }

// Waits till it can be read (or written): 0 when `ms` went by first, below 0 for however long.
int32_t host_wait(int32_t fd, int32_t write, int32_t ms) {
    struct pollfd p = {fd, write ? POLLOUT : POLLIN, 0};
    int n;
    while ((n = poll(&p, 1, ms)) < 0 && errno == EINTR) {}
    return n < 0 ? err() : n;
}

// Which of two can be read (1, 2, or both: 3), 0 when `ms` went by first. A `b` below 0 isn't waited for.
int32_t host_either(int32_t a, int32_t b, int32_t ms) {
    struct pollfd p[2] = {{a, POLLIN, 0}, {b, POLLIN, 0}};
    int n;
    while ((n = poll(p, b < 0 ? 1 : 2, ms)) < 0 && errno == EINTR) {}
    if (n < 0) return err();
    return (p[0].revents ? 1 : 0) | (b >= 0 && p[1].revents ? 2 : 0);
}

void host_close(int32_t fd) { if (fd >= 0) close(fd); }

static int unix_at(const char *path, struct sockaddr_un *a) {
    memset(a, 0, sizeof *a);
    a->sun_family = AF_UNIX;
    if (strlen(path) >= sizeof a->sun_path) return -1;
    strcpy(a->sun_path, path);
    return 0;
}

static int tcp_at(const char *ip, uint32_t port, struct sockaddr_storage *a, socklen_t *len) {
    struct sockaddr_in *v4 = (void *)a;
    struct sockaddr_in6 *v6 = (void *)a;
    memset(a, 0, sizeof *a);
    if (inet_pton(AF_INET, ip, &v4->sin_addr) == 1) {
        v4->sin_family = AF_INET;
        v4->sin_port = htons((uint16_t)port);
        *len = sizeof *v4;
        return 0;
    }
    if (inet_pton(AF_INET6, ip, &v6->sin6_addr) == 1) {
        v6->sin6_family = AF_INET6;
        v6->sin6_port = htons((uint16_t)port);
        *len = sizeof *v6;
        return 0;
    }
    return -1;
}

// How much of what a network socket's given waits in the system unsent: a short answer, or a ping, can't go ahead of what's there,
// and a slow way had seconds of it.
static void quick(int fd) {
    int on = 1, most = UNSENT;
    setsockopt(fd, IPPROTO_TCP, TCP_NODELAY, &on, sizeof on);
    setsockopt(fd, IPPROTO_TCP, TCP_NOTSENT_LOWAT, &most, sizeof most);
}

// A socket on its way to a path, or (port not 0) an address in numbers: it's there once it can be written to, or not (host_there).
int32_t host_dial(const char *to, size_t to_len, uint32_t port) {
    (void)to_len;
    struct sockaddr_un u;
    struct sockaddr_storage t;
    socklen_t len = sizeof u;
    if (port ? tcp_at(to, port, &t, &len) : unix_at(to, &u)) return -EINVAL;
    int fd = socket(port ? t.ss_family : AF_UNIX, SOCK_STREAM, 0);
    if (fd < 0) return err();
    ours(fd);
    if (port) quick(fd);
    if (connect(fd, port ? (struct sockaddr *)&t : (struct sockaddr *)&u, len) && errno != EINPROGRESS) {
        int why = err();
        close(fd);
        return why;
    }
    return fd;
}

int32_t host_there(int32_t fd) {
    int why = 0;
    socklen_t len = sizeof why;
    if (getsockopt(fd, SOL_SOCKET, SO_ERROR, &why, &len)) return err();
    return -why;
}

// Listens on a path (this user's alone, 0600) or an address in numbers.
int32_t host_listen(const char *on, size_t on_len, uint32_t port, uint32_t *bound) {
    (void)on_len;
    struct sockaddr_un u;
    struct sockaddr_storage t;
    socklen_t len = sizeof u;
    if (port != UINT32_MAX ? tcp_at(on, port, &t, &len) : unix_at(on, &u)) return -EINVAL;
    int tcp = port != UINT32_MAX, fd = socket(tcp ? t.ss_family : AF_UNIX, SOCK_STREAM, 0), yes = 1;
    if (fd < 0) return err();
    ours(fd);
    if (tcp) setsockopt(fd, SOL_SOCKET, SO_REUSEADDR, &yes, sizeof yes);
    if (bind(fd, tcp ? (struct sockaddr *)&t : (struct sockaddr *)&u, len) || (!tcp && chmod(on, 0600)) || listen(fd, 1024)) {
        int why = err();
        close(fd);
        return why;
    }
    *bound = 0;
    if (tcp && !getsockname(fd, (struct sockaddr *)&t, &(socklen_t){sizeof t}))
        *bound = ntohs(t.ss_family == AF_INET ? ((struct sockaddr_in *)&t)->sin_port : ((struct sockaddr_in6 *)&t)->sin6_port);
    return fd;
}

// One that's come: only this user's on a path. A little is held for it (Linux), so what's waiting waits here, where a newer
// listing can take its place.
int32_t host_accept(int32_t from, uint32_t local) {
    int fd;
    while ((fd = accept(from, 0, 0)) < 0 && (errno == EINTR || errno == ECONNABORTED)) {}
    if (fd < 0) return errno == EWOULDBLOCK ? -EAGAIN : err();
    ours(fd);
    if (local) {
        uid_t who = (uid_t)-1;
#ifdef __linux__
        struct ucred c;
        socklen_t len = sizeof c;
        if (!getsockopt(fd, SOL_SOCKET, SO_PEERCRED, &c, &len)) who = c.uid;
        int little = 32768;
        setsockopt(fd, SOL_SOCKET, SO_SNDBUF, &little, sizeof little);
#else
        gid_t group;
        getpeereid(fd, &who, &group);
#endif
        if (who != getuid()) { close(fd); return -EPERM; }
    } else {
        quick(fd);
    }
    return fd;
}

// The one host's lock on a data folder: its descriptor, kept open while it's held; -EAGAIN if another has it.
int32_t host_lock(const char *path, size_t path_len, const char *pid, size_t pid_len) {
    (void)path_len; (void)pid_len;
    int fd = open(path, O_RDWR | O_CREAT | O_NOFOLLOW | O_CLOEXEC, 0600);
    if (fd < 0) return err();
    if (flock(fd, LOCK_EX | LOCK_NB)) {
        int why = errno == EWOULDBLOCK ? -EAGAIN : err();
        close(fd);
        return why;
    }
    if (ftruncate(fd, 0) || write(fd, pid, strlen(pid)) < 0) {}
    return fd;
}

// This process made another program. It returns only if it couldn't be.
int32_t host_become(const uint8_t *args, size_t args_len, const uint8_t *envs, size_t envs_len) {
    char **argv = strings(args, args_len), **env = strings(envs, envs_len);
    if (!argv || !env || !argv[0]) return -EINVAL;
    signal(SIGPIPE, SIG_DFL);
    execve(argv[0], argv, env);
    return err();
}

int32_t host_name(uint8_t *into, size_t len) {
    char name[256] = "";
    if (gethostname(name, sizeof name - 1)) return err();
    size_t n = strlen(name) < len ? strlen(name) : len;
    memcpy(into, name, n);
    return (int32_t)n;
}

int32_t host_exe(uint8_t *into, size_t len) {
#ifdef __APPLE__
    char path[4096], whole[PATH_MAX];
    uint32_t size = sizeof path;
    if (_NSGetExecutablePath(path, &size) || !realpath(path, whole)) return err();
    size_t n = strlen(whole);
    if (n > len) return -ENAMETOOLONG;
    memcpy(into, whole, n);
    return (int32_t)n;
#else
    ssize_t n = readlink("/proc/self/exe", (char *)into, len);
    return n < 0 ? err() : (int32_t)n;
#endif
}

// The name it was run by: its first argument, a link's own.
int32_t host_called(uint8_t *into, size_t len) {
#ifdef __APPLE__
    const char *name = (*_NSGetArgv())[0];
#else
    char name[4096];
    int fd = open("/proc/self/cmdline", O_RDONLY | O_CLOEXEC);
    ssize_t got = fd < 0 ? -1 : read(fd, name, sizeof name - 1);
    if (fd >= 0) close(fd);
    if (got < 0) return -ENOENT;
    name[got] = 0;
#endif
    size_t n = name ? strlen(name) : 0;
    if (n > len) return -ENAMETOOLONG;
    memcpy(into, name, n);
    return (int32_t)n;
}

// This user's home folder as the system has it, whatever HOME says.
int32_t host_own_home(uint8_t *into, size_t len) {
    char room[16384];
    struct passwd one, *found = NULL;
    int why = getpwuid_r(getuid(), &one, room, sizeof room, &found);
    if (why) return -why;
    if (!found || !found->pw_dir) return -ENOENT;
    size_t n = strlen(found->pw_dir);
    if (n > len) return -ENAMETOOLONG;
    memcpy(into, found->pw_dir, n);
    return (int32_t)n;
}

// KEY=VALUE for this process and what it starts: before any thread's begun.
int32_t host_set_env(const uint8_t *entry, size_t len) {
    char *kept = malloc(len + 1);
    if (!kept) return -ENOMEM;
    memcpy(kept, entry, len);
    kept[len] = 0;
    return putenv(kept) ? err() : 0;
}

int32_t host_pid(void) { return getpid(); }

int32_t host_why(int32_t code, uint8_t *into, size_t len) {
    const char *say = strerror(code < 0 ? -code : code);
    size_t n = strlen(say) < len ? strlen(say) : len;
    memcpy(into, say, n);
    return (int32_t)n;
}

// This machine's addresses, a line each: its interface's name, whether it's up, whether it's one address alone (/32), and it.
int32_t host_addresses(uint8_t *into, size_t len) {
    struct ifaddrs *all, *at;
    if (getifaddrs(&all)) return err();
    size_t n = 0;
    for (at = all; at; at = at->ifa_next) {
        char ip[INET6_ADDRSTRLEN];
        if (!at->ifa_addr) continue;
        int family = at->ifa_addr->sa_family, alone = 0;
        const void *in;
        if (family == AF_INET) {
            in = &((struct sockaddr_in *)at->ifa_addr)->sin_addr;
            alone = at->ifa_netmask && ((struct sockaddr_in *)at->ifa_netmask)->sin_addr.s_addr == 0xffffffff;
        } else if (family == AF_INET6) in = &((struct sockaddr_in6 *)at->ifa_addr)->sin6_addr;
        else continue;
        if (!inet_ntop(family, in, ip, sizeof ip)) continue;
        int put = snprintf((char *)into + n, len - n, "%s %d %d %s\n", at->ifa_name, (at->ifa_flags & IFF_UP) != 0, alone, ip);
        if (put < 0 || (size_t)put >= len - n) break;
        n += (size_t)put;
    }
    freeifaddrs(all);
    return (int32_t)n;
}

// Bytes carried between a socket and this process's input and output, each way as it can (what's read waits for nobody but
// its own reader), till the socket's other end closes. Its input's end is said to it, and it may still answer.
int32_t host_carry(int32_t fd) {
    static uint8_t up[65536], down[65536];
    size_t un = 0, ua = 0, dn = 0, da = 0;
    int in = 1, said = 0, back = 1;
    ours(fd);
    while (back || dn > da) {
        struct pollfd p[4] = {
            {in && un == ua ? 0 : -1, POLLIN, 0}, {un > ua ? fd : -1, POLLOUT, 0},
            {back && dn == da ? fd : -1, POLLIN, 0}, {dn > da ? 1 : -1, POLLOUT, 0},
        };
        if (poll(p, 4, -1) < 0) { if (errno == EINTR) continue; return err(); }
        ssize_t n;
        if (p[0].revents) {
            if ((n = read(0, up, sizeof up)) > 0) { ua = 0; un = (size_t)n; }
            else if (n == 0 || (errno != EINTR && errno != EAGAIN)) in = 0;
        }
        if (p[1].revents) {
            if ((n = write(fd, up + ua, un - ua)) > 0) ua += (size_t)n;
            else if (n < 0 && errno != EINTR && errno != EAGAIN) { ua = un; in = 0; }
        }
        if (!in && un == ua && !said) { said = 1; shutdown(fd, SHUT_WR); }
        if (p[2].revents) {
            if ((n = read(fd, down, sizeof down)) > 0) { da = 0; dn = (size_t)n; }
            else if (n == 0 || (errno != EINTR && errno != EAGAIN)) back = 0;
        }
        if (p[3].revents) {
            // (as much as a pipe that's ready surely takes: it may be one that waits)
            size_t most = dn - da < 4096 ? dn - da : 4096;
            if ((n = write(1, down + da, most)) > 0) da += (size_t)n;
            else if (n < 0 && errno != EINTR && errno != EAGAIN) return err();
        }
    }
    return 0;
}

int32_t host_swap_apps(const char *a, size_t an, const char *b, size_t bn) {
#ifdef __APPLE__
    if (an && bn && !a[an-1] && !b[bn-1]) return renamex_np(a, b, RENAME_SWAP);
#else
    (void)a; (void)an; (void)b; (void)bn;
#endif
    return -1;
}
