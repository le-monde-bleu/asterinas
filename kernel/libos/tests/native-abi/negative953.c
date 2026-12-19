// SPDX-License-Identifier: MPL-2.0
#include <fcntl.h>
#include <errno.h>
#include <stdio.h>
#include <unistd.h>
#include <sys/mman.h>
#define CHECK(x) do { if (!(x)) { printf("NEG FAIL %d errno=%d\n",__LINE__,errno); _exit(1); } } while (0)
int main(void)
{
    setbuf(stdout,NULL);
    int fd=open("/volume/probe",O_CREAT|O_EXCL|O_RDWR,0600);
    CHECK(fd>=0 && !ftruncate(fd,4096));
    int alias=dup(fd);
    CHECK(alias>=0);
    for(int i=0;i<16;i++) {
        int d=i%2?fd:alias;
        struct flock l={.l_type=F_WRLCK,.l_whence=SEEK_SET,.l_len=1};
        CHECK(fcntl(d,F_GETLK,&l)<0 && errno==EOPNOTSUPP);
        CHECK(fcntl(d,F_SETLK,&l)<0 && errno==EOPNOTSUPP);
        CHECK(fcntl(d,F_SETLKW,&l)<0 && errno==EOPNOTSUPP);
        CHECK((fcntl(d,F_GETFL)&O_ACCMODE)==O_RDWR);
        CHECK(mmap(0,4096,3,MAP_SHARED,d,0)==MAP_FAILED && errno==ENODEV);
        CHECK(mmap(0,4096,3,MAP_PRIVATE,d,0)==MAP_FAILED && errno==ENODEV);
        char *p=mmap(0,4096,3,MAP_PRIVATE|MAP_ANONYMOUS,-1,0);
        CHECK(p!=MAP_FAILED);
        *p=42;
        CHECK(!munmap(p,4096));
        char c=0;
        CHECK(pwrite(d,"X",1,0)==1 && pread(fd,&c,1,0)==1 && c=='X');
    }
    CHECK(!close(alias) && !close(fd) && !unlink("/volume/probe"));
    puts("NEG rounds=16 locks=EOPNOTSUPP maps=ENODEV anonymous ordinary dup OK");
    return 0;
}
