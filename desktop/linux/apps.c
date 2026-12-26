// Settings' Show in application menu (rust/client-core/src/app_list.rs): an entry and its logo for each of this suite's apps, and the commands that start them;
// and the logo itself, its tile in the picked accent.
// (Nothing of the person's is touched: an entry or a command that isn't marked as ours is neither written over nor removed.)
#include "native.h"
#include <errno.h>
#include <pthread.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <unistd.h>

typedef struct { const char *id, *name, *logo, *entry; bool accent, small; } App;
static const App APPS[] = {
    { "baude-blood", "Baude Blood", "baude", "GenericName=Claude Code client\nComment=A desktop app for the claude CLI\nCategories=Development;\nKeywords=claude;ai;agent;chat;\nStartupNotify=true\n", true, false },
    { "record-blood", "Record Blood", "record", "Comment=Read AI prose with a peer who knows what you know\nCategories=Utility;\n", true, false },
    { "emission-blood", "Emission Blood", "emission", "GenericName=Web Browser\nComment=Baude's browser\nCategories=Network;WebBrowser;\n", false, true },
    { "multiplex-blood", "Multiplex Blood", "multiplex", "GenericName=Terminal\nComment=Baude's terminal\nCategories=System;TerminalEmulator;\n", false, true },
};
enum { SUITE = sizeof APPS / sizeof *APPS };
#define OPENS "X-Baude-Opens="
#define COMMAND "#!/bin/sh\n# baude:"

static pthread_mutex_t g_mu = PTHREAD_MUTEX_INITIALIZER;
static char g_colour[8];

// ---- Where things are (NULL: a test that names no place has none)

static char *under(const char *given, const char *xdg, const char *rest) {
    const char *own = getenv(given), *set = xdg ? getenv(xdg) : NULL, *home = getenv("HOME");
    if (own && *own) return strdup(own);
    if (g_headless || g_quiet || !home || *home != '/') return NULL;
    return set && *set == '/' ? strdup(set) : strf("%s/%s", home, rest);
}
static char *program_of(const App *a) {
    char *here = program_folder(), *at = strf("%s/%s", here, a->id);
    free(here);
    return at;
}
static bool have(const App *a) { char *at = program_of(a); bool is = !access(at, X_OK); free(at); return is; }
static char *entry_of(const char *share, const App *a) { return strf("%s/applications/%s.desktop", share, a->id); }
static char *logo_of(const char *share, const App *a, bool small) { return strf("%s/icons/hicolor/%s/apps/%s.svg", share, small ? "16x16" : "scalable", a->id); }
static bool lives(void) { char *here = program_folder(); bool is = !strcmp(here, "/usr/bin") || !strcmp(here, "/usr/local/bin"); free(here); return is; }
static bool there(const char *path) { struct stat s; return !lstat(path, &s); }

static bool starts(const char *path, const char *with) {
    size_t n;
    struct stat s;
    if (lstat(path, &s) || !S_ISREG(s.st_mode)) return false;
    char *p = (char *)read_all(path, 1 << 16, &n);
    bool is = p && n >= strlen(with) && !memcmp(p, with, strlen(with));
    free(p);
    return is;
}
static bool entry_ours(const char *path) {
    size_t n;
    if (!starts(path, "[Desktop Entry]\n")) return false;
    uint8_t *p = read_all(path, 1 << 16, &n);
    bool is = p && memmem(p, n, "\n" OPENS, sizeof OPENS);
    free(p);
    return is;
}

// ---- Logos

static char *logo_text(const char *name, bool accent, size_t *n) {
    char *file = strf("logos/%s.svg", name), *at = came_with(file);
    char *svg = (char *)read_all(at, 1 << 20, n);
    free(file); free(at);
    if (!svg || !accent) return svg;
    pthread_mutex_lock(&g_mu);
    char colour[8];
    memcpy(colour, g_colour, sizeof colour);
    pthread_mutex_unlock(&g_mu);
    if (!*colour) return svg;
    // (its tile is the first box with a colour)
    for (char *box = memmem(svg, *n, "<rect", 5); box;) {
        char *end = memchr(box, '>', *n - (size_t)(box - svg)), *fill = end ? memmem(box, (size_t)(end - box), " fill=\"#", 8) : NULL;
        if (fill && end - fill >= 15 && fill[14] == '"') { memcpy(fill + 7, colour, 7); break; }
        box = end ? memmem(end, *n - (size_t)(end - svg), "<rect", 5) : NULL;
    }
    return svg;
}
static const App *mine(void) { for (int i = 0; i < SUITE; i++) if (!strcmp(APPS[i].id, app_id())) return &APPS[i]; return APPS; }

// This app's logo as a file, in the accent; NULL where it came with none.
char *logo_file(void) {
    const App *a = mine();
    size_t n;
    char *svg = logo_text(a->logo, a->accent, &n);
    if (!svg) { char *at = came_with("icon.png"); if (!access(at, R_OK)) return at; free(at); return NULL; }
    uint64_t h = 1469598103934665603u;
    for (size_t i = 0; i < n; i++) h = (h ^ (uint8_t)svg[i]) * 1099511628211u;
    char *in = strf("%s/pictures", g_folder), *at = strf("%s/logo-%016llx.svg", in, (unsigned long long)h);
    make_folder(in);
    if (access(at, R_OK) && write_whole(at, svg, n, 0600)) { free(at); at = NULL; }
    free(in); free(svg);
    return at;
}
// Whether the desktop knows this app's logo by its name.
bool logo_known(void) {
    char *share = under("BAUDE_LAUNCHERS", "XDG_DATA_HOME", ".local/share"), *at = share ? logo_of(share, mine(), false) : NULL;
    bool is = lives() || (at && !access(at, R_OK));
    free(share); free(at);
    return is;
}

// ---- Entries and commands

static const char *in_folder(const char *path, const void *p, size_t n, int mode) {
    char *folder = strndup(path, (size_t)(strrchr(path, '/') - path));
    const char *why = make_folder(folder) ? write_whole(path, p, n, mode) : strerror(errno);
    free(folder);
    return why;
}
static void adds(Text *paths, const char *path) { if (paths->n) puts_(paths, "\n"); puts_(paths, path); }

static const char *write_logos(const char *share, const App *a) {
    const char *why = NULL;
    for (int small = 0; small <= (a->small ? 1 : 0) && !why; small++) {
        size_t n;
        char *name = strf("%s%s", a->logo, small ? "-16" : ""), *svg = logo_text(name, a->accent, &n), *to = logo_of(share, a, small);
        if (svg) why = in_folder(to, svg, n, 0644);
        free(name); free(svg); free(to);
    }
    return why;
}
static const char *write_entry(const char *share, const App *a) {
    char *program = program_of(a), *to = entry_of(share, a);
    Text t = { 0 };
    putf(&t, "[Desktop Entry]\nType=Application\nName=%s\n%sExec=\"", a->name, a->entry);
    // (said twice over: a quoted word of Exec, in a value where a backslash is written double)
    for (const char *c = program; *c; c++) {
        if (*c == '%') puts_(&t, "%%");
        else if (*c == '\\') puts_(&t, "\\\\\\\\");
        else if (strchr("\"`$", *c)) { puts_(&t, "\\\\"); put(&t, c, 1); }
        else put(&t, c, 1);
    }
    putf(&t, "\"%s\nIcon=%s\nTerminal=false\nStartupWMClass=%s\n" OPENS "%s\n", !strcmp(a->logo, "emission") ? " %u" : "", a->id, a->id, a->id);
    const char *why = strchr(program, '\n') ? "its folder's name can't be written there" : in_folder(to, t.p, t.n, 0644);
    if (!why) why = write_logos(share, a);
    free(t.p); free(program); free(to);
    return why;
}
static const char *write_command(const char *to, const App *a) {
    char *program = program_of(a);
    Text t = { 0 };
    putf(&t, COMMAND " %s\nexec '", a->id);
    for (const char *c = program; *c; c++) if (*c == '\'') puts_(&t, "'\\''"); else put(&t, c, 1);
    puts_(&t, "' \"$@\"\n");
    const char *why = in_folder(to, t.p, t.n, 0755);
    free(t.p); free(program);
    return why;
}

// All of the suite put in, with their commands, or taken out (the commands stay). `paths`: what was written, or what went. Why not (to be freed), or NULL.
static char *set_launchers(bool on, Text *paths) {
    char *share = under("BAUDE_LAUNCHERS", "XDG_DATA_HOME", ".local/share"), *bins = under("BAUDE_BINS", NULL, ".local/bin"), *here = program_folder(), *why = NULL;
    if (!share) { free(bins); free(here); return strdup("there's no folder for it here"); }
    bool commands = bins && strcmp(bins, here);
    // (all of them are looked at before any is changed)
    for (int i = 0; i < SUITE && !why; i++) {
        if (!have(&APPS[i])) continue;
        char *at = entry_of(share, &APPS[i]), *command = commands ? strf("%s/%s", bins, APPS[i].id) : NULL;
        if (there(at) && !entry_ours(at)) why = strf("%s is another app", at);
        else if (on && command && there(command) && !starts(command, COMMAND)) why = strf("%s is not a Baude command", command);
        for (int small = 0; small < 2 && !why && !there(at); small++) { char *l = logo_of(share, &APPS[i], small); if (there(l)) why = strf("%s is another app's", l); free(l); }
        free(at); free(command);
    }
    for (int i = 0; i < SUITE && !why; i++) {
        if (!have(&APPS[i])) continue;
        char *at = entry_of(share, &APPS[i]), *command = commands ? strf("%s/%s", bins, APPS[i].id) : NULL;
        const char *bad = on && command ? write_command(command, &APPS[i]) : NULL;
        if (!bad && on && command) adds(paths, command);
        if (!bad && on) { bad = write_entry(share, &APPS[i]); if (!bad) adds(paths, at); }
        if (!bad && !on && there(at)) {
            if (unlink(at)) bad = strerror(errno); else adds(paths, at);
            for (int small = 0; small < 2; small++) { char *l = logo_of(share, &APPS[i], small); if (!bad) unlink(l); free(l); }
        }
        if (bad) why = strdup(bad);
        free(at); free(command);
    }
    free(share); free(bins); free(here);
    return why;
}

// `--install` and `--uninstall`, before there's an app: the paths, a line each, or `!` and why not.
uint64_t native_launchers(uint32_t on, uint8_t *out, size_t room) {
    Text paths = { 0 };
    char *why = set_launchers(on != 0, &paths), *said = why ? strf("!%s", why) : NULL;
    const char *all = said ? said : paths.p ? paths.p : "";
    size_t n = strlen(all) < room ? strlen(all) : room;
    memcpy(out, all, n);
    free(why); free(said); free(paths.p);
    return n;
}

void launcher(uint32_t window, const char *key, const J *d) {
    char *share = under("BAUDE_LAUNCHERS", "XDG_DATA_HOME", ".local/share");
    if (!share) return refuse(window, key, "there's no folder for it here");
    const J *want = j_at(d, "on");
    char *at = entry_of(share, mine()), *why = NULL;
    if (want && !lives()) { Text paths = { 0 }; why = set_launchers(j_on(d, "on"), &paths); free(paths.p); }
    if (why) refuse(window, key, why);
    else {
        Text t = { 0 };
        putf(&t, "{\"on\":%s,\"fixed\":%s,\"did\":%s,\"path\":", lives() || entry_ours(at) ? "true" : "false", lives() ? "true" : "false", want ? "true" : "false");
        quote(&t, at);
        puts_(&t, "}");
        answer(window, key, t.p);
        free(t.p);
    }
    free(why); free(at); free(share);
}

static void redraws(void *none) {
    (void)none;
    window_icons();
    char *share = under("BAUDE_LAUNCHERS", "XDG_DATA_HOME", ".local/share");
    for (int i = 0; share && i < SUITE; i++) {
        char *at = entry_of(share, &APPS[i]);
        if (APPS[i].accent && entry_ours(at)) write_logos(share, &APPS[i]);
        free(at);
    }
    free(share);
}
// `colour`: "#rrggbb", "" for its own.
void native_logo(const uint8_t *p, size_t n) {
    bool is = n == 7 && *p == '#' && strspn(strndupa((const char *)p + 1, 6), "0123456789abcdefABCDEF") == 6;
    pthread_mutex_lock(&g_mu);
    if (is) memcpy(g_colour, p, 7);
    g_colour[is ? 7 : 0] = 0;
    pthread_mutex_unlock(&g_mu);
    away(redraws, NULL);
}
