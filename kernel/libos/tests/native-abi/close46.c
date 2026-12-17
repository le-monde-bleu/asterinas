// SPDX-License-Identifier: MPL-2.0
// Run with pin46.py in an isolated Ext2 guest only.
#include <errno.h>
#include <fcntl.h>
#include <pthread.h>
#include <stdio.h>
#include <sys/epoll.h>
#include <sys/syscall.h>
#include <unistd.h>

#define CHECK(x) do { if (!(x)) { printf("CLOSE FAIL line=%d errno=%d\n", __LINE__, errno); return 1; } } while (0)
static int fd;

static void *closer(void *unused) {
    return (void *)(long)(syscall(SYS_close, fd) == -1 ? errno : 0);
}

int main(void) {
    setbuf(stdout, NULL);
    fd = open("/volume/ticket-journal", O_CREAT|O_RDWR, 0600);
    CHECK(fd >= 3 && pwrite(fd,"X",1,0) == 1);
    int ep = syscall(SYS_epoll_create1,0);
    struct epoll_event event = {.events = EPOLLIN};
    CHECK(ep >= 0 && !syscall(SYS_epoll_ctl,ep,EPOLL_CTL_ADD,fd,&event));
    pthread_t t;
    CHECK(!pthread_create(&t,NULL,closer,NULL));
    long a = (long)closer(NULL);
    void *result;
    CHECK(!pthread_join(t,&result));
    long b = (long)result;
    printf("CLOSE errno=%ld,%ld\n",a,b);
    CHECK((a==EIO && b==EBADF) || (b==EIO && a==EBADF));
    CHECK(syscall(SYS_epoll_ctl,ep,EPOLL_CTL_ADD,fd,&event)<0 && errno==EEXIST);
    char c = 0;
    CHECK(pread(fd,&c,1,0)==1 && c=='X');
    int other = open("/volume/not-reused",O_CREAT|O_RDWR,0600);
    CHECK(other >= 0 && other != fd);
    CHECK(!close(fd));
    int next = open("/volume/reused",O_CREAT|O_RDWR,0600);
    CHECK(next == fd && pread(next,&c,1,0)==0);
    CHECK(syscall(SYS_close,next)<0 && errno==EBADF);
    CHECK(pwrite(next,"Z",1,0)==1 && pread(next,&c,1,0)==1 && c=='Z');
    puts("CLOSE stale ticket rejected");
    CHECK(!syscall(SYS_epoll_ctl,ep,EPOLL_CTL_ADD,next,&event));
    CHECK(!close(next) && !close(ep) && !close(other));
    puts("CLOSE rollback retry reuse epoll OK");
    return 0;
}
