/* The machine as telemetry samples it, a line of "what value…" each into `into`: its length, below 0 for none. On Linux
 * only what /proc doesn't say (load, disk, tick); on a Mac all of it, without starting a program: IOKit's registry is read
 * in place, its framework and CoreGraphics' found at run time. */
#define _GNU_SOURCE
#define _DARWIN_C_SOURCE
#include <stdarg.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <errno.h>
#include <ftw.h>
#include <signal.h>
#include <sys/stat.h>
#include <sys/statvfs.h>
#include <time.h>
#include <unistd.h>

struct out { char *at; size_t room, n; };

static void say(struct out *o, const char *form, ...) {
    va_list all;
    va_start(all, form);
    int n = vsnprintf(o->at + o->n, o->room - o->n, form, all);
    va_end(all);
    if (n > 0 && (size_t)n < o->room - o->n) o->n += (size_t)n;
}

#ifdef __APPLE__
#include <dlfcn.h>
#include <libproc.h>
#include <mach/mach.h>
#include <mach/mach_time.h>
#include <sys/resource.h>
#include <sys/sysctl.h>

typedef const void *ref;
typedef uint32_t (*matching_all)(uint32_t, ref, uint32_t *);
struct kit {
    void *(*matching)(const char *);
    matching_all services;
    uint32_t (*next)(uint32_t);
    int (*release)(uint32_t);
    ref (*property)(uint32_t, ref, ref, uint32_t);
    ref (*string)(ref, const char *, uint32_t);
    unsigned long (*type_of)(ref);
    unsigned long (*numbers)(void), (*booleans)(void), (*tables)(void);
    unsigned char (*number)(ref, long, void *);
    unsigned char (*boolean)(ref);
    ref (*entry)(ref, ref);
    void (*drop)(ref);
};

static struct kit *kit(void) {
    static struct kit k;
    static int looked;
    if (!looked) {
        looked = 1;
        void *io = dlopen("/System/Library/Frameworks/IOKit.framework/IOKit", RTLD_LAZY);
        void *cf = dlopen("/System/Library/Frameworks/CoreFoundation.framework/CoreFoundation", RTLD_LAZY);
        if (io && cf) {
            k.matching = (void *(*)(const char *))dlsym(io, "IOServiceMatching");
            k.services = (matching_all)dlsym(io, "IOServiceGetMatchingServices");
            k.next = (uint32_t(*)(uint32_t))dlsym(io, "IOIteratorNext");
            k.release = (int (*)(uint32_t))dlsym(io, "IOObjectRelease");
            k.property = (ref(*)(uint32_t, ref, ref, uint32_t))dlsym(io, "IORegistryEntryCreateCFProperty");
            k.string = (ref(*)(ref, const char *, uint32_t))dlsym(cf, "CFStringCreateWithCString");
            k.type_of = (unsigned long (*)(ref))dlsym(cf, "CFGetTypeID");
            k.numbers = (unsigned long (*)(void))dlsym(cf, "CFNumberGetTypeID");
            k.booleans = (unsigned long (*)(void))dlsym(cf, "CFBooleanGetTypeID");
            k.tables = (unsigned long (*)(void))dlsym(cf, "CFDictionaryGetTypeID");
            k.number = (unsigned char (*)(ref, long, void *))dlsym(cf, "CFNumberGetValue");
            k.boolean = (unsigned char (*)(ref))dlsym(cf, "CFBooleanGetValue");
            k.entry = (ref(*)(ref, ref))dlsym(cf, "CFDictionaryGetValue");
            k.drop = (void (*)(ref))dlsym(cf, "CFRelease");
        }
    }
    return k.matching && k.services && k.next && k.release && k.property && k.string && k.type_of && k.numbers && k.booleans && k.tables && k.number && k.boolean && k.entry && k.drop ? &k : 0;
}

/* (kCFStringEncodingUTF8, kCFNumberSInt64Type) */
static ref text(struct kit *k, const char *s) { return k->string(0, s, 0x08000100); }
static int whole(struct kit *k, ref v, int64_t *n) { return v && k->type_of(v) == k->numbers() && k->number(v, 4, n); }

static uint32_t services(struct kit *k, const char *kind) {
    void *m = k->matching(kind);
    uint32_t all = 0;
    return m && k->services(0, m, &all) == 0 ? all : 0;
}

static void disks(struct kit *k, struct out *o) {
    uint32_t all = services(k, "IOBlockStorageDriver"), one;
    if (!all) return;
    ref key = text(k, "Statistics"), r = text(k, "Bytes (Read)"), w = text(k, "Bytes (Write)");
    int64_t read = 0, wrote = 0;
    int any = 0;
    while ((one = k->next(all))) {
        ref v = k->property(one, key, 0, 0);
        if (v) {
            if (k->type_of(v) == k->tables()) {
                int64_t n = 0;
                if (whole(k, k->entry(v, r), &n) && n > 0) read += n;
                n = 0;
                if (whole(k, k->entry(v, w), &n) && n > 0) wrote += n;
                any = 1;
            }
            k->drop(v);
        }
        k->release(one);
    }
    k->release(all);
    k->drop(key), k->drop(r), k->drop(w);
    if (any) say(o, "io %lld %lld\n", (long long)read, (long long)wrote);
}

static int64_t of_battery(struct kit *k, uint32_t one, const char *name) {
    ref key = text(k, name), v = k->property(one, key, 0, 0);
    int64_t n = -1;
    if (v) {
        if (k->type_of(v) == k->booleans()) n = k->boolean(v);
        else if (!whole(k, v, &n)) n = -1;
        k->drop(v);
    }
    k->drop(key);
    return n;
}

static void battery(struct kit *k, struct out *o) {
    uint32_t all = services(k, "AppleSmartBattery"), one;
    if (!all) return;
    int said = 0;
    while ((one = k->next(all))) {
        int64_t now = of_battery(k, one, "CurrentCapacity"), most = of_battery(k, one, "MaxCapacity");
        if (!said && now >= 0 && most > 0) {
            int64_t level = (now * 100 + most / 2) / most;
            int on = of_battery(k, one, "IsCharging") == 1 || (of_battery(k, one, "FullyCharged") == 1 && of_battery(k, one, "ExternalConnected") == 1);
            say(o, "battery %lld %d\n", (long long)(level > 100 ? 100 : level), on);
            said = 1;
        }
        k->release(one);
    }
    k->release(all);
}

static void memory(struct out *o) {
    uint64_t total = 0, page = 0;
    size_t n = sizeof total;
    if (sysctlbyname("hw.memsize", &total, &n, 0, 0)) return;
    n = sizeof page;
    if (sysctlbyname("hw.pagesize", &page, &n, 0, 0)) return;
    vm_statistics64_data_t vm;
    mach_msg_type_number_t count = HOST_VM_INFO64_COUNT;
    mach_port_t host = mach_host_self();
    if (host_statistics64(host, HOST_VM_INFO64, (host_info64_t)&vm, &count) == 0) {
        /* Activity Monitor's Memory Used: app memory (anonymous, less purgeable), wired and compressed */
        uint64_t own = vm.internal_page_count > vm.purgeable_count ? vm.internal_page_count - vm.purgeable_count : 0;
        say(o, "memory %llu %llu\n", (unsigned long long)total, (unsigned long long)((own + vm.wire_count + vm.compressor_page_count) * page));
    }
    mach_port_deallocate(mach_task_self(), host);
    struct xsw_usage swap;
    n = sizeof swap;
    if (!sysctlbyname("vm.swapusage", &swap, &n, 0, 0)) say(o, "swap %llu %llu\n", (unsigned long long)swap.xsu_total, (unsigned long long)swap.xsu_used);
    uint32_t level = 0;
    n = sizeof level;
    if (!sysctlbyname("kern.memorystatus_vm_pressure_level", &level, &n, 0, 0)) say(o, "pressure %s\n", level == 1 ? "normal" : level == 2 ? "warning" : level == 4 ? "critical" : "");
}

static void idle(struct out *o) {
    static double (*since)(int, uint32_t);
    static int looked;
    if (!looked) {
        looked = 1;
        void *cg = dlopen("/System/Library/Frameworks/CoreGraphics.framework/CoreGraphics", RTLD_LAZY);
        if (cg) since = (double (*)(int, uint32_t))dlsym(cg, "CGEventSourceSecondsSinceLastEventType");
    }
    if (since) say(o, "idle %.3f\n", since(0, 0xFFFFFFFFu));
}

static void process(struct out *o, int pid) {
    struct proc_taskinfo info;
    if (proc_pidinfo(pid, PROC_PIDTASKINFO, 0, &info, sizeof info) != (int)sizeof info) return;
    mach_timebase_info_data_t tb;
    double tick = mach_timebase_info(&tb) == 0 && tb.denom ? (double)tb.numer / tb.denom / 1e9 : 1e-9;
    say(o, "proc %d %.6f %llu\n", pid, (double)(info.pti_total_user + info.pti_total_system) * tick, (unsigned long long)info.pti_resident_size);
}
#endif

/* The resident size of a child, even in a sandbox where setuid ps cannot run. */
int64_t host_resident(int64_t pid) {
#ifdef __APPLE__
    struct proc_taskinfo info;
    if (pid > 0 && pid <= INT32_MAX &&
        proc_pidinfo((int)pid, PROC_PIDTASKINFO, 0, &info, sizeof info) == (int)sizeof info)
        return (int64_t)info.pti_resident_size;
#else
    (void)pid;
#endif
    return 0;
}

/* pids: each followed by a space, a 0 after the last. */
int32_t host_machine(const uint8_t *home, uint64_t home_len, const uint8_t *pids, uint64_t pids_len, uint8_t *into, uint64_t room) {
    (void)home_len, (void)pids_len;
    if (!room) return -1;
    struct out o = {(char *)into, room, 0};
    double load[3];
    if (getloadavg(load, 3) == 3) say(&o, "load %.2f %.2f %.2f\n", load[0], load[1], load[2]);
    struct statvfs disk;
    if (!statvfs((const char *)home, &disk)) say(&o, "disk %llu %llu\n", (unsigned long long)disk.f_blocks * disk.f_frsize, (unsigned long long)(disk.f_blocks - disk.f_bfree) * disk.f_frsize), say(&o, "free %llu 0\n", (unsigned long long)disk.f_bavail * disk.f_frsize);
#ifdef __APPLE__
    memory(&o);
    struct kit *k = kit();
    if (k) disks(k, &o), battery(k, &o);
    idle(&o);
    for (char *at = (char *)pids, *end; *at; at = end) {
        long pid = strtol(at, &end, 10);
        if (end == at) break;
        while (*end == ' ') end++;
        process(&o, (int)pid);
    }
    struct rusage_info_v2 own;
    if (!proc_pid_rusage(getpid(), RUSAGE_INFO_V2, (rusage_info_t *)&own)) say(&o, "own rss %llu\nown footprint %llu\n", (unsigned long long)own.ri_resident_size, (unsigned long long)own.ri_phys_footprint);
#else
    (void)pids;
    say(&o, "tick %ld %ld\n", sysconf(_SC_CLK_TCK), sysconf(_SC_PAGESIZE));
#endif
    return (int32_t)o.n;
}

static _Thread_local int64_t weighed, met, most;
static _Thread_local time_t until;

static int weigh(const char *path, const struct stat *st, int kind, struct FTW *at) {
    (void)path, (void)at;
    if (met >= most || time(0) >= until) return 1;
    if (kind == FTW_NS) return 0;
    weighed += (int64_t)st->st_blocks * 512;
    if (!S_ISDIR(st->st_mode)) met++;
    return 0;
}

/* The disk a path takes, all it holds with it, and how many files that is: nothing opened but folders, links not followed,
 * no other file system entered. 1 if it stopped at so many files or seconds: what's told is the part it got to. */
int32_t host_weigh(const uint8_t *path, uint64_t path_len, int64_t files_most, int64_t seconds, int64_t *bytes, int64_t *files) {
    (void)path_len;
    weighed = met = 0, most = files_most, until = time(0) + seconds;
    int stopped = seconds <= 0 || files_most <= 0 || nftw((const char *)path, weigh, 32, FTW_PHYS | FTW_MOUNT) == 1;
    *bytes = weighed, *files = met;
    return stopped;
}

/* What's free for this user on the disk a path's on, -1 if it can't be told. */
int64_t host_free(const uint8_t *path, uint64_t path_len) {
    (void)path_len;
    struct statvfs disk;
    return statvfs((const char *)path, &disk) ? -1 : (int64_t)((uint64_t)disk.f_bavail * disk.f_frsize);
}

int32_t host_alive(int64_t pid) { return pid > 0 && pid <= INT32_MAX && (!kill((pid_t)pid, 0) || errno == EPERM); }

/* Whether it's built for an ARM processor. */
int32_t host_arm(void) {
#if defined(__aarch64__)
    return 1;
#else
    return 0;
#endif
}
