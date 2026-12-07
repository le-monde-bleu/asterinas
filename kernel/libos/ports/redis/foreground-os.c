// SPDX-License-Identifier: MPL-2.0
#include <errno.h>
#include <stdarg.h>
#include <stdio.h>
#include <sys/types.h>

static char loader_error[] = "dynamic loading is unsupported in this foreground guest";
static int loader_error_pending;

void *dlopen(const char *path, int flags) {
    (void)path;
    (void)flags;
    loader_error_pending = 1;
    return NULL;
}

void *dlsym(void *handle, const char *symbol) {
    (void)handle;
    (void)symbol;
    loader_error_pending = 1;
    return NULL;
}

int dlclose(void *handle) {
    (void)handle;
    loader_error_pending = 1;
    return -1;
}

char *dlerror(void) {
    if (!loader_error_pending) return NULL;
    loader_error_pending = 0;
    return loader_error;
}

int flock(int fd, int operation) {
    (void)fd;
    (void)operation;
    errno = ENOTSUP;
    return -1;
}

pid_t waitpid(pid_t pid, int *status, int options) {
    (void)pid;
    (void)status;
    (void)options;
    errno = ECHILD;
    return -1;
}

void openlog(const char *identity, int options, int facility) {
    (void)identity;
    (void)options;
    (void)facility;
}

void syslog(int priority, const char *format, ...) {
    (void)priority;
    va_list args;
    va_start(args, format);
    vfprintf(stderr, format, args);
    va_end(args);
    fputc('\n', stderr);
}
