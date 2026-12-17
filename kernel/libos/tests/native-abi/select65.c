// SPDX-License-Identifier: MPL-2.0
#define _GNU_SOURCE
#include <stdio.h>
#include <sys/eventfd.h>
#include <sys/select.h>
#include <sys/socket.h>
#include <sys/syscall.h>
#include <unistd.h>

#define CHECK(expr) do { if (!(expr)) { printf("SELECT FAIL %d\n", __LINE__); return 1; } } while (0)

int main(void) {
    int fds[130], n = 0;
    do {
        int fd = eventfd(0, EFD_NONBLOCK);
        CHECK(fd >= 0 && fd < FD_SETSIZE && n < 130);
        fds[n++] = fd;
    } while (fds[n-1] < 129);

    for (int i = 0; i < n; i++) {
        int current = fds[i];
        CHECK(eventfd_write(current, 1) == 0);
        fd_set r, w, x;
        FD_ZERO(&r);
        FD_ZERO(&w);
        FD_ZERO(&x);
        for (int j = 0; j < n; j++) {
            FD_SET(fds[j], &r);
            FD_SET(fds[j], &w);
            FD_SET(fds[j], &x);
        }
        struct timeval now = {0};
        CHECK(syscall(SYS_select, fds[n-1]+1, &r, &w, &x, &now) == n+1);
        for (int j = 0; j < n; j++) {
            CHECK(!!FD_ISSET(fds[j], &r) == (j == i));
            CHECK(FD_ISSET(fds[j], &w) && !FD_ISSET(fds[j], &x));
        }
        eventfd_t value;
        CHECK(eventfd_read(current, &value) == 0 && value == 1);
    }
    for (int i = 0; i < n; i++) CHECK(close(fds[i]) == 0);
    puts("SELECT read write except through fd=129 OK");
    int s = socket(AF_INET, SOCK_STREAM, 0), type = 0;
    socklen_t len = sizeof(type);
    CHECK(s >= 0 && getsockopt(s, SOL_SOCKET, SO_TYPE, &type, &len) == 0);
    CHECK(len == sizeof(type) && type == SOCK_STREAM && close(s) == 0);
    puts("SELECT SO_TYPE OK");
    return 0;
}
