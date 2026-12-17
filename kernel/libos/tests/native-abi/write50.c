// SPDX-License-Identifier: MPL-2.0
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <pthread.h>
#include <stdatomic.h>
#include <stdio.h>
#include <string.h>
#include <sys/stat.h>
#include <sys/syscall.h>
#include <unistd.h>

#define CHECK(x) do { if (!(x)) { printf("WRITE FAIL line=%d errno=%d\n",__LINE__,errno); _exit(1); } } while(0)
static atomic_int step;
static int second;
static void wait_phase(int value) {
    while (atomic_load(&step)!=value) syscall(SYS_sched_yield);
}
static void *worker(void *arg) {
    wait_phase(1);
    CHECK(pwrite(second,"XY",2,4)==2);
    atomic_store(&step,2);
    wait_phase(3);
    CHECK(pwrite(second,"Z",1,4)==1);
    atomic_store(&step,4);
    wait_phase(5);
    CHECK(write(second,"A",1)==1);
    CHECK(!close(second));
    return NULL;
}

int main(void) {
    setbuf(stdout,NULL);
    const char *path="/volume/shared50";
    int d=open("/volume",O_DIRECTORY);
    int f=open(path,O_CREAT|O_RDWR|O_EXCL,0600);
    second=open(path,O_RDWR);
    struct stat st, other;
    CHECK(d>=0 && f>=0 && second>=0 && second!=f);
    CHECK(!fstat(f,&st) && !fstat(second,&other) && st.st_ino==other.st_ino);
    printf("WRITE fd=%d,%d ino=%lu\n",f,second,(unsigned long)st.st_ino);
    pthread_t th;
    CHECK(!pthread_create(&th,NULL,worker,NULL));
    CHECK(write(f,"abcd",4)==4);
    atomic_store(&step,1);
    wait_phase(2);
    char buf[16]={0};
    CHECK(pread(f,buf,8,0)==6 && !memcmp(buf,"abcdXY",6));
    CHECK(!ftruncate(f,2));
    CHECK(!fstat(second,&other) && other.st_size==2);
    atomic_store(&step,3);
    wait_phase(4);
    CHECK(pread(f,buf,8,0)==5 && !memcmp(buf,"ab\0\0Z",5));
    CHECK(!fdatasync(f) && !fsync(second));
    CHECK(write(f,"T",1)==1);
    CHECK(!close(f));
    int fresh=open("/volume/reuse50",O_CREAT|O_EXCL|O_RDWR,0600);
    CHECK(fresh==f && write(fresh,"N",1)==1);
    atomic_store(&step,5);
    CHECK(!pthread_join(th,NULL));
    CHECK(!close(fresh));
    f=open(path,O_RDWR);
    CHECK(f>=0 && pread(f,buf,8,0)==5 && !memcmp(buf,"Ab\0\0T",5));
    CHECK(!fstat(f,&other) && other.st_ino==st.st_ino && other.st_size==5);
    puts("WRITE two writers truncate reuse last-close OK");
    CHECK(!fsync(d) && !fdatasync(d));
    CHECK(!syscall(SYS_syncfs,f));
    puts("WRITE full data directory volume OK");
    errno=0;
    CHECK(syscall(SYS_ftruncate,f,-1L)==-1);
    int neg=errno;
    CHECK(syscall(SYS_ftruncate,-1,-1L)==-1);
    int both=errno;
    printf("WRITE negative=%d invalid-fd-negative=%d\n",neg,both);
    CHECK(neg==EINVAL && both==EINVAL);
    CHECK(!fstat(f,&other) && other.st_size==5);
    CHECK(syscall(SYS_ftruncate,-1,1L)==-1 && errno==EBADF);
    CHECK(syscall(SYS_unlinkat,d,"shared50",1)==-1 && errno==EINVAL);
    CHECK(syscall(SYS_unlinkat,d,"shared50/",0)==-1 && errno==ENOTDIR);
    CHECK(!close(f) && !close(d));
    puts("WRITE boundaries OK");
    return 0;
}
