// SPDX-License-Identifier: MPL-2.0
#include <pthread.h>
#include <stdatomic.h>
#include <sys/syscall.h>
#include <fcntl.h>
#include <string.h>
#include <stdio.h>
#include <errno.h>
#include <unistd.h>

static atomic_int parent = 1, ready;
static atomic_int shared;
static int fd;
static void *work(void *unused) {
    atomic_store(&ready, 1);
    while (atomic_load(&parent)) syscall(SYS_sched_yield);
#ifdef CHECK_RETIRED_TARGET
    // Guest leader is TID 1. clear_child_tid, not CPU unbind, publishes exit.
    if (syscall(SYS_tkill, 1, 0) != -1 || errno != ESRCH)
        syscall(SYS_exit, 1);
    static const char retired[] = "PARENT clear=0 target=ESRCH\n";
    syscall(SYS_write, 1, retired, sizeof(retired)-1);
#endif
    struct { long sec, nsec; } t;
    unsigned char bytes[16];
    if (atomic_load(&shared) != 42 || syscall(SYS_clock_gettime, 1, &t)
        || syscall(SYS_pread64, fd, bytes, sizeof(bytes), 0) != sizeof(bytes)
        || memcmp(bytes, "main-exit-check!", 16))
        syscall(SYS_exit, 1);
    static const char ok[] = "MAIN EXIT worker memory=file=clock=ok\n";
    syscall(SYS_write, 1, ok, sizeof(ok)-1);
    syscall(SYS_exit, 0);
    return 0;
}
int main(int argc, char **argv) {
    pthread_t t;
    setbuf(stdout, NULL);
    printf("PARENT argc=%d\n",argc);
    if (argc != 2) return 1;
    fd=open(argv[1], O_RDWR|O_CREAT|O_TRUNC,0600);
    long wrote=fd<0 ? -1 : syscall(SYS_pwrite64,fd,"main-exit-check!",16,0);
    printf("PARENT fd=%d wrote=%ld errno=%d\n",fd,wrote,errno);
    if(fd<0 || wrote!=16 || syscall(SYS_set_tid_address,&parent)<=0) return 1;
    int rc=pthread_create(&t,0,work,0);
    printf("PARENT create=%d\n",rc);
    if(rc) return 1;
    while (!atomic_load(&ready)) syscall(SYS_sched_yield);
    atomic_store(&shared, 42);
    syscall(SYS_exit, 0);
    return 2;
}
