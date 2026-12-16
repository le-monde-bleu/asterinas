// SPDX-License-Identifier: MPL-2.0
#include <pthread.h>
#include <errno.h>
#include <unistd.h>
#include <sys/syscall.h>
static void *work(void *p) { return p; }
int main(void) {
    for (int stage=0;stage<=2;stage+=2) for (int i=0;i<8;i++) {
        pthread_t t;
        if (syscall(0x7f03,stage) || pthread_create(&t,0,work,0)!=EAGAIN
            || syscall(0x7f03,1)!=0) return 1;
        if (pthread_create(&t,0,work,(void*)42)) return 2;
        void *value;
        if (pthread_join(t,&value) || value!=(void*)42) return 3;
        while (syscall(0x7f03,1)) syscall(SYS_sched_yield);
    }
    static const char ok[]="ROLLBACK task=16 retries=16 live=0\n";
    syscall(SYS_write,1,ok,sizeof(ok)-1);
    return 0;
}
