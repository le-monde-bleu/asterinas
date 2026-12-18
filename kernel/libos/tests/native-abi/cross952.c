// SPDX-License-Identifier: MPL-2.0
#include <sys/stat.h>
#include <unistd.h>
#include <errno.h>
#include <stdio.h>
#include <fcntl.h>
#define CHECK(x) do { if (!(x)) { printf("CROSS FAIL line=%d errno=%d\n", __LINE__, errno); return 1; } } while (0)
int main(void)
{
    setbuf(stdout, NULL);
    CHECK(!mkdir("sub", 0700));
    CHECK(mkdir("sub", 0700) == -1 && errno == EEXIST);
    CHECK(!mkdir("denied", 0600));
    CHECK(open("denied/bad", O_CREAT | O_RDWR, 0600) < 0 && errno == EACCES);
    CHECK(open("sub/..", O_RDONLY) < 0);
    CHECK(open("sub/extra/bad", O_CREAT | O_RDWR, 0600) < 0);
    int old = open("sub/db", O_CREAT | O_RDWR, 0600);
    int fd = open("temp", O_CREAT | O_RDWR, 0600);
    CHECK(old >= 0 && fd >= 0);
    CHECK(write(old, "99", 2) == 2 && write(fd, "42", 2) == 2);
    CHECK(!fsync(fd));
    CHECK(rename("temp", "sub/db") < 0 && errno == EBUSY);
    CHECK(!close(old));
    CHECK(!rename("temp", "sub/db"));
    CHECK(open("temp", O_RDONLY) == -1 && errno == ENOENT);
    int rd = open("sub/db", O_RDONLY);
    struct stat a,b;
    CHECK(rd >= 0 && !fstat(fd,&a) && !fstat(rd,&b) && a.st_ino == b.st_ino);
    CHECK(!close(fd) && !close(rd));
    CHECK(!rename("sub/db", "moved"));
    CHECK(!rename("moved", "sub/result"));
    int dir = open("sub", O_DIRECTORY | O_RDONLY);
    CHECK(dir >= 0 && !fsync(dir) && !close(dir));
    puts("CROSS busy identity replace move deny sync OK");
    return 0;
}
