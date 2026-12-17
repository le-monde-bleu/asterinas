// SPDX-License-Identifier: MPL-2.0
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <stdio.h>
#include <string.h>
#include <sys/inotify.h>
#include <sys/mman.h>
#include <sys/stat.h>
#include <sys/syscall.h>
#include <unistd.h>

#define CHECK(e) do { if (!(e)) { printf("PREFIX FAIL line=%d errno=%d\n", __LINE__, errno); return 1; } } while (0)
#ifdef WATCH
static int q,wd;
static int got(unsigned mask) {
    struct inotify_event e[4];
    long n=read(q,e,sizeof(e));
    if (!mask) return n<0 && errno==EAGAIN;
    printf("PREFIX watch=%d mask=%u n=%ld\n",wd,mask,n);
    return n==sizeof(*e) && e->wd==wd && e->mask==mask && !e->cookie && !e->len;
}
#define EVENT(mask) CHECK(got(mask))
#else
#define EVENT(mask) ((void)0)
#endif

int main(void) {
    setbuf(stdout,NULL);
    const char *path="/volume/prefix";
    int f=open(path,O_CREAT|O_RDWR|O_TRUNC,0600);
    struct stat st;
    char *map=mmap(NULL,8192,PROT_READ|PROT_WRITE,MAP_PRIVATE|MAP_ANONYMOUS,-1,0);
    CHECK(f>=3 && map!=MAP_FAILED && !munmap(map+4096,4096));
    char *edge=map+4094;
    memcpy(edge,"AB",2);
#ifdef WATCH
    q=inotify_init1(IN_NONBLOCK);
    wd=inotify_add_watch(q,path,IN_MODIFY|IN_ACCESS);
    CHECK(q>=0 && wd>=0);
#endif
    CHECK(syscall(SYS_pwrite64,f,edge+2,4,100L)==-1 && errno==EFAULT);
    CHECK(!fstat(f,&st) && !st.st_size);
    EVENT(0);
    CHECK(pwrite(f,edge,4,2)==2 && !fstat(f,&st) && st.st_size==4);
    EVENT(IN_MODIFY);
    CHECK(write(f,"cd",2)==2);
    EVENT(IN_MODIFY);
    CHECK(pread(f,edge,4,0)==2 && !memcmp(edge,"cd",2));
    EVENT(IN_ACCESS);
    CHECK(read(f,edge,4)==2 && !memcmp(edge,"AB",2));
    EVENT(IN_ACCESS);
    CHECK(read(f,edge,1)==0);
    EVENT(0);
    CHECK(write(f,edge,4)==2 && !fstat(f,&st) && st.st_size==6);
    EVENT(IN_MODIFY);
    CHECK(write(f,"!",1)==1);
    EVENT(IN_MODIFY);
    char bytes[8];
    CHECK(pread(f,bytes,8,0)==7 && !memcmp(bytes,"cdABAB!",7));
    EVENT(IN_ACCESS);
    CHECK(!close(f));
#ifdef WATCH
    int a=open(path,O_WRONLY|O_APPEND);
    CHECK(a>=0 && lseek(a,1,SEEK_SET)==1);
    CHECK(write(a,edge+2,1)==-1 && errno==EFAULT && lseek(a,0,SEEK_CUR)==1);
    CHECK(write(a,edge,0)==0 && lseek(a,0,SEEK_CUR)==1);
    EVENT(0);
    CHECK(write(a,"x",1)==1 && lseek(a,0,SEEK_CUR)==8);
    EVENT(IN_MODIFY);
    CHECK(!close(a));
    puts("PREFIX append and notify OK");
#endif
    CHECK(!munmap(map,4096));
    puts("PREFIX progress size OK");
    return 0;
}
