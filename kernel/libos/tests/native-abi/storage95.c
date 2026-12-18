// SPDX-License-Identifier: MPL-2.0
#include <errno.h>
#include <fcntl.h>
#include <stdio.h>
#include <unistd.h>
#include <string.h>
#include <stdlib.h>

#define CHECK(x) do { if (!(x)) { printf("STORAGE FAIL line=%d errno=%d\n", __LINE__, errno); exit(1); } } while (0)
static void snapshot(const char *file, const char *data) {
    int fd = open(file, O_CREAT|O_TRUNC|O_WRONLY, 0600);
    CHECK(fd >= 0);
    CHECK(write(fd,data,2) == 2);
    CHECK(fsync(fd) == 0);
    CHECK(close(fd) == 0);
}
static void replay(const char *file, const char *value) {
    char buf[32] = {};
    int fd = open(file,O_RDONLY);
    CHECK(fd >= 0);
    CHECK(read(fd,buf,sizeof(buf)) == (ssize_t)strlen(value));
    CHECK(!memcmp(value,buf,strlen(value)));
    CHECK(close(fd) == 0);
}
int main(void) {
    const char *temp = "/volume/temp.rdb", *dst = "/volume/snap.rdb", *log = "/volume/log.aof";
    int dir = open("/volume", O_DIRECTORY|O_RDONLY);
    CHECK(dir >= 0);
    snapshot(dst,"41");
    CHECK(rename(temp,dst) == -1 && errno == ENOENT);
    replay(dst,"41");
    snapshot(temp,"42");
    CHECK(rename(temp,dst) == 0);
    CHECK(fsync(dir) == 0);
    replay(dst,"42");
    CHECK(open(temp,O_RDONLY) == -1 && errno == ENOENT);
    puts("RDB replacement OK");
    int a = open(log,O_WRONLY|O_CREAT|O_APPEND,0600);
    int b = open(log,O_WRONLY|O_APPEND);
    CHECK(a >= 0 && b >= 0);
    CHECK(fcntl(a,F_GETFL) & O_APPEND);
    CHECK(write(a,"41",2) == 2 && fdatasync(a) == 0);
    CHECK(write(b,"42",2) == 2 && fdatasync(b) == 0);
    CHECK(lseek(a,0,SEEK_CUR) == 2 && lseek(b,0,SEEK_CUR) == 4);
    CHECK(lseek(a,0,SEEK_SET) == 0 && write(a,"?",1) == 1 && fsync(a) == 0);
    CHECK(close(a) == 0 && close(b) == 0);
    replay(log,"4142?");
    int trim = open(log, O_WRONLY);
    CHECK(trim >= 0 && ftruncate(trim,4) == 0 && fsync(trim) == 0 && close(trim) == 0);
    CHECK(fsync(dir) == 0 && close(dir) == 0);
    replay(log,"4142");
    puts("AOF append replay OK");
    return 0;
}
