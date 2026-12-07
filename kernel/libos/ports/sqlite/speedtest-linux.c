// SPDX-License-Identifier: MPL-2.0

#include <errno.h>
#include <limits.h>
#include <stdio.h>
#include <stdlib.h>

int run_speedtest_at(const char *database, int size, int cache_pages);

static int parse_positive(const char *text) {
    char *end;
    errno = 0;
    long value = strtol(text, &end, 10);
    if (errno || *end || value < 1 || value > INT_MAX)
        return 0;
    return (int)value;
}

int main(int argc, char **argv) {
    if (argc != 4) {
        fprintf(stderr, "usage: %s SIZE CACHE_PAGES DATABASE\n", argv[0]);
        return 2;
    }
    const int size = parse_positive(argv[1]);
    const int cache_pages = parse_positive(argv[2]);
    if (!size || !cache_pages)
        return 2;
    return run_speedtest_at(argv[3], size, cache_pages);
}
