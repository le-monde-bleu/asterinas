// SPDX-License-Identifier: MPL-2.0

#include <errno.h>
#include <fcntl.h>
#include <stdio.h>
#include <sys/stat.h>
#include <unistd.h>

static int has_mode(int fd, unsigned expected)
{
    struct stat st;
    return fstat(fd, &st) == 0 && (st.st_mode & 07777) == expected;
}

/* Run twice on one writable fixture, or once on a fixture with no free inode. */
int main(void)
{
    const char *path = "/volume/permissions";
    struct stat st;
    int fd = open(path, O_RDWR | O_CREAT | O_EXCL, 0600);
    if (fd < 0 && errno == ENOSPC) {
        if (stat(path, &st) != -1 || errno != ENOENT)
            return 1;
        puts("NOSPACE_AT_OPEN_OK");
        return 0;
    }
    if (fd < 0 && errno == EEXIST) {
        fd = open(path, O_RDONLY);
        if (fd < 0 || !has_mode(fd, 0644) || close(fd) != 0)
            return 1;
        puts("PERSISTED_MODE_OK");
        return 0;
    }
    if (fd < 0 || !has_mode(fd, 0600))
        return 1;
    int other = open(path, O_RDONLY);
    if (other < 0 || fchmod(fd, 0644) != 0 || !has_mode(other, 0644) ||
        stat(path, &st) != 0 || (st.st_mode & 07777) != 0644 ||
        fsync(fd) != 0 || close(fd) != 0 || close(other) != 0)
        return 1;
    puts("FCHMOD_VISIBLE_OK");
    return 0;
}
