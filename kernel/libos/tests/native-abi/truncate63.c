// SPDX-License-Identifier: MPL-2.0
// Guest-only. The user exception terminates the offending worker.
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <pthread.h>
#include <stdatomic.h>
#include <stdio.h>
#include <sys/mman.h>
#include <sys/syscall.h>
#include <unistd.h>
#define P 4096
#define CHECK(x) do { if (!(x)) { printf("CUT FAIL line=%d errno=%d\n",__LINE__,errno); _exit(1); } } while (0)

static atomic_int ready, go, tid;
static volatile unsigned char *second;
static void *worker(void *arg) {
    CHECK(syscall(SYS_set_tid_address, &tid) > 0);
    CHECK(second[5] == 29);
    atomic_store(&ready,1);
    while (!atomic_load(&go)) syscall(SYS_sched_yield);
    unsigned char stale = second[5];
    printf("CUT escaped %u\n",stale);
    return NULL;
}

int main(int argc, char **argv) {
    setbuf(stdout,NULL);
    CHECK(argc == 2);
    int fd = open(argv[1],O_CREAT|O_TRUNC|O_RDWR,0600);
    int peer = open(argv[1],O_RDWR);
    CHECK(fd >= 0 && peer >= 0 && !ftruncate(fd,2*P));
    unsigned char *p = mmap(NULL,2*P,3,MAP_SHARED,fd,0);
    second = mmap(NULL,P,3,MAP_SHARED,peer,P);
    CHECK(p != MAP_FAILED && second != MAP_FAILED);
    p[0] = 17; p[P+5] = 29;
    CHECK(!close(fd) && !unlink(argv[1]));
    int fresh = open(argv[1],O_CREAT|O_RDWR,0600);
    CHECK(fresh == fd && !ftruncate(fresh,2*P));
    unsigned char *other = mmap(NULL,P,3,MAP_SHARED,fresh,P);
    CHECK(other != MAP_FAILED);
    other[5] = 42;
    atomic_store(&tid,1);
    pthread_t t;
    CHECK(!pthread_create(&t,NULL,worker,NULL));
    while (!atomic_load(&ready)) syscall(SYS_sched_yield);
    CHECK(!ftruncate(peer,P));
    CHECK(mprotect(p+P,P,3) == -1 && errno == ENOMEM);
    CHECK(mprotect((void *)second,P,3) == -1 && errno == ENOMEM);
    CHECK(!ftruncate(peer,2*P));
    unsigned char *again = mmap(NULL,P,3,MAP_SHARED,peer,P);
    CHECK(again != MAP_FAILED && again != second && again != p+P && !again[5]);
    puts("CUT aliases=2 revoked regrow=zero");
    atomic_store(&go,1);
    while (atomic_load(&tid)) syscall(SYS_sched_yield);
    CHECK(p[0] == 17 && other[5] == 42 && !again[5]);
    CHECK(!munmap(p,2*P) && !munmap((void *)second,P));
    CHECK(!munmap(again,P) && !munmap(other,P));
    CHECK(!close(fresh) && !close(peer));
    puts("CUT survivor prefix=17 replacement=42 OK");
    syscall(SYS_exit,0);
    return 1;
}
