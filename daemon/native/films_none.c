/* native/films.m is a Mac's: elsewhere nothing reads a video but ffmpeg (chats/films.blood). */
#include <stdint.h>

int32_t host_film_probe(const uint8_t *path, uint64_t path_len, int64_t scenes_ms, int64_t cut, uint8_t *into, uint64_t room) {
    (void)path, (void)path_len, (void)scenes_ms, (void)cut, (void)into, (void)room;
    return -1;
}

int32_t host_film_frame(const uint8_t *path, uint64_t path_len, int64_t ms, int64_t side, const uint8_t *to, uint64_t to_len) {
    (void)path, (void)path_len, (void)ms, (void)side, (void)to, (void)to_len;
    return 0;
}
