// SPDX-License-Identifier: MPL-2.0

#include <stdio.h>

int speedtest_main(int argc, char **argv);

int run_speedtest(int size) {
    char scale[12];
    snprintf(scale, sizeof(scale), "%d", size);
    char *argv[] = {"speedtest1", "--verify", "--size", scale, "/probe.db", NULL};
    return speedtest_main(5, argv);
}
