/* SPDX-License-Identifier: GPL-3.0-or-later
 * C++ return ABI adapted from PlxNative src/starfish.c.
 * Copyright (c) 2026 Gleb Linnik and contributors.
 */
#include <stdint.h>
#include <stdio.h>
#include <string.h>

/* std::string uses the hidden result pointer on ARM32. Resolve each layout and
 * its complete destructor together so neither allocator nor SSO leaks across
 * the boundary. All other code sees an integer packet status. */
typedef void (*feed_fn)(void *, void *, const char *);
typedef void (*destructor_fn)(void *);
typedef void (*event_fn)(int, int64_t, const char *, void *);
typedef int (*load_fn)(void *, const char *, event_fn, void *);

/* The working UxAir ARM ELF stores the low byte of r0 immediately after
 * this overload. Only that byte belongs to the C++ bool result. */
int ux_player_load(load_fn load, void *player, const char *payload, event_fn callback, void *epoch)
{
    return (load(player, payload, callback, epoch) & 0xff) != 0;
}

int ux_feed_packet(feed_fn feed, destructor_fn destroy, void *player,
                   const unsigned char *data, size_t size, uint64_t pts, int stream, int cow,
                   unsigned char output[256])
{
    char payload[160];
    int len = snprintf(payload, sizeof(payload),
        "{\"bufferAddr\":\"%p\",\"bufferSize\":%zu,\"pts\":%llu,\"esData\":%d}",
        (const void *)data, size, (unsigned long long)pts, stream);
    if (len < 0 || (size_t)len >= sizeof(payload)) return -1;
    union {
        const char *legacy;
        struct {
            const char *data;
            size_t length;
            union { char local[16]; size_t capacity; } storage;
        } modern;
    } reply = {0};
    feed(&reply, player, payload);
    const char *status = cow ? reply.legacy : reply.modern.data;
    if (!status) return -1;
    size_t length = cow ? strnlen(status, 256) : reply.modern.length;
    if (length < 256) memcpy(output, status, length);
    if (cow) destroy(&reply);
    else if (status != reply.modern.storage.local) destroy((void *)status);
    return length < 256 ? (int)length : -2;
}
