// A sign-in's way back to this computer (relay.c). Open and shut from one thread alone.
#pragma once
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
bool relay_open(uint16_t port);   // false: the port's another program's here
void relay_shut(void);            // those already asked are still answered
void relay_page(uint64_t id, int status, const char *type, const char *body, size_t n, const char *location);
// The shell's own: the browser asked for this address (from any thread); and what it's told if no answer comes.
void relay_asked(uint16_t port, uint64_t id, const char *path);
const char *relay_silent(void);
