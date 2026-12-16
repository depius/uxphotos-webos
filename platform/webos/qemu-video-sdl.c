/* QEMU-only SDL startup contract. This does not create a display surface. */
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>

static int configured;
static int context;

void SDL_SetMainReady(void) { configured = 1; }
int SDL_InitSubSystem(uint32_t flags)
{
    if (flags == 0x10) return 0;
    context = configured && flags == 0x20;
    return context ? 0 : -1;
}
int ux_mock_sdl_context(void) { return context; }

/* The smoke test runs the real menu and event loop. These renderer stubs let
   it run without a compositor and deliberately produce no visible pixels. */
#pragma GCC diagnostic push
#pragma GCC diagnostic ignored "-Wunused-parameter"
typedef struct { int x,y,w,h; } Rect;
typedef struct { uint32_t format; int w,h,refresh; void *driver; } DisplayMode;
typedef struct {
    const char *name;
    uint32_t flags, formats, pixel_formats[16];
    int max_w,max_h;
} RendererInfo;
static int handles;
static uint32_t audio_bytes;
static uint64_t audio_time;
static int audio_paused;

static void drain_audio(void) {
    struct timespec time;
    clock_gettime(CLOCK_MONOTONIC, &time);
    uint64_t now = (uint64_t)time.tv_sec * 1000000 + time.tv_nsec / 1000;
    if (!audio_paused) {
        uint64_t played = (now - audio_time) * 48000 / 1000000 * 4;
        audio_bytes = played >= audio_bytes ? 0 : audio_bytes - (uint32_t)played;
    }
    audio_time = now;
}

uint32_t SDL_OpenAudioDevice(const char *name,int capture,const void *spec,void *obtained,int flags) {
    audio_paused = 1; audio_bytes = 0; drain_audio(); return 1;
}
void SDL_PauseAudioDevice(uint32_t device,int pause) { drain_audio(); audio_paused = pause; }
int SDL_QueueAudio(uint32_t device,const void *samples,uint32_t bytes) {
    if (device != 1 || !samples || bytes % 4) return -1;
    drain_audio(); audio_bytes += bytes; return 0;
}
uint32_t SDL_GetQueuedAudioSize(uint32_t device) { drain_audio(); return audio_bytes; }
void SDL_ClearQueuedAudio(uint32_t device) { audio_bytes = 0; }
void SDL_CloseAudioDevice(uint32_t device) { audio_bytes = 0; audio_paused = 1; }
void SDL_QuitSubSystem(uint32_t flags) {}
int SDL_Init(uint32_t flags) { return SDL_InitSubSystem(flags); }
void SDL_Quit(void) { context=0; }
const char *SDL_GetError(void) { return ""; }
int SDL_SetHint(const char *k,const char *v) { return 1; }
const char *SDL_GetCurrentVideoDriver(void) { return "qemu"; }
void SDL_GetVersion(uint8_t *value) { value[0]=2; value[1]=0; value[2]=4; }
int SDL_GetCurrentDisplayMode(int i,DisplayMode *mode) { *mode=(DisplayMode){0,1920,1080,60,NULL}; return 0; }
int SDL_GL_SetAttribute(int attr,int value) { return 0; }
void *SDL_GL_GetProcAddress(const char *name) { return NULL; }
void *SDL_CreateWindow(const char *name,int x,int y,int w,int h,uint32_t flags) { return &handles; }
void SDL_DestroyWindow(void *window) {}
void *SDL_CreateRenderer(void *window,int driver,uint32_t flags) { return &handles; }
void SDL_DestroyRenderer(void *renderer) {}
int SDL_GetRendererInfo(void *renderer,RendererInfo *info) { *info=(RendererInfo){"qemu",2,0,{0},4096,4096}; return 0; }
int SDL_GetRendererOutputSize(void *renderer,int *w,int *h) { *w=1920; *h=1080; return 0; }
int SDL_RenderSetLogicalSize(void *renderer,int w,int h) { return 0; }
int SDL_RenderSetClipRect(void *renderer,const Rect *box) { return 0; }
int SDL_SetRenderDrawBlendMode(void *renderer,int mode) { return 0; }
int SDL_SetRenderDrawColor(void *renderer,uint8_t r,uint8_t g,uint8_t b,uint8_t a) { return 0; }
int SDL_RenderFillRect(void *renderer,const Rect *box) { return 0; }
int SDL_RenderDrawLine(void *renderer,int a,int b,int c,int d) { return 0; }
int SDL_RenderClear(void *renderer) { return 0; }
void SDL_RenderPresent(void *renderer) {}
void *SDL_CreateTexture(void *renderer,uint32_t format,int mode,int w,int h) { return &handles; }
int SDL_UpdateTexture(void *texture,const Rect *box,const void *pixels,int pitch) { return 0; }
void SDL_DestroyTexture(void *texture) {}
int SDL_SetTextureBlendMode(void *texture,int mode) { return 0; }
int SDL_SetTextureAlphaMod(void *texture,uint8_t level) { return 0; }
int SDL_SetTextureColorMod(void *texture,uint8_t r,uint8_t g,uint8_t b) { return 0; }
int SDL_RenderCopy(void *r,void *t,const Rect *src,const Rect *dst) { return 0; }
int SDL_RenderCopyEx(void *r,void *t,const Rect *src,const Rect *dst,double angle,const void *center,uint32_t flip) { return 0; }
int SDL_SetRenderTarget(void *renderer,void *texture) { return 0; }
int SDL_RenderReadPixels(void *r,const Rect *box,uint32_t f,void *pixels,int pitch) { return -1; }
int SDL_ShowCursor(int visible) { return visible; }
void SDL_EnableScreenSaver(void) {}
void SDL_StartTextInput(void) {}
void SDL_StopTextInput(void) {}
int SDL_SetWindowFullscreen(void *window,uint32_t flags) { return 0; }
int SDL_PollEvent(void *record) { return 0; }
int SDL_WaitEventTimeout(int *record,int timeout)
{
    static int tick;
    usleep((unsigned int)timeout * 1000);
    if (!getenv("UX_TEST_MEDIA_MENU")) return 0;
    memset(record,0,128);
    ++tick;
    if (tick==1) {
        record[0]=0x402; record[5]=220; record[6]=345;
        return 1;
    }
    if (tick==95) {
        record[0]=0x402; record[5]=220; record[6]=726;
        return 1;
    }
    record[0]=0x300;
    switch(tick) {
        case 23: case 55: case 87: case 117: case 126: record[5]=482; return 1;
        case 31: case 63: record[5]=81; return 1;
        case 32: record[6]=13; return 1;
        case 64: record[5]=40; return 1;
        default: return 0;
    }
}
#pragma GCC diagnostic pop

#ifdef UX_TEST_MODERN
static int exported;
const char *SDL_webOSCreateExportedWindow(int type)
{
    if (!context || type != 0 || exported) return 0;
    exported = 1;
    return "uxphotos-exported";
}
int ux_mock_exported_ready(void) { return exported; }
int SDL_webOSSetExportedWindow(const char *id, int *src, int *dst)
{
    return exported && !strcmp(id, "uxphotos-exported") && src[2] > 0 && dst[2] > 0 ? 0 : -1;
}
void SDL_webOSDestroyExportedWindow(const char *id)
{
    if (!strcmp(id, "uxphotos-exported")) exported = 0;
}
#endif
