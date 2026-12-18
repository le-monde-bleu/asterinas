// SPDX-License-Identifier: MPL-2.0
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <pthread.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/syscall.h>
#include <unistd.h>

#define OK(x) do { if (!(x)) { printf("P85 FAIL line=%d errno=%d\n",__LINE__,errno); return 1; } } while (0)
static char data[4096];
static int e;
static void *producer(void *arg) {
    uint64_t one=1;
    for(int i=0;i<256;i++)
        if(write(e,&one,8)!=8) return (void *)1;
    return NULL;
}

int main(void) {
    setbuf(stdout,NULL);
    int f=open("/volume/progress",O_CREAT|O_TRUNC|O_RDWR,0600);
    OK(f>=3);
    char *a=mmap(NULL,8192,PROT_READ|PROT_WRITE,MAP_PRIVATE|MAP_ANONYMOUS,-1,0);
    OK(a!=MAP_FAILED);
    memset(data,'X',4096);
    data[1536]='Y'; data[3073]='Z'; data[3074]='W';
    OK(write(f,data,4096)==4096 && !close(f));
    f=open("/volume/progress",O_RDWR);
    OK(f>=3);
    OK(!mprotect(a+4096,4096,PROT_READ));
    OK(read(f,a+4096,0)==0);
    OK(read(f,a+4096,1)==-1 && errno==EFAULT);
    ssize_t n=read(f,a+2560,4096);
    printf("P85 partial=%ld\n",(long)n);
    OK(n==1536 && !memcmp(a+2560,data,n));
    OK(read(f,a,1)==1 && a[0]=='Y');
    OK(!munmap(a+4096,4096));
    OK(syscall(SYS_read,f,a+4096,1)<0 && errno==EFAULT);

    n=write(f,a+2560,4096);
    printf("P85 write=%ld\n",(long)n);
    OK(n==1536 && read(f,a,1)==1 && a[0]=='Z');
    OK(pread(f,data,1536,1537)==1536 && !memcmp(a+2560,data,1536));
    OK(syscall(SYS_pwrite64,f,a,2,INT64_MAX)<0);
    printf("P85 overflow errno=%d\n",errno);
    OK(read(f,a,1)==1 && a[0]=='W' && !close(f));
    f=open("/volume/progress",O_RDWR|O_APPEND);
    if(f<0) { OK(errno==EINVAL); puts("P85 append unsupported"); }
    else {
        OK(write(f,"A",1)==1 && pwrite(f,"B",1,0)==1);
        OK(pread(f,a,1,0)==1);
        long pos=lseek(f,0,SEEK_CUR);
        printf("P85 append first=%c pos=%ld size=%ld\n",a[0],pos,(long)lseek(f,0,SEEK_END));
        OK(!close(f));
    }
    OK(!munmap(a,4096));
    e=syscall(SYS_eventfd2,1,O_NONBLOCK);
    uint64_t x=0,total=0;
    OK(e>=3);
    n=syscall(SYS_read,e,(void *)(UINTPTR_MAX-3),8);
    OK(n<0 && errno==EFAULT);
    n=read(e,&x,8);
    printf("P85 precheck next=%ld value=%lu\n",(long)n,(unsigned long)x);
    OK((n==8 && x==1) || (n<0 && errno==EAGAIN));
    pthread_t t;
    OK(!pthread_create(&t,NULL,producer,NULL));
    for(int i=0;total<256 && i<100000;i++) {
        if(read(e,&x,8)==8) total+=x;
        else { OK(errno==EAGAIN); syscall(SYS_sched_yield); }
    }
    void *ret=NULL;
    OK(!pthread_join(t,&ret) && !ret && total==256);
    OK(read(e,&x,8)<0 && errno==EAGAIN && !close(e));
    OK(read(e,&x,8)<0 && errno==EBADF);
    puts("P85 PASS count=256");
    return 0;
}
