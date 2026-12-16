/* One private relay between the packaged app and its DB8 owner. LS2 only wakes it. */
#define _GNU_SOURCE
#include "storage-identity.h"
#include <errno.h>
#include <fcntl.h>
#include <limits.h>
#include <poll.h>
#include <signal.h>
#include <stddef.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/file.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/un.h>
#include <time.h>
#include <unistd.h>

#define LIMIT (256 * 1024)

static int report(const char *stage)
{
    fprintf(stderr, "%s\n", stage);
    return 1;
}

static int authenticate(int client, int expected)
{
    struct ucred peer;
    socklen_t len = sizeof peer;
    if (getsockopt(client, SOL_SOCKET, SO_PEERCRED, &peer, &len) || len != sizeof peer ||
        peer.uid != geteuid() || peer.pid <= 0) return 0;
    int executable = ux_storage_open_peer(peer.pid);
    if (executable < 0) return 0;
    int valid = ux_storage_same_file(executable, expected);
    close(executable);
    return valid;
}

static long long now_ms(void)
{
    struct timespec time;
    if (clock_gettime(CLOCK_MONOTONIC, &time)) return -1;
    return (long long)time.tv_sec * 1000 + time.tv_nsec / 1000000;
}

static int wait_fd(int fd, short events, long long deadline)
{
    struct pollfd item = {fd, events, 0};
    for (;;) {
        long long now = now_ms();
        if (now < 0 || now >= deadline) return 0;
        int result = poll(&item, 1, (int)(deadline - now));
        if (result < 0 && errno == EINTR) continue;
        return result > 0 && (item.revents & events);
    }
}

static int transfer(int from, int to, long long deadline)
{
    char buf[4096];
    size_t total = 0;
    while (wait_fd(from, POLLIN, deadline)) {
        ssize_t size = read(from, buf, sizeof buf);
        if (size <= 0) return 0;
        total += (size_t)size;
        if (total > LIMIT) return 0;
        char *end = memchr(buf, '\n', (size_t)size);
        if (end && end != buf + size - 1) return 0;
        for (ssize_t offset = 0; offset < size;) {
            if (!wait_fd(to, POLLOUT, deadline)) return 0;
            ssize_t sent = write(to, buf + offset, (size_t)(size - offset));
            if (sent < 0 && (errno == EAGAIN || errno == EINTR)) continue;
            if (sent <= 0) return 0;
            offset += sent;
        }
        if (end) return 1;
    }
    return 0;
}

int main(void)
{
    if (geteuid() == 0 || getuid() != geteuid()) return report("helper-uid");
    umask(077);
    signal(SIGPIPE, SIG_IGN);
    char self[PATH_MAX];
    ssize_t n = readlink("/proc/self/exe", self, sizeof self - 1);
    if (n <= 0) return report("helper-executable-procfs");
    self[n] = 0;
    char *file = strrchr(self, '/');
    if (!file || strcmp(file, "/uxphotos-storage-relay"))
        return report("helper-executable-protection");
    int relay = ux_storage_open_executable(self);
    int running = ux_storage_open_peer(getpid());
    if (relay < 0 || running < 0 || !ux_storage_same_file(relay, running))
        return report("helper-executable-protection");
    close(relay);
    close(running);
    strcpy(file, "/uxphotos.bin");
    int app = ux_storage_open_executable(self);
    if (app < 0) return report("application-executable-protection");
    int media_test = strstr(self, "/com.github.depius.uxphotos.mediatest/") != NULL;
    if (!media_test && !strstr(self, "/com.github.depius.uxphotos/")) return report("helper-package");

    char directory[80];
    snprintf(directory, sizeof directory, "/tmp/uxphotos-%s-%lu", media_test ? "fixture" : "store", (unsigned long)geteuid());
    struct stat temp, opened;
    if (lstat("/tmp", &temp) || !S_ISDIR(temp.st_mode) || temp.st_uid != 0 ||
        ((temp.st_mode & 0022) && !(temp.st_mode & S_ISVTX))) return report("temporary-parent");
    if (mkdir(directory, 0700) && errno != EEXIST) return report("socket-directory-create");
    int anchor = open(directory, O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC);
    if (anchor < 0 || fstat(anchor, &opened) || opened.st_uid != geteuid() ||
        (opened.st_mode & 0777) != 0700 || flock(anchor, LOCK_EX | LOCK_NB)) return report("socket-directory-protection");
    struct sockaddr_un address = {.sun_family = AF_UNIX};
    snprintf(address.sun_path, sizeof address.sun_path, "/proc/self/fd/%d/socket", anchor);
    struct stat stale;
    if (fstatat(anchor, "socket", &stale, AT_SYMLINK_NOFOLLOW) == 0 &&
        (!S_ISSOCK(stale.st_mode) || stale.st_uid != geteuid() || unlinkat(anchor, "socket", 0))) return report("stale-socket");
    int listener = socket(AF_UNIX, SOCK_STREAM | SOCK_CLOEXEC | SOCK_NONBLOCK, 0);
    if (listener < 0 || bind(listener, (struct sockaddr *)&address, sizeof address) ||
        fchmodat(anchor, "socket", 0600, 0) || listen(listener, 4)) return report("socket-listener");
    if (fcntl(STDIN_FILENO, F_SETFL, O_NONBLOCK) || fcntl(STDOUT_FILENO, F_SETFL, O_NONBLOCK)) return report("helper-pipes");
    (void)report("listening");
    long long deadline = now_ms() + 8000;
    while (wait_fd(listener, POLLIN, deadline)) {
        int client = accept4(listener, NULL, NULL, SOCK_CLOEXEC | SOCK_NONBLOCK);
        if (client < 0) break;
        if (!authenticate(client, app)) {
            (void)report("application-peer-credentials-or-executable");
            close(client);
            continue;
        }
        long long request_deadline = now_ms() + 6500;
        int complete = transfer(client, STDOUT_FILENO, request_deadline) &&
            transfer(STDIN_FILENO, client, request_deadline);
        close(client);
        if (!complete) break;
        deadline = now_ms() + 8000;
    }
    unlinkat(anchor, "socket", 0);
    return 0;
}
