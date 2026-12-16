// SPDX-License-Identifier: MPL-2.0
#define _GNU_SOURCE
#include <fcntl.h>
#include <sys/stat.h>
#include <sys/syscall.h>
#include <stdio.h>
#include <unistd.h>
#include <errno.h>
#define CHECK(x) do { if (!(x)) {printf("H4 FAIL line=%d errno=%d\n", __LINE__,errno); return 1;} } while(0)
int main(void) {
    setbuf(stdout,NULL);
    int dir=syscall(SYS_openat,-7,"/volume",O_DIRECTORY,0);
    CHECK(dir>=0);
    int f=openat(dir,"case",O_CREAT|O_EXCL|O_RDWR,0666);
    CHECK(f>=0);
    struct stat st;
    CHECK(!syscall(SYS_newfstatat,dir,"case",&st,0) && (st.st_mode&0777)==0644);
    CHECK(openat(dir,"case",O_CREAT|O_EXCL|O_RDWR,0600)<0 && errno==EEXIST);
    CHECK(openat(f,"case",O_RDONLY)<0 && errno==ENOTDIR);
    CHECK(openat(-7,"case",O_RDONLY)<0 && errno==EBADF);
    CHECK(openat(dir,"../escape",O_RDONLY)<0);
    int r=openat(dir,"case",O_RDONLY);
    CHECK(r>=0 && fcntl(r,F_GETFL)%4==O_RDONLY);
    struct flock lock={.l_type=F_WRLCK,.l_whence=SEEK_SET,.l_len=1};
    CHECK(fcntl(r,F_SETLK,&lock)<0 && errno==EBADF);
    CHECK(!fcntl(f,F_SETLK,&lock));
    CHECK(!fcntl(r,F_GETLK,&lock) && lock.l_type==F_UNLCK);
    puts("H41 path stat lock OK");
    CHECK(pwrite(f,"abc",3,0)==3);
    CHECK(pwrite(r,"x",1,0)<0 && errno==EBADF);
    CHECK(syscall(SYS_pwrite64,-1,"x",1,-1L)<0 && errno==EINVAL);
    CHECK(syscall(SYS_pwrite64,f,0,1,0L)<0 && errno==EFAULT);
    CHECK(!fdatasync(f) && !fsync(f));
    CHECK(!unlinkat(dir,"case",0));
    int n=openat(dir,"case",O_CREAT|O_EXCL|O_RDWR,0600);
    CHECK(n>=0 && pwrite(n,"z",1,0)==1);
    char c;
    CHECK(pread(r,&c,1,0)==1 && c=='a');
    CHECK(!ftruncate(f,1) && !fstat(r,&st) && st.st_size==1 && st.st_nlink==0);
    CHECK(!close(f) && !close(r));
    CHECK(pread(n,&c,1,0)==1 && c=='z');
    CHECK(!close(n) && !unlinkat(dir,"case",0) && !close(dir));
    puts("H42 unlink identity sync OK");
    return 0;
}
