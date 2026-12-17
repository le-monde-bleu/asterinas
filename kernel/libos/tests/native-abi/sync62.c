// SPDX-License-Identifier: MPL-2.0
#define _GNU_SOURCE
#include <errno.h>
#include <pthread.h>
#include <signal.h>
#include <stdatomic.h>
#include <stdio.h>
#include <sys/syscall.h>
#include <time.h>
#include <unistd.h>

#define CHECK(x) do { if (!(x)) { printf("SYNC FAIL line=%d errno=%d mode=%d\n",__LINE__,errno,mode); _exit(1); } } while (0)
enum { PLAIN, RESTART, MASK, SELECT, SLEEP, TIMED };
static int mode, word;
static atomic_int tid, fired, handler_tid, go;
static sigset_t set;

static void handle(int sig) {
    int saved = errno;
    atomic_store(&handler_tid, syscall(SYS_gettid));
    atomic_fetch_add(&fired, sig == SIGUSR1);
    errno = saved;
}

static long wake(void) {
    return syscall(SYS_futex, &word, 129, 1, 0, 0, 0);
}

static void *worker(void *unused) {
    int id = syscall(SYS_gettid);
    struct timespec ts = {2, 0}, rem = {0};
    atomic_store(&tid, id);
    if (mode == MASK) {
        while (!atomic_load(&go)) syscall(SYS_sched_yield);
        CHECK(!atomic_load(&fired));
        CHECK(!pthread_sigmask(SIG_UNBLOCK, &set, NULL));
    } else {
        long r;
        if (mode == SELECT)
            r = syscall(SYS_select, 0, 0, 0, 0, 0);
        else if (mode == SLEEP)
            r = syscall(SYS_nanosleep, &ts, &rem);
        else
            r = syscall(SYS_futex, &word, 128, 0, mode == TIMED ? &ts : NULL, 0, 0);
        if (mode == RESTART) CHECK(r == 0);
        else CHECK(r == -1 && errno == EINTR);
        if (mode == SLEEP) CHECK(rem.tv_sec || rem.tv_nsec);
    }
    CHECK(atomic_load(&fired) == 1 && atomic_load(&handler_tid) == id);
    return NULL;
}

int main(void) {
    setbuf(stdout, NULL);
    sigemptyset(&set);
    sigaddset(&set, SIGUSR1);
    unsigned long mask = ~0UL, old = 0;
    CHECK(syscall(SYS_rt_sigprocmask, 0, &mask, NULL, 7) == -1 && errno == EINVAL);
    CHECK(!syscall(SYS_rt_sigprocmask, 2, &mask, &old, 8));
    CHECK(!syscall(SYS_rt_sigprocmask, 2, &old, &mask, 8));
    CHECK(!(mask & ((1UL << 8) | (1UL << 18))));
    CHECK(syscall(SYS_futex, (char *)&word + 1, 129, 1) == -1 && errno == EINVAL);
    CHECK(syscall(SYS_futex, &word, 128, 1, NULL) == -1 && errno == EAGAIN);
    struct timespec short_wait = {0, 3000000};
    CHECK(syscall(SYS_futex, &word, 128, 0, &short_wait) == -1 && errno == ETIMEDOUT);
    CHECK(!wake());
    puts("SYNC params timeout OK");
    for (mode = PLAIN; mode <= TIMED; ++mode) {
        struct sigaction a = { .sa_handler = handle, .sa_flags = mode == PLAIN ? 0 : SA_RESTART };
        CHECK(!sigaction(SIGUSR1, &a, NULL));
        if (mode == MASK) CHECK(!pthread_sigmask(SIG_BLOCK, &set, NULL));
        atomic_store(&fired, 0);
        atomic_store(&tid, 0);
        pthread_t child;
        CHECK(!pthread_create(&child, NULL, worker, NULL));
        int id;
        while (!(id = atomic_load(&tid))) syscall(SYS_sched_yield);
        usleep(30000);
        CHECK(!syscall(SYS_tgkill, getpid(), id, SIGUSR1));
        if (mode == MASK) {
            CHECK(!syscall(SYS_tkill, id, SIGUSR1));
            atomic_store(&go, 1);
            CHECK(!pthread_sigmask(SIG_UNBLOCK, &set, NULL));
        }
        if (mode == RESTART) {
            int n = 0;
            while (!atomic_load(&fired) && ++n < 500) usleep(1000);
            CHECK(atomic_load(&fired) == 1);
            n = 0;
            while (!wake()) CHECK(++n < 500 && !usleep(1000));
        }
        CHECK(!pthread_join(child, NULL));
        CHECK(!wake());
        int retry = 0;
        while (!syscall(SYS_tkill, id, 0)) CHECK(++retry < 500 && !usleep(1000));
        CHECK(errno == ESRCH);
        printf("SYNC mode=%d OK\n", mode);
    }
    puts("SYNC OK");
    return 0;
}
