#ifndef UXPHOTOS_STORAGE_IDENTITY_H
#define UXPHOTOS_STORAGE_IDENTITY_H

#include <sys/types.h>

int ux_storage_open_executable(const char *path);
int ux_storage_open_executable_diagnostic(const char *path, const char **operation);
int ux_storage_open_peer(pid_t pid);
int ux_storage_same_file(int first, int second);

#endif
