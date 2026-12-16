// SPDX-License-Identifier: MPL-2.0
#include <stdio.h>
#include <errno.h>
#include <time.h>
#include <unistd.h>
#include <sys/syscall.h>
static long sample(long id, void *p) {
    return syscall(SYS_clock_gettime,id,p) ? -errno : 0;
}
int main(void) {
    setbuf(stdout,NULL);
#ifdef USER_EXCEPTION
    __builtin_trap();
#endif
    struct timespec t={0}, before;
    if (sample(1,&before)) return 1;
    struct timespec delay={0,2000000};
    if (syscall(SYS_clock_nanosleep,1,0,&delay,NULL) || sample(1,&t)) return 2;
    if (t.tv_sec<before.tv_sec || (t.tv_sec==before.tv_sec && t.tv_nsec<=before.tv_nsec)) return 3;
    if (sample(1,NULL)!=-EFAULT || sample(1,&t)) return 4;
    for (long id=0;id<=7;id++) {
        long r=sample(id,&t);
        printf("CLOCK id=%ld ret=%ld\n",id,r);
        if ((r && !(id==3 && r==-EINVAL)) || (!r && (t.tv_nsec<0 || t.tv_nsec>=1000000000))) return 5;
    }
    printf("CLOCK dynamic=%ld\n",sample(-6,&t));
    if (sample(0x100000001L,&t) || sample(2147483647,NULL)!=-EINVAL) return 6;
#ifdef HIGH_BITS
    if (sample(0x100000000L,&t) || sample(0x100000002L,&t)) return 8;
    puts("CLOCK HIGH OK");
#endif
    if (sample(1,&t) || clock_gettime(1,&t)) return 7;
    puts("CLOCK OK");
    return 0;
}
