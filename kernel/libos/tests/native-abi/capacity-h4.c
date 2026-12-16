// SPDX-License-Identifier: MPL-2.0
#include <errno.h>
#include <fcntl.h>
#include <stdio.h>
#include <sys/stat.h>
#include <unistd.h>
#define CHECK(x) do { if (!(x)) {printf("CAP FAIL line=%d errno=%d\n",__LINE__,errno); return 1;} } while(0)

int main(void) {
    setbuf(stdout,NULL);
    int d=open("/volume",O_DIRECTORY);
    CHECK(d>=0);
    char name[24];
    for(int i=0;i<32;i++) {
        snprintf(name,sizeof name,"item%d",i);
        int f=openat(d,name,O_CREAT|O_EXCL|O_RDWR,0600);
        CHECK(f>=0 && close(f)==0);
    }
    for(int i=0;i<128;i++)
        CHECK(openat(d,"extra",O_CREAT|O_EXCL|O_RDWR,0600)<0 && errno==ENOSPC);
    CHECK(!unlinkat(d,"item1",0));
    int f=openat(d,"extra",O_CREAT|O_EXCL|O_RDWR,0600);
    CHECK(f>=0 && pwrite(f,"a",1,0)==1);
    CHECK(ftruncate(f,67108865)<0 && errno==EFBIG);
    CHECK(pwrite(f,"b",1,67108864)<0 && errno==EFBIG);
    struct stat st;
    char c;
    CHECK(!fstat(f,&st) && st.st_size==1 && pread(f,&c,1,0)==1 && c=='a');
    CHECK(!close(f) && !close(d));
    puts("CAP ENOSPC=128 EFBIG=2 recovery OK");
    return 0;
}
