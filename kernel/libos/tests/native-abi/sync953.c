// SPDX-License-Identifier: MPL-2.0
#include <errno.h>
#include <fcntl.h>
#include <stdio.h>
#include <unistd.h>
#include <string.h>
#define OK(c) do { if (!(c)) { printf("SYNC FAIL %d errno=%d\n",__LINE__,errno); return 1; } } while (0)

static int flush(int fd, int data)
{
    return (data ? fdatasync(fd) : fsync(fd)) == 0 ? 0 : errno;
}

int main(int argc, char **argv)
{
    setbuf(stdout, NULL);
    OK(argc == 2);
    int expected = !strcmp(argv[1],"clean") ? 0 :
        !strcmp(argv[1],"reject") ? EBUSY : EIO;
    int independent = !strcmp(argv[1],"data") ? EIO : 0;
    int a=open("/volume/check",O_RDWR), b=open("/volume/check",O_RDWR), alias=dup(a);
    int dir=open("/volume",O_DIRECTORY|O_RDONLY);
    OK(a>=0 && b>=0 && alias>=0 && dir>=0);
    char bytes[4095];
    memset(bytes,'Y',sizeof(bytes));
    OK(!ftruncate(a,sizeof(bytes)));
    OK(pwrite(a,bytes,sizeof(bytes),0)==sizeof(bytes));
    int first=flush(a,0);
    int c=open("/volume/check",O_RDWR);
    OK(c>=0);
    int second=flush(alias,1);
    int other=flush(b,0);
    int again=flush(b,1);
    int late=flush(c,0);
    int directory=flush(dir,0);
    printf("SYNC %s first=%d alias=%d independent=%d again=%d late=%d dir=%d\n",
        argv[1],first,second,other,again,late,directory);
    OK(!close(a) && !close(b) && !close(alias) && !close(c) && !close(dir));
    OK(first==expected && !second && other==independent && !again && !late && !directory);
    puts("SYNC closed OK");
    return 0;
}
