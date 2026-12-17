// SPDX-License-Identifier: MPL-2.0
#include <stdio.h>
#include <errno.h>
#include <unistd.h>
#include <fcntl.h>

int main(void) {
    setbuf(stdout,NULL);
    int fd=open("/volume/check-journal",O_RDWR);
    char c=0;
    if(fd<0 || pread(fd,&c,1,0)!=1 || c!='A') return 1;
    errno=0;
    long wr=pwrite(fd,"B",1,0);
    int err=errno;
    printf("PWRITE result=%ld errno=%d\n",wr,err);
    if(wr==1) {
        errno=0;
#ifdef DATA
        long rc=fdatasync(fd);
#else
        long rc=fsync(fd);
#endif
        err=errno;
        printf("SYNC result=%ld errno=%d\n",rc,err);
        if(rc!=-1 || err!=EIO) return 2;
    } else if(wr!=-1 || err!=EIO) return 3;
    puts("WRITEBACK error OK");
    int retry=fsync(fd);
    printf("RETRY result=%d errno=%d\n",retry,retry?errno:0);
    int closed=close(fd);
    int close_error=errno;
    printf("CLOSE result=%d errno=%d\n",closed,closed?close_error:0);
#ifdef CHECK_CLOSE_ROLLBACK
    if(closed!=-1 || close_error!=EIO || fcntl(fd,F_GETFD)<0) return 4;
    if(close(fd)!=-1 || errno!=EIO || fcntl(fd,F_GETFD)<0) return 5;
    puts("CLOSE real EIO retained twice");
#endif
    return 0;
}
