// Spelling by Enchant and grammar by harper-ls, for Record's pages (rust/record/src/gpui/proofing.rs and proofing/linux.rs): both are looked for when a page is
// first checked, and what's missing is said. All of it on one thread, which keeps the dictionary, harper-ls and what each line said.
#include "native.h"
#include <dlfcn.h>
#include <errno.h>
#include <fcntl.h>
#include <locale.h>
#include <poll.h>
#include <pthread.h>
#include <regex.h>
#include <signal.h>
#include <stdlib.h>
#include <string.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>
#include <wchar.h>
#include <wctype.h>

typedef struct { size_t from, to; bool grammar; char *fixes; } Slip;   // fixes: `|` between them
typedef struct { Slip *all; size_t n; } Slips;
static void slip(Slips *s, size_t from, size_t to, bool grammar, char *fixes) {
    s->all = realloc(s->all, (s->n + 1) * sizeof *s->all);
    s->all[s->n++] = (Slip){ from, to, grammar, fixes };
}
// A fix as `Edit.spelt` can read it.
static void fix(Text *t, int *n, const char *f) {
    if (*n >= 5 || !*f || strlen(f) >= 60 || strpbrk(f, ";|")) return;
    if (t->n) puts_(t, "|");
    puts_(t, f);
    ++*n;
}
// The letter at `s`, and how long it is.
static size_t letter(const char *s, size_t left, wchar_t *c) {
    mbstate_t st = { 0 };
    size_t k = mbrtowc(c, s, left, &st);
    if (k == 0 || k > left) { *c = 0xFFFD; return 1; }
    return k;
}

// ---- Enchant

static struct {
    void *(*init)(void), *(*request)(void *, const char *);
    int (*check)(void *, const char *, ssize_t);
    void (*add)(void *, const char *, ssize_t), (*free_list)(void *, char **), (*free_dict)(void *, void *), (*free)(void *);
    char **(*suggest)(void *, const char *, ssize_t, size_t *);
    void *broker, *dict;
} e;
static void dictionary(void) {
    void *l = dlopen("libenchant-2.so.2", RTLD_NOW | RTLD_LOCAL);
    if (!l) return;
#define GET(f, name) *(void **)&e.f = dlsym(l, "enchant_" name)
    GET(init, "broker_init"); GET(request, "broker_request_dict"); GET(check, "dict_check"); GET(add, "dict_add"); GET(suggest, "dict_suggest");
    GET(free_list, "dict_free_string_list"); GET(free_dict, "broker_free_dict"); GET(free, "broker_free");
    if (!e.init || !e.request || !e.check || !e.add || !e.suggest || !e.free_list || !e.free_dict || !e.free || !(e.broker = e.init())) return;
    const char *said = NULL, *from[] = { "LC_ALL", "LC_MESSAGES", "LANG" };
    for (int i = 0; i < 3 && !(said && *said); i++) said = getenv(from[i]);
    char *lang = strdup(said ? said : ""), *whole, *part;
    lang[strcspn(lang, ".@")] = 0;
    whole = strdup(lang);
    lang[strcspn(lang, "_")] = 0;
    part = lang;
    const char *tags[] = { whole, part, "en_US", "en_GB", "en" };
    for (int i = 0; i < 5 && !e.dict; i++) if (*tags[i] && strcmp(tags[i], "C") && strcmp(tags[i], "POSIX")) e.dict = e.request(e.broker, tags[i]);
    free(whole); free(lang);
}
static size_t apostrophe(const char *s, size_t left) { return left && *s == '\'' ? 1 : left >= 3 && !memcmp(s, "\xE2\x80\x99", 3) ? 3 : 0; }
static void spells(const char *line, size_t n, Slips *out) {
    for (size_t i = 0; i < n;) {
        wchar_t c;
        size_t k = letter(line + i, n - i, &c), from = i, letters = 0;
        if (!iswalpha((wint_t)c)) { i += k; continue; }
        Text word = { 0 };
        bool lower = false;
        while (i < n) {
            k = letter(line + i, n - i, &c);
            if (iswalpha((wint_t)c)) { put(&word, line + i, k); lower |= iswlower((wint_t)c) != 0; letters++; i += k; continue; }
            // (one within a word is a part of it)
            size_t a = apostrophe(line + i, n - i);
            if (!a || i + a >= n) break;
            letter(line + i + a, n - i - a, &c);
            if (!iswalpha((wint_t)c)) break;
            puts_(&word, "'");
            letters++;
            i += a;
        }
        if (letters >= 2 && lower && e.check(e.dict, word.p, (ssize_t)word.n) > 0) {
            size_t many = 0;
            char **list = e.suggest(e.dict, word.p, (ssize_t)word.n, &many);
            Text fixes = { 0 };
            int kept = 0;
            for (size_t j = 0; list && j < many; j++) fix(&fixes, &kept, list[j]);
            if (list) e.free_list(e.dict, list);
            slip(out, from, i, false, fixes.p);
        }
        free(word.p);
    }
}

// ---- harper-ls: messages with their length before them

static struct { pid_t pid; int in, out; Text got; uint64_t next; } h = { .in = -1, .out = -1 };
// (spelling is Enchant's; a heading in sentence case isn't a mistake, as macOS has it)
#define CONFIG "{\"linters\":{\"SpellCheck\":false,\"spell_check\":false,\"UseTitleCase\":false}}"
static void harper_ends(void) {
    if (h.pid) { kill(h.pid, SIGKILL); waitpid(h.pid, NULL, 0); }
    if (h.in >= 0) close(h.in);
    if (h.out >= 0) close(h.out);
    free(h.got.p);
    h.pid = 0; h.in = h.out = -1; h.got = (Text){ 0 };
}
static int64_t now_ms(void) { struct timespec t; clock_gettime(CLOCK_MONOTONIC, &t); return (int64_t)t.tv_sec * 1000 + t.tv_nsec / 1000000; }
// (one that takes nothing in for three seconds is given up)
static bool sends(const char *body) {
    char *all = strf("Content-Length: %zu\r\n\r\n%s", strlen(body), body);
    size_t n = strlen(all), done = 0;
    int64_t until = now_ms() + 3000;
    while (done < n) {
        ssize_t k = write(h.in, all + done, n - done);
        if (k > 0) { done += (size_t)k; continue; }
        if (errno == EINTR) continue;
        struct pollfd p = { h.in, POLLOUT, 0 };
        int64_t left = until - now_ms();
        if (errno != EAGAIN || left <= 0 || poll(&p, 1, (int)left) < 0) break;
    }
    free(all);
    return done == n;
}
static bool tells(char *body) { bool ok = sends(body); free(body); return ok; }
// The next message there is, or NULL once it's `until`.
static J *hears(int64_t until) {
    for (;;) {
        char *end = h.got.n ? memmem(h.got.p, h.got.n, "\r\n\r\n", 4) : NULL;
        if (end) {
            size_t head = (size_t)(end - h.got.p) + 4, n = 0;
            for (char *l = h.got.p; l < end; l = (char *)memchr(l, '\n', (size_t)(end + 2 - l)) + 1) if (!strncasecmp(l, "Content-Length:", 15)) n = strtoul(l + 15, NULL, 10);
            if (!n || n > 16 << 20) return NULL;
            if (h.got.n >= head + n) {
                J *j = json_read(h.got.p + head, n);
                memmove(h.got.p, h.got.p + head + n, h.got.n - head - n);
                h.got.n -= head + n;
                return j;
            }
        } else if (h.got.n > 1 << 16) return NULL;
        struct pollfd p = { h.out, POLLIN, 0 };
        int64_t left = until - now_ms();
        if (left <= 0 || poll(&p, 1, (int)left) <= 0) return NULL;
        char b[1 << 14];
        ssize_t k = read(h.out, b, sizeof b);
        if (k <= 0) return NULL;
        put(&h.got, b, (size_t)k);
    }
}
// Till the answer to call `id`, or (0) what's said of the page `uri`; what it asks on the way is answered.
static J *waits(uint64_t id, const char *uri) {
    int64_t until = now_ms() + 3000;
    for (J *v; (v = hears(until)); json_free(v)) {
        const char *method = j_str(v, "method");
        J *its = j_at(v, "id");
        if (*method && its) {
            Text t = { 0 };
            puts_(&t, "{\"jsonrpc\":\"2.0\",\"id\":");
            put_json(&t, its);
            puts_(&t, ",\"result\":");
            if (!strcmp(method, "workspace/configuration")) {
                J *items = j_at(j_at(v, "params"), "items");
                puts_(&t, "[");
                for (J *x = items ? items->kids : NULL; x; x = x->next) { puts_(&t, CONFIG); if (x->next) puts_(&t, ","); }
                puts_(&t, "]");
            } else puts_(&t, "null");
            puts_(&t, "}");
            if (!tells(t.p)) { json_free(v); return NULL; }
        } else if (id ? !*method && its && its->kind == J_NUM && its->n == (double)id : !strcmp(method, "textDocument/publishDiagnostics") && !strcmp(j_str(j_at(v, "params"), "uri"), uri)) return v;
    }
    return NULL;
}
static void harper(void) {
    int in[2], out[2], none = open("/dev/null", O_WRONLY | O_CLOEXEC);
    if (pipe2(in, O_CLOEXEC)) { close(none); return; }
    if (pipe2(out, O_CLOEXEC)) { close(in[0]); close(in[1]); close(none); return; }
    char *argv[] = { "harper-ls", "--stdio", NULL };
    h.pid = spawn(argv, NULL, NULL, in[0], out[1], none);
    close(in[0]); close(out[1]); close(none);
    h.in = in[1]; h.out = out[0];
    fcntl(h.in, F_SETFL, O_NONBLOCK);
    if (!h.pid) return harper_ends();
    uint64_t id = ++h.next;
    J *said = NULL;
    bool ok = tells(strf("{\"jsonrpc\":\"2.0\",\"id\":%llu,\"method\":\"initialize\",\"params\":{\"processId\":%d,\"rootUri\":null,\"capabilities\":{\"general\":{\"positionEncodings\":[\"utf-16\"]},"
                         "\"textDocument\":{\"publishDiagnostics\":{},\"codeAction\":{\"codeActionLiteralSupport\":{\"codeActionKind\":{\"valueSet\":[\"quickfix\"]}}}},\"workspace\":{\"configuration\":true}},"
                         "\"initializationOptions\":{\"harper-ls\":" CONFIG "}}}", (unsigned long long)id, getpid()))
        && (said = waits(id, NULL)) && sends("{\"jsonrpc\":\"2.0\",\"method\":\"initialized\",\"params\":{}}")
        && sends("{\"jsonrpc\":\"2.0\",\"method\":\"workspace/didChangeConfiguration\",\"params\":{\"settings\":{\"harper-ls\":" CONFIG "}}}");
    json_free(said);
    if (!ok) harper_ends();
}
// Where the letter that starts `unit` UTF-16 units into a line is; its end for one past it.
static size_t byte_at(const char *line, size_t n, double unit) {
    size_t i = 0;
    for (double u = 0; i < n && u < unit;) { wchar_t c; i += letter(line + i, n - i, &c); u += c > 0xFFFF ? 2 : 1; }
    return i;
}
// Is a word blamed for what's hidden next to it? The article before a `code`, and the word after one that starts a sentence. (Two spaces are ones someone typed.)
static bool beside_hidden(const char *line, size_t n, size_t from, size_t to, const char *rule) {
    size_t k = 0;
    if (!strcmp(rule, "AnA")) { while (to + k < n && line[to + k] == ' ') k++; return k > (to + k == n ? 1 : 2); }
    if (!strcmp(rule, "SentenceCapitalization")) { while (k < from && line[from - 1 - k] == ' ') k++; return k > (k == from ? 1 : 2); }
    return false;
}
static bool same_range(const J *a, const J *b) {
    static const char *const at[] = { "start", "end" };
    for (int i = 0; i < 2; i++) if (j_num(j_at(a, at[i]), "line") != j_num(j_at(b, at[i]), "line") || j_num(j_at(a, at[i]), "character") != j_num(j_at(b, at[i]), "character")) return false;
    return true;
}
static bool reads(const char *line, size_t n, Slips *out) {
    char *uri = strf("file:///tmp/record-proof-%d-%llu.md", getpid(), (unsigned long long)++h.next);
    Text t = { 0 };
    putf(&t, "{\"jsonrpc\":\"2.0\",\"method\":\"textDocument/didOpen\",\"params\":{\"textDocument\":{\"uri\":\"%s\",\"languageId\":\"markdown\",\"version\":1,\"text\":", uri);
    quote_n(&t, line, n);
    puts_(&t, "}}}");
    J *v = tells(t.p) ? waits(0, uri) : NULL, *all = j_at(j_at(v, "params"), "diagnostics");
    bool ok = all && all->kind == J_LIST;
    for (J *d = ok ? all->kids : NULL; d && ok; d = d->next) {
        J *r = j_at(d, "range");
        double a = j_num(j_at(r, "start"), "character"), b = j_num(j_at(r, "end"), "character");
        size_t from = byte_at(line, n, a), to = byte_at(line, n, b > a ? b : a + 1);
        if (from >= to || beside_hidden(line, n, from, to, j_str(d, "code"))) continue;
        uint64_t id = ++h.next;
        Text q = { 0 }, fixes = { 0 };
        putf(&q, "{\"jsonrpc\":\"2.0\",\"id\":%llu,\"method\":\"textDocument/codeAction\",\"params\":{\"textDocument\":{\"uri\":\"%s\"},\"range\":", (unsigned long long)id, uri);
        put_json(&q, r);
        puts_(&q, ",\"context\":{\"diagnostics\":[");
        put_json(&q, d);
        puts_(&q, "]}}}");
        J *said = tells(q.p) ? waits(id, NULL) : NULL, *acts = j_at(said, "result");
        ok = said != NULL;
        int kept = 0;
        for (J *x = acts && acts->kind == J_LIST ? acts->kids : NULL; x; x = x->next) {
            J *changes = j_at(j_at(j_at(x, "edit"), "changes"), uri);
            for (J *c = changes && changes->kind == J_LIST ? changes->kids : NULL; c; c = c->next) if (same_range(j_at(c, "range"), r)) fix(&fixes, &kept, j_str(c, "newText"));
        }
        json_free(said);
        bool had = false;
        for (size_t i = 0; i < out->n; i++) had |= out->all[i].from == from && out->all[i].to == to;
        if (had) free(fixes.p); else slip(out, from, to, true, fixes.p);
    }
    json_free(v);
    if (ok) ok = tells(strf("{\"jsonrpc\":\"2.0\",\"method\":\"textDocument/didClose\",\"params\":{\"textDocument\":{\"uri\":\"%s\"}}}", uri));
    free(uri);
    return ok;
}

// ---- What isn't words: code, links, addresses, paths, names of things in code, numbers

static regex_t g_skip;
static bool g_skips;
#define B "[[:alnum:]_]"
static const char SKIP[] = "`[^`]*`?|\\[\\[[^]]*\\]\\]|\\]\\([^)[:space:]]*\\)?|<?\\b(https?://|www\\.)[^[:space:]<>\"]*>?|[[:alnum:]_.+-]+@[[:alnum:]_-]+\\.[[:alnum:]_.-]+|@\\{[^}]*\\}?|[@#][[:alnum:]_./:-]+"
    "|[^][:space:][()]*[/\\\\][^[:space:]]*|" B "*[[:alnum:]]_[[:alnum:]]" B "*|\\b[a-z]+[A-Z]" B "*|\\b" B "*[0-9]" B "*";
static void hides(char *line, size_t n) {
    regmatch_t m;
    for (size_t at = 0; g_skips && at < n && !regexec(&g_skip, line + at, 1, &m, at ? REG_NOTBOL : 0);) {
        if (m.rm_eo <= m.rm_so) { at += (size_t)m.rm_so + 1; continue; }
        memset(line + at + m.rm_so, ' ', (size_t)(m.rm_eo - m.rm_so));
        at += (size_t)m.rm_eo;
    }
}
// About the words written, and not the spaces put for what's hidden? (one about a whole sentence stands, whatever's in it)
static bool about_words(const char *hidden, const char *written, size_t from, size_t to) {
    int words = 0;
    for (size_t i = from; i < to; i++) words += hidden[i] != ' ' && hidden[i] != '\t' && (i == from || hidden[i - 1] == ' ' || hidden[i - 1] == '\t');
    return words && (words >= 8 || !memcmp(hidden + from, written + from, to - from));
}

// ---- One line after another, each kept with what it said

enum { LINES = 4096 };
typedef struct { char *line; Slips s; } Kept;
static Kept *g_kept;
static void forgets(Kept *k) { for (size_t i = 0; i < k->s.n; i++) free(k->s.all[i].fixes); free(k->s.all); free(k->line); *k = (Kept){ 0 }; }
static void all_forgotten(void) { for (int i = 0; g_kept && i < LINES; i++) forgets(&g_kept[i]); }
static Kept *looked(const char *line, size_t n) {
    uint64_t x = 1469598103934665603u;
    for (size_t i = 0; i < n; i++) x = (x ^ (uint8_t)line[i]) * 1099511628211u;
    Kept *k = &g_kept[(x ^ x >> 32) % LINES];
    if (k->line && !strcmp(k->line, line)) return k;
    forgets(k);
    k->line = strdup(line);
    if (e.dict) spells(line, n, &k->s);
    if (h.pid && !reads(line, n, &k->s)) harper_ends();
    return k;
}
static bool g_open;
static void opens(void) {
    if (g_open) return;
    g_open = true;
    locale_t utf8 = newlocale(LC_CTYPE_MASK, "C.UTF-8", NULL);
    if (utf8) uselocale(utf8);
    g_skips = !regcomp(&g_skip, SKIP, REG_EXTENDED);
    g_kept = calloc(LINES, sizeof *g_kept);
    dictionary();
    harper();
}

// What's wrong in a text that's `base` bytes into its page: `;from,to,1 for grammar,fix|fix` of each.
static void looks_over(const char *text, size_t base, Text *out) {
    bool code = false;
    for (const char *line = text, *end; line; line = end ? end + 1 : NULL) {
        end = strchr(line, '\n');
        size_t n = end ? (size_t)(end - line) : strlen(line), at = strspn(line, " \t");
        bool fence = at < n && !strncmp(line + at, "```", 3);
        if (fence) code = !code;
        if (code || fence || at >= n) continue;
        char *hidden = strndup(line, n);
        hides(hidden, n);
        Kept *k = looked(hidden, n);
        size_t at0 = base + (size_t)(line - text);
        for (size_t i = 0; i < k->s.n; i++) {
            Slip *s = &k->s.all[i];
            if (about_words(hidden, line, s->from, s->to)) putf(out, ";%zu,%zu,%d,%s", at0 + s->from, at0 + s->to, s->grammar, s->fixes ? s->fixes : "");
        }
        free(hidden);
    }
}

static Queue *g_checks;
typedef struct { uint32_t window; char *key; J *d; } Proof;
static void proofs(void *arg) {
    Proof *p = arg;
    const char *what = j_str(p->d, "do"), *text = j_str(p->d, "text"), *word = j_str(p->d, "word");
    opens();
    if (!strcmp(what, "learn")) {
        Text t = { 0 };
        for (size_t i = 0, n = strlen(word); i < n;) { size_t a = apostrophe(word + i, n - i); if (a) puts_(&t, "'"); else put(&t, word + i, 1); i += a ? a : 1; }
        // (a test's words aren't the person's)
        if (e.dict && t.n && !((g_headless || g_quiet) && !getenv("ENCHANT_CONFIG_DIR"))) { e.add(e.dict, t.p, (ssize_t)t.n); all_forgotten(); }
        free(t.p);
        answer(p->window, p->key, NULL);
    } else {
        Text out = { 0 }, t = { 0 };
        looks_over(text, 0, &out);
        puts_(&t, "{\"text\":");
        quote(&t, out.p ? out.p : "");
        // (what's missing, by its words in schema/copy/proofing.json)
        putf(&t, ",\"lacks\":\"%s\"}", e.dict && h.pid ? "" : e.dict ? "grammar" : h.pid ? "spelling" : "missing");
        answer(p->window, p->key, t.p);
        free(out.p); free(t.p);
    }
    free(p->key); json_free(p->d); free(p);
}
// {do: spell, text} → {text, lacks}; {do: learn, word}. It keeps d.
void proof(uint32_t window, const char *key, J *d) {
    if (!g_checks) g_checks = queue_new();
    Proof *p = malloc(sizeof *p);
    *p = (Proof){ window, strdup(key), d };
    queue_put(g_checks, proofs, p);
}

// ---- As one types: what's round the caret of the box that has the keys, once the typing rests

enum { REST = 350 };
typedef struct { uint64_t rev, size, base, n; } Rev;
static struct { uint32_t window; Rev is; } g_typed;
static pthread_mutex_t g_typed_mu = PTHREAD_MUTEX_INITIALIZER;
typedef struct { uint32_t window; Rev is; int64_t due; char text[]; } Typed;
static bool still_so(const Typed *t) {
    pthread_mutex_lock(&g_typed_mu);
    bool so = g_typed.window == t->window && g_typed.is.n == t->is.n;
    pthread_mutex_unlock(&g_typed_mu);
    return so;
}
static void typed(void *arg) {
    Typed *t = arg;
    for (int64_t left; still_so(t) && (left = t->due - now_ms()) > 0;) usleep((useconds_t)(left < 50 ? left : 50) * 1000);
    if (still_so(t)) {
        opens();
        Text said = { 0 }, all = { 0 };
        // (Edit.spelt's own mark)
        putf(&said, "\xF4\x8F\xBF\xBD~%llu,%llu,%llu,%zu", (unsigned long long)t->is.rev, (unsigned long long)t->is.size, (unsigned long long)t->is.base, (size_t)t->is.base + strlen(t->text));
        looks_over(t->text, (size_t)t->is.base, &said);
        puts_(&said, "\xF4\x8F\xBF\xBD");
        puts_(&all, "{\"text\":");
        quote(&all, said.p);
        puts_(&all, "}");
        if ((e.dict || h.pid) && still_so(t)) tell(t->window, "spelt", all.p);
        free(said.p); free(all.p);
    }
    free(t);
}
// After every frame: the box that has the keys (n: rev, the box's size, base, from, to, marked from, marked to, 1 spelling | 2 a password), or none.
void native_typing(uint32_t window, const uint64_t *n, size_t count, const uint8_t *bytes, size_t size) {
    bool on = count >= 8 && (n[7] & 3) == 1 && n[6] <= n[5] && size && !g_headless;
    pthread_mutex_lock(&g_typed_mu);
    Rev *is = &g_typed.is;
    bool same = g_typed.window == window && on && is->rev == n[0] && is->size == n[1] && is->base == n[2];
    if (!same && (on || g_typed.window == window)) { g_typed.window = on ? window : 0; *is = (Rev){ on ? n[0] : 0, on ? n[1] : 0, on ? n[2] : 0, is->n + 1 }; }
    Rev now = *is;
    pthread_mutex_unlock(&g_typed_mu);
    if (!on || same) return;
    if (!g_checks) g_checks = queue_new();
    Typed *t = malloc(sizeof *t + size + 1);
    *t = (Typed){ window, now, now_ms() + REST };
    memcpy(t->text, bytes, size);
    t->text[size] = 0;
    queue_put(g_checks, typed, t);
}

static void closes(void *none) {
    (void)none;
    harper_ends();
    all_forgotten();
    free(g_kept);
    g_kept = NULL;
    if (g_skips) regfree(&g_skip);
    if (e.dict) e.free_dict(e.broker, e.dict);
    if (e.broker) e.free(e.broker);
}
void proof_end(void) { if (g_checks) { queue_put(g_checks, closes, NULL); queue_wait(g_checks, 4000); } }
