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
#ifdef CHECK_BATCH
    // With 64 KiB staging the last accepted pages are not yet on disk.
    int peer=open(argv[1],O_RDWR);
    if(peer<0 || i<16 || ftruncate(peer,i*4096)!=-1 || errno!=ENOSPC) return 6;
    if(pread(fd,&c,1,(i-1)*4096)!=1 || c!=42) return 7;
    puts("BATCH failed flush preserved tail");
    // Keep one byte of the staged extent and verify the rest cannot reappear.
    off_t keep=(i-16)*4096+1;
    if(ftruncate(peer,keep) || pread(fd,&c,1,keep-1)!=1 || c!=42
       || pread(fd,&c,1,keep)!=0 || ftruncate(fd,keep+1)
       || pread(peer,&c,1,keep)!=1 || c!=0 || close(peer)) return 8;
    puts("BATCH retained prefix zero tail");
#endif
    if(ftruncate(fd,0) || pwrite(fd,page,4096,0)!=4096 || fsync(fd) || close(fd)) return 5;
    puts("EXT2 ENOSPC recovered");
    return 0;
}
