// SPDX-License-Identifier: MPL-2.0
// Guest-only probe. Assumes one leader and monotonically allocated TIDs.
#define _GNU_SOURCE
#include <errno.h>
#include <pthread.h>
#include <signal.h>
#include <stdatomic.h>
#include <stdio.h>
#include <sys/epoll.h>
#include <sys/syscall.h>
#include <unistd.h>

#define CHECK(x) do { if (!(x)) { printf("TARGET FAIL line=%d errno=%d\n",__LINE__,errno); _exit(1); } } while (0)
extern long __clone(int (*fn)(void *), void *stack, int flags, void *arg,
                    void *ptid, void *tls, void *ctid);
static _Alignas(16) char stack[32768];
static atomic_int id, delivered;
static int ep;

static int unexpected(void *arg) {
    syscall(SYS_exit_group, 1);
    return 1;
}

static void handle(int sig) {
    int saved = errno;
    atomic_fetch_add(&delivered, syscall(SYS_gettid) == atomic_load(&id));
    errno = saved;
}

static void *worker(void *arg) {
    struct epoll_event event;
    atomic_store(&id, syscall(SYS_gettid));
    CHECK(syscall(SYS_epoll_wait, ep, &event, 1, 2000) == -1 && errno == EINTR);
    CHECK(atomic_load(&delivered) == 1);
    return NULL;
}

int main(void) {
    setbuf(stdout, NULL);
    int word = 123;
    for (int i = 2; i <= 41; i++) {
        CHECK(__clone(unexpected, stack + sizeof stack, 0x7d0f00, NULL,
                      (void *)-1, NULL, &word) == -EFAULT);
        CHECK(word == 123 && syscall(SYS_tkill, i, 0) == -1 && errno == ESRCH);
    }
    puts("TARGET holes=40 OK");
    CHECK(signal(SIGUSR1, handle) != SIG_ERR);
    ep = syscall(SYS_epoll_create1, 0);
    CHECK(ep >= 0);
    pthread_t child;
    CHECK(!pthread_create(&child, NULL, worker, NULL));
    while (!atomic_load(&id)) syscall(SYS_sched_yield);
    int tid = atomic_load(&id);
    CHECK(tid == 42 && !syscall(SYS_tkill, tid, 0));
    CHECK(syscall(SYS_tgkill, 2, tid, SIGUSR1) == -1 && errno == ESRCH);
    CHECK(syscall(SYS_tgkill, 0, tid, SIGUSR1) == -1 && errno == EINVAL);
    usleep(30000);
    CHECK(!syscall(SYS_tgkill, 1, tid, SIGUSR1));
    CHECK(!pthread_join(child, NULL));
    CHECK(syscall(SYS_tkill, tid, SIGUSR1) == -1 && errno == ESRCH);
    CHECK(!close(ep));
    puts("TARGET epoll=EINTR stale=ESRCH OK");
    return 0;
}
