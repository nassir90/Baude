// What Blood has no way to do itself on a Mac. Everything asked for is answered later, through one queue (say), so nothing here holds up the thread that draws.
#import <AppKit/AppKit.h>
#import <QuartzCore/QuartzCore.h>
#import <WebKit/WebKit.h>

// What a message is: views.told's numbers.
enum { SAY_OPENED = 0, SAY_CLOSED = 1, SAY_LINE = 2, SAY_ANSWER = 8, SAY_ERROR = 9, SAY_SHELL = 10, SAY_HEARING = 11, SAY_PIXELS = 12, SAY_PORTRAIT = 111 };
// client.Do's numbers (Do.at), after the connections'.
enum {
    DO_PORTRAIT = 111, DO_OPEN = 100, DO_CLOSE = 101, DO_SEND = 102,
    DO_URL = 0, DO_COPY, DO_PASTE, DO_PICK, DO_SAVE, DO_READ, DO_KEEP, DO_KEPT, DO_NOTIFY, DO_UNNOTIFY, DO_RUN,
    DO_REVEAL, DO_BADGE, DO_MIC, DO_PLAY, DO_WINDOW, DO_WEB, DO_LOOK, DO_CLIP, DO_SHOT, DO_FONT, DO_NOTES, DO_SPEECH, DO_SAVED = 24, DO_UPDATE, DO_FOLDERS = 28, DO_RELAY = 29
};

// No window server: pictures only (--headless-render).
extern bool g_headless;
// For the tests: a real app that's never in front, never seen, opens nothing of the person's and posts nothing.
extern bool g_quiet;
extern NSString *g_folder;

void say_bytes(uint32_t window, uint32_t what, NSString *key, const void *bytes, size_t len, const void *from);
void say(uint32_t window, uint32_t what, NSString *key, id json);
void answer(uint32_t window, NSString *key, id json);
void refuse(uint32_t window, NSString *key, NSString *why);
// Something of the shell's own, told to a window, or to all with EVERY.
#define EVERY 0xFFFFFFFFu
void tell(uint32_t window, NSString *op, id json);
void wake(void);
bool waking(void);
uint64_t native_pressed(uint64_t set);
uint64_t native_used(uint64_t set);
void on_main(void (^what)(void));
void note(NSString *line);
#define AWAY(...) dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{ @autoreleasepool __VA_ARGS__ })

NSDictionary *about_file(NSString *path);
void portrait(uint32_t window, NSData *job);
NSDictionary *picture_ready(NSData *any);
NSData *picture_round(NSData *any);
NSDictionary *file_ready(NSString *path);
void saved_notes(uint32_t window, NSString *key, NSDictionary *d);
void follow_folders(uint32_t window, NSString *key, NSDictionary *d);
void app_pretend(uint32_t window, NSDictionary *d);
NSURL *address_of(NSString *text);

NSWindow *window_of(uint32_t n);
uint32_t number_of(NSWindow *w);
uint64_t shell_of(uint32_t n);
NSView *drawing_of(NSWindow *w);

void link_open(NSString *key, NSString *path);
void link_close(NSString *key, bool silent);
void link_send(NSString *key, const void *bytes, size_t len);
bool link_stale(const void *from);
void links_end(void);

NSString *came_with(NSString *name);
NSString *own_file(NSString *name);
NSString *before(NSString *name);            // what a file of the app's own begins as, from the Baude or Emission this one follows (before.m)

void app_begin(void);
void app_quits(void);
void app_choose(NSString *title);
uint32_t native_is_record(void);
uint32_t native_is_emission(void);
uint32_t native_is_multiplex(void);
// The window the person's in, or was last.
uint32_t app_front(void);
void app_window(uint64_t shell, uint32_t n);
void app_forget(uint32_t n);
void app_look(uint32_t window, NSString *key, NSDictionary *d);
void notify(uint32_t window, NSString *key, NSDictionary *d);
void unnotify(NSString *which);
void notify_begin(void);
void microphone(uint32_t window, NSString *key, NSDictionary *d);
void play(uint32_t window, NSString *key, NSDictionary *d);
void film(uint32_t window, NSString *key, NSDictionary *d);
// How long a film of this computer's is, in seconds; 0 for anything else.
double film_length(NSString *path);
void pdf_page(uint32_t window, NSString *key, NSDictionary *d);
// The microphone's sound, 16-bit, a piece at a time to `sound`; `ready` has why there's none, or nil. What's left comes before `then`.
void mic_give(double rate, bool echo, void (^sound)(NSData *pcm), void (^ready)(NSString *why));
void mic_end(void (^then)(void));
void speak(uint32_t window, NSString *key, NSDictionary *d);
void update(uint32_t window, NSString *key, NSDictionary *d);
void card(NSDictionary *d);
uint32_t card_screen(void);
void screen_shot(uint32_t window, NSString *key, uint32_t on);
bool may_see_screen(uint32_t window, NSString *key);
void screen_film(uint32_t window, NSString *key, NSScreen *there);
bool filming(void);
// `sent`: it goes as it was recorded; else it can be marked first (reel.m).
void film_end(bool give, bool sent);
bool marking(void);
void mark_end(bool give);
void card_level(void);
void mark_up(CGImageRef picture, NSScreen *on, bool seen, void (^keys)(bool on), void (^given)(CGImageRef, NSArray *notes));
void mark_keys(bool on);
void reel_up(NSString *path, NSScreen *on, bool seen, void (^keys)(bool on), void (^given)(NSString *path, NSArray *notes));
void mark_hear(NSString *text, bool said);
void mark_drive(NSDictionary *d);
NSString *mark_state(void);
// The speech models on this computer, and getting them: the program's exit code, or -1 when that isn't what it was started for.
NSArray *models_here(void);
int models_install(void);
bool models_get(NSString *kind);
// Opus, a packet of 20 ms at a time (opus.m). 960 samples as one; one as 16-bit sound, nil for what isn't.
typedef struct Opus Opus;
Opus *opus_new(void);
void opus_end(Opus *o);
NSData *opus_pack(Opus *o, const int16_t *pcm);
NSData *opus_open(Opus *o, NSData *packet);
void web(uint32_t window, NSString *key, NSDictionary *d);
// Emission's sign-ins (sign_ins.m), a Bot's given some (bots.m), and which way a profile's pages go out (route.m).
bool sign_ins(uint32_t window, NSString *key, NSDictionary *d, WKWebView *page, WKContentWorld *world, WKHTTPCookieStore *to);
int cookies_put(WKHTTPCookieStore *s, NSArray *add, void (^done)(void));
void passwords_forget(NSString *profile);
int bot_dial(NSString *data, NSString *profile);
NSString *bot_run(void);
void bots(uint32_t window, NSString *key);
void cookies_to_bot(uint32_t window, NSString *key, NSDictionary *d, NSArray *cookies);
void route(uint32_t window, NSString *key, NSDictionary *d, WKWebsiteDataStore *store);
NSString *route_goes(NSString *profile, NSURL *u);
void route_forget(NSString *profile, WKWebsiteDataStore *store);
void routes_end(void);
// Pages driven by what's asked of them (driven.m), and the programs that ask (lent.m).
@class Driven;
void read_lines(int s, void (^each)(const char *at, const char *end));     // `end` is at the newline; till the other side goes
Driven *driven_new(NSDictionary *d, bool person);
void driven_did(Driven *b, NSString *ticket, NSDictionary *d);
void driven_row(Driven *b, NSArray<NSDictionary *> *row, uint32_t slot);
void driven_fronted(Driven *b, void (^said)(uint32_t slot));
void driven_end(Driven *b);
void driven_done(NSString *key);
void web_back(void);
bool lent_answer(NSString *key, id json);
bool lent_does(uint32_t window, NSString *key, NSDictionary *d);
NSString *bot_data(void);
NSTask *bot_task(NSArray<NSString *> *with);
NSString *home_path(void);
int home_listens(NSString *run);
void web_place(uint32_t window, const int32_t *n, size_t count);
void web_forget(uint32_t window);
bool web_at(NSWindow *w, NSPoint in_window);
WKWebView *web_focused(NSWindow *w);
bool web_keeps(WKWebView *view, NSEvent *e);
void font(uint32_t window, NSString *key, NSDictionary *d);
void notes(uint32_t window, NSString *key, NSData *raw);
void notes_end(void);
void quits_end(void);
void terms_end(void);
NSDictionary<NSString *, NSString *> *launchers_there(void);
void logos_redrawn(NSDictionary<NSString *, NSString *> *at);

// The box that has the keys, for input methods (ime.m).
void ime_say(NSView *v, const uint64_t *n, size_t count, const uint8_t *bytes, size_t size);
bool ime_takes(NSWindow *w, NSEvent *e);
void ime_pretend(uint32_t window, NSDictionary *d);
// What's wrong in a text: `;from,to,grammar,fix|fix` of each, in its bytes. On the main thread.
void spelling(NSString *text, void (^said)(NSString *));
NSString *guesses(NSString *line, uint64_t from, uint64_t to);

// Blood's own, in pkg/ui/mac/shell_mac.m.
extern uint64_t blood_ui_post_event(uint64_t host, uint64_t kind, uint64_t mods, int64_t a, int64_t b);
extern void *blood_mac_nswindow(uint64_t host);
// An event nobody answers: only to be woken by.
#define EV_WOKEN 0x5001

void relay(uint32_t window, NSString *key, NSDictionary *d);
