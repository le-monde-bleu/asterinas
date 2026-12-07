/* SPDX-License-Identifier: MPL-2.0 */
/* Declarations used to inventory the foreground port's process dependency. */
#ifndef ASTER_REDIS_PROBE_WAIT_H
#define ASTER_REDIS_PROBE_WAIT_H
#include <sys/types.h>
#define WNOHANG 1
#define WEXITSTATUS(status) (((status) & 0xff00) >> 8)
#define WTERMSIG(status) ((status) & 0x7f)
#define WIFEXITED(status) (WTERMSIG(status) == 0)
#define WIFSIGNALED(status) (WTERMSIG(status) != 0 && WTERMSIG(status) != 0x7f)
pid_t waitpid(pid_t pid, int *status, int options);
#endif
