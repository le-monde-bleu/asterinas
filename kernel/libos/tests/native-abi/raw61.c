// SPDX-License-Identifier: MPL-2.0
#define _GNU_SOURCE
#include <sched.h>
#include <stdatomic.h>
#include <stdio.h>
#include <stdint.h>
#include <sys/syscall.h>
#include <unistd.h>

// musl's public clone wrapper rejects thread/TLS flags before syscall entry.
// Use the same static musl trampoline as pthread_create, with raw -errno.
extern long __clone(int (*fn)(void *), void *stack, int flags, void *arg,
                    void *ptid, void *tls, void *ctid);

static _Alignas(16) unsigned char stacks[2][65536];
static _Alignas(16) uintptr_t tls[2][64];
static atomic_int ptid[2], ctid[2], seen[2], valid[2];

// The child uses only a successful raw gettid and atomic accesses. It must
// not depend on a libc pthread structure or reuse its parent's TLS.
static int child(void *arg) {
    int i = (intptr_t)arg;
    int id = syscall(SYS_gettid);
    int local;
    uintptr_t here = (uintptr_t)&local;
    atomic_store(&valid[i], id == ptid[i] && __builtin_thread_pointer() == tls[i]
        && here >= (uintptr_t)stacks[i] && here < (uintptr_t)(stacks[i]+sizeof stacks[i]));
    atomic_store(&seen[i],id);
    return 0;
}

int main(void) {
    setbuf(stdout,NULL);
    for (int i=0;i<2;i++) {
        tls[i][0]=(uintptr_t)tls[i];
        ctid[i]=123;
        int flags=0x3d0f00 | (i ? 0x400000 : 0);
        int id=__clone(child,stacks[i]+sizeof stacks[i],flags,(void *)(intptr_t)i,&ptid[i],tls[i],&ctid[i]);
        if (id<=0 || ptid[i]!=id) { printf("RAW FAIL publish %d\n",id);return 1; }
        while(atomic_load(&ctid[i])) syscall(SYS_sched_yield);
        if (!valid[i] || seen[i]!=id || (i && id==ptid[0])) return 2;
        printf("RAW flags=%x parent=%d child=%d clear=0 tls=private stack=private OK\n",flags,id,seen[i]);
    }
    return 0;
}
