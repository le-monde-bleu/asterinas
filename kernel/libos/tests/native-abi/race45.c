// SPDX-License-Identifier: MPL-2.0
#include <fcntl.h>
#include <pthread.h>
#include <stdatomic.h>
#include <stdio.h>
#include <sys/syscall.h>
#include <unistd.h>

static int fd;
static struct { char value; atomic_uchar pinned, resume; } probe = {.value='A'};
static void *writer(void *arg) {
    return (void *)syscall(SYS_pwrite64,fd,&probe,1,123L);
}
int main(void) {
    setbuf(stdout,NULL);
    pthread_t t;
    fd=open("/volume/old-journal",O_CREAT|O_RDWR,0600);
    if(fd<0 || pthread_create(&t,0,writer,0)) return 1;
    while(!atomic_load(&probe.pinned)) syscall(SYS_sched_yield);
    if(close(fd)) return 2;
    int next=open("/volume/new",O_CREAT|O_RDWR,0600);
    if(next!=fd || pwrite(next,"B",1,0)!=1) return 3;
    printf("REUSED fd=%d\n",next);
    atomic_store(&probe.resume,1);
    void *r;
    if(pthread_join(t,&r) || (long)r!=1) return 4;
    int old=open("/volume/old-journal",O_RDONLY);
    char a=0,b=0;
    long x=pread(old,&a,1,123),y=pread(next,&b,1,0);
    printf("RACE old=%ld/%d new=%ld/%d\n",x,a,y,b);
    if(x!=1 || a!='A' || y!=1 || b!='B' || close(old) || close(next)) return 5;
    puts("RACE identity OK");
    return 0;
}
