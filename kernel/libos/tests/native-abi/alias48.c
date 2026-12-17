// SPDX-License-Identifier: MPL-2.0
// Only run with the pin48.py overlay.
#include <fcntl.h>
#include <pthread.h>
#include <stdatomic.h>
#include <stdio.h>
#include <string.h>
#include <sys/syscall.h>
#include <unistd.h>

#define CHECK(e) do { if (!(e)) { printf("ALIAS FAIL line=%d\n",__LINE__); return 1; } } while (0)
static int fd;
static struct { char value; atomic_uchar pinned, resume; } probe = {.value='A'};
static void *worker(void *arg) {
    return (void *)syscall(SYS_write,fd,&probe,1);
}
int main(void) {
    setbuf(stdout,NULL);
    fd=open("/volume/old-journal",O_RDWR|O_CREAT,0600);
    int alias=dup(fd);
    pthread_t t;
    CHECK(fd>=3 && alias>=0 && !pthread_create(&t,NULL,worker,NULL));
    while (!atomic_load(&probe.pinned)) syscall(SYS_sched_yield);
    CHECK(!close(fd));
    int next=open("/volume/new",O_RDWR|O_CREAT,0600);
    CHECK(next==fd && write(next,"N",1)==1);
    CHECK(write(alias,"B",1)==1);
    atomic_store(&probe.resume,1);
    void *rc;
    CHECK(!pthread_join(t,&rc) && (long)rc==1);
    CHECK(write(alias,"C",1)==1 && write(next,"!",1)==1);
    char old[4], fresh[4];
    CHECK(pread(alias,old,4,0)==3 && !memcmp(old,"BAC",3));
    CHECK(pread(next,fresh,4,0)==2 && !memcmp(fresh,"N!",2));
    CHECK(!close(alias) && !close(next));
    puts("ALIAS old=BAC new=N! OK");
    return 0;
}
