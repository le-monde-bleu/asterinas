// SPDX-License-Identifier: MPL-2.0

#include <inttypes.h>
#include <stdio.h>
#include <time.h>

#include "sqlite3.h"

int speedtest_main(int argc, char **argv);

static int64_t benchmark_clock(void) {
#ifdef LIBOS_SPEEDTEST
    extern int64_t elapsed_microseconds(void);
    return elapsed_microseconds();
#else
    struct timespec stamp;
    if (clock_gettime(CLOCK_MONOTONIC, &stamp) != 0)
        return -1;
    return (int64_t)stamp.tv_sec * 1000000 + stamp.tv_nsec / 1000;
#endif
}

int run_speedtest_at(const char *database, int size, int cache_pages) {
    char scale[12];
    char cache[12];
    snprintf(scale, sizeof(scale), "%d", size);
    char *argv[12] = {
        "speedtest1", "--verify", "--size", scale, "--pagesize", "4096", "--journal", "delete",
    };
    int argc = 8;
    if (cache_pages > 0) {
        snprintf(cache, sizeof(cache), "%d", cache_pages);
        argv[argc++] = "--cachesize";
        argv[argc++] = cache;
    }
    argv[argc++] = (char *)database;
    argv[argc] = NULL;

    setvbuf(stdout, NULL, _IOLBF, 0);
    printf("SQLITE_BENCH_CONFIG version=%s page_size=4096 journal=delete "
           "temp_store_memory=%d default_full_sync=%d threadsafe=%d\n",
           sqlite3_libversion(), sqlite3_compileoption_used("TEMP_STORE=3"),
           sqlite3_compileoption_used("DEFAULT_SYNCHRONOUS=2"), sqlite3_threadsafe());
    const int64_t start = benchmark_clock();
    if (start < 0)
        return 1;
    printf("SQLITE_BENCH_BEGIN %d %d %" PRId64 "\n", size, cache_pages, start);
    fflush(stdout);
    const int status = speedtest_main(argc, argv);
    const int64_t end = benchmark_clock();
    printf("SQLITE_BENCH_END %d %" PRId64 "\n", status, end);
    fflush(stdout);
    return status != 0 || end < start;
}

int run_speedtest_with_cache(int size, int cache_pages) {
    return run_speedtest_at("/probe.db", size, cache_pages);
}

int run_speedtest(int size) {
    return run_speedtest_with_cache(size, 0);
}
