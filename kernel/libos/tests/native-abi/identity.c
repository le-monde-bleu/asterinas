// SPDX-License-Identifier: MPL-2.0
// Run with the paired audit overlay for the controlled interleaving.
#include <pthread.h>
#include <errno.h>
#include <stdio.h>
#include <fcntl.h>
#include <sys/syscall.h>
#include <stdint.h>
#include <unistd.h>
#include <string.h>
#define CHECK(c) do { if (!(c)) {printf("FD FAIL line=%d errno=%d\n",__LINE__,errno);return 1;} } while(0)
static int fd;
static _Thread_local int owner;
static int replace(void) {
    char b;
    CHECK(owner==0);
    owner=42;
    CHECK(pread(fd,&b,1,10002)==1 && b=='A');
    CHECK(!close(fd));
    CHECK(pread(fd,&b,1,0)==-1 && errno==EBADF);
    CHECK(open("/volume/next.db",O_RDONLY)==fd);
    CHECK(pread(fd,&b,1,10003)==1 && b=='B');
    puts("FD REUSED");
    return 0;
}
static void *worker(void *arg) {
    (void)arg;
    return (void *)(intptr_t)replace();
}
int main(int argc,char **argv) {
    setbuf(stdout,NULL);
    CHECK(argc==2);
    char b[8]={0};
    fd=open(argv[1],O_CREAT|O_TRUNC|O_RDWR,0600);
    CHECK(fd>=3 && pwrite(fd,"abcdefgh",8,0)==8);
    CHECK(pwrite(fd,"AAA",3,10001)==3);
    int other=open("/volume/next.db",O_CREAT|O_TRUNC|O_RDWR,0600);
    CHECK(other>=0 && pwrite(other,"BBB",3,10001)==3 && !close(other));
    CHECK(read(fd,b,2)==2 && !memcmp(b,"ab",2));
    CHECK(pread(fd,b,1,7)==1 && *b=='h');
    CHECK(read(fd,b,1)==1 && *b=='c');
    int du=dup(fd);
    CHECK(du>=0 && pread(du,b,1,0)==1 && *b=='a');
    CHECK(read(du,b,1)==1 && *b=='d');
    CHECK(read(fd,b,1)==1 && *b=='e' && !close(du));
    puts("FD POSITION OK");
    CHECK(syscall(SYS_pread64,fd,NULL,0,0)==0);
    CHECK(syscall(SYS_pread64,-1,b,4,INT64_MAX)==-1 && errno==EBADF);
    int dir=open("/volume",O_RDONLY|O_DIRECTORY);
    CHECK(dir>=0 && pread(dir,b,1,0)==-1 && errno==EISDIR && !close(dir));
    int pipes[2];
    CHECK(!syscall(SYS_pipe2,pipes,0));
    CHECK(pread(pipes[0],b,1,0)==-1 && errno==ESPIPE);
    CHECK(!close(pipes[0]) && !close(pipes[1]));
    puts("FD RIGHTS OK");
    CHECK(pread(fd,b,1,8001)==1);
    CHECK(pread(fd,b,1,20001)==0);
    CHECK(syscall(SYS_pread64,fd,NULL,1,8002)==-1 && errno==EFAULT);
    puts("FD EVENTS OK");
#ifdef INTERLEAVE
    pthread_t thread;
    owner=7;
    CHECK(!pthread_create(&thread,NULL,worker,NULL));
    CHECK(pread(fd,b,1,10001)==1 && *b=='A');
    void *result;
    CHECK(!pthread_join(thread,&result) && !result && owner==7);
    CHECK(pread(fd,b,1,10002)==1 && *b=='B');
    puts("FD IDENTITY OK");
#endif
    CHECK(!close(fd));
    puts("FD OK");
    return 0;
}
