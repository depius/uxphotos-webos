#define _GNU_SOURCE
#include "storage-identity.h"
#include <errno.h>
#include <fcntl.h>
#include <arpa/inet.h>
#include <net/if.h>
#include <poll.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <grp.h>
#include <sys/mount.h>
#include <sys/ioctl.h>
#include <sys/reboot.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/un.h>
#include <sys/wait.h>
#include <unistd.h>

static void run_as(const char *name, char *const args[], int uid)
{
    printf("[GUEST] %s started\n", name);
    fflush(stdout);
    pid_t pid = fork();
    if (pid == 0) {
        if (uid && (setgroups(0, NULL) || setgid(uid) || setuid(uid))) {
            perror("setuid");
            _exit(125);
        }
        execv(args[0], args);
        perror("execv");
        _exit(126);
    }
    int status;
    if (pid < 0 || waitpid(pid, &status, 0) != pid) {
        printf("[GUEST] %s wait failed\n", name);
    } else if (WIFSIGNALED(status)) {
        printf("[GUEST] %s signal=%d\n", name, WTERMSIG(status));
    } else if (WIFEXITED(status)) {
        printf("[GUEST] %s exit=%d\n", name, WEXITSTATUS(status));
    }
    fflush(stdout);
}

static void run(const char *name, char *const args[])
{
    run_as(name, args, 0);
}

static void collect_log(const char *path)
{
    printf("[GUEST] collected %s\n", path);
    fflush(stdout);
    int fd = open(path, O_RDONLY);
    if (fd < 0) return;
    char chunk[512];
    ssize_t n;
    while ((n = read(fd, chunk, sizeof chunk)) > 0) (void)write(1, chunk, (size_t)n);
    close(fd);
}

static int child_ok(pid_t child)
{
    int status;
    return child > 0 && waitpid(child, &status, 0) == child &&
        WIFEXITED(status) && WEXITSTATUS(status) == 0;
}

static int rename_as_application(const char *from, const char *to, int should_rename)
{
    pid_t child = fork();
    if (child == 0) {
        if (setgroups(0, NULL) || setgid(1234) || setuid(1234)) _exit(1);
        int result = rename(from, to);
        _exit(should_rename ? result != 0 : result == 0 || (errno != EACCES && errno != EPERM));
    }
    return child_ok(child);
}

static void check_storage_identity(void)
{
    const char *parent = "/tmp/uxphotos-identity";
    const char *tree = "/tmp/uxphotos-identity/tree";
    const char *moved = "/tmp/uxphotos-identity/moved";
    const char *program = "/tmp/uxphotos-identity/tree/probe";
    const char *copy = "/tmp/uxphotos-identity/moved/probe";
    const char *link = "/tmp/uxphotos-identity/link";
    int ok = 0;
    if (mkdir(parent, 0755) || mkdir(tree, 0755)) goto done;
    int file = open(program, O_CREAT | O_EXCL | O_WRONLY, 0755);
    if (file < 0) goto done;
    close(file);
    if (chmod(parent, 0777)) goto done;
    const char *operation;
    int candidate = ux_storage_open_executable_diagnostic(program, &operation);
    if (candidate >= 0 || errno != EACCES || strcmp(operation, "replaceable parent policy") ||
        !rename_as_application(tree, moved, 1)) goto done;
    if (rename(moved, tree) || chmod(parent, 01777) ||
        !rename_as_application(tree, moved, 0) || symlink(program, link)) goto done;
    if (ux_storage_open_executable_diagnostic(copy, &operation) >= 0 || errno != ENOENT ||
        strcmp(operation, "openat path component")) goto done;
    int pinned = ux_storage_open_executable(program);
    if (pinned < 0 || ux_storage_open_executable(link) >= 0 || rename(tree, moved)) goto done;
    if (mkdir(tree, 0755)) goto done;
    file = open(program, O_CREAT | O_EXCL | O_WRONLY, 0755);
    if (file < 0) goto done;
    close(file);
    int replacement = ux_storage_open_executable(program);
    int original = ux_storage_open_executable(copy);
    ok = original >= 0 && replacement >= 0 &&
        ux_storage_same_file(pinned, original) && !ux_storage_same_file(pinned, replacement);
    close(pinned);
    close(original);
    close(replacement);
done:
    printf("[GUEST] storage executable inode and ancestor protection exit=%d\n", !ok);
    fflush(stdout);
}

static void check_storage_relay(void)
{
    const char *relay = "/app/com.github.depius.uxphotos.mediatest/uxphotos-storage-relay";
    const char *app = "/app/com.github.depius.uxphotos.mediatest/uxphotos.bin";
    const char *socket_path = "/tmp/uxphotos-fixture-1234/socket";
    if (access(relay, X_OK) != 0) return;
    int requests[2], responses[2], ok = 0;
    if (pipe2(requests, O_CLOEXEC) || pipe2(responses, O_CLOEXEC)) goto done;
    pid_t helper = fork();
    if (helper == 0) {
        if (dup2(responses[0], 0) < 0 || dup2(requests[1], 1) < 0 ||
            setgroups(0, NULL) || setgid(1234) || setuid(1234)) _exit(1);
        execl(relay, relay, (char *)NULL);
        _exit(1);
    }
    close(requests[1]);
    close(responses[0]);
    if (helper < 0) goto done;
    for (int i = 0; i < 250 && access(socket_path, F_OK) != 0; i++) usleep(10000);
    if (access(socket_path, F_OK) != 0) goto stop;

    // Sharing a GID does not grant another UID access to the private socket.
    pid_t separate = fork();
    if (separate == 0) {
        alarm(3);
        if (setgroups(0, NULL) || setgid(1234) || setuid(1235)) _exit(1);
        int fd = socket(AF_UNIX, SOCK_STREAM, 0);
        struct sockaddr_un address = {.sun_family = AF_UNIX};
        snprintf(address.sun_path, sizeof address.sun_path, "%s", socket_path);
        _exit(fd >= 0 && connect(fd, (struct sockaddr *)&address, sizeof address) < 0 && errno == EACCES ? 0 : 1);
    }
    if (!child_ok(separate)) goto stop;

    // Same UID is insufficient: this process is not the installed app executable.
    pid_t other = fork();
    if (other == 0) {
        alarm(3);
        if (setgroups(0, NULL) || setgid(1234) || setuid(1234)) _exit(1);
        int fd = socket(AF_UNIX, SOCK_STREAM, 0);
        struct sockaddr_un address = {.sun_family = AF_UNIX};
        snprintf(address.sun_path, sizeof address.sun_path, "%s", socket_path);
        if (fd < 0 || connect(fd, (struct sockaddr *)&address, sizeof address)) _exit(1);
        char byte;
        _exit(read(fd, &byte, 1) == 0 ? 0 : 1);
    }
    if (!child_ok(other)) goto stop;
    struct pollfd incoming = {requests[0], POLLIN, 0};
    if (poll(&incoming, 1, 0) != 0) goto stop;

    pid_t trusted = fork();
    if (trusted == 0) {
        alarm(10);
        if (setgroups(0, NULL) || setgid(1234) || setuid(1234)) _exit(1);
        execl(app, app, "--startup-probe", "storage-relay", "--state-dir", "/tmp/relay-app", (char *)NULL);
        _exit(1);
    }
    char request[64] = {0};
    static const char reply[] = "{\"ok\":true,\"stage\":\"protected\",\"fixture\":true}\n";
    size_t count = 0;
    while (count < sizeof request - 1 && poll(&incoming, 1, 5000) == 1) {
        ssize_t n = read(requests[0], request + count, sizeof request - 1 - count);
        if (n <= 0) break;
        count += (size_t)n;
        if (request[count - 1] == '\n') break;
    }
    if (!strcmp(request, "{\"op\":\"probe\"}\n") &&
        write(responses[1], reply, sizeof reply - 1) == (ssize_t)(sizeof reply - 1))
        ok = child_ok(trusted);
    else if (trusted > 0) {
        kill(trusted, SIGKILL);
        (void)child_ok(trusted);
    }
stop:
    kill(helper, SIGTERM);
    (void)child_ok(helper);
    close(requests[0]);
    close(responses[1]);
done:
    printf("[GUEST] authenticated storage relay exit=%d\n", !ok);
    fflush(stdout);
}

int main(void)
{
    const char *logs[] = { "/tmp/com.github.depius.uxphotos-boot-0/startup.previous.log",
                           "/tmp/com.github.depius.uxphotos-boot-0/startup.log" };
    mount("proc", "/proc", "proc", 0, NULL);
    int socket_fd = socket(AF_INET, SOCK_DGRAM, 0);
    struct ifreq loopback = { .ifr_name = "lo" };
    if (socket_fd < 0 || ioctl(socket_fd, SIOCGIFFLAGS, &loopback) < 0) {
        perror("loopback flags");
    } else {
        loopback.ifr_flags |= IFF_UP;
        if (ioctl(socket_fd, SIOCSIFFLAGS, &loopback) < 0) perror("loopback up");
    }
    if (socket_fd >= 0 && access("/app/uxphotos-engineering", X_OK) == 0) {
        struct ifreq alias = { .ifr_name = "lo:1" };
        struct sockaddr_in address = { .sin_family = AF_INET };
        if (inet_pton(AF_INET, "10.77.0.1", &address.sin_addr) == 1) {
            memcpy(&alias.ifr_addr, &address, sizeof address);
            if (ioctl(socket_fd, SIOCSIFADDR, &alias) < 0) perror("TLS fixture loopback alias");
        }
    }
    if (socket_fd >= 0) close(socket_fd);
    setenv("LD_LIBRARY_PATH", "/lib/arm-linux-gnueabi", 1);
    chmod("/tmp", 01777);
    check_storage_identity();
    check_storage_relay();
    char *loader[] = {"/lib/arm-linux-gnueabi/libc.so.6", NULL};
    char *old[] = {"/app/uxphotos-1.0.0", NULL};
    char *c[] = {"/app/probe-c", NULL};
    char *pie[] = {"/app/probe-c-pie", NULL};
    char *rust[] = {"/app/probe-rust", NULL};
    char *exec[] = {"/app/uxphotos", "--startup-probe", "headless", "--state-dir", "/tmp/state", NULL};
    char *direct[] = {"/app/uxphotos.bin", "--startup-probe", "headless", "--state-dir", "/tmp/state", NULL};
    char *supervised[] = {"/app/uxphotos", "--supervise-startup", "--startup-probe",
                          "headless", "--state-dir", "/tmp/state", NULL};
    char *video[] = {"/app/uxphotos", "--startup-probe", "video-isolation",
                     "--state-dir", "/tmp/state", NULL};
    char *feed[] = {"/app/uxphotos", "--startup-probe", "video-feed",
                    "--state-dir", "/tmp/state", NULL};
    char *benchmark[] = {"/app/uxphotos", "--panorama-benchmark", NULL};
    char *recovery[] = {"/app/uxphotos.bin", "--startup-probe", "media-recovery", "--state-dir", "/media/developer/uxphotos-qemu-media-check", NULL};
    char *engineering = "/app/uxphotos-engineering";
    if (access(engineering, X_OK) == 0) {
        video[0] = engineering;
        feed[0] = engineering;
        recovery[0] = engineering;
    } else {
        engineering = direct[0];
    }
    run("loader", loader);
    if (access(old[0], X_OK) == 0) run("1.0.0 release", old);
    run("C ET_EXEC", c);
    run("C PIE with adjacent relocations", pie);
    run("minimal Rust/dlopen", rust);
    run("same-PID launcher and full Rust app", exec);
    run("direct manifest native payload", direct);
    run("supervised launcher and full Rust app", supervised);
    for (size_t i = 0; i < sizeof logs / sizeof *logs; ++i) collect_log(logs[i]);
    if (access("/app/uxphotos-engineering", X_OK) == 0) {
        char *storage[] = {engineering, "--startup-probe", "login-storage", "--state-dir", "/media/developer/uxphotos-qemu-auth-check", NULL};
        run("protected login storage", storage);
        char *tls[] = {engineering, "--startup-probe", "nas-tls", "--state-dir", "/tmp/nas-tls", NULL};
        run("Private HTTPS certificate workflow", tls);
        const char *permissions = "/media/developer/uxphotos-qemu-permissions";
        mkdir(permissions, 0777);
        chmod(permissions, 0777);
        mkdir("/media/developer/uxphotos-qemu-permissions/wrong-owner", 0700);
        mkdir("/media/developer/uxphotos-qemu-permissions/wrong-mode", 0755);
        chown("/media/developer/uxphotos-qemu-permissions/wrong-mode", 1234, 1234);
        mkdir("/media/developer/uxphotos-qemu-permissions/inaccessible", 0555);
        mkdir("/media/developer/uxphotos-qemu-permissions/readonly", 0755);
        mkdir("/media/developer/uxphotos-qemu-permissions/reboot", 0700);
        mkdir("/media/developer/uxphotos-qemu-permissions/reboot/logs", 0700);
        mkdir("/media/developer/uxphotos-qemu-permissions/reboot/thumbnails", 0700);
        chown("/media/developer/uxphotos-qemu-permissions/reboot/logs", 1234, 1234);
        chown("/media/developer/uxphotos-qemu-permissions/reboot/thumbnails", 1234, 1234);
        chown("/media/developer/uxphotos-qemu-permissions/reboot", 1234, 1234);
        int foreign = open("/media/developer/uxphotos-qemu-permissions/reboot/logs/media.log", O_CREAT | O_WRONLY, 0600);
        if (foreign >= 0) close(foreign);
        int marker = open("/media/developer/uxphotos-qemu-permissions/fixture", O_CREAT | O_WRONLY, 0644);
        if (marker >= 0) close(marker);
        if (mount("tmpfs", "/media/developer/uxphotos-qemu-permissions/readonly", "tmpfs", MS_RDONLY, "mode=0777")) {
            perror("mount readonly storage fixture");
        }
        char *capabilities[] = {engineering, "--startup-probe", "storage-capabilities", "--state-dir",
                                "/media/developer/uxphotos-qemu-permissions/runtime", NULL};
        run_as("unprivileged private storage capability", capabilities, 1234);
    }
    collect_log(logs[1]);
    run("video with missing firmware libraries", video);
    collect_log(logs[1]);
    setenv("LD_LIBRARY_PATH", "/fixtures:/lib/arm-linux-gnueabi", 1);
    run("video native fault isolation", video);
    collect_log(logs[1]);
    setenv("LD_LIBRARY_PATH", "/incomplete:/lib/arm-linux-gnueabi", 1);
    run("video with missing Starfish symbols", video);
    setenv("LD_LIBRARY_PATH", "/playback:/lib/arm-linux-gnueabi", 1);
    setenv("APPID", "com.github.depius.uxphotos", 1);
    setenv("UX_TEST_STRICT_CONTEXT", "1", 1);
    setenv("UX_TEST_PLAYER_MODE", "exit-zero", 1);
    run("video constructor exit zero", video);
    run("managed media constructor exit zero", recovery);
    unsetenv("UX_TEST_PLAYER_MODE");
    run("managed media recovery after constructor exit", recovery);
    setenv("UX_TEST_PLAYER_MODE", "exit-nonzero", 1);
    run("video constructor exit nonzero", video);
    setenv("UX_TEST_PLAYER_MODE", "no-service", 1);
    run("video missing media registration", video);
    setenv("UX_TEST_PLAYER_MODE", "load-refused", 1);
    run("video Load low byte rejected", video);
    setenv("UX_TEST_PLAYER_MODE", "missing-load-event", 1);
    run("video Load completion timeout", video);
    setenv("UX_TEST_PLAYER_MODE", "reject-feed", 1);
    run("video initial Feed timeout", video);
    setenv("UX_TEST_PLAYER_MODE", "missing-first-frame", 1);
    run("video first frame timeout", video);
    setenv("UX_TEST_PLAYER_MODE", "decoder-error", 1);
    run("video native decoder error", video);
    unsetenv("UX_TEST_PLAYER_MODE");
    setenv("LD_PRELOAD", "/playback/libluna-service2.so.3", 1);
    setenv("UX_TEST_LUNA_DENIED", "1", 1);
    run("video BUFFERSTREAM fixture", feed);
    char *avi[] = {engineering, "--startup-probe", "avi-feed",
                   "--state-dir", "/tmp/state", NULL};
    run("native AVC and PCM AVI fixture",avi);
    setenv("UX_TEST_PLAYER_MODE", "b7-preroll", 1);
    char *pre_preroll[] = {"/app/uxphotos-1.0.7", "--startup-probe", "video-feed",
                           "--state-dir", "/tmp/state", NULL};
    if (access(pre_preroll[0], X_OK) == 0) run("1.0.7 strict preroll baseline", pre_preroll);
    char *pre_feed[] = {"/app/uxphotos-1.0.8", "--startup-probe", "video-feed",
                       "--state-dir", "/tmp/state", NULL};
    if (access(pre_feed[0], X_OK) == 0) run("1.0.8 wrapped Feed baseline", pre_feed);
    run("B7 strict prerelease preroll lifecycle", feed);
    char *pre_acb[] = {"/app/uxphotos-1.0.9", "--startup-probe", "video-feed",
                       "--state-dir", "/tmp/state", NULL};
    setenv("UX_TEST_ACB_MODE", "zero-sink", 1);
    if (access(pre_acb[0], X_OK) == 0) run("1.0.9 ACB zero status baseline", pre_acb);
    run("ACB zero status with acknowledged presentation", feed);
    setenv("UX_TEST_ACB_MODE", "negative-loaded", 1);
    char *elementary[] = {engineering, "--startup-probe", "elementary-feed",
                         "--state-dir", "/tmp/state", NULL};
    run("native elementary Feed probe", elementary);
    char *diagnostic[] = {"/app/uxphotos-mediatest", "--startup-probe", "elementary-feed",
                         "--state-dir", "/tmp/diagnostic-state", NULL};
    if (access(diagnostic[0], X_OK) == 0) {
        setenv("APPID", "com.github.depius.uxphotos.mediatest", 1);
        run("independent native media diagnostic", diagnostic);
        collect_log("/tmp/diagnostic-state/uxphotos.log");
        char *menu[] = {"/app/uxphotos-mediatest", "--state-dir", "/tmp/diagnostic-menu", NULL};
        setenv("UX_TEST_MEDIA_MENU", "1", 1);
        run("packaged Media Test pointer and OK workflow", menu);
        unsetenv("UX_TEST_MEDIA_MENU");
        collect_log("/tmp/diagnostic-menu/uxphotos.log");
        collect_log("/tmp/diagnostic-menu/media.log");
        char *legacy[] = {"/app/uxphotos-mediatest", "--startup-probe", "legacy-playback",
                          "--state-dir", "/tmp/diagnostic-legacy", NULL};
        run("FFmpeg software video and queued PCM", legacy);
        collect_log("/tmp/diagnostic-legacy/media.log");
        setenv("APPID", "com.github.depius.uxphotos", 1);
    }
    if (engineering != direct[0]) {
        char *legacy[] = {engineering, "--startup-probe", "legacy-playback",
                          "--state-dir", "/tmp/engineering-legacy", NULL};
        run("FFmpeg software video and queued PCM", legacy);
        char *pcm[] = {engineering, "--startup-probe", "video-feed", "--media-test-file", "/app/avc-pcm-short.mov",
                       "--state-dir", "/tmp/state", NULL};
        char *frag[] = {engineering, "--startup-probe", "video-feed", "--media-test-file", "/app/avc-fragmented.mp4",
                        "--state-dir", "/tmp/state", NULL};
        if (access(pcm[4], R_OK) == 0) run("MOV PCM compatibility", pcm);
        if (access(frag[4], R_OK) == 0) run("fragmented MP4 compatibility", frag);
        const char *angles[] = {"0", "90", "180", "270"};
        setenv("UX_TEST_PLAYER_MODE", "rotation-fixture", 1);
        for (size_t i = 0; i < sizeof angles / sizeof *angles; ++i) {
            char clip[48], label[48], state[48], log[64];
            snprintf(clip, sizeof clip, "/app/orientation-%s.mov", angles[i]);
            if (access(clip, R_OK) != 0) continue;
            for (int pass = 0; pass <= (i == 2); ++pass) {
                char *mode = pass ? "sequence" : "descriptor";
                snprintf(label, sizeof label, "rotation %s %s", angles[i], mode);
                snprintf(state, sizeof state, "/tmp/rotation-%s-%s", angles[i], mode);
                snprintf(log, sizeof log, "%s/media.log", state);
                char *rotate[] = {engineering, "--startup-probe", "video-feed", "--media-test-file", clip,
                                  "--acb-rotation-fixture", mode, "--state-dir", state,
                                  pass ? "--fullscreen" : NULL, NULL};
                run(label, rotate);
                collect_log(log);
            }
        }
        if (access("/app/proof-0.mov", R_OK) == 0) {
            mkdir("/etc", 0755);
            FILE *version = fopen("/etc/webos-release", "w");
            if (version) {
                fputs("ID=webos\nVERSION_ID=\"3.9.3\"\n", version);
                fclose(version);
                char *sequence[] = {engineering, "--startup-probe", "acb-sequence", "--media-test-file", "/app",
                                    "--state-dir", "/tmp/acb-production", NULL};
                run("production ACB sequence lifecycle", sequence);
                collect_log("/tmp/acb-production/media.log");
                unlink("/etc/webos-release");
            }
        }
    }
    setenv("UX_TEST_PLAYER_MODE", "b7-preroll", 1);
    setenv("UX_TEST_ACB_MODE", "detached", 1);
    run("ACB detached presentation timeout", elementary);
    unsetenv("UX_TEST_ACB_MODE");
    setenv("UX_TEST_PLAYER_MODE", "async-load-event", 1);
    run("video asynchronous GLib load", feed);
    setenv("UX_TEST_PLAYER_MODE", "query-load", 1);
    run("video query Load completion", feed);
    unsetenv("UX_TEST_PLAYER_MODE");
    setenv("LD_LIBRARY_PATH", "/modern:/lib/arm-linux-gnueabi", 1);
    setenv("UX_TEST_MODERN_FIXTURE", "1", 1);
    run("modern SDL window and CXX11 fixture", feed);
    unsetenv("UX_TEST_MODERN_FIXTURE");
    unsetenv("LD_PRELOAD");
    unsetenv("UX_TEST_LUNA_DENIED");
    collect_log("/tmp/state/uxphotos.log");
    setenv("LD_LIBRARY_PATH", "/lib/arm-linux-gnueabi", 1);
    run("ARM panorama CPU benchmark", benchmark);
    const char *legacy_benchmarks[] = {"/app/legacy-xvid.avi", "/app/legacy-mjpeg.avi", "/app/legacy-extended.avi"};
    for (size_t i = 0; i < sizeof(legacy_benchmarks) / sizeof(*legacy_benchmarks); i++) {
        char *clip = (char *)legacy_benchmarks[i];
        if (access(clip, R_OK) == 0) {
            char *decode[] = {"/app/uxphotos.bin", "--legacy-benchmark", clip, NULL};
            run(clip, decode);
        }
    }
    collect_log(logs[1]);
    if (access(old[0], X_OK) == 0 && rename(old[0], "/app/uxphotos.bin") == 0) {
        /* In this disposable guest, also exercise the launcher's signal reporting. */
        run("supervised original release", supervised);
        collect_log(logs[1]);
    }
    puts("[GUEST] finished");
    fflush(stdout);
    reboot(RB_POWER_OFF);
    for (;;) pause();
}
