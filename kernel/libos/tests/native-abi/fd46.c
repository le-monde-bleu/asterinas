// SPDX-License-Identifier: MPL-2.0
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <stdio.h>
#include <stdlib.h>
#include <sys/resource.h>
#include <sys/socket.h>
#include <sys/epoll.h>
#include <sys/syscall.h>
#include <sys/wait.h>
#include <unistd.h>

#define CHECK(x) do { if (!(x)) { printf("FD FAIL line=%d errno=%d\n", __LINE__, errno); return 1; } } while (0)

int main(int argc, char **argv) {
    setbuf(stdout, NULL);
    if (argc == 4) {
        CHECK(fcntl(atoi(argv[2]), F_GETFD) < 0 && errno == EBADF);
        CHECK(fcntl(atoi(argv[3]), F_GETFD) == 0);
        puts("FD exec OK");
        return 0;
    }
    int f = open("/volume/testfd", O_RDWR | O_CREAT, 0600);
    CHECK(f >= 3);
    int pair[2];
    CHECK(syscall(SYS_pipe2, 0, 0) < 0 && errno == EFAULT);
    CHECK(!syscall(SYS_pipe2, pair, 0) && pair[0] == f+1 && pair[1] == f+2);
    CHECK(!close(pair[0]) && !close(pair[1]));
    CHECK(close(pair[1]) < 0 && errno == EBADF);
    puts("FD pipe EFAULT reuse OK");
#ifdef KERNEL_TEST
    CHECK(syscall(SYS_socketpair,AF_UNIX,SOCK_STREAM,0,0)<0 && errno==EFAULT);
    CHECK(!socketpair(AF_UNIX,SOCK_STREAM,0,pair));
    printf("FD socketpair after EFAULT %d %d\n",pair[0],pair[1]);
    CHECK(pair[0]==f+1 && pair[1]==f+2);
    int ep = epoll_create1(0);
    struct epoll_event event = {.events=EPOLLIN,.data.u64=42};
    CHECK(ep>=0 && !epoll_ctl(ep,EPOLL_CTL_ADD,pair[0],&event));
    CHECK(write(pair[1],"X",1)==1 && epoll_wait(ep,&event,1,0)==1 && event.data.u64==42);
    CHECK(!close(pair[0]) && !close(pair[1]));
    CHECK(!pipe(pair) && pair[0]==f+1 && pair[1]==f+2);
    CHECK(write(pair[1],"Y",1)==1 && epoll_wait(ep,&event,1,0)==0);
    CHECK(!close(pair[0]) && !close(pair[1]) && !close(ep));
    puts("FD socketpair epoll reuse OK");
    int d = fcntl(f, F_DUPFD_CLOEXEC, f+4);
    CHECK(d == f+4);
    struct rlimit limit;
    CHECK(!getrlimit(RLIMIT_NOFILE, &limit));
    limit.rlim_cur = f+2;
    CHECK(!setrlimit(RLIMIT_NOFILE, &limit));
    CHECK(fcntl(d,F_GETFD) == FD_CLOEXEC);
    CHECK(pipe(pair) < 0 && errno == EMFILE);
    CHECK(dup(f) == f+1 && dup(f) < 0 && errno == EMFILE);
    CHECK(dup2(f,d) < 0 && errno == EBADF);
    CHECK(fcntl(f,F_DUPFD,f+2) < 0 && errno == EINVAL);
    limit.rlim_cur = f+16;
    CHECK(!setrlimit(RLIMIT_NOFILE, &limit));
    int n = open("/volume/otherfd", O_CREAT|O_RDWR, 0600);
    struct flock lock = {.l_type=F_WRLCK,.l_whence=SEEK_SET};
    CHECK(n >= 0 && !fcntl(n,F_SETLK,&lock));
    CHECK(dup2(f,n)==n);
    CHECK(write(f,"ab",2)==2 && lseek(n,0,SEEK_CUR)==2);
    pid_t child = fork();
    CHECK(child >= 0);
    if (!child) {
        int other = open("/volume/otherfd",O_RDWR);
        CHECK(other >= 0 && !fcntl(other,F_SETLK,&lock));
        CHECK(!close(f));
        char a[16], b[16];
        snprintf(a,sizeof a,"%d",d);
        snprintf(b,sizeof b,"%d",n);
        execl("/bin/sqlite-txn","sqlite-txn","exec",a,b,(char *)0);
        return 2;
    }
    int status;
    CHECK(waitpid(child,&status,0)==child && status==0);
    CHECK(fcntl(d,F_GETFD)==FD_CLOEXEC && !close(f));
    puts("FD limits rollback dup2 lock fork OK");
#endif
    return 0;
}
