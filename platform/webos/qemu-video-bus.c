/* QEMU-only Luna and GLib context fixtures. No calls are made to the TV bus. */
#define _GNU_SOURCE
#include <stdatomic.h>
#include <stdbool.h>
#include <stddef.h>
#include <stdlib.h>
#include <string.h>
#include <sys/syscall.h>
#include <unistd.h>

static atomic_int initialized;
int ux_mock_luna_attempted(void) { return atomic_load(&initialized); }

#ifdef UX_QEMU_GLIB
void *g_main_context_new(void) { return &initialized; }
void *g_main_loop_new(void *context, int running) { return !running ? context : NULL; }
int g_main_context_iteration(void *context, int block)
{
    if (context && !block) atomic_store(&initialized, 1);
    return 0;
}
void g_main_loop_unref(void *loop) { (void)loop; }
void g_main_context_unref(void *context) { (void)context; }
int ux_mock_glib_ready(void) { return atomic_load(&initialized); }
#else
bool LSErrorInit(void *error) { return error != NULL; }
void LSErrorFree(void *error) { (void)error; }
bool LSRegister(const char *name, void **handle, void *error)
{
    atomic_store(&initialized, 1);
    if (name || !handle || !error || getenv("UX_TEST_STRICT_CONTEXT")) return false;
    *handle = &initialized;
    return true;
}
bool LSRegisterApplicationService(const char *name, const char *app, void **handle, void *error)
{
    atomic_store(&initialized, 1);
    if (name || !app || strcmp(app, "com.github.depius.uxphotos") || !handle || !error) return false;
    if (getenv("UX_TEST_STRICT_CONTEXT") && getpid() != syscall(SYS_gettid)) return false;
    if (getenv("UX_TEST_LUNA_DENIED")) {
        struct ls_error_prefix { int code; const char *message; };
        struct ls_error_prefix *failure = error;
        failure->code = -1027;
        failure->message = "Invalid permissions for (null)";
        return false;
    }
    *handle = &initialized;
    return true;
}
bool LSGmainAttach(void *handle, void *loop, void *error)
{
    if (!handle || !loop || !error) return false;
    atomic_store(&initialized, 1);
    return true;
}
bool LSUnregister(void *handle, void *error) { return handle && error; }
int ux_mock_luna_ready(void) { return atomic_load(&initialized); }
#endif
