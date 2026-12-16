// SPDX-License-Identifier: MPL-2.0
#include <stdio.h>
#include <errno.h>
#include <stdint.h>
#include <sys/mman.h>
#include <sys/syscall.h>
#include <unistd.h>
#include <fcntl.h>
#include <time.h>
#include <string.h>
#include "input.h"
static int fails;
static void test(const char *label, long r, int expected)
{
    if (r<0) r=-errno;
    printf("CROSS %s got=%ld want=%d\n",label,r,expected);
    fails+=r!=expected;
}
int main(int argc,char **argv){
    setbuf(stdout,NULL);
    if(argc!=2)return 1;
    int fd=open(argv[1],O_RDWR|O_CREAT|O_TRUNC,0600);
    if(fd<0 || pwrite(fd,input,128,0)!=128)return 2;
    unsigned char *p=mmap(NULL,8192,PROT_READ|PROT_WRITE,MAP_PRIVATE|MAP_ANONYMOUS,-1,0);
    if(p==MAP_FAILED)return 3;
    struct timespec ts;
    test("T08-high",syscall(SYS_clock_gettime,0x100000001L,&ts),0);
    test("T04-both",syscall(SYS_clock_gettime,0x7fffffff,NULL),-EINVAL);
    test("T06-good",syscall(SYS_clock_gettime,1,p+4088),0);
    test("P08-good",syscall(SYS_pread64,fd,p+4088,16,0),16);
    fails+=memcmp(p+4088,input,16)!=0;
    test("unmap",munmap(p+4096,4096),0);
    test("T06-split",syscall(SYS_clock_gettime,1,p+4088),-EFAULT);
    test("T05-ro",syscall(SYS_clock_gettime,1,input),-EFAULT);
    test("P08-ro",syscall(SYS_pread64,fd,input,16,0),-EFAULT);
    long result=syscall(SYS_pread64,fd,p+4088,16,0);
    printf("CROSS partial=%ld\n",result<0?-errno:result);
    fails+=!((result<0 && errno==EFAULT)||result==8);
    test("P08-recover",syscall(SYS_pread64,fd,p,16,0),16);
    test("T06-recover",syscall(SYS_clock_gettime,1,&ts),0);
    close(fd);
    fd=open(argv[1],O_WRONLY);
    if(fd<0)return 4;
    test("P07-writeonly",syscall(SYS_pread64,fd,p,16,0),-EBADF);
    test("P07-close",close(fd),0);
    test("P08-unmap",munmap(p,4096),0);
    printf("CROSS_END failures=%d\n",fails);
    return !!fails;
}
