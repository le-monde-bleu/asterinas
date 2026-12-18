// SPDX-License-Identifier: MPL-2.0
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <stdint.h>
#include <stdio.h>
#include <sys/mman.h>
#include <sys/syscall.h>
#include <unistd.h>
#define OK(x) do { if (!(x)) { printf("O85 FAIL line=%d errno=%d\n", __LINE__,errno); return 1; } } while (0)
#define BAD(x,e) OK((x)==-1 && errno==(e))
int main(void) {
    setbuf(stdout,NULL);
    puts("O85 begin");
    OK(syscall(SYS_getpid)>0);
    int f=open("/volume/a85",O_CREAT|O_RDWR|O_TRUNC,0600);
    OK(f>=3 && write(f,"abc",3)==3 && pwrite(f,"X",1,1)==1);
    int r=open("/volume/a85",O_RDONLY);
    char b[8]={0};
    OK(r>=3 && read(r,b,1)==1 && b[0]=='a' && pread(r,b,1,2)==1 && b[0]=='c');
    OK(read(r,b,6)==2 && b[0]=='X' && b[1]=='c' && read(r,b,1)==0);
    BAD(write(r,b,1),EBADF);
    OK(!close(f) && !close(r));
    puts("O85 file OK");
    int e=syscall(SYS_eventfd2,7,O_NONBLOCK);
    OK(e>=3);
    char *p=mmap(NULL,4096,PROT_READ,MAP_PRIVATE|MAP_ANONYMOUS,-1,0);
    OK(p!=MAP_FAILED);
    BAD(syscall(SYS_read,e,p,8),EFAULT);
    uint64_t x=0;
    long n=read(e,&x,8);
    printf("O85 fault next=%ld errno=%d value=%lu\n",n,n<0?errno:0,(unsigned long)x);
    OK((n<0 && errno==EAGAIN) || (n==8 && x==7));
    OK(!munmap(p,4096));
    BAD(read(e,&x,8),EAGAIN);
    x=UINT64_MAX;
    BAD(write(e,&x,8),EINVAL);
    x--;
    OK(write(e,&x,8)==8);
    x=1;
    BAD(write(e,&x,8),EAGAIN);
    OK(read(e,&x,8)==8 && x==UINT64_MAX-1);
    OK(!close(e));
    OK(syscall(SYS_getpid)>0);
    puts("O85 event OK");
    return 0;
}
