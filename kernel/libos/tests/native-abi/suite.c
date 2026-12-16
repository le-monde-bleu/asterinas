// SPDX-License-Identifier: MPL-2.0
#include <errno.h>
#include <fcntl.h>
#include <stdio.h>
#include <sys/syscall.h>
#include <unistd.h>
int probe_a(int,char **),probe_d(int,char **),probe_p(int,char **);
int probe_f(int,char **),probe_b(int,char **),probe_h(void);
static int limits(char *path) {
    unsigned long limits[2]={6,6};
    long rc=syscall(SYS_prlimit64,0,7,limits,NULL);
    printf("LIMIT set=%ld path=%s\n",rc,path);
    if(rc) return 1;
    int fd=open(path,O_RDONLY);
    printf("LIMIT fd=%d errno=%d\n",fd,fd<0?errno:0);
    if(fd<0) return 2;
    int first=dup(fd);
    int second=dup(fd);
    int last=dup(fd);
    int error=errno;
    printf("LIMIT dup=%d,%d,%d errno=%d\n",first,second,last,error);
    if(fd!=3 || first!=4 || second!=5 || last!=-1 || error!=EMFILE) return 2;
    if(close(4) || dup(fd)!=4 || close(4) || close(5) || close(fd)) return 3;
    puts("LIMIT OK");
    return 0;
}
int main(int argc,char **argv) {
    if (argc!=2 || probe_h()) return 1;
    if (probe_a(argc,argv) || probe_d(argc,argv) || probe_p(argc,argv)) return 2;
    if (probe_f(argc,argv)) return 3;
    char *args[]={"sqlite","/volume/txn.db",NULL};
    if (probe_b(2,args)) return 4;
    if (limits(argv[1])) {printf("LIMIT FAIL errno=%d\n",errno); return 5;}
    puts("SUITE OK");
    return 0;
}
