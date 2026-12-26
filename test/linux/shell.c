// The Linux shell's own part (desktop/linux) by itself, with no window: test/linux/shell.py starts it. A line in, `WHAT KEY DATA`; a line out for each
// thing said, `KIND KEY DATA`.
#include "../../desktop/linux/native.h"
#include <poll.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
uint32_t native_begin(void);
void native_typing(uint32_t window, const uint64_t *n, size_t count, const uint8_t *bytes, size_t size);
void native_end(void);
void native_logo(const uint8_t *, size_t);
void native_link_listens(const uint8_t *, size_t);
void native_link_answer(uint64_t, const uint8_t *, size_t);
void native_quit_listens(const uint8_t *, size_t);
void native_quit_emissions(const uint8_t *, size_t);
uint32_t native_hand_over(const uint8_t *, size_t, const uint8_t *, size_t);
void native_ask(uint32_t, uint32_t, const uint8_t *, size_t, const uint8_t *, size_t);
uint32_t native_peek(uint64_t *, size_t);
void native_take(uint8_t *, size_t);
uint32_t native_quitting(void);
uint64_t native_faces(const uint8_t *, size_t, uint8_t *, size_t);
uint64_t native_system_faces(uint8_t *, size_t);
// (Blood's window isn't here)
uint64_t blood_ui_post_event(uint64_t h, uint64_t k, uint64_t m, int64_t a, int64_t b) { (void)h; (void)k; (void)m; (void)a; (void)b; return 1; }
uint64_t blood_ui_clipboard_read(uint64_t h, uint8_t *o, uint64_t c) { (void)h; (void)o; (void)c; return 0; }
uint64_t blood_ui_clipboard_write(uint64_t h, const uint8_t *t, uint64_t n) { (void)h; (void)t; (void)n; return 0; }
uint64_t blood_ui_toggle_fullscreen(uint64_t h) { (void)h; return 0; }

static void says(void) {
    uint64_t head[4];
    while (native_peek(head, 4)) {
        char *b = calloc(1, head[3] + 1);
        native_take((uint8_t *)b, head[3]);
        printf("%d %.*s %s\n", (int)head[0], (int)head[2], b, b + head[2]);
        free(b);
    }
    fflush(stdout);
}
int main(int argc, char **argv) {
    // (a second start hands over to the first before it has begun: `shell RUN LINE`)
    if (argc == 3) { printf("%u\n", native_hand_over((uint8_t *)argv[1], strlen(argv[1]), (uint8_t *)argv[2], strlen(argv[2]))); return 0; }
    native_begin();
    static char line[1 << 20];
    setvbuf(stdin, NULL, _IONBF, 0);
    for (bool in = true; in && !native_quitting();) {
        says();
        struct pollfd p = { 0, POLLIN, 0 };
        if (poll(&p, 1, 10) <= 0) continue;
        if (!fgets(line, sizeof line, stdin)) break;
        line[strcspn(line, "\n")] = 0;
        char *key = strchr(line, ' '), *data = key ? strchr(key + 1, ' ') : NULL;
        if (!data) { if (!strcmp(line, "end")) in = false; continue; }
        *key++ = 0;
        *data++ = 0;
        if (!strcmp(line, "faces")) {
            uint8_t out[8192];
            uint64_t n = strcmp(data, "-") ? native_faces((uint8_t *)data, strlen(data), out, sizeof out - 1) : native_system_faces(out, sizeof out - 1);
            out[n] = 0;
            Text t = { 0 };
            quote(&t, (char *)out);
            printf("faces %s %s\n", key, t.p);
            free(t.p);
        } else if (!strcmp(line, "logo")) native_logo((uint8_t *)data, strcmp(data, "-") ? strlen(data) : 0);
        else if (!strcmp(line, "typed")) {
            // (the box that has the keys, its caret at its end: `typed REV,BASE,HOW TEXT`)
            unsigned long long rev = 0, base = 0, how = 0, n = strlen(data);
            sscanf(key, "%llu,%llu,%llu", &rev, &base, &how);
            native_typing(1, (uint64_t[]){ rev, base + n, base, base + n, base + n, 0, 0, how }, 8, (uint8_t *)data, n);
        } else if (!strcmp(line, "listens")) native_link_listens((uint8_t *)data, strlen(data));
        else if (!strcmp(line, "says")) native_link_answer(strtoull(key, NULL, 10), (uint8_t *)data, strlen(data));
        else if (!strcmp(line, "quits")) native_quit_listens((uint8_t *)data, strlen(data));
        else if (!strcmp(line, "quit")) native_quit_emissions((uint8_t *)data, strlen(data));
        else native_ask(0, (uint32_t)atoi(line), (uint8_t *)key, strlen(key), (uint8_t *)data, strlen(data));
    }
    says();
    native_end();
    return 0;
}
