// SPDX-License-Identifier: MPL-2.0
#include <fcntl.h>
#include <stdio.h>
#include <unistd.h>
#include <string.h>

#define CHECK(x) do { if (!(x)) { printf("BATCH FAIL line=%d\n", __LINE__); return 1; } } while (0)

int main(void)
{
    static char buf[4096], check[4096];
    int fd = open("/volume/batch", O_RDWR | O_CREAT | O_TRUNC, 0600);
    CHECK(fd >= 0);
    int alias = dup(fd), reader = open("/volume/batch", O_RDONLY);
    CHECK(alias >= 0 && reader >= 0);
    for (int i = 0; i < 16; ++i) {
        memset(buf, 'A' + i, sizeof(buf));
        CHECK(pwrite(fd, buf, sizeof(buf), i * 4096) == 4096);
    }
    for (int i = 0; i < 16; ++i) {
        memset(buf, 'A' + i, sizeof(buf));
        CHECK(pread(reader, check, sizeof(check), i * 4096) == 4096);
        CHECK(memcmp(buf, check, sizeof(buf)) == 0);
    }
    CHECK(close(fd) == 0 && fsync(alias) == 0);
    CHECK(close(reader) == 0 && close(alias) == 0);
    int dir = open("/volume", O_RDONLY | O_DIRECTORY);
    CHECK(dir >= 0 && fsync(dir) == 0 && close(dir) == 0);
    puts("BATCH 65536 visible alias-sync directory-sync OK");
    return 0;
}
