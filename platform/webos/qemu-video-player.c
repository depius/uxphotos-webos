/* QEMU-only Starfish C++ ABI fixture. No decoding takes place here. */
#include <stdbool.h>
#include <dlfcn.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

typedef void (*event_callback)(int, int64_t, const char *, void *);
struct player {
    event_callback event;
    void *context;
    bool video, pcm, paused;
    bool registered;
    bool audio;
    bool requested, frame, vp9, preroll, completed, early_play, hevc, backed_off;
    bool second_tick;
};
static bool preroll_complete;
int ux_mock_preroll_complete(void) { return preroll_complete; }

void construct(struct player *, const char *) __asm__("_ZN17StarfishMediaAPIsC1EPKc");
void destruct(struct player *) __asm__("_ZN17StarfishMediaAPIsD1Ev");
void player_delete(void *) __asm__("_ZdlPv");
void *player_new(unsigned int bytes) __asm__("_Znwj");
bool foreground(struct player *) __asm__("_ZN17StarfishMediaAPIs16notifyForegroundEv");
const char *media_id(struct player *) __asm__("_ZN17StarfishMediaAPIs10getMediaIDEv");
int load(struct player *, const char *, event_callback, void *)
    __asm__("_ZN17StarfishMediaAPIs4LoadEPKcPFvixS1_PvES2_");
#ifdef UX_TEST_MODERN
void feed(char **, struct player *, const char *) __asm__("_ZN17StarfishMediaAPIs4FeedB5cxx11EPKc");
#else
void feed(char **, struct player *, const char *) __asm__("_ZN17StarfishMediaAPIs4FeedEPKc");
#endif
void drop_cow(void *) __asm__("_ZNSsD1Ev");
bool play(struct player *) __asm__("_ZN17StarfishMediaAPIs4PlayEv");
bool pause_player(struct player *) __asm__("_ZN17StarfishMediaAPIs5PauseEv");
bool seek(struct player *, const char *) __asm__("_ZN17StarfishMediaAPIs4SeekEPKc");
bool eos(struct player *) __asm__("_ZN17StarfishMediaAPIs7pushEOSEv");
bool unload(struct player *) __asm__("_ZN17StarfishMediaAPIs6UnloadEv");
int loaded(struct player *) __asm__("_ZN17StarfishMediaAPIs15isLoadCompletedEv");

void *player_new(unsigned int bytes) { return bytes >= sizeof(struct player) ? malloc(bytes) : NULL; }
void destruct(struct player *p) { if (!p) abort(); }
void player_delete(void *p) { free(p); }
void construct(struct player *p, const char *config)
{
    const char *mode = getenv("UX_TEST_PLAYER_MODE");
    if (mode && !strcmp(mode, "exit-zero")) exit(0);
    if (mode && !strcmp(mode, "exit-nonzero")) exit(37);
    if (getenv("UX_TEST_STRICT_CONTEXT")) {
        int (*sdl)(void) = dlsym(RTLD_DEFAULT, "ux_mock_sdl_context");
#ifdef UX_TEST_MODERN
        int (*plane)(void) = dlsym(RTLD_DEFAULT, "ux_mock_exported_ready");
#else
        int (*plane)(void) = dlsym(RTLD_DEFAULT, "ux_mock_acb_ready");
#endif
        int (*luna)(void) = dlsym(RTLD_DEFAULT, "ux_mock_luna_attempted");
        if (!p || config || !sdl || !sdl() || !plane || !plane() || (luna && luna())) exit(38);
    }
    memset(p, 0, sizeof(*p));
    p->registered = !(mode && !strcmp(mode, "no-service"));
}
bool foreground(struct player *p) { return p != NULL; }
const char *media_id(struct player *p) { return p && p->registered ? "qemu-media" : NULL; }
int load(struct player *p, const char *payload, event_callback event, void *context)
{
    const char *mode = getenv("UX_TEST_PLAYER_MODE");
    if (mode && !strcmp(mode, "load-refused")) return 0x100;
    if (!strstr(payload, "BUFFERSTREAM")) return false;
#ifdef UX_TEST_MODERN
    if (!strstr(payload, "\"windowId\":\"uxphotos-exported\"")) return false;
#endif
    p->vp9 = strstr(payload, "VP9") != NULL;
    p->hevc = strstr(payload, "H265") != NULL;
    p->preroll = mode && !strcmp(mode, "b7-preroll");
    preroll_complete = false;
    if (!strstr(payload, "H264") && !strstr(payload, "H265") && !p->vp9) return false;
#ifndef UX_TEST_MODERN
    if (!strstr(payload, "\"videoFpsScale\":1,") || !strstr(payload, "\"maximum\":2097152")) return false;
#endif
    p->audio = strstr(payload, "PCM") != NULL;
    p->event = event;
    p->context = context;
    if (mode && !strcmp(mode, "rotation-fixture"))
        event(4, 0, "{\"context\":\"fixture\",\"video\":{\"rotation\":0,\"width\":1280,\"height\":720}}", context);
    event(0x4a, 7, NULL, context);
    if (p->preroll) {
        event(0x0d, 1, NULL, context);
        const int setup[] = {0x0e, 0x05, 0x0f, 0x08, 0x11};
        for (size_t i = 0; i < sizeof(setup) / sizeof(*setup); ++i) event(setup[i], 0, NULL, context);
    } else if (mode && !strcmp(mode, "async-load-event")) {
        void (*defer)(event_callback, void *) = dlsym(RTLD_DEFAULT, "ux_mock_glib_defer");
        if (!defer) return false;
        defer(event, context);
    } else if (!mode || (strcmp(mode, "missing-load-event") && strcmp(mode, "query-load"))) {
        event(0x16, 0, NULL, context);
    }
    return 0x101;
}
int loaded(struct player *p)
{
    const char *mode = getenv("UX_TEST_PLAYER_MODE");
    return p->event && mode && !strcmp(mode, "query-load") ? 0x101 : 0x100;
}
void feed(char **result, struct player *p, const char *payload)
{
#ifdef UX_TEST_MODERN
    *result = (char *)(result + 2);
    #define REPLY(value) do { \
        size_t reply_length = strlen(value); \
        if (reply_length >= 16) { \
            *result = malloc(reply_length + 1); \
            if (!*result) abort(); \
        } \
        memcpy(result + 1, &reply_length, sizeof(reply_length)); \
        strcpy(*result, value); \
    } while (0)
#else
    #define REPLY(value) (*result = value)
#endif
    REPLY("Error");
    const char *mode = getenv("UX_TEST_PLAYER_MODE");
    if (!p->requested && !p->preroll && (!mode || strcmp(mode, "missing-load-event"))) return;
    if (mode && !strcmp(mode, "reject-feed")) {
        REPLY("BufferFull");
        return;
    }
    unsigned long address = 0, length = 0;
    if (sscanf(payload, "{\"bufferAddr\":\"%lx\",\"bufferSize\":%lu", &address, &length) != 2
        || !address || length < 8) return;
    const unsigned char *bytes = (const unsigned char *)address;
    if (strstr(payload, "\"esData\":1") && (p->vp9 ? (bytes[0] & 0xc0) == 0x80 : !memcmp(bytes, "\0\0\0\1", 4))) {
        if (p->preroll && !p->video) {
            unsigned params = 0;
            bool key = false;
            for (size_t i = 0; i + 4 < length; ++i) {
                if (memcmp(bytes + i, "\0\0\0\1", 4)) continue;
                unsigned nal = p->hevc ? (bytes[i+4] >> 1) & 63 : bytes[i+4] & 31;
                if (p->hevc && nal >= 32 && nal <= 34) params |= 1u << (nal-32);
                if (!p->hevc && (nal == 7 || nal == 8)) params |= 1u << (nal-7);
                if (p->hevc ? nal >= 16 && nal <= 21 : nal == 5) key = true;
            }
            if (!key || params != (p->hevc ? 7u : 3u)) return;
            if (!p->backed_off) {
                p->backed_off = true;
                REPLY("BufferFull");
                return;
            }
        }
        p->video = true;
    }
    else if (strstr(payload, "\"esData\":2") && !(length % 4)) p->pcm = true;
    else return;
#ifdef UX_TEST_MODERN
    REPLY("native feed status Ok");
#else
    REPLY(p->preroll ? "status Ok" : "Ok");
#endif
    if (p->preroll) {
        if (p->early_play && !p->completed && p->video && (!p->audio || p->pcm)) {
            p->completed = true;
            preroll_complete = true;
            p->event(0x16, 0, NULL, p->context);
        }
        return;
    }
    if (!p->frame && p->video && (!p->audio || p->pcm)
        && (!mode || strcmp(mode, "missing-first-frame"))) {
        p->frame = true;
        p->event(mode && !strcmp(mode, "decoder-error") ? 0x13 : 0, 0, NULL, p->context);
    } else if (p->frame && !p->second_tick && mode && !strcmp(mode, "rotation-fixture")) {
        p->second_tick = true;
        p->event(0, 200, NULL, p->context);
    }
    #undef REPLY
}
void drop_cow(void *value) { (void)value; }
bool play(struct player *p)
{
    p->requested = true;
    p->paused = false;
    if (p->preroll && !p->completed) {
        if (!p->video && !p->pcm) return false;
        p->early_play = true;
        return true;
    }
#ifndef UX_TEST_MODERN
    if (p->preroll) {
        int (*present)(void) = dlsym(RTLD_DEFAULT, "ux_mock_acb_can_present");
        if (!present || !present()) return false;
    }
#endif
    p->event(0x1a, 0, NULL, p->context);
    if (p->preroll && !p->frame) {
        p->frame = true;
        p->event(0, 0, NULL, p->context);
    }
    return true;
}
bool pause_player(struct player *p) { p->paused = true; return true; }
bool seek(struct player *p, const char *target) { return p->paused && target && *target; }
bool eos(struct player *p) {
    bool accepted = p->video && (!p->audio || p->pcm);
    const char *mode = getenv("UX_TEST_PLAYER_MODE");
    if (accepted && mode && !strcmp(mode, "rotation-fixture"))
        p->event(0x1c, 0, NULL, p->context);
    return accepted;
}
bool unload(struct player *p) { p->event(0x17, 0, NULL, p->context); return true; }
