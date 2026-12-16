/* A QEMU-only firmware stand-in. The first native call raises a fatal signal. */
#include <signal.h>
#include <dlfcn.h>
#include <stdlib.h>
#include <stdbool.h>
#include <string.h>

static int initialized;
static int loaded;
static int bound, windowed, attached;
typedef void (*AcbCallback)(long,long,long,long,long,const char *);
static AcbCallback events;
static long serial;
int ux_mock_acb_ready(void) { return initialized; }
int ux_mock_acb_can_present(void) { return loaded && bound && windowed && attached; }

static int status(const char *name)
{
    const char *mode = getenv("UX_TEST_ACB_MODE");
    if (mode && !strcmp(mode, "zero-sink") && !strcmp(name, "sink")) return 0;
    if (mode && !strcmp(mode, "negative-loaded") && !strcmp(name, "loaded")) return -3;
    return 1;
}

static int completion(long h, long *task, long event)
{
    if (!task || !events) return 0;
    *task = ++serial;
    events(h, *task, event, 1, 0, NULL);
    return 1;
}

long AcbAPI_create(void)
{
#ifdef UX_TEST_HEALTHY
    if (getenv("UX_TEST_STRICT_CONTEXT") && !dlsym(RTLD_DEFAULT, "_ZN17StarfishMediaAPIsC1EPKc")) return 0;
    return 1;
#else
    /* Rust's stack-overflow handler restores the default disposition for a
       non-stack fault. Raise it again to exercise actual fatal-signal exit. */
    raise(SIGSEGV);
    raise(SIGSEGV);
    return 0;
#endif
}
bool AcbAPI_initialize(long h, int t, const char *a, AcbCallback callback)
{ initialized = h && t == 10 && a && callback; events = callback; return initialized; }
int AcbAPI_setState(long h, int a, int b, long *task)
{
    if (!initialized || !h || a != 1 || b < 0 || b > 3) return 0;
    const char *mode = getenv("UX_TEST_PLAYER_MODE");
    if (mode && !strcmp(mode, "b7-preroll")) {
        int (*completed)(void) = dlsym(RTLD_DEFAULT, "ux_mock_preroll_complete");
        if (b == 1 && (!completed || !completed())) return 0;
        if (b == 1 && (!bound || !windowed || !attached)) return -4;
        if (b == 2 && !ux_mock_acb_can_present()) return 0;
    }
    if (b == 0) loaded = 0;
    if (b == 1) loaded = 1;
    if (!completion(h, task, b)) return 0;
    return status(b == 1 ? "loaded" : "state");
}
int AcbAPI_setDisplayWindow(long h, long x, long y, long w, long z, bool display, long *task)
{ windowed = h && bound && x >= 0 && y >= 0 && w > 0 && z > 0 && x+w <= 1920 && y+z <= 1080 && display; return windowed && completion(h,task,10); }
int AcbAPI_setMediaVideoData(long h, const char *data, long *task) { return h && data && task; }
bool AcbAPI_setMediaId(long h, const char *id) { bound = initialized && h && id && !strcmp(id,"qemu-media"); return bound; }
bool AcbAPI_setSinkType(long h, int type) {
    const char *mode = getenv("UX_TEST_ACB_MODE");
    if (!h || !bound || type != 0 || (mode && !strcmp(mode,"detached"))) return 0;
    attached = 1;
    return status("sink");
}
int AcbAPI_finalize(long h) { initialized=bound=windowed=attached=loaded=0; events=NULL; return h != 0; }
void AcbAPI_destroy(long h) { (void)h; }
