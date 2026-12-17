// SPDX-License-Identifier: MPL-2.0
// Use pin47.py only on the disposable sqlite-ext2 guest copy.
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <pthread.h>
#include <stdio.h>
#include <sys/epoll.h>
#include <sys/select.h>
#include <sys/stat.h>
#include <sys/syscall.h>
#include <sys/uio.h>
#include <unistd.h>

#define CHECK(expr) do { if (!(expr)) { printf("LOCK FAIL line=%d errno=%d\n", __LINE__, errno); return 1; } } while (0)

static int fd, ep;
static char bytes[2];
static struct epoll_event interest = {.events = EPOLLIN, .data.u64 = 47}, result;
static struct stat st;
static pthread_t thread;

static void *worker(void *arg) {
    long rc = -1;
    struct iovec iov[] = {{bytes, 1}, {bytes+1, 1}};
    fd_set set;
    struct timeval timeout = {0};
    switch ((long)arg) {
    case 1: rc = open("/volume/reserve", O_CREAT|O_RDWR, 0600); break;
    case 2: rc = syscall(SYS_readv, fd, iov, 2); break;
    case 3: rc = syscall(SYS_epoll_ctl, ep, EPOLL_CTL_ADD, fd, &interest); break;
    case 4: rc = syscall(SYS_epoll_wait, ep, &result, 1, 0, 0); break;
    case 5:
        FD_ZERO(&set);
        FD_SET(fd, &set);
        rc = syscall(SYS_select, fd+1, &set, NULL, NULL, &timeout);
        break;
    case 6: rc = syscall(SYS_syncfs, fd); break;
    case 7: rc = syscall(SYS_fstat, fd, &st); break;
    }
    return (void *)(rc == -1 ? -(long)errno : rc);
}

static int pause_at(long step) {
    CHECK(syscall(0x7f47, step) == step);
    CHECK(!pthread_create(&thread, NULL, worker, (void *)step));
    for (int i=0; i<100000; i++) {
        if (syscall(0x7f47, 99) == 100+step) return 0;
        syscall(SYS_sched_yield);
    }
    printf("LOCK barrier timeout step=%ld\n",step);
    return 1;
}

static int resume(long expected) {
    void *rc;
    CHECK(!syscall(0x7f47, 0));
    CHECK(!pthread_join(thread, &rc));
    printf("LOCK result=%ld expected=%ld\n", (long)rc, expected);
    CHECK((long)rc == expected);
    return 0;
}

static int counter(int value) { return syscall(SYS_eventfd2, value, 0); }

int main(void) {
    setbuf(stdout, NULL);
    CHECK(!pause_at(1));
    CHECK(close(3) == -1 && errno == EBADF);
    CHECK(fcntl(3,F_GETFD) == -1 && errno == EBADF);
    int tmp = counter(0);
    CHECK(tmp == 4 && !close(tmp));
    CHECK(!resume(3) && !close(3));
    CHECK(open("/volume/missing",O_RDONLY) == -1 && errno == ENOENT);

    int p[2], q[2];
    CHECK(!syscall(SYS_pipe2,p,0) && p[0]==3 && write(p[1],"AB",2)==2);
    fd = p[0];
    CHECK(!pause_at(2));
    CHECK(!close(fd) && !syscall(SYS_pipe2,q,0) && q[0]==fd && write(q[1],"Z",1)==1);
    CHECK(!resume(2) && bytes[0]=='A' && bytes[1]=='B');
    char c;
    CHECK(read(fd,&c,1)==1 && c=='Z');
    CHECK(!close(q[0]) && !close(q[1]) && !close(p[1]));

    fd = counter(0);
    ep = syscall(SYS_epoll_create1,0);
    CHECK(fd==3 && ep==4);
    CHECK(!pause_at(3) && !close(fd) && counter(1)==fd);
    CHECK(!resume(-EBADF));
    CHECK(!syscall(SYS_epoll_ctl,ep,EPOLL_CTL_ADD,fd,&interest));
    CHECK(!pause_at(4) && !close(fd) && counter(0)==fd);
    // Closing the monitored slot revokes its pending registration before delivery.
    CHECK(!resume(0));
    CHECK(!syscall(SYS_epoll_wait,ep,&result,1,0,0));
    CHECK(!pause_at(5) && !close(fd) && counter(1)==fd);
    CHECK(!resume(-EBADF) && !close(ep) && !close(fd));

    fd = open("/volume/old-journal",O_CREAT|O_RDWR,0600);
    CHECK(fd==3 && pwrite(fd,"A",1,0)==1 && !pause_at(6));
    CHECK(!close(fd) && open("/volume/new",O_CREAT|O_RDWR,0600)==fd);
    CHECK(!resume(0) && pwrite(fd,"BB",2,0)==2 && !pause_at(7));
    CHECK(!close(fd) && open("/volume/reused",O_CREAT|O_RDWR,0600)==fd);
    CHECK(!resume(0) && st.st_size==2);
    CHECK(!fstat(fd,&st) && st.st_size==0 && !close(fd));

    unsigned long lim[2]={3,1024};
    CHECK(!syscall(SYS_prlimit64,0,7,lim,NULL));
    CHECK(open("/volume/full",O_CREAT|O_RDWR,0600)<0 && errno==EMFILE);
    lim[0]=1024;
    CHECK(!syscall(SYS_prlimit64,0,7,lim,NULL));
    CHECK(open("/volume/full",O_RDONLY)<0 && errno==ENOENT);
    CHECK(counter(0)==3 && !close(3));
    puts("LOCK reservation vector ctl snapshot select sync stat OK");
    return 0;
}
