// SPDX-License-Identifier: MPL-2.0
// Exercise the generic kernel's timer callback -> work queue -> SIGALRM path.
#define _GNU_SOURCE
#include <signal.h>
#include <stdio.h>
#include <sys/syscall.h>
#include <sys/time.h>
#include <unistd.h>

static volatile sig_atomic_t seen;
static void delivered(int sig) {
    if (sig == SIGALRM)
        seen = 1;
}

int main(void) {
    struct sigaction action = {.sa_handler = delivered};
    sigemptyset(&action.sa_mask);
    if (sigaction(SIGALRM, &action, NULL))
        return 1;
    puts("TIMER begin");
    if (syscall(SYS_getpid) <= 0)
        return 2;
    for (int i = 0; i < 3; i++) {
        struct itimerval timer = {.it_value.tv_usec = 20000};
        seen = 0;
        if (setitimer(ITIMER_REAL, &timer, NULL))
            return 3;
        for (int j = 0; !seen && j < 1000; j++)
            usleep(1000);
        if (!seen || syscall(SYS_getpid) <= 0)
            return 4;
    }
    puts("TIMER delivered=3 OK");
    return 0;
}
