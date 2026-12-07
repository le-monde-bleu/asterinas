// SPDX-License-Identifier: MPL-2.0

#include <stdio.h>

int speedtest_main(int argc, char **argv);

int run_speedtest_with_cache(int size, int cache_pages) {
    char scale[12];
    char cache[12];
    snprintf(scale, sizeof(scale), "%d", size);
    char *argv[8] = {"speedtest1", "--verify", "--size", scale};
    int argc = 4;
    if (cache_pages > 0) {
        snprintf(cache, sizeof(cache), "%d", cache_pages);
        argv[argc++] = "--cachesize";
        argv[argc++] = cache;
    }
    argv[argc++] = "/probe.db";
    argv[argc] = NULL;
    return speedtest_main(argc, argv);
}

int run_speedtest(int size) {
    return run_speedtest_with_cache(size, 0);
}
