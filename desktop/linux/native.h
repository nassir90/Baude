// What Blood has no way to do itself on Linux: the same calls as ../native/ has for the Mac, in C. Everything asked for is answered later, through one
// queue (say), so nothing here holds up the thread that draws.
#pragma once
#ifndef _GNU_SOURCE
#define _GNU_SOURCE
#endif
// (not <stdatomic.h>: where gcc's is found first, clang can't take it)
typedef _Atomic(int) atomic_int;
typedef _Atomic(_Bool) atomic_bool;
#define atomic_init(p, v) __c11_atomic_init(p, v)
#define atomic_load(p) __c11_atomic_load(p, __ATOMIC_SEQ_CST)
#define atomic_store(p, v) __c11_atomic_store(p, v, __ATOMIC_SEQ_CST)
#define atomic_exchange(p, v) __c11_atomic_exchange(p, v, __ATOMIC_SEQ_CST)
#define atomic_fetch_add(p, v) __c11_atomic_fetch_add(p, v, __ATOMIC_SEQ_CST)
#define atomic_fetch_sub(p, v) __c11_atomic_fetch_sub(p, v, __ATOMIC_SEQ_CST)
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <sys/types.h>

// What a message is: views.told's numbers.
enum { SAY_OPENED = 0, SAY_CLOSED = 1, SAY_LINE = 2, SAY_ANSWER = 8, SAY_ERROR = 9, SAY_SHELL = 10, SAY_HEARING = 11, SAY_PIXELS = 12 };
// client.Do's numbers (Do.at), after the connections'.
enum {
    DO_OPEN = 100, DO_CLOSE = 101, DO_SEND = 102,
    DO_URL = 0, DO_COPY, DO_PASTE, DO_PICK, DO_SAVE, DO_READ, DO_KEEP, DO_KEPT, DO_NOTIFY, DO_UNNOTIFY, DO_RUN,
    DO_REVEAL, DO_BADGE, DO_MIC, DO_PLAY, DO_WINDOW, DO_WEB, DO_LOOK, DO_CLIP, DO_SHOT, DO_FONT, DO_NOTES, DO_SPEECH, DO_SAVED = 24, DO_UPDATE, DO_FOLDERS = 28, DO_RELAY = 29
};
#define EVERY 0xFFFFFFFFu
#define EV_WOKEN 0x5001

extern bool g_headless, g_quiet;
extern char *g_folder;

// ---- text.c: JSON, and text that grows
typedef enum { J_NULL, J_FALSE, J_TRUE, J_NUM, J_STR, J_LIST, J_MAP } Kind;
typedef struct J { Kind kind; double n; char *s; size_t len; char *key; struct J *kids, *next; } J;
J *json_read(const void *p, size_t n);   // NULL if it isn't JSON
void json_free(J *j);
J *j_at(const J *j, const char *key);    // NULL where there's none, or it's null
const char *j_str(const J *j, const char *key);   // "" where there's none
double j_num(const J *j, const char *key);
bool j_on(const J *j, const char *key);
bool is_text(const char *s);

typedef struct { char *p; size_t n, room; } Text;
void put(Text *t, const void *p, size_t n);
void puts_(Text *t, const char *s);
void putf(Text *t, const char *f, ...) __attribute__((format(printf, 2, 3)));
void quote(Text *t, const char *s);      // as a JSON string; what isn't UTF-8 becomes U+FFFD
void quote_n(Text *t, const char *s, size_t n);
void put_json(Text *t, const J *j);
char *base64(const void *p, size_t n);
uint8_t *unbase64(const char *s, size_t n, size_t *out);
char *strf(const char *f, ...) __attribute__((format(printf, 1, 2)));

// ---- core.c
typedef struct Link Link;
void say_bytes(uint32_t window, uint32_t what, const char *key, const void *bytes, size_t len, Link *from);
void answer(uint32_t window, const char *key, const char *json);   // NULL: {}
void refuse(uint32_t window, const char *key, const char *why);
void tell(uint32_t window, const char *op, const char *json);
void note(const char *f, ...) __attribute__((format(printf, 1, 2)));
void wake(void);
void follow_folders(uint32_t window, const char *key, const J *d);
char *full(const char *path);            // with the home folder for its ~
char *own_file(const char *name);        // NULL for one that isn't the app's
char *program_path(void);
char *program_folder(void);
bool started_headless(void);
char *own_build(void);
void reaps(int pid);                     // one that's started and not waited for
char *came_with(const char *name);
bool make_folder(const char *path);
uint8_t *read_all(const char *path, size_t most, size_t *n);
uint8_t *read_from(const char *path, off_t from, size_t most, size_t *n);
#define SYNCED 0x10000                   // with a mode: on the disk before it's in the other's place
const char *write_whole(const char *path, const void *p, size_t n, int mode);   // NULL, or why not
void about_file(Text *t, const char *path);
void away(void (*f)(void *), void *arg);
void settings_changed(void);
void zone(void);
const char *shared_folder(void);         // where settings.json is
const char *app_name(void);              // baude, record, emission, multiplex
const char *app_id(void);                // its desktop entry's

typedef struct Queue Queue;              // a thread that does one thing after another
Queue *queue_new(void);
void queue_put(Queue *q, void (*f)(void *), void *arg);
bool queue_wait(Queue *q, int ms);       // till all that's in it now is done; ms < 0: however long
void queue_end(Queue *q);                // its thread goes once it's empty; what's put in it from then on is done at once
void queue_free(Queue *q);               // after queue_end: nobody has it any more

int spawn(char *const *argv, const char *cwd, char *const *env, int in, int out, int err);   // its pid, or 0

// ---- link.c
void link_open(const char *key, const char *path);
void link_close(const char *key, bool silent);
void link_send(const char *key, const void *bytes, size_t len);
bool link_stale(Link *from);
void link_hold(Link *l);
void link_drop(Link *l);
void links_end(void);

// ---- desk.c: the desktop, over D-Bus, and what else the system says
void desk_begin(void);
void desk_end(void);
void notify(uint32_t window, const char *key, J *d);   // these keep d
void unnotify(const char *id);
void pick(uint32_t window, const char *key, J *d);
void save(uint32_t window, const char *key, J *d);
void reveal(uint32_t window, const char *key, const char *path);
void badge(const char *text);
void app_quits(void);

// ---- apps.c: the application menu's entries, and the logo
char *logo_file(void);                   // in the accent; NULL where it came with none
bool logo_known(void);                   // by its name, to the desktop
void launcher(uint32_t window, const char *key, const J *d);

// ---- proof.c: spelling and grammar
void proof(uint32_t window, const char *key, J *d);     // keeps d
void proof_end(void);

// ---- links.c: this process's own sockets
void own_sockets_end(void);

// ---- notes.c: Record's notebooks, and handing over to it
void notes(uint32_t window, const char *key, J *d);     // keeps d
void notes_end(void);

// ---- sound.c
void play(uint32_t window, const char *key, J *d);      // keeps d
void play_piece(const char *which, uint32_t window, double rate, const int16_t *pcm, size_t n, bool end);
void play_stop(const char *which);
void microphone(uint32_t window, const char *key, const J *d);
void mic_give(double rate, void (*sound)(void *, const int16_t *, size_t), void (*ready)(void *, const char *), void (*over)(void *), void *of);
void mic_end(void);
void sound_end(void);

// ---- speech.c
void speak(uint32_t window, const char *key, J *d);     // keeps d
void speech_end(void);

// ---- update.c
void update(uint32_t window, const char *key, J *d);    // keeps d

// ---- fetch.c
void fetch_picture(uint32_t window, const char *key, const char *url);

// ---- saved.c
void saved_notes(uint32_t window, const char *key, const J *d);

// ---- icon.c
void window_icons(void);
bool activate_existing(void);

// ---- clip.c: false where it's for Blood's own clipboard to do
bool clip_give(uint32_t window, const char *key, const J *d, const char *words);
bool clip_take(uint32_t window, const char *key);
void clip_asked(const char *kind, int fd);
void clip_lost(void);
bool wl_clip_begins(void), wl_clip_turn(void), wl_clip_has(const char *kind), wl_clip_ask(const char *kind, Text *t), wl_clip_set(const char *const *kinds, int n);   // clip_wl.c
int wl_clip_fd(void);
void wl_clip_all(void);
bool on_x(void);                         // the screen is X's, as Blood picks it

// ---- hash.c
typedef struct { uint32_t h[8]; uint8_t part[64]; size_t have; uint64_t n; bool is256; } Hash;
void hash_begin(Hash *h, bool is256);
void hash_more(Hash *h, const void *p, size_t n);
void hash_end(Hash *h, uint8_t *out);
void sha1(const void *p, size_t n, uint8_t out[20]);

// ---- window.c
uint32_t app_front(void);
uint64_t shell_of(uint32_t n);
void app_x_frame(int fd, void *display, uint32_t window, bool mapped, int x, int y);
uint64_t shell_at(int fd, uint32_t *wide);
uint64_t native_used(uint64_t set);
uint64_t native_pressed(uint64_t set);
void app_window(uint64_t shell, uint32_t n);
void app_forget(uint32_t n);
void app_looked(bool on);
void app_look(uint32_t window, const char *key, const J *d);
bool only_waking(void);
void own_display(bool begins), own_display_is(int fd, bool on);   // a connection to the screen that's no window's: between the two calls, and said

// ---- picture.c
char *picture_ready(const uint8_t *p, size_t n);       // the members {media, data, small, w, h} without their braces; NULL if it isn't one
char *file_ready(const char *path);
uint8_t *picture_points(const uint8_t *p, size_t n, uint32_t edge);   // a square one's RGBA, at that size
bool picture_round(const uint8_t *p, size_t n, const char *badge, const char *to);
bool write_png(const char *path, const uint8_t *rgba, uint32_t w, uint32_t h);
uint8_t *png_of(const uint8_t *rgba, uint32_t w, uint32_t h, size_t *n);
const char *picture_kind(const uint8_t *p, size_t n);  // png, jpg, gif, webp; NULL

// Blood's own, in pkg/ui/linux.
extern uint64_t blood_ui_post_event(uint64_t host, uint64_t kind, uint64_t mods, int64_t a, int64_t b);
extern uint64_t blood_ui_clipboard_read(uint64_t host, uint8_t *out, uint64_t cap);
extern uint64_t blood_ui_clipboard_write(uint64_t host, const uint8_t *text, uint64_t len);
extern uint64_t blood_ui_toggle_fullscreen(uint64_t host);
// fell.c: before anything that may fail
void fell_begin(void);

void relay(uint32_t window, const char *key, const J *d);
