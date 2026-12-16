// SPDX-License-Identifier: MPL-2.0
#include <pthread.h>
#include <stdatomic.h>
#include <sys/syscall.h>
#include <unistd.h>
static atomic_int ready, word;
static void *worker(void *arg) {
    atomic_store(&ready, 1);
#if defined(WAIT_SLEEP)
    struct { long sec, nsec; } timeout = {3600,0};
    syscall(SYS_nanosleep, &timeout, 0);
#elif defined(WAIT_SELECT)
    syscall(SYS_select, 0, 0, 0, 0, 0);
#else
    syscall(SYS_futex, &word, 128, 0, 0, 0, 0);
#endif
    /* Group cancellation must prevent returning to userspace. */
    syscall(SYS_write, 1, "GROUP ESCAPED\n", 14);
    syscall(SYS_exit, 1);
    return 0;
}
int main(void) {
    pthread_t thread;
    if (pthread_create(&thread, 0, worker, 0)) return 1;
    while (!atomic_load(&ready)) syscall(SYS_sched_yield);
    for (int i=0; i<100; ++i) syscall(SYS_sched_yield);
    syscall(SYS_write, 1, "GROUP EXIT requested\n", 21);
    syscall(SYS_exit_group, 0);
    return 1;
}
