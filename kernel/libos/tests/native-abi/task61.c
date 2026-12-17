// SPDX-License-Identifier: MPL-2.0
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <pthread.h>
#include <stdint.h>
#include <stdatomic.h>
#include <stdio.h>
#include <string.h>
#include <sys/syscall.h>
#include <unistd.h>

#define CHECK(x) do { if (!(x)) { printf("TASK FAIL line=%d errno=%d\n",__LINE__,errno); _exit(1); } } while(0)
static _Thread_local volatile int local = 19;
static atomic_int ready, turn, entered;
static int file, alias;
static long ids[3];
static uintptr_t addresses[3];

static void *worker(void *arg) {
    int i=(int)(intptr_t)arg;
    CHECK(local==19);
    local=100+i;
    ids[i]=syscall(SYS_gettid);
    addresses[i]=(uintptr_t)&local;
    atomic_fetch_add(&ready,1);
    while(atomic_load(&turn)!=i+1) syscall(SYS_sched_yield);
    CHECK(local==100+i && syscall(SYS_gettid)==ids[i]);
    char b;
    CHECK(read(file,&b,1)==1 && b=='B'+i);
    if (i==2) CHECK(close(alias)==0);
    atomic_fetch_add(&turn,1);
    return (void *)(intptr_t)local;
}

#ifdef GUEST_REJECT
// musl's public clone wrapper rejects thread/TLS flags before syscall entry.
// Use the same static musl trampoline as pthread_create, with raw -errno.
extern long __clone(int (*fn)(void *), void *stack, int flags, void *arg,
                    void *ptid, void *tls, void *ctid);
static _Alignas(16) char stack[32768];
static int unexpected(void *unused) {
    atomic_fetch_add(&entered,1);
    syscall(SYS_exit,1);
    return 1;
}
static void reject(void) {
    int word=123;
    const int flags=0x7d0f00;
    for(int i=0;i<40;i++) {
        CHECK(__clone(unexpected,stack+sizeof stack,flags,NULL,(void *)-1,NULL,&word)==-EFAULT);
        CHECK(word==123 && !atomic_load(&entered));
    }
    CHECK(syscall(SYS_clone,flags,0,&word,&word,0)==-1 && errno==EINVAL);
    CHECK(syscall(SYS_clone,flags,stack+sizeof stack,&word,&word,-1L)==-1 && errno==EINVAL);
    CHECK(syscall(SYS_clone,flags|0x100000000UL,stack+sizeof stack,&word,&word,0)==-1 && errno==EINVAL);
    CHECK(word==123 && !atomic_load(&entered));
    puts("TASK rollback 40 EFAULT invalid stack TLS flags OK");
}
#endif

int main(int argc, char **argv) {
    setbuf(stdout,NULL);
    CHECK(argc==2);
    CHECK(syscall(SYS_clone,0x10000,0,0,0,0)==-1 && errno==EINVAL);
#ifdef GUEST_REJECT
    reject();
#endif
    local=77;
    file=open(argv[1],O_RDWR|O_CREAT|O_TRUNC,0600);
    CHECK(file>=0 && pwrite(file,"ABCDE",5,0)==5);
    alias=dup(file);
    CHECK(alias>=0);
    char b;
    CHECK(read(file,&b,1)==1 && b=='A');
    pthread_t threads[3];
    for(int i=0;i<3;i++) CHECK(!pthread_create(&threads[i],NULL,worker,(void *)(intptr_t)i));
    while(atomic_load(&ready)!=3) syscall(SYS_sched_yield);
    const long me=syscall(SYS_gettid);
    for(int i=0;i<3;i++) {
        CHECK(ids[i]>0 && ids[i]!=me && addresses[i]!=(uintptr_t)&local);
        for(int j=0;j<i;j++) CHECK(ids[i]!=ids[j] && addresses[i]!=addresses[j]);
    }
    atomic_store(&turn,1);
    for(int i=0;i<3;i++) {
        void *result;
        CHECK(!pthread_join(threads[i],&result) && (intptr_t)result==100+i);
    }
    CHECK(local==77 && atomic_load(&turn)==4);
    CHECK(read(file,&b,1)==1 && b=='E');
    CHECK(read(alias,&b,1)==-1 && errno==EBADF);
    CHECK(!close(file));
    puts("TASK TLS=4 identities=4 shared-offset=ABCDE close=EBADF joined=3 OK");
    return 0;
}
