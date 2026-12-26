// The host's item in the Mac's menu bar: a program of its own (`baude-daemon menu-bar`), so that the host never waits on an open menu and
// never loads AppKit. It's told what to say a line at a time, fields split by 0x1f (daemon/core/menu.blood): the title, the menu's first
// line, Quit's words, 1 if the host's stopping, 1 if sessions run, then each session's id and text. It says `open ID` and `quit`, and ends
// when its input does. With a picture's path it's never in the menu bar: the same menu is drawn there, and written beside it as text.
#include <errno.h>
#include <stdint.h>
#include <string.h>

#ifndef __APPLE__
int32_t host_menu_bar(const char *picture, size_t picture_len) { (void)picture; (void)picture_len; return -ENOSYS; }
int32_t host_at_screen(void) { return 0; }
#else
#include <dispatch/dispatch.h>
#include <dlfcn.h>
#include <objc/message.h>
#include <objc/runtime.h>
#include <poll.h>
#include <pthread.h>
#include <stdbool.h>
#include <stdio.h>
#include <stdlib.h>
#include <unistd.h>

extern void *objc_autoreleasePoolPush(void);
extern void objc_autoreleasePoolPop(void *);

// GET(what it gives, of what, "name"), CALL(what it gives, (its arguments' types), of what, "name:", arguments…)
#define TYPES(...) , __VA_ARGS__
#define GET(R, o, name) ((R (*)(id, SEL))objc_msgSend)((id)(o), sel_registerName(name))
#define CALL(R, T, o, name, ...) ((R (*)(id, SEL TYPES T))objc_msgSend)((id)(o), sel_registerName(name), __VA_ARGS__)
#define CLASS(name) ((id)objc_getClass(name))

enum { MOST = 40 };
struct size { double w, h; };
struct rect { double x, y, w, h; };

static id bar_item, menu, target, activity;
static const char *picture;
static char *said, *field[MOST];
static int fields;

static id text(const char *s) {
    id t = CALL(id, (const char *), CLASS("NSString"), "stringWithUTF8String:", s);
    return t ? t : text("");
}

static void answer(const char *what, const char *id_of) {
    char line[256];
    int n = snprintf(line, sizeof line, "%s%s%s\n", what, *id_of ? " " : "", id_of);
    if (n > 0 && (size_t)n < sizeof line && write(1, line, (size_t)n) < 0) return;
}

static void quit_host(id self, SEL s, id from) { (void)self; (void)s; (void)from; answer("quit", ""); }
static void open_chat(id self, SEL s, id from) {
    (void)self; (void)s;
    id of = GET(id, from, "representedObject");
    if (of) answer("open", GET(const char *, of, "UTF8String"));
}
// AppKit's own quit (logging out, say) is Quit's: this goes once the host has, by its input's end.
static unsigned long should_terminate(id self, SEL s, id app) { (void)self; (void)s; (void)app; answer("quit", ""); return 2; }

static id add(const char *what, const char *action, const char *key) {
    id i = CALL(id, (id, SEL, id), GET(id, CLASS("NSMenuItem"), "alloc"), "initWithTitle:action:keyEquivalent:", text(what), action ? sel_registerName(action) : NULL, text(key));
    CALL(void, (signed char), i, "setEnabled:", action != NULL);
    if (action) CALL(void, (id), i, "setTarget:", target);
    CALL(void, (id), menu, "addItem:", i);
    GET(void, i, "release");
    return i;
}

static void draw(void);

// The one menu is filled again, so one that's open changes too.
static void fill(void) {
    bool stopping = *field[3] == '1', running = *field[4] == '1';
    GET(void, menu, "removeAllItems");
    add(field[1], NULL, "");
    for (int i = 5; i + 1 < fields; i += 2) {
        id row = add(field[i + 1], "openChat:", "");
        CALL(void, (long), row, "setIndentationLevel:", 1);
        CALL(void, (id), row, "setRepresentedObject:", text(field[i]));
    }
    CALL(void, (id), menu, "addItem:", GET(id, CLASS("NSMenuItem"), "separatorItem"));
    if (stopping) CALL(void, (signed char), add(field[2], "quitHost:", "q"), "setEnabled:", 0);
    else add(field[2], "quitHost:", "q");
    if (picture) { draw(); return; }
    CALL(void, (id), GET(id, bar_item, "button"), "setTitle:", text(field[0]));
    // (while sessions run it isn't to nap: it'd say so late)
    id process = GET(id, CLASS("NSProcessInfo"), "processInfo");
    if (running && !activity) activity = GET(id, CALL(id, (uint64_t, id), process, "beginActivityWithOptions:reason:", 0x00FFFFFFULL & ~(1ULL << 20), text("Sessions running")), "retain");
    if (!running && activity) { CALL(void, (id), process, "endActivity:", activity); GET(void, activity, "release"); activity = NULL; }
}

// A line taken, its own to free.
static void take(void *line) {
    void *pool = objc_autoreleasePoolPush();
    free(said);
    said = line;
    fields = 0;
    for (char *at = said; at && fields < MOST;) {
        char *end = strchr(at, 0x1f);
        if (end) *end++ = 0;
        field[fields++] = at;
        at = end;
    }
    if (fields >= 5) fill();
    objc_autoreleasePoolPop(pool);
}

static void *read_lines(void *none) {
    (void)none;
    char *line = NULL;
    size_t room = 0;
    ssize_t n;
    while ((n = getline(&line, &room, stdin)) > 0) {
        if (line[n - 1] == '\n') line[n - 1] = 0;
        char *one = strdup(line);
        if (one) dispatch_async_f(dispatch_get_main_queue(), one, take);
    }
    _exit(0);
}

// What's drawn for a test: the menu as it is, in the system's own font.
static id ink(double grey) { return CALL(id, (double, double), CLASS("NSColor"), "colorWithWhite:alpha:", grey, 1.0); }
static id style_of(id font, double grey) {
    id keys[2] = {*(id *)dlsym(RTLD_DEFAULT, "NSFontAttributeName"), *(id *)dlsym(RTLD_DEFAULT, "NSForegroundColorAttributeName")}, values[2] = {font, ink(grey)};
    return CALL(id, (const id *, const id *, unsigned long), CLASS("NSDictionary"), "dictionaryWithObjects:forKeys:count:", values, keys, 2);
}
static void block(double grey, struct rect r) {
    GET(void, ink(grey), "setFill");
    CALL(void, (struct rect), CLASS("NSBezierPath"), "fillRect:", r);
}
static double wide(id what, id style) { return CALL(struct size, (id), what, "sizeWithAttributes:", style).w; }
static void put(id what, id style, double x, double y) { CALL(void, (struct size, id), what, "drawAtPoint:withAttributes:", ((struct size){x, y}), style); }

static void draw(void) {
    enum { ROW = 22, LINE = 11, BAR = 24, EDGE = 14, INDENT = 11 };
    char at[4096];
    snprintf(at, sizeof at, "%s.new", picture);
    FILE *as = fopen(at, "w");
    if (!as) return;
    id plain = CALL(id, (double), CLASS("NSFont"), "menuFontOfSize:", 0.0), on = style_of(plain, 0.1), off = style_of(plain, 0.55), title = text(field[0]);
    long n = GET(long, menu, "numberOfItems");
    double w = wide(title, on) + 2 * EDGE, h = BAR + 2 * 5;
    for (long i = 0; i < n; i++) {
        id one = CALL(id, (long), menu, "itemAtIndex:", i);
        if (GET(signed char, one, "isSeparatorItem")) { h += LINE; continue; }
        double need = wide(GET(id, one, "title"), on) + 2 * EDGE + INDENT * (double)GET(long, one, "indentationLevel") + 40;
        if (need > w) w = need;
        h += ROW;
    }
    long wide_px = (long)(w + 1) * 2, high_px = (long)h * 2;
    id rep = CALL(id, (unsigned char **, long, long, long, long, signed char, signed char, id, long, long), GET(id, CLASS("NSBitmapImageRep"), "alloc"),
                  "initWithBitmapDataPlanes:pixelsWide:pixelsHigh:bitsPerSample:samplesPerPixel:hasAlpha:isPlanar:colorSpaceName:bytesPerRow:bitsPerPixel:", NULL, wide_px, high_px, 8, 4, 1, 0,
                  *(id *)dlsym(RTLD_DEFAULT, "NSCalibratedRGBColorSpace"), 0, 0);
    CALL(void, (struct size), rep, "setSize:", ((struct size){(double)wide_px / 2, h}));
    id context = CALL(id, (id), CLASS("NSGraphicsContext"), "graphicsContextWithBitmapImageRep:", rep);
    CALL(void, (id), CLASS("NSGraphicsContext"), "setCurrentContext:", context);
    block(0.96, (struct rect){0, 0, w + 1, h});
    block(0.82, (struct rect){0, h - BAR, w + 1, BAR});
    put(title, on, EDGE, h - BAR + 4);
    fprintf(as, "%s\n", field[0]);
    double y = h - BAR - 5;
    for (long i = 0; i < n; i++) {
        id one = CALL(id, (long), menu, "itemAtIndex:", i);
        if (GET(signed char, one, "isSeparatorItem")) { y -= LINE; block(0.8, (struct rect){EDGE, y + 5, w - 2 * EDGE, 1}); fprintf(as, "---\n"); continue; }
        long in = GET(long, one, "indentationLevel");
        bool enabled = GET(signed char, one, "isEnabled");
        id what = GET(id, one, "title"), key = GET(id, one, "keyEquivalent");
        y -= ROW;
        put(what, enabled ? on : off, EDGE + INDENT * (double)in, y + 3);
        if (GET(unsigned long, key, "length")) put(CALL(id, (id), text("⌘"), "stringByAppendingString:", GET(id, key, "uppercaseString")), off, w - EDGE - 24, y + 3);
        fprintf(as, "%s%s%s%s%s\n", enabled ? "" : "(off) ", in ? "  " : "", GET(const char *, what, "UTF8String"), GET(unsigned long, key, "length") ? " cmd+" : "", GET(const char *, key, "UTF8String"));
    }
    CALL(void, (id), CLASS("NSGraphicsContext"), "setCurrentContext:", NULL);
    id png = CALL(id, (unsigned long, id), rep, "representationUsingType:properties:", 4, GET(id, CLASS("NSDictionary"), "dictionary"));
    CALL(signed char, (id, signed char), png, "writeToFile:atomically:", text(picture), 1);
    GET(void, rep, "release");
    fclose(as);
    char beside[4096];
    snprintf(beside, sizeof beside, "%s.txt", picture);
    rename(at, beside);
}

// In a test, the item whose words are in PICTURE.pick is picked, if it can be.
static void pick(void) {
    char at[4096], what[512];
    snprintf(at, sizeof at, "%s.pick", picture);
    FILE *f = fopen(at, "r");
    if (!f) return;
    size_t n = fread(what, 1, sizeof what - 1, f);
    fclose(f);
    unlink(at);
    what[n] = 0;
    long i = CALL(long, (id), menu, "indexOfItemWithTitle:", text(what));
    if (i >= 0 && GET(signed char, CALL(id, (long), menu, "itemAtIndex:", i), "isEnabled")) CALL(void, (long), menu, "performActionForItemAtIndex:", i);
}

int32_t host_menu_bar(const char *to, size_t to_len) {
    (void)to_len;
    if (!dlopen("/System/Library/Frameworks/AppKit.framework/AppKit", RTLD_LAZY)) return -ENOENT;
    void *pool = objc_autoreleasePoolPush();
    picture = *to ? to : NULL;
    Class own = objc_allocateClassPair((Class)objc_getClass("NSObject"), "BaudeHostMenu", 0);
    class_addMethod(own, sel_registerName("quitHost:"), (IMP)quit_host, "v@:@");
    class_addMethod(own, sel_registerName("openChat:"), (IMP)open_chat, "v@:@");
    class_addMethod(own, sel_registerName("applicationShouldTerminate:"), (IMP)should_terminate, "Q@:@");
    objc_registerClassPair(own);
    target = GET(id, own, "new");
    id app = GET(id, CLASS("NSApplication"), "sharedApplication");
    menu = GET(id, CLASS("NSMenu"), "new");
    CALL(void, (signed char), menu, "setAutoenablesItems:", 0);
    if (picture) {
        objc_autoreleasePoolPop(pool);
        char *line = NULL;
        size_t room = 0;
        setvbuf(stdin, NULL, _IONBF, 0);
        for (;;) {
            struct pollfd p = {.fd = 0, .events = POLLIN};
            pool = objc_autoreleasePoolPush();
            if (poll(&p, 1, 100) > 0) {
                ssize_t n = getline(&line, &room, stdin);
                if (n <= 0) return 0;
                if (line[n - 1] == '\n') line[n - 1] = 0;
                char *one = strdup(line);
                if (one) take(one);
            } else pick();
            objc_autoreleasePoolPop(pool);
        }
    }
    // (no Dock icon; and no window brought back after a crash: AppKit could ask first, and wait on it)
    CALL(signed char, (long), app, "setActivationPolicy:", 1);
    CALL(void, (id), app, "setDelegate:", target);
    id ignore = CALL(id, (id, id), CLASS("NSDictionary"), "dictionaryWithObject:forKey:", CALL(id, (signed char), CLASS("NSNumber"), "numberWithBool:", 1), text("ApplePersistenceIgnoreState"));
    CALL(void, (id), GET(id, CLASS("NSUserDefaults"), "standardUserDefaults"), "registerDefaults:", ignore);
    bar_item = GET(id, CALL(id, (double), GET(id, CLASS("NSStatusBar"), "systemStatusBar"), "statusItemWithLength:", -1.0), "retain");
    CALL(void, (id), bar_item, "setMenu:", menu);
    pthread_t reader;
    if (pthread_create(&reader, NULL, read_lines, NULL)) return -EAGAIN;
    objc_autoreleasePoolPop(pool);
    GET(void, app, "run");
    return 0;
}

// Whether this is a session at the machine's own screen, with a menu bar to be in.
int32_t host_at_screen(void) {
    void *cg = dlopen("/System/Library/Frameworks/CoreGraphics.framework/CoreGraphics", RTLD_LAZY);
    const void *(*copy)(void) = cg ? (const void *(*)(void))dlsym(cg, "CGSessionCopyCurrentDictionary") : NULL;
    const void *session = copy ? copy() : NULL;
    if (!session) return 0;
    void (*release)(const void *) = (void (*)(const void *))dlsym(RTLD_DEFAULT, "CFRelease");
    if (release) release(session);
    return 1;
}
#endif
