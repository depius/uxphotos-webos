#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <limits.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/prctl.h>
#include <sys/stat.h>
#include <sys/types.h>
#include <sys/utsname.h>
#include <sys/wait.h>
#include <unistd.h>

extern char **environ;
static volatile sig_atomic_t child;
static volatile sig_atomic_t timed_out;

static void forward(int signal_number)
{
    if (signal_number == SIGALRM) timed_out = 1;
    if (child > 0) kill((pid_t)child, signal_number == SIGALRM ? SIGKILL : signal_number);
}

static void marker(const char *message)
{
    dprintf(STDERR_FILENO, "[BOOT] %s\n", message);
}

/* Values are limited to the few environment keys relevant to native launch.
   Keep a malformed value from injecting lines into the report. */
static void field(const char *name, const char *value)
{
    char cleaned[256];
    if (!value) value = "(unset)";
    size_t i = 0;
    for (; i < sizeof cleaned - 1 && value[i]; ++i) {
        unsigned char c = (unsigned char)value[i];
        cleaned[i] = c >= 32 && c < 127 ? (char)c : '?';
    }
    cleaned[i] = 0;
    dprintf(STDERR_FILENO, "[BOOT] %s=%s\n", name, cleaned);
}

static void capture(uid_t owner)
{
    char directory[160];
    const char *context = getenv("APPID");
    const char *app = context && !strcmp(context, "com.github.depius.uxphotos.mediatest")
        ? "com.github.depius.uxphotos.mediatest" : "com.github.depius.uxphotos";
    snprintf(directory, sizeof directory, "/tmp/%s-boot-%lu", app, (unsigned long)owner);
    if (mkdir(directory, 0700) < 0 && errno != EEXIST) return;

    int dir = open(directory, O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC);
    if (dir < 0) return;
    struct stat info;
    if (fstat(dir, &info) != 0 || info.st_uid != owner || (info.st_mode & 0077)) {
        close(dir);
        return;
    }
    if (renameat(dir, "startup.log", dir, "startup.previous.log") != 0 && errno != ENOENT) {
        close(dir);
        return;
    }
    int file = openat(dir, "startup.log", O_WRONLY | O_CREAT | O_EXCL | O_NOFOLLOW | O_CLOEXEC, 0600);
    close(dir);
    if (file < 0) return;
    /* dup2 clears close-on-exec on stdout and stderr so the loader is captured too. */
    if (file <= STDERR_FILENO) {
        int duplicate = fcntl(file, F_DUPFD_CLOEXEC, 3);
        close(file);
        file = duplicate;
    }
    if (file >= 0) {
        (void)dup2(file, STDERR_FILENO);
        (void)dup2(file, STDOUT_FILENO);
        close(file);
    }
}

static int start(char *const argv[])
{
    execve(argv[0], argv, environ);
    dprintf(STDERR_FILENO, "[BOOT] execve failed errno=%d\n", errno);
    return 126;
}

static int supervise(char *const argv[])
{
    /* Only the SSH diagnostic uses a child. Install handlers before the fork
       and block signals until the child PID is published. */
    const int signals[] = { SIGTERM, SIGINT, SIGHUP, SIGQUIT, SIGALRM };
    sigset_t blocked, original;
    sigemptyset(&blocked);
    struct sigaction action = { .sa_handler = forward };
    sigemptyset(&action.sa_mask);
    for (size_t i = 0; i < sizeof signals / sizeof *signals; ++i) {
        sigaddset(&blocked, signals[i]);
        if (sigaction(signals[i], &action, NULL) != 0) return 125;
    }
    if (sigprocmask(SIG_BLOCK, &blocked, &original) != 0) return 125;
    pid_t parent = getpid();
    pid_t pid = fork();
    if (pid < 0) {
        marker("Diagnostic fork failed");
        return 125;
    }
    if (pid == 0) {
        if (prctl(PR_SET_PDEATHSIG, SIGKILL) != 0 || getppid() != parent) _exit(125);
        for (size_t i = 0; i < sizeof signals / sizeof *signals; ++i) signal(signals[i], SIG_DFL);
        if (sigprocmask(SIG_SETMASK, &original, NULL) != 0) _exit(125);
        _exit(start(argv));
    }
    child = pid;
    alarm(20);
    if (sigprocmask(SIG_SETMASK, &original, NULL) != 0) {
        (void)kill(pid, SIGKILL);
    }
    int status;
    pid_t received;
    do {
        received = waitpid(pid, &status, 0);
    } while (received < 0 && errno == EINTR);
    child = 0;
    alarm(0);
    if (received < 0) {
        marker("Diagnostic waitpid failed");
        return 125;
    }
    if (WIFSIGNALED(status)) {
        int cause = WTERMSIG(status);
        dprintf(STDERR_FILENO, "[BOOT] Child terminated by signal %d\n", cause);
        if (timed_out) {
            marker("Diagnostic startup deadline reached");
            return 124;
        }
        return 128 + cause;
    }
    int code = WIFEXITED(status) ? WEXITSTATUS(status) : 125;
    dprintf(STDERR_FILENO, "[BOOT] Child exit status %d\n", code);
    return code;
}

int main(int argc, char **argv)
{
    uid_t owner = geteuid();
    capture(owner);
    marker("Launcher entered");
    struct utsname system;
    if (uname(&system) == 0) {
        dprintf(STDERR_FILENO, "[BOOT] Platform detected kernel=%s machine=%s pid=%ld uid=%lu gid=%lu\n",
                system.release, system.machine, (long)getpid(), (unsigned long)owner,
                (unsigned long)getegid());
    }
    const char *keys[] = { "APPID", "XDG_RUNTIME_DIR", "WAYLAND_DISPLAY", "SDL_VIDEODRIVER", "EGL_PLATFORM" };
    for (size_t i = 0; i < sizeof keys / sizeof *keys; ++i) field(keys[i], getenv(keys[i]));
    const char *preload = getenv("LD_PRELOAD");
    field("LD_PRELOAD", !preload || !*preload ? "unset/empty" :
          strstr(preload, "libSegFault.so") ? "set (libSegFault.so present)" : "set");
    field("LD_LIBRARY_PATH", getenv("LD_LIBRARY_PATH") ? "set" : "unset");
    char cwd[PATH_MAX];
    if (getcwd(cwd, sizeof cwd)) field("cwd", cwd);

    char path[PATH_MAX];
    ssize_t length = readlink("/proc/self/exe", path, sizeof path - 1);
    if (length >= 0 && (size_t)length < sizeof path - 1) {
        path[length] = 0;
    } else if (argc < 1 || !realpath(argv[0], path)) {
        marker("Cannot locate launcher executable");
        return 126;
    }
    field("launcher", path);
    char *filename = strrchr(path, '/');
    const char sibling[] = "uxphotos.bin";
    if (!filename || (size_t)(filename + 1 - path) + sizeof sibling > sizeof path) {
        marker("Cannot resolve native executable path");
        return 126;
    }
    memcpy(filename + 1, sibling, sizeof sibling);
    field("application", path);
    if (access(path, X_OK) != 0) {
        dprintf(STDERR_FILENO, "[BOOT] Native executable unavailable errno=%d\n", errno);
        return 126;
    }
    marker("Application executable located");
    int report = argc >= 2 && strcmp(argv[1], "--supervise-startup") == 0;
    if (report) ++argv;
    argv[0] = path;
    marker(report ? "Starting native application (supervised diagnostics)" :
                    "Starting native application (same process and PID)");
    return report ? supervise(argv) : start(argv);
}
