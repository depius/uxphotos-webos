/* Keep the verified inode open for the entire authentication. */
#define _GNU_SOURCE
#include "storage-identity.h"
#include <errno.h>
#include <fcntl.h>
#include <limits.h>
#include <stdio.h>
#include <string.h>
#include <sys/stat.h>
#include <unistd.h>

static int fail(int fd, int error)
{
    close(fd);
    errno = error;
    return -1;
}

int ux_storage_open_executable_diagnostic(const char *path, const char **operation)
{
    char name[PATH_MAX];
    *operation = "absolute path validation";
    if (path[0] != '/' || strlen(path) >= sizeof name) {
        errno = EINVAL;
        return -1;
    }
    strcpy(name, path);
    *operation = "open root";
    int parent = open("/", O_PATH | O_DIRECTORY | O_CLOEXEC);
    if (parent < 0) return -1;
    struct stat directory;
    *operation = "fstat root";
    if (fstat(parent, &directory)) return fail(parent, errno);
    *operation = "root ownership policy";
    if (directory.st_uid != 0) return fail(parent, EACCES);

    for (char *part = name + 1; ; ) {
        char *end = strchr(part, '/');
        if (end) *end = 0;
        *operation = "path component validation";
        if (!*part || !strcmp(part, ".") || !strcmp(part, "..")) return fail(parent, EINVAL);
        /* Verify the parent edge before opening a name below it. A sticky
         * root-owned parent protects the root-owned child checked below. */
        *operation = "replaceable parent policy";
        if ((directory.st_mode & 0022) && !(directory.st_mode & S_ISVTX))
            return fail(parent, EACCES);

        int flags = O_PATH | O_NOFOLLOW | O_CLOEXEC;
        *operation = "openat path component";
        int child = openat(parent, part, flags | (end ? O_DIRECTORY : 0));
        if (child < 0) return fail(parent, errno);
        close(parent);
        *operation = "fstat path component";
        if (fstat(child, &directory)) return fail(child, errno);
        *operation = "root ownership policy";
        if (directory.st_uid != 0) return fail(child, EACCES);
        if (!end) {
            *operation = "executable file policy";
            if (!S_ISREG(directory.st_mode) || (directory.st_mode & 0022))
                return fail(child, EACCES);
            return child;
        }
        parent = child;
        part = end + 1;
    }
}

int ux_storage_open_executable(const char *path)
{
    const char *operation;
    return ux_storage_open_executable_diagnostic(path, &operation);
}

int ux_storage_open_peer(pid_t pid)
{
    if (pid <= 0) {
        errno = EINVAL;
        return -1;
    }
    char path[40];
    snprintf(path, sizeof path, "/proc/%ld", (long)pid);
    int process = open(path, O_PATH | O_DIRECTORY | O_CLOEXEC | O_NOFOLLOW);
    if (process < 0) return -1;
    /* exe is the kernel's link to the executed inode, including after a rename. */
    int executable = openat(process, "exe", O_PATH | O_CLOEXEC);
    if (executable < 0) return fail(process, errno);
    close(process);
    return executable;
}

int ux_storage_same_file(int first, int second)
{
    struct stat a, b;
    return fstat(first, &a) == 0 && fstat(second, &b) == 0 &&
        S_ISREG(a.st_mode) && S_ISREG(b.st_mode) && a.st_dev == b.st_dev && a.st_ino == b.st_ino;
}
