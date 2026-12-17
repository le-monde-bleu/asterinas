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

static int word, round_id;
static atomic_int ids[2], result[2], caught;
#define CHECK(x) do { if (!(x)) { printf("RACE FAIL round=%d line=%d errno=%d\n",round_id,__LINE__,errno); _exit(1); } } while (0)

static void handle(int sig) {
    int saved = errno;
    atomic_store(&caught, syscall(SYS_gettid));
    errno = saved;
}

static void *waiter(void *arg) {
    int i = (long)arg;
    struct timespec ts = {1, 0};
    atomic_store(&ids[i], syscall(SYS_gettid));
    long rc = syscall(SYS_futex, &word, 128, 0, &ts, 0, 0);
    CHECK(rc == 0 || (rc == -1 && errno == EINTR));
    atomic_store(&result[i], rc == 0 ? 1 : 2);
    return NULL;
}

static long wake(int max) {
    return syscall(SYS_futex, &word, 129, max, 0, 0, 0);
}

int main(void) {
    setbuf(stdout, NULL);
    struct sigaction a = { .sa_handler = handle };
    CHECK(!sigaction(SIGUSR1, &a, NULL));
    int wins = 0, cancels = 0;
    for (round_id = 0; round_id < 24; round_id++) {
        pthread_t jobs[2];
        atomic_store(&caught, 0);
        for (long i = 0; i < 2; i++) {
            atomic_store(&ids[i], 0);
            atomic_store(&result[i], 0);
            CHECK(!pthread_create(&jobs[i], NULL, waiter, (void *)i));
        }
        while (!atomic_load(&ids[0]) || !atomic_load(&ids[1])) syscall(SYS_sched_yield);
        usleep(20000);
        int target = round_id % 2, wakes = 0;
        if (round_id % 3 == 0) {
            // Shared wake must not consume either private registration.
            CHECK(syscall(SYS_futex, &word, 1, 2, 0, 0, 0) == 0);
            CHECK(wake(round_id % 2 ? 0 : -1) == 1);
            wakes++;
            while (!atomic_load(&result[0]) && !atomic_load(&result[1])) usleep(1000);
            target = atomic_load(&result[0]) ? 1 : 0;
        }
        CHECK(!syscall(SYS_tkill, atomic_load(&ids[target]), SIGUSR1));
        if (round_id % 3 != 2) {
            while (!atomic_load(&result[target])) usleep(1000);
            CHECK(atomic_load(&result[target]) == 2);
        }
        wakes += wake(2);
        for (int i = 0; i < 2; i++) CHECK(!pthread_join(jobs[i], NULL));
        CHECK(atomic_load(&caught) == atomic_load(&ids[target]));
        CHECK(atomic_load(&result[1-target]) == 1);
        CHECK(wakes == 1 + (atomic_load(&result[target]) == 1));
        CHECK(!wake(2));
        if (wakes == 2) wins++;
        else cancels++;
    }
    printf("RACE pairs=24 wake=%d cancel=%d residual=0 OK\n", wins, cancels);
    return 0;
}
