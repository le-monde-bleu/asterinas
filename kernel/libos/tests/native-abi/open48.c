// SPDX-License-Identifier: MPL-2.0
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <pthread.h>
#include <stdatomic.h>
#include <stdio.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/syscall.h>
#include <unistd.h>

#define CHECK(e) do { if (!(e)) { printf("OPEN FAIL line=%d errno=%d\n",__LINE__,errno); return 1; } } while (0)
#define BAD(e,n) CHECK((e)==-1 && errno==(n))

static atomic_int go;
struct job { int fd, writing, a, b; char mark; };
static void *run(void *arg) {
    struct job *job = arg;
    while (!atomic_load(&go)) syscall(SYS_sched_yield);
    for (int i=0; i<32; i++) {
        char c = job->mark;
        if (job->writing) {
            if (write(job->fd,&c,1)!=1) return (void *)1;
        } else {
            if (read(job->fd,&c,1)!=1) return (void *)1;
            if (c=='A') job->a++;
            else if (c=='B') job->b++;
            else return (void *)1;
        }
        syscall(SYS_sched_yield);
    }
    return NULL;
}

static int pair(int f, int writing) {
    struct job x={f,writing,0,0,'A'}, y={dup(f),writing,0,0,'B'};
    pthread_t t;
    void *rc;
    atomic_store(&go,0);
    CHECK(y.fd>=0 && !pthread_create(&t,NULL,run,&y));
    atomic_store(&go,1);
    CHECK(!run(&x) && !pthread_join(t,&rc) && !rc);
    if (!writing) CHECK(x.a+y.a==32 && x.b+y.b==32);
    CHECK(!close(y.fd));
    return 0;
}

int main(void) {
    setbuf(stdout,NULL);
    const char *path="/volume/open48";
    int f=open(path,O_CREAT|O_TRUNC|O_RDWR|O_CLOEXEC,0600);
    int d=dup(f), r=open(path,O_RDONLY), w=open(path,O_WRONLY);
    char b[16]={0};
    CHECK(f>=3 && d>=0 && r>=0 && w>=0);
    CHECK(pwrite(f,"abcdef",6,0)==6);
    CHECK(read(f,b,1)==1 && b[0]=='a');
    CHECK(pread(d,b,1,4)==1 && b[0]=='e');
    CHECK(pwrite(d,"F",1,5)==1);
    CHECK(read(d,b,1)==1 && b[0]=='b' && read(r,b,1)==1 && b[0]=='a');
    BAD(syscall(SYS_read,d,0,1),EFAULT);
    CHECK(read(f,b,0)==0 && read(d,b,10)==4 && !memcmp(b,"cdeF",4));
    CHECK(read(f,b,1)==0);
    BAD(read(w,b,0),EBADF);
    BAD(pread(w,b,1,0),EBADF);
    BAD(pwrite(r,b,1,0),EBADF);
    CHECK(fcntl(f,F_GETFD)==FD_CLOEXEC && fcntl(d,F_GETFD)==0);
    int set=fcntl(d,F_SETFL,O_NONBLOCK);
    int flags=fcntl(f,F_GETFL);
    long wr=write(d,"!",1);
    printf("OPEN set=%d nonblock=%d write=%ld\n",set,!!(flags&O_NONBLOCK),wr);
    CHECK(!set && flags>=0 && (flags&O_NONBLOCK) && !(fcntl(r,F_GETFL)&O_NONBLOCK));
    CHECK(wr==1 && pread(f,b,1,6)==1 && b[0]=='!');
    CHECK(!fcntl(f,F_SETFL,0) && !(fcntl(d,F_GETFL)&O_NONBLOCK));
    BAD(write(r,b,0),EBADF);
    BAD(syscall(SYS_write,w,0,1),EFAULT);
    CHECK(write(w,b,0)==0 && write(w,"X",1)==1 && pread(r,b,1,0)==1 && b[0]=='X');
    CHECK(!close(f) && write(d,"?",1)==1 && pread(r,b,1,7)==1 && b[0]=='?');
    CHECK(!close(r) && !close(w) && !close(d));
    puts("OPEN identity rights zero EOF OK");

    f=open(path,O_RDWR|O_TRUNC);
    CHECK(f>=0 && !pair(f,1) && !close(f));
    r=open(path,O_RDONLY);
    CHECK(r>=0 && !pair(r,0) && read(r,b,1)==0 && !close(r));
    puts("OPEN threads 32+32 OK");

    char *p=mmap(NULL,8192,PROT_READ|PROT_WRITE,MAP_PRIVATE|MAP_ANONYMOUS,-1,0);
    CHECK(p!=MAP_FAILED && !munmap(p+4096,4096));
    char *edge=p+4094;
    f=open(path,O_RDWR|O_TRUNC);
    CHECK(f>=0 && pwrite(f,"abcd",4,0)==4);
    long n=read(f,edge,4);
    printf("OPEN cross-read=%ld errno=%d\n",n,n<0?errno:0);
    CHECK((n==2 && !memcmp(edge,"ab",2)) || (n==-1 && errno==EFAULT));
    CHECK(read(f,b,1)==1 && b[0]==(n==2?'c':'a'));
    memcpy(edge,"XY",2);
    w=open(path,O_WRONLY);
    CHECK(w>=0);
    long m=write(w,edge,4);
    printf("OPEN cross-write=%ld errno=%d\n",m,m<0?errno:0);
    CHECK(m==2 || (m==-1 && errno==EFAULT));
    CHECK(write(w,"Z",1)==1 && pread(f,b,4,0)==4);
    CHECK(!memcmp(b,m==2?"XYZd":"Zbcd",4));
    CHECK(!close(w) && !close(f) && !munmap(p,4096));
    puts("OPEN progress OK");
    return 0;
}
