// SPDX-License-Identifier: MPL-2.0
#include <pthread.h>
#include <stdatomic.h>
#include <errno.h>
#include <stdio.h>
#include <sys/syscall.h>
#include <unistd.h>
static atomic_int release_workers, ready;
static void *worker(void *unused) {
    atomic_fetch_add(&ready, 1);
    while (!atomic_load(&release_workers)) syscall(SYS_sched_yield);
    return (void *)42;
}
int main(void) {
    pthread_t t[32], retry;
    for (int round=0; round<3; ++round) {
        atomic_store(&ready,0); atomic_store(&release_workers,0);
        for(int i=0;i<32;++i) if(pthread_create(&t[i],0,worker,0)) return 1;
        while(atomic_load(&ready)!=32) syscall(SYS_sched_yield);
        if(pthread_create(&retry,0,worker,0)!=EAGAIN) return 2;
        atomic_store(&release_workers,1);
        for(int i=0;i<32;++i) { void *r; if(pthread_join(t[i],&r)||r!=(void*)42) return 3; }
        int result;
        do { result=pthread_create(&retry,0,worker,0); if(result==EAGAIN) syscall(SYS_sched_yield); } while(result==EAGAIN);
        if(result || pthread_join(retry,0)) return 4;
    }
    puts("THREAD LIMIT rounds=3 rejected=3 recovered=3 joined=99");
    return 0;
}
