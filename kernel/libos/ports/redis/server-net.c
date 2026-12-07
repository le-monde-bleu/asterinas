// SPDX-License-Identifier: MPL-2.0
#include <arpa/inet.h>
#include <errno.h>
#include <fcntl.h>
#include <stdarg.h>
#include <stdint.h>
#include <string.h>
#include <sys/socket.h>
#include <netinet/tcp.h>
#include <unistd.h>

#define HOST(name) __attribute__((import_module("redis_net"), import_name(#name)))
HOST(socket) extern int host_socket(void);
HOST(bind) extern int host_bind(int fd, unsigned address, unsigned port);
HOST(listen) extern int host_listen(int fd, int backlog);
HOST(accept) extern int host_accept(int fd);
HOST(endpoint) extern int64_t host_endpoint(int fd, int peer);
HOST(close) extern int host_close(int fd);
HOST(pipe) extern int host_pipe(int fds[2]);
HOST(flags) extern int host_flags(int fd, int operation, int value);

static int checked(int result) {
    if (result >= 0) return result;
    errno = -result;
    return -1;
}

int aster_redis_socket(int family, int type, int protocol) {
    if (family != AF_INET || type != SOCK_STREAM ||
        (protocol != 0 && protocol != IPPROTO_TCP)) return checked(-EAFNOSUPPORT);
    return checked(host_socket());
}

int aster_redis_bind(int fd, const struct sockaddr *addr, socklen_t len) {
    if (!addr || len < sizeof(struct sockaddr_in)) return checked(-EINVAL);
    if (addr->sa_family != AF_INET) return checked(-EAFNOSUPPORT);
    struct sockaddr_in address;
    memcpy(&address, addr, sizeof(address));
    return checked(host_bind(fd, ntohl(address.sin_addr.s_addr), ntohs(address.sin_port)));
}

int aster_redis_listen(int fd, int backlog) {
    return checked(host_listen(fd, backlog));
}

static int endpoint(int fd, int peer, struct sockaddr *addr, socklen_t *len) {
    if (!addr || !len || *len < sizeof(struct sockaddr_in)) return checked(-EINVAL);
    int64_t value = host_endpoint(fd, peer);
    if (value < 0) return checked((int)value);
    struct sockaddr_in address = {
        .sin_family = AF_INET,
        .sin_port = htons((uint16_t)value),
        .sin_addr = {.s_addr = htonl((uint32_t)((uint64_t)value >> 16))}
    };
    memcpy(addr, &address, sizeof(address));
    *len = sizeof(address);
    return 0;
}

int probe_accept(int fd, struct sockaddr *addr, socklen_t *len) {
    if (addr && (!len || *len < sizeof(struct sockaddr_in))) return checked(-EINVAL);
    int accepted = checked(host_accept(fd));
    if (accepted < 0 || !addr) return accepted;
    if (endpoint(accepted, 1, addr, len) == 0) return accepted;
    host_close(accepted);
    return -1;
}

int aster_redis_getpeername(int fd, struct sockaddr *addr, socklen_t *len) {
    return endpoint(fd, 1, addr, len);
}

int aster_redis_getsockname(int fd, struct sockaddr *addr, socklen_t *len) {
    return endpoint(fd, 0, addr, len);
}

int probe_close(int fd) {
    if (fd < 3) return close(fd);
    return checked(host_close(fd));
}

int probe_fcntl(int fd, int operation, ...) {
    if (operation == F_GETFD) {
        const int value = checked(host_flags(fd, 0, 0));
        return value == 1 ? FD_CLOEXEC : value;
    }
    if (operation == F_GETFL) {
        const int value = checked(host_flags(fd, 1, 0));
        return value == 1 ? O_NONBLOCK : value;
    }
    if (operation != F_SETFD && operation != F_SETFL) return checked(-EINVAL);
    va_list args;
    va_start(args, operation);
    const int value = va_arg(args, int);
    va_end(args);
    return checked(host_flags(fd, operation == F_SETFD ? 2 : 3,
        operation == F_SETFD ? !!(value & FD_CLOEXEC) : !!(value & O_NONBLOCK)));
}

int aster_redis_setsockopt(int fd, int level, int option, const void *value, socklen_t len) {
    if (checked(host_flags(fd, 0, 0)) < 0) return -1;
    if (!value || len != sizeof(int)) return checked(-EINVAL);
    int enabled;
    memcpy(&enabled, value, sizeof(enabled));
    /* The foreground endpoint has exclusive ownership and TCP_NODELAY enabled. */
    if (enabled && ((level == SOL_SOCKET && option == 2) ||
                    (level == IPPROTO_TCP && option == TCP_NODELAY))) return 0;
    return checked(-ENOPROTOOPT);
}

int aster_redis_connect(int fd, const struct sockaddr *addr, socklen_t len) {
    (void)fd; (void)addr; (void)len;
    return checked(-ENOTSUP);
}

int aster_redis_pipe(int fds[2]) {
    return checked(host_pipe(fds));
}
