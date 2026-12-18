// SPDX-License-Identifier: MPL-2.0
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/epoll.h>
#include <sys/syscall.h>
#include <unistd.h>
#define OK(x) do { if (!(x)) { printf("M85 FAIL line=%d errno=%d\n",__LINE__,errno); return 1; } } while (0)
static char src[4096], dst[4096];

static int ready(int e, int wr) {
    unsigned long set=1UL<<e;
    long zero[2]={0};
    return syscall(SYS_select,e+1,wr?NULL:&set,wr?&set:NULL,NULL,zero);
}

int main(void) {
    setbuf(stdout,NULL);
    puts("M85 begin");
    int file=0,writeable=0,map=0,event=0,poll=0;
    char *anon=mmap(NULL,4096,PROT_READ|PROT_WRITE,MAP_PRIVATE|MAP_ANONYMOUS,-1,0);
    OK(anon!=MAP_FAILED);
    anon[0]='X';
    OK(!munmap(anon,4096));
    int e=syscall(SYS_eventfd2,0,O_NONBLOCK);
    if(e<0) { OK(errno==ENOSYS); }
    else {
        event=1;
        uint64_t x=5;
        OK(!ready(e,0) && ready(e,1)==1);
        OK(write(e,&x,7)<0 && errno==EINVAL);
        OK(write(e,&x,8)==8 && ready(e,0)==1);
        OK(read(e,&x,7)<0 && errno==EINVAL);
        OK(read(e,&x,8)==8 && x==5 && !ready(e,0));
        OK(!close(e));
    }
    int ep=syscall(SYS_epoll_create1,0);
    if(ep<0) { OK(errno==ENOSYS); }
    else { poll=1; OK(!close(ep)); }
    int f=open("/volume/fixture",O_RDONLY);
    if(f<0) { OK(errno==ENOSYS); }
    else {
        file=1;
        OK(read(f,dst,1)==0 && !close(f));
        int w=open("/volume/test",O_CREAT|O_TRUNC|O_RDWR,0600);
        if(w<0) { OK(errno==EROFS); }
        else {
            writeable=1;
            memset(src,'t',sizeof(src));
            OK(write(w,src,4096)==4096);
            OK(pread(w,dst,4096,0)==4096 && !memcmp(src,dst,4096));
            OK(pread(w,dst,77,4090)==6);
            char *p=mmap(NULL,4096,PROT_READ,MAP_PRIVATE,w,0);
            if(p==MAP_FAILED) { OK(errno==ENODEV); }
            else { map=1; OK(p[0]=='t' && !munmap(p,4096)); }
            OK(!close(w));
        }
    }
    printf("M85 PASS file=%d write=%d map=%d event=%d poll=%d\n",file,writeable,map,event,poll);
    return 0;
}
