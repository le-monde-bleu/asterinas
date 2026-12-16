// SPDX-License-Identifier: MPL-2.0
#include <stdio.h>
#include <string.h>
#include "sqlite3.h"
static int expect(sqlite3 *db, const char *sql, const char *value) {
    sqlite3_stmt *stmt=0;
    int ok=sqlite3_prepare_v2(db,sql,-1,&stmt,0)==SQLITE_OK
        && sqlite3_step(stmt)==SQLITE_ROW
        && !strcmp((const char*)sqlite3_column_text(stmt,0),value);
    sqlite3_finalize(stmt);
    return ok;
}
int main(int argc,char **argv) {
    sqlite3 *db=0;
    if(argc!=2 || sqlite3_open_v2(argv[1],&db,SQLITE_OPEN_READONLY,0)!=SQLITE_OK) return 1;
    int ok=expect(db,"PRAGMA integrity_check","ok")
        && expect(db,"SELECT count(*) FROM committed","21")
        && expect(db,"SELECT count(*) FROM z1","2000")
        && expect(db,"SELECT count(*) FROM z1 WHERE c=printf('%05d',a)","2000");
    if(sqlite3_close(db)!=SQLITE_OK || !ok) return 2;
    puts("REOPEN_SQLITE_OK rows=2000 commits=21 integrity=ok");
    return 0;
}
