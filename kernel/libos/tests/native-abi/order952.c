// SPDX-License-Identifier: MPL-2.0
#include <fcntl.h>
#include <pthread.h>
#include <unistd.h>
#include <stdio.h>
#include <string.h>
#include <stdlib.h>
#include <sys/mman.h>
#define CHECK(x) do { if (!(x)) { printf("ORDER FAIL %d\n",__LINE__); _exit(1); } } while (0)

static int fd[2];
static void *sync_one(void *p)
{
    int i = *(int *)p;
    CHECK(!fsync(fd[i]));
    printf("ORDER synced %d\n", i);
    return NULL;
}

int main(void)
{
    setbuf(stdout, NULL);
    int ids[] = {0, 1};
    pthread_t threads[2];
    char data[4096];
    fd[0] = open("/volume/check", O_RDWR);
    fd[1] = open("/volume/other", O_RDWR);
    for (int i=0; i<2; ++i) {
        memset(data, 'A'+i, sizeof(data));
        CHECK(fd[i]>=0 && pwrite(fd[i],data,sizeof(data),0)==sizeof(data));
    }
    volatile char *page = mmap(NULL,4096,PROT_READ|PROT_WRITE,MAP_SHARED,fd[0],0);
    CHECK(page!=MAP_FAILED && *page=='A');
    CHECK(!pthread_create(&threads[0],NULL,sync_one,&ids[0]));
    usleep(30000);
    CHECK(!pthread_create(&threads[1],NULL,sync_one,&ids[1]));
    usleep(40000);
    *page = 'Z';
    puts("ORDER redirty");
    for (int i=0; i<2; ++i) CHECK(!pthread_join(threads[i],NULL));
    CHECK(!fsync(fd[0]) && !munmap((void *)page,4096));
    CHECK(!close(fd[0]) && !close(fd[1]));
    puts("ORDER final sync OK");
    return 0;
}
