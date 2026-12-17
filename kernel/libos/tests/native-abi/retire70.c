// SPDX-License-Identifier: MPL-2.0
#define _GNU_SOURCE
#include <errno.h>
#include <stdint.h>
#include <stdio.h>
#include <sys/epoll.h>
#include <sys/eventfd.h>
#include <sys/syscall.h>
#include <unistd.h>

#define CHECK(expr) do { if (!(expr)) { printf("RETIRE FAIL %d errno=%d\n", __LINE__, errno); return 1; } } while (0)

static long poll_one(int ep, struct epoll_event *out) {
    return syscall(SYS_epoll_wait, ep, out, 1, 0);
}

int main(void) {
    int ep = epoll_create1(0);
    int fd = eventfd(0, EFD_NONBLOCK);
    CHECK(ep >= 0 && fd >= 0);
    for (unsigned i = 0; i < 64; ++i) {
        struct epoll_event in = {.events = EPOLLIN, .data.u64 = (1ULL << 48) + i}, out;
        CHECK(epoll_ctl(ep, EPOLL_CTL_ADD, fd, &in) == 0);
        CHECK(eventfd_write(fd, 1) == 0);
        // Retire either side while a ready token still exists.
        if (i % 2) {
            CHECK(close(ep) == 0 && epoll_create1(0) == ep);
        } else {
            CHECK(close(fd) == 0 && eventfd(1, EFD_NONBLOCK) == fd);
        }
        CHECK(poll_one(ep, &out) == 0);
        CHECK(epoll_ctl(ep, EPOLL_CTL_MOD, fd, &in) == -1 && errno == ENOENT);
        in.data.u64 += 128;
        CHECK(epoll_ctl(ep, EPOLL_CTL_ADD, fd, &in) == 0);
        CHECK(poll_one(ep, &out) == 1 && out.data.u64 == in.data.u64 && (out.events & EPOLLIN));
        eventfd_t value;
        CHECK(eventfd_read(fd, &value) == 0 && value == 1);
        CHECK(epoll_ctl(ep, EPOLL_CTL_DEL, fd, NULL) == 0);
        CHECK(poll_one(ep, &out) == 0);
    }
    CHECK(close(ep) == 0 && close(fd) == 0);
    puts("RETIRE target=32 poller=32 stale=0 fresh=64 OK");
    return 0;
}
