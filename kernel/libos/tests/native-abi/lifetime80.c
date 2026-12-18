// SPDX-License-Identifier: MPL-2.0
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <stdio.h>
#include <sys/syscall.h>
#include <unistd.h>

#define CHECK(x) do { if (!(x)) { printf("H8 FAIL line=%d errno=%d\n", __LINE__, errno); return 1; } } while (0)

int main(void) {
    const char *path = "/volume/life";
    char byte;
    CHECK(syscall(SYS_getpid) > 0);
    for (int i = 0; i < 64; i++) {
        CHECK(open("/volume/absent", O_RDONLY) < 0 && errno == ENOENT);
        int fd = open(path, O_CREAT | O_TRUNC | O_RDWR | O_CLOEXEC, 0600);
        CHECK(fd == 3);
        int dupfd = dup(fd), independent = open(path, O_RDONLY);
        CHECK(dupfd == 4 && independent == 5);
        CHECK(fcntl(fd, F_GETFD) == FD_CLOEXEC && fcntl(dupfd, F_GETFD) == 0);
        CHECK(!fcntl(dupfd, F_SETFD, FD_CLOEXEC) && !fcntl(fd, F_SETFD, 0));
        CHECK(fcntl(dupfd, F_GETFD) == FD_CLOEXEC && !fcntl(fd, F_GETFD));
        CHECK(!fcntl(dupfd, F_SETFL, O_NONBLOCK));
        int flags = fcntl(fd, F_GETFL);
        CHECK(flags >= 0 && (flags & O_NONBLOCK));
        CHECK(!(fcntl(independent, F_GETFL) & O_NONBLOCK));
        CHECK(write(fd, "a", 1) == 1 && write(dupfd, "b", 1) == 1);
        CHECK(!close(fd));
        int reused = open("/volume/next", O_CREAT | O_TRUNC | O_RDWR, 0600);
        CHECK(reused == fd && !fcntl(reused, F_GETFD));
        CHECK(write(dupfd, "c", 1) == 1 && !close(dupfd));
        CHECK(read(reused, &byte, 1) == 0);
        for (int n = 0; n < 3; n++)
            CHECK(read(independent, &byte, 1) == 1 && byte == 'a' + n);
        CHECK(!close(independent) && !close(reused));
        CHECK(close(reused) < 0 && errno == EBADF);
    }
    CHECK(syscall(SYS_getpid) > 0);
    puts("H8 PASS cancel=64 dup=64 independent=64 reuse=64 flags=64");
    return 0;
}
