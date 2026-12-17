// SPDX-License-Identifier: MPL-2.0
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <stdio.h>
#include <sys/mman.h>
#include <sys/syscall.h>
#include <unistd.h>
#define P 4096
#define CHECK(x) do { if (!(x)) { printf("STREAM FAIL line=%d errno=%d\n",__LINE__,errno); _exit(1); } } while (0)
int main(void) {
    setbuf(stdout,NULL);
    unsigned char *a = mmap(NULL,P,3,0x22,-1,0);
    CHECK(a != MAP_FAILED && !a[0]);
    a[0] = 88;
    CHECK(!munmap(a,P));
    const char *path = "/tmp/iperf3.Six063";
    int fd = syscall(SYS_open,path,O_RDWR|O_CREAT|O_EXCL,0600);
    CHECK(fd >= 0 && !ftruncate(fd,P+1));
    unsigned char *p = mmap(NULL,P+1,3,MAP_SHARED,fd,0);
    CHECK(p != MAP_FAILED);
    p[P] = 33;
    p[P+1] = 66;
    CHECK(!munmap(p,P));
    CHECK(ftruncate(fd,2*P) == -1 && errno == EBUSY);
    CHECK(!munmap(p+P,P) && !ftruncate(fd,2*P));
    p = mmap(NULL,2*P,3,MAP_SHARED,fd,0);
    CHECK(p != MAP_FAILED && p[P] == 33 && !p[P+1]);
    CHECK(!syscall(SYS_unlink,path) && !close(fd));
    CHECK(p[P] == 33 && !munmap(p,2*P));
    puts("STREAM partial busy release grow zero OK");
    return 0;
}
