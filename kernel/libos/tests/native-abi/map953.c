// SPDX-License-Identifier: MPL-2.0
#include <fcntl.h>
#include <errno.h>
#include <stdio.h>
#include <sys/mman.h>
#include <unistd.h>
#define OK(c) do { if (!(c)) { printf("CACHE FAIL %d errno=%d\n",__LINE__,errno); _exit(1); } } while (0)
int main(void)
{
    setbuf(stdout,NULL);
    int fd=open("/volume/map953",O_CREAT|O_RDWR,0600);
    OK(fd>=0 && !ftruncate(fd,4096) && pwrite(fd,"A",1,0)==1);
    char *private=mmap(NULL,4096,3,MAP_PRIVATE,fd,0);
    OK(private!=MAP_FAILED && *private=='A');
    *private='P';
    char c;
    OK(pread(fd,&c,1,0)==1 && c=='A');
    char *shared=mmap(NULL,4096,3,MAP_SHARED,fd,0);
    if (shared==MAP_FAILED) {
        OK(errno==EOPNOTSUPP && pread(fd,&c,1,0)==1 && c=='A');
        puts("CACHE private OK shared rejected 95");
    } else {
        OK(*shared=='A');
        *shared='B';
        OK(pread(fd,&c,1,0)==1 && c=='B');
        OK(pwrite(fd,"C",1,0)==1 && *shared=='C');
        OK(!munmap(shared,4096));
        puts("CACHE private OK shared bidirectional OK");
    }
    OK(*private=='P' && !close(fd) && !munmap(private,4096));
    puts("CACHE isolated close OK");
    return 0;
}
