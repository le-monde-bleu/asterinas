// SPDX-License-Identifier: MPL-2.0
#include <fcntl.h>
#include <sys/mman.h>
#include <sys/syscall.h>
#include <stdio.h>
#include <unistd.h>
#include <errno.h>
#define REQUIRE(x) do { if (!(x)) { printf("HIT FAIL line=%d error=%d\n",__LINE__,errno); return 1; } } while(0)
int main(void) {
    char buf[4096]={42};
    puts("HIT BEGIN");
    syscall(SYS_getpid);
    int a=open("/volume/data",O_CREAT|O_RDWR,0600);
    int b=open("/volume/data",O_RDWR);
    REQUIRE(a>=0 && b>=0);
    REQUIRE(write(a,buf,4096)==4096);
    struct flock l={.l_type=F_WRLCK,.l_whence=SEEK_SET,.l_start=0,.l_len=16};
    REQUIRE(!fcntl(a,F_SETLK,&l));
    l.l_start=3; l.l_len=4; l.l_type=F_UNLCK;
    REQUIRE(!fcntl(b,F_SETLK,&l));
    REQUIRE(!fsync(a));
    REQUIRE(read(b,buf,1)==1 && buf[0]==42);
    char *p=mmap(0,4096,PROT_READ,MAP_SHARED,b,0);
    if (p!=MAP_FAILED) {
        REQUIRE(p[0]==42);
        REQUIRE(!munmap(p,4096));
        puts("HIT map read OK");
    } else printf("HIT map rejected errno=%d\n",errno);
    REQUIRE(!close(a) && !close(b));
    syscall(SYS_getpid);
    puts("HIT END");
    return 0;
}
