// SPDX-License-Identifier: MPL-2.0
#include <errno.h>
#include <fcntl.h>
#include <stdio.h>
#include <stdlib.h>
#include <sys/wait.h>
#include <unistd.h>
#include <sys/stat.h>
#define CHECK(x) do { if (!(x)) { printf("OWNER FAIL %d errno=%d\n", __LINE__, errno); _exit(1); } } while (0)

static void lock(int fd, int ok)
{
    struct flock f = {.l_type=F_WRLCK, .l_whence=SEEK_SET, .l_len=1};
    int rc = fcntl(fd,F_SETLK,&f);
    if (ok) CHECK(rc == 0);
    else CHECK(rc == -1 && (errno == EAGAIN || errno == EACCES));
}

int main(void)
{
    setbuf(stdout,NULL);
    alarm(30);
    int a = open("/volume/id",O_CREAT|O_RDWR,0600);
    int b = open("/other/id",O_CREAT|O_RDWR,0600);
    struct stat x,y;
    CHECK(a>=0 && b>=0 && !fstat(a,&x) && !fstat(b,&y));
    printf("OWNER identity %lu/%lu %lu/%lu\n",(unsigned long)x.st_dev,
        (unsigned long)x.st_ino,(unsigned long)y.st_dev,(unsigned long)y.st_ino);
    int keep = dup(a);
    CHECK(keep>=0);
    for(int i=0;i<8;i++) {
        lock(a,1);
        int p[2],q[2];
        CHECK(!pipe(p) && !pipe(q));
        pid_t pid = fork();
        CHECK(pid>=0);
        char c;
        if(!pid) {
            lock(a,0);
            lock(b,1);
            CHECK(write(p[1],"x",1)==1 && read(q[0],&c,1)==1);
            lock(a,1);
            CHECK(write(p[1],"x",1)==1 && read(q[0],&c,1)==1);
            _exit(0);
        }
        CHECK(read(p[0],&c,1)==1);
        CHECK(dup2(b,a)==a);
        CHECK(write(q[1],"y",1)==1 && read(p[0],&c,1)==1);
        lock(keep,0);
        lock(a,0);
        CHECK(write(q[1],"y",1)==1);
        int status;
        CHECK(waitpid(pid,&status,0)==pid && status==0);
        lock(keep,1);
        lock(a,1);
        CHECK(dup2(keep,a)==a);
        CHECK(!close(p[0])&&!close(p[1])&&!close(q[0])&&!close(q[1]));
    }
    CHECK(!close(keep)&&!close(a)&&!close(b));
    puts("OWNER dup2 two mounts child exit rounds=8 OK");
    return 0;
}
