// SPDX-License-Identifier: MPL-2.0
#include <signal.h>
#include <stdio.h>
#include <errno.h>
#include <unistd.h>
#include <sys/syscall.h>
#include <sys/mman.h>
#include <string.h>
#include <stdint.h>
#define CHECK(c) do { if(!(c)){printf("SIGNAL FAIL line=%d errno=%d\n",__LINE__,errno);return 1;} }while(0)
static volatile sig_atomic_t calls;
static void handler(int sig) { if(sig==SIGUSR1) ++calls; }
int main(void) {
    setbuf(stdout,NULL);
    long id=syscall(SYS_gettid);
    CHECK(id>0 && syscall(SYS_tkill,id,0)==0);
    CHECK(syscall(SYS_tkill,0,0)==-1 && errno==EINVAL);
    CHECK(syscall(SYS_tkill,id,65)==-1 && errno==EINVAL);
    CHECK(syscall(SYS_tkill,2147483647,0)==-1 && errno==ESRCH);
    CHECK(signal(SIGUSR1,handler)!=SIG_ERR);
    sigset_t set;
    sigemptyset(&set);
    sigaddset(&set,SIGUSR1);
    CHECK(!sigprocmask(SIG_BLOCK,&set,NULL));
    CHECK(!raise(SIGUSR1) && !raise(SIGUSR1) && calls==0);
    CHECK(!sigprocmask(SIG_UNBLOCK,&set,NULL) && calls==1);
    char *p=mmap(NULL,8192,PROT_READ|PROT_WRITE,MAP_PRIVATE|MAP_ANONYMOUS,-1,0);
    CHECK(p!=MAP_FAILED && !munmap(p+4096,4096));
    memset(p+4088,0,8);
    CHECK(syscall(SYS_rt_sigaction,SIGUSR1,p+4088,NULL,8)==-1 && errno==EFAULT);
    CHECK(!munmap(p,4096));
    CHECK(!raise(SIGUSR1) && calls==2);
    CHECK(signal(SIGUSR1,SIG_IGN)!=SIG_ERR);
    CHECK(!raise(SIGUSR1) && calls==2);
    puts("SIGNAL OK");
    return 0;
}
