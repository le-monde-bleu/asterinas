// SPDX-License-Identifier: MPL-2.0
#include <errno.h>
#include <fcntl.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <sys/syscall.h>
#include <time.h>
#include <unistd.h>
#include "input.h"

static unsigned char buf[8208];
static int failures;
static long call_read(int fd, void *p, size_t n, int64_t off)
{
    long r = syscall(SYS_pread64, fd, p, n, off);
    return r < 0 ? -errno : r;
}
static void check(const char *name, long got, long want)
{
    printf("H03 %s got=%ld expected=%ld\n", name, got, want);
    failures += got != want;
}
static int clock_test(void)
{
    struct { long a; struct timespec t; long b; } x = {111,{0,0},222};
    int faults = 0;
    int64_t first = 0, last = 0;
    for (int i = 0; i < 10000; ++i) {
        if (syscall(SYS_clock_gettime,CLOCK_MONOTONIC,&x.t)) return 1;
        int64_t now = x.t.tv_sec * INT64_C(1000000000) + x.t.tv_nsec;
        if (!i) first = now;
        faults += now < last || x.t.tv_nsec < 0 || x.t.tv_nsec >= 1000000000;
        last = now;
    }
    check("T01-T02", faults + (first == last) + (x.a != 111 || x.b != 222), 0);
    check("T05", syscall(SYS_clock_gettime,1,0) < 0 ? -errno : 0, -EFAULT);
    check("T08-libc", clock_gettime(CLOCK_MONOTONIC,&x.t),0);
    return 0;
}
int main(int argc, char **argv)
{
    setbuf(stdout,NULL);
    if (argc!=2 || clock_test()) return 1;
    int fd = open(argv[1],O_CREAT|O_RDWR|O_TRUNC,0600);
    if (fd < 0) {printf("OPEN %d\n",errno);return 1;}
    size_t n=sizeof(input), pos=0;
    while(pos<n) {
        long r=syscall(SYS_pwrite64,fd,input+pos,n-pos,pos);
        if(r<=0) {printf("WRITE %d\n",errno);return 1;}
        pos+=r;
    }
    long starts[]={0,0,0,37,4095,n-7,n,n+1,0,0};
    size_t lengths[]={16,128,4096,128,4096,128,128,128,4097,8192};
    for(unsigned i=0;i<10;i++){
        size_t need=starts[i]>=n?0:n-starts[i];
        if(need>lengths[i])need=lengths[i];
        memset(buf,0xa5,sizeof(buf));
        long r=call_read(fd,buf+1,lengths[i],starts[i]);
        printf("H03 segment=%u first=%ld\n",i,r);
        long total=r;
        while(r>0 && total<(long)need){
            r=call_read(fd,buf+1+total,need-total,starts[i]+total);
            if(r>0) total+=r;
        }
        check("P01-04",total,need);
        if(need && memcmp(input+starts[i],buf+1,need)) failures++;
        if(buf[0]!=0xa5 || buf[1+need]!=0xa5) failures++;
    }
    check("P05",call_read(fd,buf,0,0),0);
    check("P05-badfd",call_read(-1,buf,0,0),-EBADF);
    check("P06-neg",call_read(fd,buf,1,-1),-EINVAL);
    check("P06-both",call_read(-1,buf,1,-1),-EINVAL);
    check("P06-overflow",call_read(fd,buf,4,INT64_MAX),-EINVAL);
    check("P08",call_read(fd,NULL,1,0),-EFAULT);
    check("after-fault",call_read(fd,buf,16,0),16);
    close(fd);
    check("P07",call_read(fd,buf,1,0),-EBADF);
    printf("H03 BEFORE_INVALID failures=%d\n",failures);
    check("T04",syscall(SYS_clock_gettime,0x7fffffff,&(struct timespec){0})<0?-errno:0,-EINVAL);
    check("T04-recover",syscall(SYS_clock_gettime,1,&(struct timespec){0}),0);
    printf("H03 END failures=%d\n",failures);
    return !!failures;
}
