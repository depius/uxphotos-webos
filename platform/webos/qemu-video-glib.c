/* Delivers a deferred firmware callback only when the default context is iterated. */
#include <stddef.h>
#include <stdint.h>

typedef void (*event_callback)(int, int64_t, const char *, void *);
static event_callback pending;
static void *cookie;

void ux_mock_glib_defer(event_callback callback, void *context)
{
    pending = callback;
    cookie = context;
}

int g_main_context_iteration(void *context, int block)
{
    event_callback callback = pending;
    if (context || block || !callback) return 0;
    pending = NULL;
    callback(0x16, 0, NULL, cookie);
    return 1;
}
