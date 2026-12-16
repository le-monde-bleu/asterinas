// SPDX-License-Identifier: MPL-2.0
#include "sqlite3.h"
#include <stdio.h>
#include <string.h>
#include <unistd.h>

static int check(void *arg,int cols,char **row,char **names) {
    int *seen=arg;
    if(cols!=1 || !row[0] || *seen>1 || strcmp(row[0],*seen?"ok":"1:42")) return 1;
    ++*seen;
    return 0;
}
int main(int argc,char **argv) {
    sqlite3 *db=NULL;
    setbuf(stdout,NULL);
    if(argc!=2) return 1;
#ifdef RECOVER
    int seen=0;
    if(sqlite3_open_v2(argv[1],&db,SQLITE_OPEN_READWRITE,NULL)!=SQLITE_OK) return 2;
    int rc=sqlite3_exec(db,"SELECT count(*)||':'||sum(x) FROM t; PRAGMA integrity_check;",check,&seen,NULL);
    printf("reopen rc=%d seen=%d msg=%s\n",rc,seen,sqlite3_errmsg(db));
    if(rc || seen!=2 || sqlite3_close(db)) return 3;
    puts("RECOVER integrity OK");
    return 0;
#else
    if(sqlite3_open(argv[1],&db)) return 4;
    if(sqlite3_exec(db,"PRAGMA journal_mode=DELETE; PRAGMA synchronous=FULL;"
        "BEGIN; CREATE TABLE t(x); INSERT INTO t VALUES(42); COMMIT;",0,0,0)) return 5;
    puts("COMMIT 42");
#ifdef DIRTY
    if(sqlite3_exec(db,"BEGIN IMMEDIATE; UPDATE t SET x=99;",0,0,0)
        || sqlite3_db_cacheflush(db)) return 6;
    puts("UNCOMMITTED 99 cacheflush");
#endif
    puts("CUT HERE");
    for(;;) {}
#endif
}
