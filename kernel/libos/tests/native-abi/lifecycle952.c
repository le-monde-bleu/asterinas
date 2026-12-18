// SPDX-License-Identifier: MPL-2.0
#define _GNU_SOURCE
#include <sys/wait.h>
#include <sys/mman.h>
#include <errno.h>
#include <fcntl.h>
#include <pthread.h>
#include <stdatomic.h>
#include <stdio.h>
#include <stdlib.h>
#include <unistd.h>
#include <signal.h>
#include <setjmp.h>
#define OK(c) do { if (!(c)) { printf("FAIL line=%d errno=%d\n",__LINE__,errno); _exit(1); } } while(0)

static volatile sig_atomic_t interrupted;
static void cancel(int sig) { interrupted = sig; }
static void waiter(int fd) {
    struct flock l={.l_type=F_WRLCK,.l_whence=SEEK_SET,.l_len=1};
    OK(fcntl(fd,F_SETLK,&l)==0);
    int p[2];
    OK(!pipe(p));
    pid_t pid=fork();
    OK(pid>=0);
    if(!pid) {
        struct sigaction sa={.sa_handler=cancel};
        sigemptyset(&sa.sa_mask);
        OK(!sigaction(SIGUSR1,&sa,0));
        OK(fcntl(fd,F_SETLK,&l)==-1 && (errno==EAGAIN||errno==EACCES));
        OK(write(p[1],"w",1)==1);
        OK(fcntl(fd,F_SETLKW,&l)==-1 && errno==EINTR && interrupted==SIGUSR1);
        OK(fcntl(fd,F_SETLK,&l)==-1 && (errno==EAGAIN||errno==EACCES));
        _exit(0);
    }
    char b;
    OK(read(p[0],&b,1)==1);
    usleep(30000);
    OK(!kill(pid,SIGUSR1));
    int status;
    OK(waitpid(pid,&status,0)==pid && status==0);
    l.l_type=F_UNLCK;
    OK(!fcntl(fd,F_SETLK,&l));
    OK(!close(p[0])&&!close(p[1]));
}

static sigjmp_buf jump;
static volatile sig_atomic_t cause;
static void fault(int sig) { cause=sig; siglongjmp(jump,1); }
static atomic_int phase;
static unsigned char *map;
static void *reader(void *arg) {
    while(!atomic_load(&phase)) sched_yield();
    if(!sigsetjmp(jump,1)) {
        volatile unsigned char byte=map[4096];
        OK(byte==42);
    }
    while(atomic_load(&phase)!=2) sched_yield();
    cause=0;
    if(!sigsetjmp(jump,1)) {
        volatile unsigned char stale=map[4096];
        printf("FAIL stale=%d\n",stale);
        _exit(1);
    }
    OK(cause==SIGBUS || cause==SIGSEGV);
    return NULL;
}
int main(void) {
    setbuf(stdout,NULL);
    alarm(30);
    int a=open("/volume/cancel",O_CREAT|O_RDWR|O_TRUNC,0600);
    OK(a>=0);
    for(int i=0;i<8;i++) waiter(a);
    puts("CANCEL EINTR owner held pipe closed rounds=8");
    struct sigaction sa={.sa_handler=fault};
    sigemptyset(&sa.sa_mask);
    OK(!sigaction(SIGBUS,&sa,0)&&!sigaction(SIGSEGV,&sa,0));
    int bus=0;
    for(int i=0;i<16;i++) {
        OK(pwrite(a,"*",1,4096)==1);
        map=mmap(NULL,8192,PROT_READ,MAP_SHARED,a,0);
        OK(map!=MAP_FAILED);
        atomic_store(&phase,0);
        pthread_t t;
        OK(!pthread_create(&t,NULL,reader,NULL));
        atomic_store(&phase,1);
        if(i%2) sched_yield();
        OK(!ftruncate(a,4096));
        atomic_store(&phase,2);
        OK(!pthread_join(t,NULL));
        bus+=cause==SIGBUS;
        OK(!munmap(map,8192));
        OK(!ftruncate(a,8192));
        char z=1;
        OK(pread(a,&z,1,4096)==1&&!z);
    }
    printf("FAULT revoked=16 bus=%d segv=%d regrow=zero\n",bus,16-bus);
    OK(!close(a)&&!unlink("/volume/cancel"));
    return 0;
}
