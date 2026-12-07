// SPDX-License-Identifier: MPL-2.0
/* POSIX call declarations for Redis's foreground WASI network port. */
#ifndef ASTER_REDIS_WASI_INET_PORT_H
#define ASTER_REDIS_WASI_INET_PORT_H

#include <sys/types.h>
#include <sys/socket.h>
#include <sys/un.h>
#include <unistd.h>
#include <fcntl.h>

#ifndef SO_ERROR
#define SO_ERROR 4
#endif
#ifndef SO_KEEPALIVE
#define SO_KEEPALIVE 9
#endif
#ifndef SO_REUSEADDR
#define SO_REUSEADDR 2
#endif
#ifndef SO_SNDTIMEO
#define SO_SNDTIMEO 21
#endif
#ifndef SO_RCVTIMEO
#define SO_RCVTIMEO 20
#endif
#ifndef AF_LOCAL
#define AF_LOCAL 0xffff
#endif

struct aster_redis_sockaddr_un {
    sa_family_t sun_family;
    char sun_path[108];
};
#define sockaddr_un aster_redis_sockaddr_un

int aster_redis_socket(int family, int type, int protocol);
int aster_redis_setsockopt(int fd, int level, int option, const void *value, socklen_t len);
int aster_redis_bind(int fd, const struct sockaddr *addr, socklen_t len);
int aster_redis_listen(int fd, int backlog);
int aster_redis_connect(int fd, const struct sockaddr *addr, socklen_t len);
int aster_redis_getsockname(int fd, struct sockaddr *addr, socklen_t *len);
int aster_redis_getpeername(int fd, struct sockaddr *addr, socklen_t *len);
int aster_redis_pipe(int fds[2]);

/* These entry points are provided by the descriptor probe. */
int probe_accept(int fd, struct sockaddr *addr, socklen_t *len);
int probe_fcntl(int fd, int operation, ...);
int probe_close(int fd);

#define socket aster_redis_socket
#define setsockopt aster_redis_setsockopt
#define bind aster_redis_bind
#define listen aster_redis_listen
#define connect aster_redis_connect
#define getsockname aster_redis_getsockname
#define getpeername aster_redis_getpeername
#define pipe aster_redis_pipe
#define accept probe_accept
#define fcntl probe_fcntl
#define close probe_close

#endif
