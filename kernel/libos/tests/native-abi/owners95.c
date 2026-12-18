// SPDX-License-Identifier: MPL-2.0
#include <sys/wait.h>
#include <errno.h>
#include <stdio.h>
#include <stdlib.h>
#include <fcntl.h>
#include <unistd.h>
#include <signal.h>
#define MUST(c) do { if (!(c)) { printf("OWNER FAIL line=%d errno=%d\n",__LINE__,errno); exit(1); } } while(0)

static int op(int fd, int kind, int cmd, long start, long len) {
    struct flock l = {.l_type=kind,.l_whence=SEEK_SET,.l_start=start,.l_len=len};
    return fcntl(fd,cmd,&l);
}
static void check(int fd) {
    pid_t child = fork();
    MUST(child >= 0);
    if (!child) {
        struct flock l = {.l_type=F_WRLCK,.l_whence=SEEK_SET,.l_start=1,.l_len=1};
        MUST(fcntl(fd,F_GETLK,&l)==0 && l.l_type==F_WRLCK && l.l_pid==getppid());
        MUST(op(fd,F_RDLCK,F_SETLK,1,1)==-1 && (errno==EAGAIN || errno==EACCES));
        MUST(op(fd,F_WRLCK,F_SETLK,4,4)==0);
        MUST(op(fd,F_WRLCK,F_SETLK,12,0)==0);
        MUST(!close(fd));
        _exit(0);
    }
    int status;
    MUST(waitpid(child,&status,0)==child && status==0);
}
int main(void) {
    alarm(12);
    int a=open("/volume/owners",O_CREAT|O_RDWR,0600);
    int b=open("/volume/owners",O_RDWR);
    MUST(a>=0 && b>=0);
    MUST(!op(a,F_WRLCK,F_SETLK,12,-12));
    MUST(!op(a,F_UNLCK,F_SETLK,4,4));
    check(a);
    MUST(!op(a,F_WRLCK,F_SETLK,4,4));
    int pipefd[2];
    MUST(pipe(pipefd)==0);
    pid_t child=fork();
    MUST(child>=0);
    if (!child) {
        MUST(op(a,F_WRLCK,F_SETLK,5,1)==-1 && (errno==EAGAIN||errno==EACCES));
        MUST(write(pipefd[1],"x",1)==1);
        MUST(!op(a,F_WRLCK,F_SETLKW,0,0));
        _exit(0);
    }
    char byte;
    MUST(read(pipefd[0],&byte,1)==1);
    usleep(50000);
    MUST(close(b)==0);
    int st;
    MUST(waitpid(child,&st,0)==child && st==0);
    MUST(!op(a,F_WRLCK,F_SETLK,0,0));
    MUST(!close(a));
    puts("OWNER split conflict merge close wake exit OK");
    return 0;
}
