// SPDX-License-Identifier: MPL-2.0
#include <errno.h>
#include <fcntl.h>
#include <stdio.h>
#include <unistd.h>
static char page[4096]={42};
int main(int argc,char **argv) {
    setbuf(stdout,NULL);
    if(argc!=2) return 1;
    int fd=open(argv[1],O_CREAT|O_RDWR|O_EXCL,0600);
    if(fd<0) return 2;
    int i;
    for(i=0;i<512;i++) {
        long count=pwrite(fd,page,sizeof page,i*4096);
        if(count==4096) continue;
        printf("EXT2 full pages=%d result=%ld errno=%d\n",i,count,errno);
        if(count!=-1 || errno!=ENOSPC || !i) return 3;
        break;
    }
    char c;
    if(i==512 || pread(fd,&c,1,0)!=1 || c!=42) return 4;
    if(ftruncate(fd,0) || pwrite(fd,page,4096,0)!=4096 || fsync(fd) || close(fd)) return 5;
    puts("EXT2 ENOSPC recovered");
    return 0;
}
