// SPDX-License-Identifier: MPL-2.0
// Build with static musl and run with --smp-check on four CPUs.
#include <pthread.h>
#include <stdatomic.h>
#include <sys/syscall.h>
#include <unistd.h>

static atomic_int tid_word = 1, ready, go;

static void *worker(void *unused) {
    if (syscall(SYS_set_tid_address, &tid_word) <= 0)
        return (void *)1;
    atomic_store(&ready, 1);
    while (!atomic_load(&go)) {}
    struct { long sec, nsec; } ts;
    if (syscall(SYS_clock_gettime, 1, &ts))
        return (void *)1;
#ifdef EXIT_READ
    if (syscall(0x7f01, 0))
        return (void *)1;
#endif
#ifdef NORMAL_EXIT
    syscall(SYS_exit, 0);
#else
    __builtin_trap();
#endif
    return 0;
}

int main(void) {
    pthread_t t;
    if (pthread_create(&t, 0, worker, 0))
        return 1;
    while (!atomic_load(&ready)) {}
    atomic_store(&go, 1);
    while (atomic_load(&tid_word)) {
#ifdef EXIT_READ
        // The block worker shares the bootstrap CPU with this survivor.
        syscall(SYS_sched_yield);
#endif
    }
    // The worker bypassed libc cleanup. Do not join or reuse its stack.
    struct { long sec, nsec; } ts;
    if (syscall(SYS_clock_gettime, 1, &ts))
        return 2;
    static const char ok[] = "SURVIVOR OK tid=0 clock=ok\n";
    syscall(SYS_write, 1, ok, sizeof(ok)-1);
    syscall(SYS_exit_group, 0);
    return 3;
}
