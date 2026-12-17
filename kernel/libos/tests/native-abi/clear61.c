// SPDX-License-Identifier: MPL-2.0
#define _GNU_SOURCE
#include <errno.h>
#include <pthread.h>
#include <stdatomic.h>
#include <stdio.h>
#include <sys/syscall.h>
#include <unistd.h>

static atomic_int first=111, last=222, armed, proceed;
static void *worker(void *arg) {
    long id=syscall(SYS_gettid);
    if(syscall(SYS_set_tid_address,&first)!=id || syscall(SYS_set_tid_address,&last)!=id)
        _exit(2);
    atomic_store(&armed,1);
    while(!atomic_load(&proceed)) syscall(SYS_sched_yield);
    struct timespec delay={0,50000000};
    syscall(SYS_nanosleep,&delay,NULL);
    syscall(SYS_exit,0);
    return NULL;
}
int main(void) {
    pthread_t t;
    if(pthread_create(&t,NULL,worker,NULL)) return 1;
    while(!atomic_load(&armed)) syscall(SYS_sched_yield);
    struct timespec timeout={2,0};
    atomic_store(&proceed,1);
    long ret=syscall(SYS_futex,&last,0,222,&timeout,NULL,0);
    if(ret!=0 || first!=111 || last!=0) {
        printf("CLEAR FAIL ret=%ld errno=%d first=%d last=%d\n",ret,errno,first,last);
        return 3;
    }
    // SYS_exit bypassed libc teardown. Do not join or reuse the worker stack.
    static const char msg[]="CLEAR old=111 final=0 futex=0 OK\n";
    syscall(SYS_write,1,msg,sizeof(msg)-1);
    syscall(SYS_exit_group,0);
    return 4;
}
