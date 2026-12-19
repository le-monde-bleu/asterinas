// SPDX-License-Identifier: MPL-2.0
#include <errno.h>
#include <fcntl.h>
#include <stdio.h>
#include <unistd.h>
#include <sys/mman.h>
#define OK(x) do { if (!(x)) { printf("LEASE FAIL %d errno=%d\n",__LINE__,errno); _exit(1); } } while (0)
static long base[4];
static void counts(int nodes,int pages,int leases,int slots)
{
    int want[] = {nodes,pages,leases,slots};
    for (int i=0; i<4; i++) {
        long delta = syscall(0x7f04,6+i)-base[i];
        if (delta!=want[i]) printf("count %d got=%ld want=%d\n",i,delta,want[i]);
        OK(delta==want[i]);
    }
}
int main(void)
{
    setbuf(stdout,NULL);
    for (int i=0;i<4;i++) {
        base[i]=syscall(0x7f04,6+i);
        OK(base[i]>=0);
    }
    for(int round=0;round<16;round++) {
        int fd=open("/volume/lease",O_CREAT|O_EXCL|O_RDWR,0600);
        OK(fd>=0 && !ftruncate(fd,4096));
        char *a=mmap(0,4096,PROT_READ|PROT_WRITE,MAP_SHARED,fd,0);
        char *b=mmap(0,4096,PROT_READ|PROT_WRITE,MAP_SHARED,fd,0);
        OK(a!=MAP_FAILED && b!=MAP_FAILED);
        counts(1,1,2,1);
        *a=42;
        OK(*b==42 && !close(fd) && !munmap(a,4096));
        counts(1,1,1,0);
        OK(!syscall(0x7f04,5) && !munmap(b,4096));
        counts(1,1,0,0);
        fd=open("/volume/lease",O_RDWR);
        char value=0;
        OK(fd>=0 && pread(fd,&value,1,0)==1 && value==42);
        OK(ftruncate(fd,0)<0 && errno==EBUSY);
        a=mmap(0,4096,PROT_READ|PROT_WRITE,MAP_SHARED,fd,0);
        OK(a!=MAP_FAILED && *a==42);
        counts(1,1,1,1);
        *a=43;
        OK(!munmap(a,4096));
        counts(1,0,0,1);
        OK(pread(fd,&value,1,0)==1 && value==43);
        OK(!unlink("/volume/lease") && !close(fd));
        counts(0,0,0,0);
    }
    puts("LEASE rounds=16 failed=1/1/0/0 retried=1/0/0/1 final=0/0/0/0 OK");
    return 0;
}
