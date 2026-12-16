// SPDX-License-Identifier: MPL-2.0
// Static musl. Generate input.h using fixture.py. Link with -Wl,--wrap=pread.
#include <stdio.h>
#include <string.h>
#include <errno.h>
#include <fcntl.h>
#include <unistd.h>
#include <sys/syscall.h>
#include "sqlite3.h"
#include "input.h"
#define CHECK(x) do { if (!(x)) {printf("FIX FAIL line=%d errno=%d\n",__LINE__,errno);return 1;} } while (0)
static int active, calls, pages, headers;
#ifdef TRACE_VFS
// Single connection only. Wrap the main database after open and restore
// the original method table before close.
static sqlite3_io_methods traced;
static const sqlite3_io_methods *base;
static int reads;
static int trace_read(sqlite3_file *file,void *out,int size,sqlite3_int64 off) {
    int rc=base->xRead(file,out,size,off);
    ++reads;
    printf("FIX xRead off=%lld len=%d rc=%d\n",(long long)off,size,rc);
    return rc;
}
#endif
ssize_t __wrap_pread(int fd,void *buf,size_t len,off_t off) {
    ssize_t n=syscall(SYS_pread64,fd,buf,len,off);
    int saved=errno;
    if (active) {
        ++calls;
        pages+=n==4096;
        headers+=off==0 && n>=16 && !memcmp(buf,input,16);
        printf("FIX SQL17 fd=%d off=%lld len=%zu ret=%zd\n",fd,(long long)off,len,n);
    }
    errno=saved;
    return n;
}
int main(int argc,char **argv) {
    setbuf(stdout,NULL);
    CHECK(argc==2);
    int fd=open(argv[1],O_CREAT|O_TRUNC|O_RDWR,0600);
    CHECK(fd>=0);
    for(size_t i=0;i<sizeof input;i+=4096)
        CHECK(pwrite(fd,input+i,4096,i)==4096);
    CHECK(!close(fd));
    fd=open(argv[1],O_RDONLY);
    CHECK(fd>=0);
    static unsigned char b[4096];
    for(size_t i=0;i<sizeof input;i+=4096) {
        CHECK(syscall(SYS_pread64,fd,b,sizeof b,i)==4096);
        CHECK(!memcmp(b,input+i,4096));
    }
    CHECK(!close(fd));
    printf("FIX BYTES=%zu\n",sizeof input);
    sqlite3 *db=NULL;
    active=1;
    CHECK(sqlite3_open_v2(argv[1],&db,SQLITE_OPEN_READONLY,NULL)==SQLITE_OK);
#ifdef TRACE_VFS
    sqlite3_file *file=NULL;
    CHECK(!sqlite3_file_control(db,"main",SQLITE_FCNTL_FILE_POINTER,&file));
    CHECK(file && file->pMethods && file->pMethods->xRead);
    base=file->pMethods;
    traced=*base;
    traced.xRead=trace_read;
    file->pMethods=&traced;
#endif
    sqlite3_stmt *s;
    CHECK(!sqlite3_prepare_v2(db,"SELECT n,b FROM d ORDER BY n",-1,&s,NULL));
    unsigned long sum=0;
    static const char zeros[512];
    for(int i=0;i<64;i++) {
        CHECK(sqlite3_step(s)==SQLITE_ROW && sqlite3_column_int(s,0)==i);
        CHECK(sqlite3_column_bytes(s,1)==512 && !memcmp(sqlite3_column_blob(s,1),zeros,512));
        sum+=sqlite3_column_int(s,0);
    }
    CHECK(sqlite3_step(s)==SQLITE_DONE && !sqlite3_finalize(s));
    CHECK(!sqlite3_prepare_v2(db,"PRAGMA integrity_check",-1,&s,NULL));
    CHECK(sqlite3_step(s)==SQLITE_ROW && !strcmp((const char*)sqlite3_column_text(s,0),"ok"));
    CHECK(sqlite3_step(s)==SQLITE_DONE && !sqlite3_finalize(s));
#ifdef TRACE_VFS
    file->pMethods=base;
    printf("FIX VFS reads=%d\n",reads);
    CHECK(reads>0);
#endif
    CHECK(!sqlite3_close(db));
    active=0;
    CHECK(headers && pages && sum==2016);
    printf("FIX OK sum=%lu calls=%d pages=%d headers=%d\n",sum,calls,pages,headers);
    return 0;
}
