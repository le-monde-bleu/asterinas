// SPDX-License-Identifier: MPL-2.0
#define _GNU_SOURCE
#include <arpa/inet.h>
#include <errno.h>
#include <fcntl.h>
#include <pthread.h>
#include <stdio.h>
#include <sys/mman.h>
#include <sys/select.h>
#include <sys/socket.h>
#include <sys/syscall.h>
#include <unistd.h>

#define CHECK(x) do { if (!(x)) { printf("HIT FAIL %d errno=%d\n", __LINE__, errno); return 1; } } while (0)

static void *worker(void *arg) {
    return arg;
}

int main(void) {
    puts("HIT begin");
    CHECK(syscall(SYS_getpid) > 0);
    struct timespec now;
    CHECK(!syscall(SYS_clock_gettime, CLOCK_MONOTONIC, &now));
    char *p = mmap(NULL, 4096, PROT_READ | PROT_WRITE, MAP_ANONYMOUS | MAP_PRIVATE, -1, 0);
    CHECK(p != MAP_FAILED);
    int fd = open("/volume/probe.db", O_CREAT | O_TRUNC | O_RDWR, 0600);
    CHECK(fd >= 0 && write(fd, "H", 1) == 1);
    CHECK(close(fd) == 0);
    fd = open("/volume/probe.db", O_RDONLY);
    CHECK(fd >= 0 && read(fd, p, 1) == 1 && p[0] == 'H');
    CHECK(close(fd) == 0);
    pthread_t t;
    void *ret;
    CHECK(!pthread_create(&t, NULL, worker, p));
    CHECK(!pthread_join(t, &ret) && ret == p);
    CHECK(munmap(p, 4096) == 0);
    int sock = socket(AF_INET, SOCK_STREAM | SOCK_NONBLOCK, 0);
    CHECK(sock >= 0);
    struct sockaddr_in addr = {.sin_family=AF_INET, .sin_port=htons(8080),
                               .sin_addr.s_addr=htonl(0x0a00020f) /* isolated 10.0.2.15 */};
    CHECK(!bind(sock, (void *)&addr, sizeof(addr)));
    CHECK(!listen(sock, 8));
    fd_set r;
    FD_ZERO(&r);
    FD_SET(sock, &r);
    struct timeval wait = {.tv_usec=50000};
    CHECK(syscall(SYS_select, sock+1, &r, NULL, NULL, &wait) == 0);
    CHECK(!close(sock));
    CHECK(syscall(SYS_getpid) > 0);
    puts("HIT done");
    return 0;
}
