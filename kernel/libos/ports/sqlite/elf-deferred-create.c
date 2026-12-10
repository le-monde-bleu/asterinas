// SPDX-License-Identifier: MPL-2.0

#include <errno.h>
#include <fcntl.h>
#include <stdio.h>
#include <string.h>
#include <sys/stat.h>
#include <unistd.h>

static const char *journal = "/volume/create-check-journal";
static const char *other = "/volume/other-check-journal";

static int contains(int fd, char expected)
{
    char data;
    return pread(fd, &data, 1, 0) == 1 && data == expected;
}

static int truncation_keeps_cache_coherent(const char *path)
{
    char page[4096];
    struct stat st;
    memset(page, 'A', sizeof(page));
    int first = open(path, O_RDWR | O_CREAT | O_EXCL, 0600);
    int second = open(path, O_RDWR);
    if (first < 0 || second < 0 ||
        pwrite(first, page, sizeof(page), 0) != sizeof(page) ||
        fsync(first) ||
        pread(first, page, 4, 0) != 4 || memcmp(page, "AAAA", 4) ||
        pwrite(second, "X", 1, 1) != 1 ||
        pread(first, page, 4, 0) != 4 || memcmp(page, "AXAA", 4) ||
        fsync(second) ||
        pread(first, page, 4, 0) != 4 || memcmp(page, "AXAA", 4) ||
        ftruncate(first, 4) || pwrite(second, "Z", 1, 100) != 1 ||
        fsync(second) || fstat(first, &st) || st.st_size != 101 ||
        pread(first, page, 101, 0) != 101 ||
        memcmp(page, "AXAA", 4) || page[100] != 'Z')
        return 0;
    for (int i = 4; i < 100; ++i) {
        if (page[i] != 0)
            return 0;
    }
    if (close(first) || close(second) || unlink(path))
        return 0;

    first = open(path, O_RDWR | O_CREAT | O_EXCL, 0600);
    return first >= 0 && !fstat(first, &st) && st.st_size == 0 &&
        !close(first) && !unlink(path);
}

/*
 * Boot twice on a clean writable fixture with deferred creation enabled.
 * On a full inode fixture, the first open must fail and leave no entry.
 */
int main(void)
{
    struct stat st;
    int first = open(journal, O_RDWR | O_CREAT | O_EXCL, 0600);
    if (first < 0 && errno == ENOSPC) {
        if (stat(journal, &st) != -1 || errno != ENOENT)
            return 1;
        puts("DEFERRED_OPEN_ENOSPC_OK");
        return 0;
    }
    if (first < 0 && errno == EEXIST) {
        first = open(journal, O_RDONLY);
        int second = open(other, O_RDONLY);
        if (first < 0 || second < 0 || !contains(first, 'A') ||
            !contains(second, 'B') || close(first) || close(second))
            return 1;
        puts("DEFERRED_RESTART_OK");
        return 0;
    }
    if (first < 0 || stat(journal, &st) || st.st_size != 0 ||
        (st.st_mode & 07777) != 0600)
        return 1;
    ino_t inode = st.st_ino;
    int reader = open(journal, O_RDONLY);
    if (reader < 0 || fstat(reader, &st) || st.st_ino != inode ||
        open(journal, O_RDWR | O_CREAT | O_EXCL, 0600) != -1 ||
        errno != EEXIST)
        return 1;

    /* This creation may publish the first reservation but must not reuse it. */
    int second = open(other, O_RDWR | O_CREAT | O_EXCL, 0600);
    if (second < 0 || fstat(second, &st) || st.st_ino == inode ||
        pwrite(first, "A", 1, 0) != 1 || !contains(reader, 'A') ||
        pwrite(second, "B", 1, 0) != 1 || fsync(second) ||
        close(first) || close(reader) || close(second) ||
        !truncation_keeps_cache_coherent("/volume/header-check-journal") ||
        !truncation_keeps_cache_coherent("/volume/header-check.db"))
        return 1;

    puts("DEFERRED_RESERVATION_AND_VISIBILITY_OK");
    return 0;
}
