// SPDX-License-Identifier: MPL-2.0
#include <pthread.h>
#include <stdatomic.h>
#include <stdio.h>
#include <unistd.h>
#include <sys/syscall.h>
static atomic_int ready;
static _Thread_local int local;
static void *work(void *arg) {
    int id=(int)(long)arg;
    local=id;
    atomic_fetch_add(&ready,1);
    // No syscall or voluntary yield. All three workers must run in parallel.
    unsigned long n;
    for(n=0;n<2000000000UL && atomic_load(&ready)<3;n++) {}
    if(atomic_load(&ready)!=3 || local!=id) return (void*)1;
    for(int i=0;i<100;i++) {
        struct {long sec,nsec;} t;
        if(syscall(SYS_clock_gettime,1,&t)) return (void*)2;
    }
    return 0;
}
int main(void) {
    setbuf(stdout,NULL);
    pthread_t ts[3];
    for(long i=0;i<3;i++) if(pthread_create(&ts[i],0,work,(void*)(i+1))) return 1;
    for(int i=0;i<3;i++){void *r;if(pthread_join(ts[i],&r)||r) return 2;}
    puts("PARALLEL OK threads=3");
    return 0;
}
