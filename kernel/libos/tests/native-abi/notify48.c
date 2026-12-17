// SPDX-License-Identifier: MPL-2.0
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <stdio.h>
#include <sys/inotify.h>
#include <sys/syscall.h>
#include <unistd.h>

#define CHECK(e) do { if (!(e)) { printf("NOTIFY FAIL line=%d errno=%d\n",__LINE__,errno); return 1; } } while (0)

static int event(int q,int wd,unsigned mask) {
    struct inotify_event e[8];
    int n=read(q,e,sizeof(e));
    if (!mask) return n==-1 && errno==EAGAIN;
    if (n<=0) return 0;
    printf("NOTIFY wd=%d mask=%u cookie=%u len=%u bytes=%d\n",e->wd,e->mask,e->cookie,e->len,n);
    return n==sizeof(*e) && e->wd==wd && e->mask==mask && !e->cookie && !e->len;
}

int main(void) {
    setbuf(stdout,NULL);
    const char *a="/volume/a", *b="/volume/b";
    int f=open(a,O_CREAT|O_RDWR,0600),d=dup(f),other=open(b,O_CREAT|O_RDWR,0600);
    int q=inotify_init1(IN_NONBLOCK);
    CHECK(f>=0 && d>=0 && other>=0 && q>=0);
    int x=inotify_add_watch(q,a,IN_ACCESS|IN_MODIFY);
    int y=inotify_add_watch(q,b,IN_ACCESS|IN_MODIFY);
    CHECK(x>=0 && y>=0 && x!=y);
    char c;
    CHECK(write(d,"ab",2)==2 && event(q,x,IN_MODIFY));
    CHECK(pread(f,&c,1,0)==1 && c=='a' && event(q,x,IN_ACCESS));
    CHECK(pwrite(f,"Y",1,0)==1 && event(q,x,IN_MODIFY));
    CHECK(lseek(d,0,SEEK_SET)==0 && read(f,&c,1)==1 && c=='Y' && event(q,x,IN_ACCESS));
    CHECK(read(f,&c,0)==0 && write(f,&c,0)==0 && event(q,0,0));
    CHECK(syscall(SYS_read,f,0,1)<0 && errno==EFAULT && event(q,0,0));
    CHECK(dup2(other,f)==f && write(f,"C",1)==1 && event(q,y,IN_MODIFY));
    CHECK(read(d,&c,1)==1 && c=='b' && event(q,x,IN_ACCESS));
    CHECK(read(d,&c,1)==0 && event(q,0,0));
    puts("NOTIFY six events OK");
    return 0;
}
