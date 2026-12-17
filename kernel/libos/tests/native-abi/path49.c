// SPDX-License-Identifier: MPL-2.0
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <stdio.h>
#include <sys/stat.h>
#include <sys/syscall.h>
#include <unistd.h>
#ifdef KERNEL
#include <sys/wait.h>
#endif

#define CHECK(x) do { if (!(x)) { printf("PATH FAIL line=%d errno=%d\n", __LINE__, errno); return 1; } } while (0)
#define BAD(x, e) CHECK((x) == -1 && errno == (e))
#define at(d,p,f) syscall(SYS_openat,d,p,f,0666)
#define meta(d,p,s,f) syscall(SYS_newfstatat,d,p,s,f)
#define lock(d,c,l) syscall(SYS_fcntl,d,c,l)

#ifdef KERNEL
// A forked file table observes the parent's POSIX locks, even on the same OFD.
static int observer(int fd, int kind) {
    pid_t child = fork();
    CHECK(child >= 0);
    if (!child) {
        struct flock q = {.l_type=F_WRLCK, .l_start=2, .l_len=1};
        _exit(lock(fd,F_GETLK,&q) || q.l_type != kind ||
              (kind == F_WRLCK && q.l_pid != getppid()));
    }
    int status;
    CHECK(waitpid(child,&status,0)==child && status==0);
    return 0;
}
#endif

int main(void) {
    setbuf(stdout,NULL);
    struct stat a,b;
    int dir=at(-8,"/volume",O_DIRECTORY);
    CHECK(dir>=0);
    int d=dup(dir);
    CHECK(d>=0 && !close(dir));
    int f=at(d,"path49",O_CREAT|O_EXCL|O_RDWR);
    CHECK(f>=0);
    CHECK(!meta(-9,"/volume/path49",&a,0) && !meta(d,"path49",&b,AT_SYMLINK_NOFOLLOW));
    CHECK(a.st_ino==b.st_ino && S_ISREG(a.st_mode) && a.st_nlink==1);
    printf("PATH identity mode=%o\n",a.st_mode&0777);
    BAD(at(-8,"missing",0), EBADF);
    BAD(at(f,"child",0), ENOTDIR);
    BAD(at(d,"",0), ENOENT);
    BAD(meta(f,"",&b,0), ENOENT);
    BAD(at(d,"path49",O_CREAT|O_EXCL|O_RDWR), EEXIST);
    int ro=at(d,"path49",O_RDONLY);
    CHECK(ro>=0);
    struct flock l={.l_type=F_WRLCK,.l_start=2,.l_len=2};
    BAD(lock(ro,F_SETLK,&l),EBADF);
    CHECK(!close(ro));
    int alias=dup(f);
    CHECK(alias>=0 && !lock(f,F_SETLK,&l));
    CHECK(!lock(alias,F_GETLK,&l) && l.l_type==F_UNLCK);
#ifdef KERNEL
    CHECK(!observer(f,F_WRLCK));
#endif
    CHECK(!close(alias));
#ifdef KERNEL
    CHECK(!observer(f,F_UNLCK));
#endif
    l.l_type=F_WRLCK;
    CHECK(!lock(f,F_SETLKW,&l) && !close(f));
    f=at(d,"path49",O_RDWR);
    CHECK(f>=0 && !lock(f,F_GETLK,&l) && l.l_type==F_UNLCK);
#ifdef KERNEL
    CHECK(!observer(f,F_UNLCK));
#endif
    puts("PATH owner close reopen OK");
    int ids[4096], n=0;
    while(n<4096 && (ids[n]=dup(f))>=0) n++;
    CHECK(n>0 && n<4096 && errno==EMFILE);
    BAD(at(d,"absent49",O_CREAT|O_RDWR),EMFILE);
    int rc=meta(d,"absent49",&b,0);
    printf("PATH full residual=%d count=%d\n",rc==0,n);
    while(n) CHECK(!close(ids[--n]));
    CHECK(rc<0);
    BAD(meta(d,"absent49",&b,0),ENOENT);
    CHECK(!meta(f,"",&b,AT_EMPTY_PATH) && b.st_ino==a.st_ino);
    BAD(meta(f,"",(void *)1,AT_EMPTY_PATH),EFAULT);
    BAD(lock(f,F_GETLK,(void *)1),EFAULT);
    BAD(at(d,(const char *)1,0),EFAULT);
    CHECK(!meta(f,"",&b,AT_EMPTY_PATH) && b.st_ino==a.st_ino);
    char long_name[257];
    for (int i=0;i<256;i++) long_name[i]='x';
    long_name[256]=0;
    BAD(at(d,long_name,O_CREAT|O_RDWR),ENAMETOOLONG);
    CHECK(!meta(d,"path49",&b,0));
    puts("PATH faults recovery OK");
    BAD(at(d,"bad",O_DIRECTORY|O_CREAT),EINVAL);
    BAD(meta(d,"path49",&b,0x40000000),EINVAL);
    l=(struct flock){.l_type=F_WRLCK,.l_start=4,.l_len=-2};
    CHECK(!lock(f,F_SETLK,&l));
    l.l_len=-5;
    BAD(lock(f,F_SETLK,&l),EINVAL);
    l.l_len=1; l.l_start=0x7fffffffffffffffLL;
    BAD(lock(f,F_SETLK,&l),EOVERFLOW);
    l.l_start=0; l.l_len=0;
    CHECK(!lock(f,F_SETLK,&l));
#ifndef KERNEL
    CHECK(pwrite(f,"Q",1,0)==1);
    CHECK(!syscall(SYS_fchmod,f,0400));
    BAD(at(d,"path49",O_WRONLY|O_TRUNC),EACCES);
    char byte;
    CHECK(pread(f,&byte,1,0)==1 && byte=='Q');
    CHECK(!syscall(SYS_fchmod,f,0600));
    BAD(at(d,"../escape",O_CREAT|O_RDWR),ENOENT);
    BAD(at(-1,"/volume/../escape",O_CREAT|O_RDWR),ENOENT);
    BAD(at(-1,"/outside",O_CREAT|O_RDWR),ENOENT);
    BAD(at(d,"path49",O_TRUNC),EINVAL);
    CHECK((a.st_mode&0777)==0644);
#endif
    CHECK(!close(f) && !syscall(SYS_unlinkat,d,"path49",0));
    BAD(meta(d,"path49",&b,0),ENOENT);
    CHECK(!close(d));
    puts("PATH ranges stat rollback OK");
    return 0;
}
