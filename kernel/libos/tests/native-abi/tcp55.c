// SPDX-License-Identifier: MPL-2.0
#define _GNU_SOURCE
#include <sys/syscall.h>
#include <sys/socket.h>
#include <sys/uio.h>
#include <sys/epoll.h>
#include <netinet/in.h>
#include <unistd.h>
#include <stdio.h>
#include <errno.h>
#include <stdint.h>
#include <fcntl.h>
#include <string.h>
#define CHECK(x) do { if (!(x)) { printf("TCP FAIL %d errno=%d\n", __LINE__, errno); _exit(1); } } while (0)
static char payload[131072];
static int ep;
static void monitor(int fd, int op, int mask) {
    struct epoll_event e = {.events=mask,.data.fd=fd};
    CHECK(!syscall(SYS_epoll_ctl,ep,op,fd,&e));
}
static void ready(int fd) {
    struct epoll_event e;
    CHECK(syscall(SYS_epoll_wait,ep,&e,1,8000,0)==1 && e.data.fd==fd);
}
int main(void) {
    setbuf(stdout,NULL);
    int l=socket(AF_INET,SOCK_STREAM|SOCK_NONBLOCK,0);
    struct sockaddr_in a={.sin_family=AF_INET,.sin_port=htons(11211)};
    CHECK(l>=3 && !bind(l,(void *)&a,sizeof a) && !listen(l,8));
    ep=syscall(SYS_epoll_create1,0);
    monitor(l,1,EPOLLIN);
    puts("TCP listen OK");
    ready(l);
    int f=syscall(SYS_accept4,l,NULL,NULL,SOCK_NONBLOCK);
    CHECK(f>=3);
    CHECK(!close(l));
    monitor(f,1,EPOLLIN);
    ready(f);
    char r[4]={0};
    struct iovec v[2]={{r,1},{r+1,3}};
    CHECK(syscall(SYS_readv,f,v,2)==4 && !memcmp(r,"PING",4));
    long empty=syscall(SYS_readv,f,v,2);
    int err=errno;
    printf("TCP empty=%ld errno=%d\n",empty,err);
    CHECK(empty==-1 && err==EAGAIN);
    CHECK(syscall(SYS_writev,f,v,2)==4);
    v[0]=(struct iovec){payload,SIZE_MAX};
    CHECK(syscall(SYS_writev,f,v,2)==-1 && errno==EINVAL);
    CHECK(syscall(SYS_readv,f,v,1025)==-1 && errno==EINVAL);
    struct msghdr m={.msg_iov=v,.msg_iovlen=1025};
    CHECK(sendmsg(f,&m,0)==-1 && errno==EMSGSIZE);
    m.msg_iovlen=2;
    v[0]=(struct iovec){r,4};
    v[1]=(struct iovec){(void *)-1,4};
    CHECK(sendmsg(f,&m,0)==4);
    puts("TCP vectors bounds prefix EAGAIN OK");
    monitor(f,3,EPOLLOUT);
    memset(payload,'Q',sizeof payload);
    m.msg_iovlen=1;
    v[0]=(struct iovec){payload,sizeof payload};
    long n=sendmsg(f,&m,0);
    CHECK(n>0 && n<sizeof payload);
    printf("TCP partial=%ld\n",n);
    CHECK(syscall(SYS_fcntl,f,F_SETFL,0)==0);
    long done=n, waits=0;
    const long target=8*1024*1024;
    while(done<target) {
        v[0].iov_len=target-done>sizeof payload?sizeof payload:target-done;
        n=sendmsg(f,&m,MSG_DONTWAIT);
        if(n<0 && errno==EAGAIN) { waits++;ready(f);continue; }
        CHECK(n>0);
        done+=n;
    }
    printf("TCP sent=%ld waits=%ld\n",done,waits);
    CHECK(waits>0);
    CHECK(!(syscall(SYS_fcntl,f,F_GETFL,0)&O_NONBLOCK));
    v[0]=(struct iovec){r,1};
    CHECK(syscall(SYS_readv,f,v,1)==1 && r[0]=='!');
    puts("TCP blocking readv OK");
    CHECK(!close(f) && !close(ep));
    puts("TCP close OK");
    return 0;
}
