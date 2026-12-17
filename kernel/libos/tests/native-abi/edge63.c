// SPDX-License-Identifier: MPL-2.0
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
#define CHECK(x) do { if (!(x)) { printf("EDGE FAIL line=%d errno=%d\n",__LINE__,errno); _exit(1); } } while (0)
static volatile unsigned char *page;
static atomic_int ready, done, tid;

static void *worker(void *unused) {
#ifdef PROTECT_TRAP
    CHECK(syscall(SYS_set_tid_address, &tid) > 0);
    atomic_store(&ready, 1);
    while (!atomic_load(&done)) syscall(SYS_sched_yield);
    *page = 99;
    puts("EDGE escaped");
#else
    struct timespec ts = {2, 0};
    atomic_store(&ready, 1);
    CHECK(!syscall(SYS_futex, page, 128, 0, &ts, 0, 0));
    atomic_store(&done, 1);
#endif
    return NULL;
}

int main(int argc, char **argv) {
    setbuf(stdout, NULL);
    CHECK(argc == 2);
    pthread_t child;
#ifdef PROTECT_TRAP
    page = mmap(NULL,P,3,0x22,-1,0);
    CHECK(page != MAP_FAILED);
    *page = 77;
    atomic_store(&tid, 1);
    CHECK(!pthread_create(&child,NULL,worker,NULL));
    while (!atomic_load(&ready)) syscall(SYS_sched_yield);
    CHECK(!mprotect((void *)page,P,PROT_READ));
    atomic_store(&done,1);
    while (atomic_load(&tid)) syscall(SYS_sched_yield);
    CHECK(*page == 77 && !munmap((void *)page,P));
    puts("EDGE protected survivor=77 OK");
    syscall(SYS_exit,0);
#else
    int fd = open(argv[1],O_RDWR|O_CREAT|O_TRUNC,0600);
    CHECK(fd >= 0 && !ftruncate(fd,3*P));
    void *base = mmap(NULL,3*P,3,0x22,-1,0);
    CHECK(base != MAP_FAILED && !munmap(base,3*P));
    for (int i=0;i<3;i++) {
        CHECK(!syscall(0x7f04,i));
        CHECK(mmap(NULL,3*P,3,0x22,-1,0) == MAP_FAILED && errno == ENOMEM);
        CHECK(!syscall(0x7f04,i));
        CHECK(mmap(NULL,3*P,3,MAP_SHARED,fd,0) == MAP_FAILED && errno == ENOMEM);
        CHECK(!ftruncate(fd,0) && !ftruncate(fd,3*P));
        unsigned char *p = mmap(NULL,3*P,3,MAP_SHARED,fd,0);
        CHECK(p == base && !p[0] && !p[P] && !p[2*P]);
        CHECK(!munmap(p,3*P));
    }
    puts("EDGE rollback anon=3 shared=3 OK");
    unsigned char *p = mmap(NULL,3*P,3,MAP_SHARED,fd,0);
    CHECK(p != MAP_FAILED);
    p[2*P] = 37;
    CHECK(!syscall(0x7f04,5));
    CHECK(msync(p+2*P,P,MS_SYNC) == -1 && errno == EIO);
    CHECK(!msync(p+2*P,P,MS_SYNC));
    CHECK(ftruncate(fd,2*P+1) == -1 && errno == EBUSY);
    CHECK(!syscall(0x7f04,5));
    CHECK(ftruncate(fd,2*P) == -1 && errno == EIO && p[2*P] == 37);
    CHECK(!munmap(p+2*P,P));
    char b;
    CHECK(pread(fd,&b,1,2*P) == 1 && b == 37);
    CHECK(!ftruncate(fd,2*P));
    CHECK(!munmap(p,2*P));
    CHECK(!ftruncate(fd,P+1));
    CHECK(mmap(NULL,P+1,3,MAP_SHARED,fd,0) == MAP_FAILED && errno == EINVAL);
    CHECK(!ftruncate(fd,0) && !close(fd));
    puts("EDGE writeback EIO retry=37 partial EOF OK");
    page = mmap(NULL,P,3,0x22,-1,0);
    CHECK(page != MAP_FAILED && !pthread_create(&child,NULL,worker,NULL));
    while (!atomic_load(&ready)) syscall(SYS_sched_yield);
    usleep(30000);
    CHECK(!munmap((void *)page,P));
    unsigned char *again = mmap(NULL,P,3,0x22,-1,0);
    CHECK(again == page);
    again[7] = 53;
    CHECK(syscall(SYS_futex, again, 129, 1) == 1);
    CHECK(!pthread_join(child,NULL) && atomic_load(&done));
    CHECK(again[7] == 53 && !syscall(SYS_futex, again, 129, 1));
    CHECK(!munmap(again,P));
    puts("EDGE futex reuse residual=0 OK");
#endif
    return 0;
}
