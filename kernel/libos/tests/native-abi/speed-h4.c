// SPDX-License-Identifier: MPL-2.0
// Keep the embedded guest and kernel initramfs on the same static ELF.
#include <stdio.h>
#include <string.h>
#include "sqlite3.h"

int run_speedtest_at(const char *, int, int);

#ifndef H4_SCALE
#define H4_SCALE 1
#endif

int main(int argc, char **argv) {
    if (argc != 2 || run_speedtest_at(argv[1], H4_SCALE, 65536)) return 1;
    sqlite3 *db = NULL;
    sqlite3_stmt *stmt = NULL;
    int ok = sqlite3_open_v2(argv[1], &db, SQLITE_OPEN_READONLY, NULL)==SQLITE_OK
        && sqlite3_prepare_v2(db,"PRAGMA integrity_check",-1,&stmt,NULL)==SQLITE_OK
        && sqlite3_step(stmt)==SQLITE_ROW
        && sqlite3_column_text(stmt,0)
        && !strcmp((const char *)sqlite3_column_text(stmt,0),"ok")
        && sqlite3_step(stmt)==SQLITE_DONE;
    if (sqlite3_finalize(stmt)!=SQLITE_OK || sqlite3_close(db)!=SQLITE_OK || !ok)
        return 1;
    puts("H44 integrity ok");
    return 0;
}
