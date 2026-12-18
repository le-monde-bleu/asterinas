// SPDX-License-Identifier: MPL-2.0
// Build with static musl and run with --smp-check on four CPUs.
#include <pthread.h>
#include <stdatomic.h>
#include <sys/syscall.h>
#include <unistd.h>

#ifdef EXIT_FILE
#ifndef EXIT_READ
#error "EXIT_FILE requires EXIT_READ"
#endif
#include <fcntl.h>
static int original, alias;
static atomic_int pinned, reused;
#endif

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
#ifdef EXIT_FILE
    // The acceptance guest holds an open description across user execution.
    if (syscall(0x7f01, 1, original))
        syscall(SYS_exit_group, 12);
    atomic_store(&pinned, 1);
    while (!atomic_load(&reused))
        syscall(SYS_sched_yield);
#else
    if (syscall(0x7f01, 0))
        return (void *)1;
#endif
#endif
#ifdef NORMAL_EXIT
    syscall(SYS_exit, 0);
#else
    __builtin_trap();
#endif
    return 0;
}

int main(void) {
#ifdef EXIT_FILE
    original = open("/volume/held", O_CREAT | O_RDWR | O_TRUNC, 0600);
    alias = dup(original);
    if (original != 3 || alias != 4 || write(alias, "A", 1) != 1)
        return 10;
#endif
    pthread_t t;
    if (pthread_create(&t, 0, worker, 0))
        return 1;
    while (!atomic_load(&ready)) {}
    atomic_store(&go, 1);
#ifdef EXIT_FILE
    while (!atomic_load(&pinned))
        syscall(SYS_sched_yield);
    if (close(alias) || close(original) ||
        open("/volume/reused", O_CREAT | O_RDWR | O_TRUNC, 0600) != original ||
        write(original, "B", 1) != 1)
        syscall(SYS_exit_group, 11);
    atomic_store(&reused, 1);
#endif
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
#ifdef EXIT_FILE
    char a = 0, b = 0;
    int old = open("/volume/held", O_RDONLY);
    if (old != alias || pread(old, &a, 1, 0) != 1 || a != 'A' ||
        pread(original, &b, 1, 0) != 1 || b != 'B' || close(old) || close(original))
        return 13;
    static const char proof[] = "FD81 survivor old=A new=B slots=3,4 closed\n";
    syscall(SYS_write, 1, proof, sizeof(proof)-1);
#endif
    static const char ok[] = "SURVIVOR OK tid=0 clock=ok\n";
    syscall(SYS_write, 1, ok, sizeof(ok)-1);
    syscall(SYS_exit_group, 0);
    return 3;
}
