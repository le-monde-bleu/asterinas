// SPDX-License-Identifier: MPL-2.0
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <stdio.h>
#include <sys/ioctl.h>
#include <sys/syscall.h>
#include <unistd.h>

#define CHECK(x) do { if (!(x)) { printf("FLAGS FAIL line=%d errno=%d\n", __LINE__, errno); return 1; } } while (0)

int main(void) {
    const char *path = "/volume/flags81";
    int f = open(path, O_CREAT | O_RDWR | O_CLOEXEC, 0600);
    int d = dup(f), other = open(path, O_RDONLY), on = 1, off = 0;
    CHECK(f >= 3 && d >= 3 && other >= 3);
    CHECK(!syscall(SYS_ioctl, d, FIONBIO, &on));
    int flags = fcntl(f, F_GETFL);
    printf("FLAGS after ioctl=%x\n", flags);
    CHECK(flags >= 0 && (flags & O_NONBLOCK));
    int separate = fcntl(other, F_GETFL);
    CHECK(separate >= 0 && !(separate & O_NONBLOCK));
    CHECK(!fcntl(d, F_SETFL, 0) && !(fcntl(f, F_GETFL) & O_NONBLOCK));
    CHECK(!fcntl(f, F_SETFL, O_NONBLOCK));
    CHECK(!syscall(SYS_ioctl, f, FIONBIO, &off) && !(fcntl(d, F_GETFL) & O_NONBLOCK));
    CHECK(!close(f));
    int next = open(path, O_RDWR);
    CHECK(next == f && !syscall(SYS_ioctl, d, FIONBIO, &on));
    CHECK(!(fcntl(next, F_GETFL) & O_NONBLOCK));
    CHECK(!close(d) && !close(other) && !close(next));
    puts("FLAGS PASS alias independent reuse");
    return 0;
}
