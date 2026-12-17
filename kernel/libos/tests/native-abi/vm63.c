// SPDX-License-Identifier: MPL-2.0
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <pthread.h>
#include <stdatomic.h>
#include <stdint.h>
#include <stdio.h>
#include <sys/mman.h>
#include <sys/syscall.h>
#include <unistd.h>

#define P 4096
#define CHECK(x) do { if (!(x)) { printf("VM FAIL line=%d errno=%d\n", __LINE__, errno); _exit(1); } } while (0)
static atomic_int stage;
static volatile unsigned char *alias;
static int file;
static void *peer(void *unused) {
    for (int i = 1; i <= 32; i++) {
        while (atomic_load(&stage) != 2*i-1) syscall(SYS_sched_yield);
        CHECK(alias[17] == i);
        unsigned char value;
        CHECK(pread(file, &value, 1, P+17) == 1 && value == i);
        value = i + 1;
        CHECK(pwrite(file, &value, 1, P+18) == 1);
        alias[19] = i + 2;
        atomic_store(&stage, 2*i);
    }
    return NULL;
}

static void anonymous(void) {
    unsigned char *p = mmap(NULL, 3*P-1, 3, MAP_PRIVATE|MAP_ANONYMOUS, -1, 0);
    CHECK(p != MAP_FAILED && !p[0] && !p[3*P-2]);
    p[0] = 8; p[P] = 9; p[2*P] = 10;
    CHECK(!syscall(SYS_mprotect, p+P, 1, PROT_NONE));
    CHECK(!syscall(SYS_mprotect, p+P, P, 3) && p[P] == 9);
    CHECK(syscall(SYS_mprotect, p+1, P, 3) == -1 && errno == EINVAL);
    CHECK(!munmap(p+P, 1));
    CHECK(syscall(SYS_mprotect, p, 3*P, PROT_READ) == -1 && errno == ENOMEM);
    CHECK(p[0] == 8 && p[2*P] == 10);
    CHECK(!munmap(p, 3*P));
    CHECK(!munmap(p, 3*P));
    CHECK(syscall(SYS_mmap, 0, 0, 3, 0x22, -1, 0) == -1 && errno == EINVAL);
    unsigned long old = syscall(SYS_brk, 0);
    unsigned long at = (old+P-1)&~(P-1UL);
    CHECK(syscall(SYS_brk, at+P+1) == at+P+1);
    volatile unsigned char *top = (void *)(at+P);
    *top = 88;
    CHECK(syscall(SYS_brk, at+1) == at+1);
    CHECK(syscall(SYS_brk, at+P+1) == at+P+1 && !*top);
    CHECK(syscall(SYS_brk, old) == old);
    puts("VM anon protect hole brk OK");
}

int main(int argc, char **argv) {
    setbuf(stdout, NULL);
    CHECK(argc == 2);
    anonymous();
    const char *path = argv[1];
    int fd = open(path, O_RDWR|O_CREAT|O_TRUNC, 0600);
    CHECK(fd >= 0 && !ftruncate(fd, 2*P));
    CHECK(pwrite(fd, "a", 1, P) == 1);
    int ro = open(path, O_RDONLY);
    CHECK(ro >= 0);
    CHECK(mmap(NULL,P,3,MAP_SHARED,ro,0) == MAP_FAILED && errno == EACCES);
    unsigned char *p = mmap(NULL,P,3,MAP_PRIVATE,ro,P);
    CHECK(p != MAP_FAILED && p[0] == 'a');
    p[0] = 'b';
    char b;
    CHECK(pread(fd,&b,1,P) == 1 && b == 'a');
    CHECK(!munmap(p,P));
    puts("VM private offset OK");
#ifdef EXT_PRIVATE
    CHECK(mmap(NULL,P,1,MAP_SHARED,ro,0) == MAP_FAILED && errno == EOPNOTSUPP);
    CHECK(!close(ro) && !close(fd));
    puts("VM ext private OK");
    return 0;
#endif
    p = mmap(NULL,P,1,MAP_SHARED,ro,0);
    CHECK(p != MAP_FAILED);
    CHECK(syscall(SYS_mprotect, p,P,3) == -1 && errno == EACCES);
    CHECK(!munmap(p,P) && !close(ro));
    puts("VM ceiling OK");
    file = open(path,O_RDWR);
    CHECK(file >= 0);
    p = mmap(NULL,2*P,3,MAP_SHARED,fd,0);
    alias = mmap(NULL,P,3,MAP_SHARED,file,P);
    CHECK(p != MAP_FAILED && alias != MAP_FAILED && alias[0] == 'a');
    CHECK(!close(fd));
    CHECK(!unlink(path));
    int replacement = open(path,O_RDWR|O_CREAT|O_TRUNC,0600);
    CHECK(replacement == fd && pwrite(replacement,"z",1,P) == 1);
    pthread_t t;
    CHECK(!pthread_create(&t,NULL,peer,NULL));
    for (int i = 1; i <= 32; i++) {
        p[P+17] = i;
        atomic_store(&stage, 2*i-1);
        while (atomic_load(&stage) != 2*i) syscall(SYS_sched_yield);
        CHECK(p[P+18] == i+1 && p[P+19] == i+2);
    }
    CHECK(!pthread_join(t,NULL));
    puts("VM alias peer=32 OK");
    CHECK(!msync(p,2*P,MS_SYNC));
    CHECK(!munmap(p+P,P));
    CHECK(alias[19] == 34);
    CHECK(!munmap((void *)alias,P));
    CHECK(pread(file,&b,1,P+19) == 1 && b == 34);
    CHECK(pread(replacement,&b,1,P) == 1 && b == 'z');
    CHECK(!ftruncate(file,P));
    CHECK(!ftruncate(file,2*P) && pread(file,&b,1,P+19) == 1 && !b);
    CHECK(!munmap(p,P));
    CHECK(!close(file) && !close(replacement));
    puts("VM sync partial truncate reuse OK");
    return 0;
}
