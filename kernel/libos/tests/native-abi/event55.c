// SPDX-License-Identifier: MPL-2.0
#define _GNU_SOURCE
#include <sys/syscall.h>
#include <sys/epoll.h>
#include <sys/eventfd.h>
#include <sys/select.h>
#include <unistd.h>
#include <stdio.h>
#include <errno.h>
#include <pthread.h>
#include <stdint.h>
#define CHECK(x) do { if (!(x)) { printf("EV FAIL %d errno=%d\n", __LINE__, errno); _exit(1); } } while (0)
static int ep, fd;
static uint64_t one = 1;
static struct epoll_event in = {.events=EPOLLIN, .data.u64=55}, out;
static long receive(int ms) { return syscall(SYS_epoll_wait, ep, &out, 1, ms, 0); }
static void *worker(void *p) {
#ifdef PIN
    if (p) return (void *)receive(1000);
#endif
    struct timespec ts={0,10000000};
    syscall(SYS_nanosleep,&ts,NULL);
    CHECK(write(fd,&one,8)==8);
    return NULL;
}
int main(void) {
    pthread_t th;
    ep=syscall(SYS_epoll_create1,0);
    fd=syscall(SYS_eventfd2,0,EFD_NONBLOCK);
    CHECK(ep>=0 && fd>=0);
    CHECK(syscall(SYS_epoll_ctl,ep,1,fd,&in)==0);
    CHECK(syscall(SYS_epoll_ctl,ep,1,fd,&in)==-1 && errno==EEXIST);
    CHECK(receive(5)==0);
    CHECK(!pthread_create(&th,NULL,worker,NULL));
    CHECK(receive(1000)==1 && out.data.u64==55);
    CHECK(!pthread_join(th,NULL));
    fd_set set;
    FD_ZERO(&set); FD_SET(fd,&set);
    struct timeval tv={0};
    CHECK(syscall(SYS_select,fd+1,&set,NULL,NULL,&tv)==1 && FD_ISSET(fd,&set));
    puts("EV timeout duplicate wake select OK");
#ifdef PIN
    for (long close_fd=0; close_fd<=1; ++close_fd) {
        CHECK(syscall(0x7f47,4)==4);
        CHECK(!pthread_create(&th,NULL,worker,(void *)1));
        int i=0;
        while(syscall(0x7f47,99)!=104 && ++i<100000) syscall(SYS_sched_yield);
        CHECK(i<100000);
        if (close_fd) {
            CHECK(!close(fd));
            CHECK(syscall(SYS_eventfd2,1,EFD_NONBLOCK)==fd);
        } else CHECK(!syscall(SYS_epoll_ctl,ep,2,fd,NULL));
        in.data.u64++;
        CHECK(!syscall(SYS_epoll_ctl,ep,1,fd,&in));
        syscall(0x7f47,0);
        void *got;
        CHECK(!pthread_join(th,&got));
        CHECK((long)got==1 && out.data.u64==in.data.u64);
        printf("EV fresh close=%ld token=%lu\n",close_fd,(unsigned long)out.data.u64);
    }
#endif
    CHECK(!syscall(SYS_epoll_ctl,ep,2,fd,NULL));
    CHECK(syscall(SYS_epoll_ctl,ep,2,fd,NULL)==-1 && errno==ENOENT);
    CHECK(receive(0)==0);
    CHECK(!close(fd) && !close(ep));
    puts("EV cancel OK");
    return 0;
}
