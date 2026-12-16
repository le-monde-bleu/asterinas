// SPDX-License-Identifier: MPL-2.0
// Static musl. The acceptance guest implements 0x7f02 only in multi-read-check.
#include <pthread.h>
#include <stdatomic.h>
#include <sys/syscall.h>
#include <unistd.h>

static atomic_int tid[2] = {1, 1}, ready, collecting, verified;

static int collect(int first) {
    int seen = 0;
    while (seen != 3) {
        long result = syscall(0x7f02, 2);
        if (!result)
            continue;
        if (result < first || result > first + 1)
            return 0;
        int bit = 1 << (result - first);
        if (seen & bit)
            return 0;
        seen |= bit;
    }
    return 1;
}

static void *worker(void *arg) {
    long i = (long)arg;
    if (syscall(SYS_set_tid_address, &tid[i]) <= 0 || syscall(0x7f02, 0))
        syscall(SYS_exit, 1);
    atomic_fetch_add(&ready, 1);
    while (atomic_load(&ready) != 2) {}
    if (i == 0) {
#ifdef NORMAL_EXIT
        syscall(SYS_exit, 0);
#else
        __builtin_trap();
#endif
    }
    while (!atomic_load(&collecting)) {}
    struct { long sec, nsec; } ts;
    if (collect(3) && !syscall(SYS_clock_gettime, 1, &ts))
        atomic_store(&verified, 1);
    syscall(SYS_exit, !atomic_load(&verified));
    return 0;
}

int main(void) {
    pthread_t threads[2];
    for (long i = 0; i < 2; i++)
        if (pthread_create(&threads[i], 0, worker, (void *)i))
            return 1;
    while (atomic_load(&tid[0]))
        syscall(SYS_sched_yield);
    if (atomic_load(&ready) != 2 || !atomic_load(&tid[1]) || syscall(0x7f02, 1))
        return 2;
    atomic_store(&collecting, 1);
    if (!collect(1))
        return 3;
    while (atomic_load(&tid[1]))
        syscall(SYS_sched_yield);
    if (!atomic_load(&verified))
        return 4;
    static const char ok[] = "MULTI survivor clock=ok masks=3,3 tids=clear\n";
    syscall(SYS_write, 1, ok, sizeof(ok)-1);
    syscall(SYS_exit_group, 0);
    return 5;
}
