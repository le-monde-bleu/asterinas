// SPDX-License-Identifier: MPL-2.0
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <pthread.h>
#include <stdatomic.h>
#include <stdio.h>
#include <sys/stat.h>
#include <sys/syscall.h>
#include <unistd.h>

#define CHECK(x) do { if (!(x)) { printf("V90 FAIL line=%d errno=%d\n",__LINE__,errno); return 1; } } while (0)
static const char *name="/volume/shared90";
static atomic_int go;
static void *create(void *unused) {
    while (!atomic_load(&go)) syscall(SYS_sched_yield);
    int f=open(name,O_CREAT|O_RDWR|O_EXCL,0600);
    return (void *)(long)(f<0 ? -errno : f);
}
int main(void) {
    setbuf(stdout,NULL);
    for (int i=0;i<12;i++) {
        pthread_t t;
        void *result;
        atomic_store(&go,0);
        CHECK(!pthread_create(&t,NULL,create,NULL));
        atomic_store(&go,1);
        long a=(long)create(NULL);
        CHECK(!pthread_join(t,&result));
        long b=(long)result;
        CHECK((a>=3 && b==-EEXIST) || (b>=3 && a==-EEXIST));
        int f=a<0?b:a, d=dup(f), r=open(name,O_RDWR);
        struct stat old,other;
        CHECK(d>=3 && r>=3 && !fstat(f,&old) && !fstat(r,&other) && old.st_ino==other.st_ino);
        CHECK(write(f,"abc",3)==3 && lseek(d,-2,SEEK_CUR)==1 && lseek(r,0,SEEK_CUR)==0);
        CHECK(lseek(f,-2,SEEK_CUR)==-1 && errno==EINVAL && lseek(d,0,SEEK_CUR)==1);
        CHECK(pwrite(r,"X",1,1)==1 && lseek(r,0,SEEK_CUR)==0);
        CHECK(!unlink(name) && !fstat(d,&old) && old.st_nlink==0);
        CHECK(!close(f));
        int fresh=open(name,O_CREAT|O_EXCL|O_RDWR,0600);
        CHECK(fresh==f && !fstat(fresh,&other) && other.st_ino!=old.st_ino);
        char c;
        CHECK(read(d,&c,1)==1 && c=='X' && lseek(r,0,SEEK_END)==3);
        CHECK(read(fresh,&c,1)==0 && write(fresh,"Z",1)==1);
        CHECK(!fsync(d) && !close(d) && !close(r));
        CHECK(pread(fresh,&c,1,0)==1 && c=='Z' && !close(fresh) && !unlink(name));
    }
    puts("V90 PASS exclusive=12 seek=12 unlink=12 reuse=12");
    return 0;
}
