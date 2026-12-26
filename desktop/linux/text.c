// JSON, text that grows, and base64.
#include "native.h"
#include <math.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

void put(Text *t, const void *p, size_t n) {
    if (t->n + n + 1 > t->room) {
        t->room = (t->n + n + 1) * 2;
        t->p = realloc(t->p, t->room);
        if (!t->p) abort();
    }
    if (n) memcpy(t->p + t->n, p, n);
    t->n += n;
    t->p[t->n] = 0;
}
void puts_(Text *t, const char *s) { put(t, s, strlen(s)); }
void putf(Text *t, const char *f, ...) {
    va_list a;
    va_start(a, f);
    char *s = NULL;
    int n = vasprintf(&s, f, a);
    va_end(a);
    if (n >= 0) { put(t, s, (size_t)n); free(s); }
}
char *strf(const char *f, ...) {
    va_list a;
    va_start(a, f);
    char *s = NULL;
    if (vasprintf(&s, f, a) < 0) abort();
    va_end(a);
    return s;
}

// How many bytes the character here takes, 0 if it isn't one.
static size_t whole(const uint8_t *s, size_t n) {
    if (s[0] < 0x80) return 1;
    size_t k = s[0] >= 0xC2 && s[0] < 0xE0 ? 2 : (s[0] & 0xF0) == 0xE0 ? 3 : s[0] >= 0xF0 && s[0] < 0xF5 ? 4 : 0;
    if (!k || k > n) return 0;
    for (size_t i = 1; i < k; i++) if ((s[i] & 0xC0) != 0x80) return 0;
    if ((s[0] == 0xE0 && s[1] < 0xA0) || (s[0] == 0xED && s[1] > 0x9F) || (s[0] == 0xF0 && s[1] < 0x90) || (s[0] == 0xF4 && s[1] > 0x8F)) return 0;
    return k;
}

void quote_n(Text *t, const char *s, size_t n) {
    put(t, "\"", 1);
    for (size_t i = 0; i < n;) {
        uint8_t c = (uint8_t)s[i];
        size_t from = i;
        while (i < n && (c = (uint8_t)s[i]) >= 32 && c < 128 && c != '"' && c != '\\') i++;
        if (i > from) { put(t, s + from, i - from); continue; }
        if (c == '"' || c == '\\') { char e[2] = { '\\', (char)c }; put(t, e, 2); i++; }
        else if (c < 32) { putf(t, "\\u%04x", c); i++; }
        else {
            size_t k = whole((const uint8_t *)s + i, n - i);
            if (k) { put(t, s + i, k); i += k; } else { put(t, "\xEF\xBF\xBD", 3); i++; }
        }
    }
    put(t, "\"", 1);
}
void quote(Text *t, const char *s) { quote_n(t, s, strlen(s)); }

typedef struct { const char *p, *end; int deep; } In;
static void space(In *i) { while (i->p < i->end && strchr(" \t\r\n", *i->p) && *i->p) i->p++; }
static int hex4(const char *p) {
    int v = 0;
    for (int k = 0; k < 4; k++) {
        char c = p[k];
        int d = c >= '0' && c <= '9' ? c - '0' : c >= 'a' && c <= 'f' ? c - 'a' + 10 : c >= 'A' && c <= 'F' ? c - 'A' + 10 : -1;
        if (d < 0) return -1;
        v = v * 16 + d;
    }
    return v;
}
static void put_char(Text *t, uint32_t c) {
    char b[4];
    if (c < 0x80) { b[0] = (char)c; put(t, b, 1); }
    else if (c < 0x800) { b[0] = (char)(0xC0 | c >> 6); b[1] = (char)(0x80 | (c & 63)); put(t, b, 2); }
    else if (c < 0x10000) { b[0] = (char)(0xE0 | c >> 12); b[1] = (char)(0x80 | (c >> 6 & 63)); b[2] = (char)(0x80 | (c & 63)); put(t, b, 3); }
    else { b[0] = (char)(0xF0 | c >> 18); b[1] = (char)(0x80 | (c >> 12 & 63)); b[2] = (char)(0x80 | (c >> 6 & 63)); b[3] = (char)(0x80 | (c & 63)); put(t, b, 4); }
}
static char *string(In *i, size_t *len) {
    if (i->p >= i->end || *i->p != '"') return NULL;
    i->p++;
    Text t = { 0 };
    put(&t, "", 0);
    while (i->p < i->end) {
        const char *from = i->p;
        while (i->p < i->end && *i->p != '"' && *i->p != '\\') i->p++;
        put(&t, from, (size_t)(i->p - from));
        if (i->p >= i->end) break;
        if (*i->p++ == '"') { *len = t.n; return t.p; }
        if (i->p >= i->end) break;
        char c = *i->p++;
        if (c == 'u') {
            int v = i->end - i->p >= 4 ? hex4(i->p) : -1;
            if (v < 0) break;
            i->p += 4;
            uint32_t ch = (uint32_t)v;
            if (ch >= 0xD800 && ch < 0xDC00 && i->end - i->p >= 6 && i->p[0] == '\\' && i->p[1] == 'u') {
                int low = hex4(i->p + 2);
                if (low >= 0xDC00 && low < 0xE000) { ch = 0x10000 + ((ch - 0xD800) << 10) + ((uint32_t)low - 0xDC00); i->p += 6; }
            }
            put_char(&t, ch >= 0xD800 && ch < 0xE000 ? 0xFFFD : ch);
        } else {
            const char *at = strchr("n\nt\tr\rb\bf\f\"\"\\\\//", c);
            if (!at || !c) break;
            put(&t, at + 1, 1);
        }
    }
    free(t.p);
    return NULL;
}
static J *value(In *i) {
    space(i);
    if (i->p >= i->end || i->deep > 64) return NULL;
    J *j = calloc(1, sizeof *j);
    char c = *i->p;
    if (c == '"') { j->kind = J_STR; if ((j->s = string(i, &j->len))) return j; }
    else if (c == '{' || c == '[') {
        j->kind = c == '{' ? J_MAP : J_LIST;
        char end = c == '{' ? '}' : ']';
        i->p++;
        i->deep++;
        J **to = &j->kids;
        space(i);
        if (i->p < i->end && *i->p == end) { i->p++; i->deep--; return j; }
        for (;;) {
            char *key = NULL;
            size_t n;
            space(i);
            if (c == '{') {
                if (!(key = string(i, &n))) break;
                space(i);
                if (i->p >= i->end || *i->p++ != ':') { free(key); break; }
            }
            J *kid = value(i);
            if (!kid) { free(key); break; }
            kid->key = key;
            *to = kid;
            to = &kid->next;
            space(i);
            if (i->p >= i->end) break;
            char x = *i->p++;
            if (x == end) { i->deep--; return j; }
            if (x != ',') break;
        }
    } else if (i->end - i->p >= 4 && !memcmp(i->p, "true", 4)) { j->kind = J_TRUE; i->p += 4; return j; }
    else if (i->end - i->p >= 5 && !memcmp(i->p, "false", 5)) { j->kind = J_FALSE; i->p += 5; return j; }
    else if (i->end - i->p >= 4 && !memcmp(i->p, "null", 4)) { i->p += 4; return j; }
    else {
        char b[64];
        size_t k = 0;
        while (i->p + k < i->end && k < 63 && i->p[k] && strchr("+-0123456789.eE", i->p[k])) { b[k] = i->p[k]; k++; }
        b[k] = 0;
        char *stop = b;
        j->kind = J_NUM;
        j->n = strtod(b, &stop);
        if (k && stop == b + k && isfinite(j->n)) { i->p += k; return j; }
    }
    json_free(j);
    return NULL;
}
J *json_read(const void *p, size_t n) {
    In i = { p, (const char *)p + n, 0 };
    J *j = n ? value(&i) : NULL;
    space(&i);
    if (j && i.p != i.end) { json_free(j); return NULL; }
    return j;
}
void json_free(J *j) {
    while (j) { J *next = j->next; json_free(j->kids); free(j->s); free(j->key); free(j); j = next; }
}
J *j_at(const J *j, const char *key) {
    if (j && j->kind == J_MAP) for (J *k = j->kids; k; k = k->next) if (!strcmp(k->key, key)) return k->kind == J_NULL ? NULL : k;
    return NULL;
}
const char *j_str(const J *j, const char *key) { J *k = j_at(j, key); return k && k->kind == J_STR ? k->s : ""; }
double j_num(const J *j, const char *key) { J *k = j_at(j, key); return k && k->kind == J_NUM ? k->n : 0; }
bool j_on(const J *j, const char *key) { J *k = j_at(j, key); return k && (k->kind == J_TRUE || (k->kind == J_NUM && k->n != 0)); }
void put_json(Text *t, const J *j) {
    if (!j || j->kind == J_NULL) puts_(t, "null");
    else if (j->kind == J_TRUE || j->kind == J_FALSE) puts_(t, j->kind == J_TRUE ? "true" : "false");
    else if (j->kind == J_NUM) { if (j->n == floor(j->n) && fabs(j->n) < 1e15) putf(t, "%.0f", j->n); else putf(t, "%.17g", j->n); }
    else if (j->kind == J_STR) quote_n(t, j->s, j->len);
    else {
        put(t, j->kind == J_MAP ? "{" : "[", 1);
        for (J *k = j->kids; k; k = k->next) {
            if (k != j->kids) put(t, ",", 1);
            if (k->key) { quote(t, k->key); put(t, ":", 1); }
            put_json(t, k);
        }
        put(t, j->kind == J_MAP ? "}" : "]", 1);
    }
}

static const char LETTERS[] = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
char *base64(const void *from, size_t n) {
    const uint8_t *p = from;
    char *out = malloc((n + 2) / 3 * 4 + 1), *o = out;
    for (size_t i = 0; i < n; i += 3) {
        uint32_t v = (uint32_t)p[i] << 16 | (i + 1 < n ? (uint32_t)p[i + 1] << 8 : 0) | (i + 2 < n ? p[i + 2] : 0);
        *o++ = LETTERS[v >> 18];
        *o++ = LETTERS[v >> 12 & 63];
        *o++ = i + 1 < n ? LETTERS[v >> 6 & 63] : '=';
        *o++ = i + 2 < n ? LETTERS[v & 63] : '=';
    }
    *o = 0;
    return out;
}
uint8_t *unbase64(const char *s, size_t n, size_t *out) {
    uint8_t *to = malloc(n / 4 * 3 + 4), *o = to;
    uint32_t v = 0;
    int bits = 0;
    for (size_t i = 0; i < n && s[i] != '='; i++) {
        const char *at = s[i] ? strchr(LETTERS, s[i]) : NULL;
        if (!at) continue;
        v = v << 6 | (uint32_t)(at - LETTERS);
        if ((bits += 6) >= 8) { bits -= 8; *o++ = (uint8_t)(v >> bits); }
    }
    *out = (size_t)(o - to);
    return to;
}

// Whether it's UTF-8 all through.
bool is_text(const char *s) {
    for (const uint8_t *p = (const uint8_t *)s; *p;) {
        int more = *p < 0x80 ? 0 : *p >= 0xC2 && *p < 0xE0 ? 1 : (*p & 0xF0) == 0xE0 ? 2 : *p >= 0xF0 && *p < 0xF5 ? 3 : -1;
        if (more < 0 || (*p == 0xE0 && p[1] < 0xA0) || (*p == 0xED && p[1] > 0x9F) || (*p == 0xF0 && p[1] < 0x90) || (*p == 0xF4 && p[1] > 0x8F)) return false;
        for (p++; more; more--, p++) if ((*p & 0xC0) != 0x80) return false;
    }
    return true;
}
