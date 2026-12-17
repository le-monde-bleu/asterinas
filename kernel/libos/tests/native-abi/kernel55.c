// SPDX-License-Identifier: MPL-2.0
#define _GNU_SOURCE
#include <errno.h>
#include <poll.h>
#include <signal.h>
#include <pthread.h>
#include <stdio.h>
#include <sys/socket.h>
#include <sys/uio.h>
#include <unistd.h>
#include <string.h>
#define CHECK(x) do { if (!(x)) {printf("KI FAIL %d errno=%d\n",__LINE__,errno);_exit(1);} } while(0)
static pthread_t main_thread;
static volatile sig_atomic_t seen;
static void handler(int sig) { seen=sig; }
static void *interrupt(void *p) {
    usleep(50000);
    CHECK(!pthread_kill(main_thread,SIGUSR1));
    return NULL;
}
int main(void) {
    int p[2];
    CHECK(!socketpair(AF_UNIX,SOCK_STREAM,0,p));
    struct iovec v[]={{"ab",2},{"cd",2}};
    struct msghdr m={.msg_iov=v,.msg_iovlen=2};
    CHECK(sendmsg(p[0],&m,0)==4);
    char b[4]={0};
    struct iovec r[]={{b,2},{b+2,2}};
    CHECK(readv(p[1],r,2)==4 && !memcmp(b,"abcd",4));
    CHECK(writev(p[0],v,2)==4 && read(p[1],b,4)==4);
    m.msg_iovlen=1025;
    CHECK(sendmsg(p[0],&m,0)==-1 && errno==EMSGSIZE);
    puts("KI message OK");
    struct sigaction sa={.sa_handler=handler};
    CHECK(!sigaction(SIGUSR1,&sa,NULL));
    main_thread=pthread_self();
    pthread_t th;
    CHECK(!pthread_create(&th,NULL,interrupt,NULL));
    struct pollfd fd={.fd=p[1],.events=POLLIN};
    int n=poll(&fd,1,1500);
    CHECK(n==-1 && errno==EINTR && seen==SIGUSR1);
    CHECK(!pthread_join(th,NULL));
    CHECK(poll(&fd,1,5)==0);
    puts("KI EINTR cleanup OK");
    return 0;
}
