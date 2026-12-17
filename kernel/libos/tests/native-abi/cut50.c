// SPDX-License-Identifier: MPL-2.0
// Stop after a specific successful SQLite VFS callback, in transaction two.
// The VM controller kills QEMU only after the marker reaches the serial port.
#include "sqlite3.h"
#include <stdio.h>
#include <string.h>
#include <unistd.h>
#ifndef POINT
#define POINT 0
#endif
static int armed;
static sqlite3_vfs wrapper;
static sqlite3_vfs *base;
static sqlite3_io_methods journal, database;
static int (*journal_sync)(sqlite3_file *,int);
static int (*database_sync)(sqlite3_file *,int);

static void event(int id) {
    if (!armed) return;
    printf("VFS event=%d\n",id);
    if (id==POINT) {
        printf("CUT HERE point=%d\n",id);
        for (;;) {}
    }
}
static int sync_j(sqlite3_file *f,int flags) {
    int rc=journal_sync(f,flags);
    if (!rc) event(1);
    return rc;
}
static int sync_db(sqlite3_file *f,int flags) {
    int rc=database_sync(f,flags);
    if (!rc) event(2);
    return rc;
}
static int observe_open(sqlite3_vfs *v,const char *name,sqlite3_file *f,int flags,int *out) {
    int rc=base->xOpen(base,name,f,flags,out);
    if (rc) return rc;
    if (flags & SQLITE_OPEN_MAIN_JOURNAL) {
        journal=*f->pMethods;
        journal_sync=journal.xSync;
        journal.xSync=sync_j;
        f->pMethods=&journal;
    } else if (flags & SQLITE_OPEN_MAIN_DB) {
        database=*f->pMethods;
        database_sync=database.xSync;
        database.xSync=sync_db;
        f->pMethods=&database;
    }
    return rc;
}
static int observe_delete(sqlite3_vfs *v,const char *name,int dirsync) {
    int watched=strstr(name,"-journal")!=NULL;
    if (watched) event(3);
    int rc=base->xDelete(base,name,dirsync);
    if (!rc && watched) event(4);
    return rc;
}
int main(int argc,char **argv) {
    sqlite3 *db=NULL;
    setbuf(stdout,NULL);
    if (argc!=2) return 1;
    base=sqlite3_vfs_find(NULL);
    if (!base) return 2;
    wrapper=*base;
    wrapper.zName="observe50";
    wrapper.pNext=NULL;
    wrapper.xOpen=observe_open;
    wrapper.xDelete=observe_delete;
    if (sqlite3_vfs_register(&wrapper,0)) return 3;
    int flags=SQLITE_OPEN_READWRITE|(POINT?SQLITE_OPEN_CREATE:0);
    if (sqlite3_open_v2(argv[1],&db,flags,wrapper.zName)) return 4;
    if (!POINT) {
        sqlite3_stmt *s=NULL;
        if (sqlite3_prepare_v2(db,"SELECT count(*),sum(x) FROM t",-1,&s,NULL)
            || sqlite3_step(s)!=SQLITE_ROW || sqlite3_column_int(s,0)!=1) return 5;
        int value=sqlite3_column_int(s,1);
        if (sqlite3_finalize(s) || (value!=42 && value!=99)) return 6;
        if (sqlite3_prepare_v2(db,"PRAGMA integrity_check",-1,&s,NULL)
            || sqlite3_step(s)!=SQLITE_ROW || strcmp((const char *)sqlite3_column_text(s,0),"ok")
            || sqlite3_step(s)!=SQLITE_DONE || sqlite3_finalize(s) || sqlite3_close(db)) return 7;
        printf("RECOVER value=%d\nRECOVER integrity OK\n",value);
        return 0;
    }
    if (sqlite3_exec(db,"PRAGMA journal_mode=DELETE;PRAGMA synchronous=FULL;"
        "BEGIN; CREATE TABLE t(x); INSERT INTO t VALUES(42); COMMIT;",NULL,NULL,NULL)) return 8;
    puts("COMMIT 42");
    armed=1;
    sqlite3_exec(db,"BEGIN IMMEDIATE; UPDATE t SET x=99; COMMIT;",NULL,NULL,NULL);
    puts("CUT MISSED");
    return 9;
}
