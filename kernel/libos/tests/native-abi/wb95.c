// SPDX-License-Identifier: MPL-2.0
#include <fcntl.h>
#include <errno.h>
#include <stdio.h>
#include <unistd.h>
#include <string.h>

static int sync_error(int fd, int data) {
    int rc = data ? fdatasync(fd) : fsync(fd);
    return rc == 0 ? 0 : errno;
}
int main(void) {
    const char *p = "/volume/check";
    int a = open(p,O_RDWR), alias = dup(a), b = open(p,O_RDWR);
    char block[4096];
    memset(block,'X',sizeof(block));
    if (a<0 || alias<0 || b<0 || pwrite(a,block,sizeof(block),0)!=sizeof(block)) return 1;
    int first = sync_error(a,0);
    int c = open(p,O_RDWR);
    int second = sync_error(alias,1);
    int other = sync_error(b,0);
    int again = sync_error(b,1);
    int late = sync_error(c,0);
    printf("WB first=%d alias=%d independent=%d again=%d late=%d\n",first,second,other,again,late);
    if (close(c) || close(b) || close(alias) || close(a)) return 2;
    return first == EIO && !second && other == EIO && !again && !late ? 0 : 3;
}
