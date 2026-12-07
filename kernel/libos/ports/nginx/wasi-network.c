// SPDX-License-Identifier: MPL-2.0

#include <arpa/inet.h>
#include <errno.h>
#include <fcntl.h>
#include <netinet/tcp.h>
#include <poll.h>
#include <stdarg.h>
#include <stddef.h>
#include <stdint.h>
#include <string.h>
#include <sys/socket.h>
#include <sys/uio.h>
#include <unistd.h>

_Static_assert(sizeof(struct pollfd) == 8, "poll entry size");
_Static_assert(offsetof(struct pollfd, revents) == 6, "poll output offset");
_Static_assert(POLLIN == 1 && POLLOUT == 2 && POLLNVAL == 0x4000, "poll event ABI");

#define IMPORT(name) __attribute__((import_module("nginx_net"), import_name(#name)))
IMPORT(socket_fd_base) extern int host_socket_fd_base(void);
IMPORT(socket) extern int host_socket(void);
IMPORT(bind) extern int host_bind(int, uint32_t, unsigned);
IMPORT(listen) extern int host_listen(int, int);
IMPORT(accept) extern int host_accept(int);
IMPORT(endpoint) extern int64_t host_endpoint(int, int);
IMPORT(close) extern int host_close(int);
IMPORT(valid) extern int host_valid(int);
IMPORT(shutdown_send) extern int host_shutdown_send(int);
IMPORT(recv) extern int host_recv(int, void *, size_t);
IMPORT(send) extern int host_send(int, const void *, size_t);
IMPORT(poll) extern int host_poll(struct pollfd *, nfds_t, int);

static int checked(int result)
{
    if (result >= 0) {
        return result;
    }
    errno = -result;
    return -1;
}

int socket(int domain, int type, int protocol)
{
    if (domain != AF_INET || type != SOCK_STREAM
        || (protocol != 0 && protocol != IPPROTO_TCP)) {
        return checked(-EAFNOSUPPORT);
    }
    return checked(host_socket());
}

int bind(int fd, const struct sockaddr *address, socklen_t length)
{
    if (address == NULL || length < sizeof(struct sockaddr_in)) {
        return checked(-EINVAL);
    }
    struct sockaddr_in ipv4;
    memcpy(&ipv4, address, sizeof(ipv4));
    if (ipv4.sin_family != AF_INET) {
        return checked(-EAFNOSUPPORT);
    }
    return checked(host_bind(fd, ntohl(ipv4.sin_addr.s_addr), ntohs(ipv4.sin_port)));
}

int listen(int fd, int backlog)
{
    return checked(host_listen(fd, backlog));
}

static int endpoint(int fd, int peer, struct sockaddr *address, socklen_t *length)
{
    if (address == NULL || length == NULL || *length < sizeof(struct sockaddr_in)) {
        return checked(-EINVAL);
    }
    const int64_t value = host_endpoint(fd, peer);
    if (value < 0) {
        return checked((int)value);
    }
    const struct sockaddr_in ipv4 = {
        .sin_family = AF_INET,
        .sin_port = htons((uint16_t)value),
        .sin_addr = {.s_addr = htonl((uint32_t)((uint64_t)value >> 16))}
    };
    memcpy(address, &ipv4, sizeof(ipv4));
    *length = sizeof(ipv4);
    return 0;
}

int __wrap_accept(int fd, struct sockaddr *address, socklen_t *length)
{
    if (address != NULL && (length == NULL || *length < sizeof(struct sockaddr_in))) {
        return checked(-EINVAL);
    }
    const int accepted = checked(host_accept(fd));
    if (accepted < 0 || address == NULL || endpoint(accepted, 1, address, length) == 0) {
        return accepted;
    }
    host_close(accepted);
    return -1;
}

int getsockname(int fd, struct sockaddr *address, socklen_t *length)
{
    return endpoint(fd, 0, address, length);
}

int getpeername(int fd, struct sockaddr *address, socklen_t *length)
{
    return endpoint(fd, 1, address, length);
}

int connect(int fd, const struct sockaddr *address, socklen_t length)
{
    (void)fd;
    (void)address;
    (void)length;
    return checked(-ENOTSUP);
}

int setsockopt(int fd, int level, int option, const void *value, socklen_t length)
{
    if (!host_valid(fd)) {
        return checked(-EBADF);
    }
    if (value == NULL || length != sizeof(int)) {
        return checked(-ENOPROTOOPT);
    }
    int enabled;
    memcpy(&enabled, value, sizeof(enabled));
    /* LibOS binds an exclusive listener and accepts streams with TCP_NODELAY. */
    if (enabled == 1 && ((level == SOL_SOCKET && option == 2)
                        || (level == IPPROTO_TCP && option == TCP_NODELAY))) {
        return 0;
    }
    return checked(-ENOPROTOOPT);
}

int getsockopt(int fd, int level, int option, void *value, socklen_t *length)
{
    if (!host_valid(fd)) {
        return checked(-EBADF);
    }
    (void)level;
    (void)option;
    (void)value;
    (void)length;
    return checked(-ENOPROTOOPT);
}

int __real_close(int fd);
int __wrap_close(int fd)
{
    return fd < host_socket_fd_base() ? __real_close(fd) : checked(host_close(fd));
}

int __real_fcntl(int fd, int command, ...);
int __wrap_fcntl(int fd, int command, ...)
{
    if (command == F_GETFD || command == F_GETFL) {
        if (fd < host_socket_fd_base()) {
            return __real_fcntl(fd, command);
        }
        if (!host_valid(fd)) {
            return checked(-EBADF);
        }
        return command == F_GETFD ? FD_CLOEXEC : O_NONBLOCK;
    }
    if (command != F_SETFD && command != F_SETFL) {
        return checked(-ENOTSUP);
    }
    va_list arguments;
    va_start(arguments, command);
    const int flags = va_arg(arguments, int);
    va_end(arguments);
    if (fd < host_socket_fd_base()) {
        return __real_fcntl(fd, command, flags);
    }
    if (!host_valid(fd)) {
        return checked(-EBADF);
    }
    if ((command == F_SETFL && flags == O_NONBLOCK)
        || (command == F_SETFD && flags == FD_CLOEXEC)) {
        return 0;
    }
    return checked(-ENOTSUP);
}

ssize_t __wrap_recv(int fd, void *buffer, size_t size, int flags)
{
    return checked(flags == 0 ? host_recv(fd, buffer, size) : -ENOTSUP);
}

ssize_t __wrap_send(int fd, const void *buffer, size_t size, int flags)
{
    return checked(flags == 0 ? host_send(fd, buffer, size) : -ENOTSUP);
}

ssize_t __real_writev(int fd, const struct iovec *vectors, int count);
ssize_t __wrap_writev(int fd, const struct iovec *vectors, int count)
{
    if (fd < host_socket_fd_base()) {
        return __real_writev(fd, vectors, count);
    }
    ssize_t total = 0;
    for (int index = 0; index < count; ++index) {
        const int used = checked(host_send(fd, vectors[index].iov_base, vectors[index].iov_len));
        if (used < 0) {
            return total != 0 ? total : -1;
        }
        total += used;
        if ((size_t)used != vectors[index].iov_len) {
            break;
        }
    }
    return total;
}

ssize_t __real_readv(int fd, const struct iovec *vectors, int count);
ssize_t __wrap_readv(int fd, const struct iovec *vectors, int count)
{
    if (fd < host_socket_fd_base()) {
        return __real_readv(fd, vectors, count);
    }
    for (int index = 0; index < count; ++index) {
        if (vectors[index].iov_len != 0) {
            return checked(host_recv(fd, vectors[index].iov_base, vectors[index].iov_len));
        }
    }
    return 0;
}

int __wrap_shutdown(int fd, int direction)
{
    return checked(direction == SHUT_WR ? host_shutdown_send(fd) : -ENOTSUP);
}

int __wrap_poll(struct pollfd *entries, nfds_t count, int timeout)
{
    return checked(host_poll(entries, count, timeout));
}
