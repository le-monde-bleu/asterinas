// SPDX-License-Identifier: MPL-2.0
#ifndef ASTER_REDIS_WASI_FOREGROUND_PROCESS_H
#define ASTER_REDIS_WASI_FOREGROUND_PROCESS_H

#include <errno.h>
#include <sys/types.h>
#include <unistd.h>

#ifndef LOG_USER
#define LOG_USER (1 << 3)
#endif

/* The standalone guest has no process table or descriptor duplication. */
static inline int aster_redis_kill(pid_t pid, int signal_number) {
    (void)pid;
    (void)signal_number;
    errno = ENOTSUP;
    return -1;
}

static inline pid_t aster_redis_fork(void) {
    errno = ENOTSUP;
    return -1;
}

static inline int aster_redis_execve(const char *path, char *const argv[], char *const envp[]) {
    (void)path;
    (void)argv;
    (void)envp;
    errno = ENOTSUP;
    return -1;
}

static inline int aster_redis_dup(int fd) {
    (void)fd;
    errno = ENOTSUP;
    return -1;
}

static inline int aster_redis_mkstemp(char *file_template) {
    (void)file_template;
    errno = ENOTSUP;
    return -1;
}

#define kill aster_redis_kill
#define fork aster_redis_fork
#define execve aster_redis_execve
#define dup aster_redis_dup
#define mkstemp aster_redis_mkstemp

#endif
