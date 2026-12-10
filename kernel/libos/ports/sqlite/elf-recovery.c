// SPDX-License-Identifier: MPL-2.0

#include <errno.h>
#include <stdio.h>
#include <string.h>
#include <sys/stat.h>
#include <unistd.h>

#include "sqlite3.h"

/* SQLite DELETE/FULL synchronizes the database before calling xDelete. */
static const char *journal_path;
static int (*delete_file)(sqlite3_vfs *, const char *, int);

static int interrupt_commit(sqlite3_vfs *vfs, const char *path, int sync_dir)
{
    if (strcmp(path, journal_path) == 0) {
        puts("SQLITE_HOT_JOURNAL_READY");
        fflush(stdout);
        _exit(0);
    }
    return delete_file(vfs, path, sync_dir);
}

static int matches(sqlite3 *db, const char *sql, const char *expected)
{
    sqlite3_stmt *stmt = NULL;
    int ok = sqlite3_prepare_v2(db, sql, -1, &stmt, NULL) == SQLITE_OK &&
             sqlite3_step(stmt) == SQLITE_ROW &&
             sqlite3_column_text(stmt, 0) != NULL &&
             strcmp((const char *)sqlite3_column_text(stmt, 0), expected) == 0 &&
             sqlite3_step(stmt) == SQLITE_DONE;
    sqlite3_finalize(stmt);
    return ok;
}

int main(int argc, char **argv)
{
    int prepare = argc == 3 && strcmp(argv[2], "--prepare") == 0;
    if (argc != 2 && !prepare)
        return 2;
    sqlite3 *db = NULL;
    char *journal = sqlite3_mprintf("%s-journal", argv[1]);
    if (!journal)
        return 1;
    struct stat st;
    /* Require the fixture before opening SQLite, which may recover on access. */
    if (!prepare && (stat(journal, &st) != 0 || st.st_size == 0))
        return 1;
    int rc = sqlite3_open_v2(argv[1], &db, SQLITE_OPEN_READWRITE |
                            (prepare ? SQLITE_OPEN_CREATE : 0), NULL);
    if (rc != SQLITE_OK)
        return 1;
    if (prepare) {
        /* Use an absolute path in a fresh directory. An existing table is an error. */
        if (sqlite3_exec(db, "PRAGMA journal_mode=DELETE; PRAGMA synchronous=FULL;"
                         "CREATE TABLE t(k INTEGER PRIMARY KEY, v INTEGER);"
                         "INSERT INTO t VALUES(1,42); BEGIN IMMEDIATE; UPDATE t SET v=99 WHERE k=1",
                         NULL, NULL, NULL) != SQLITE_OK)
            return 1;
        sqlite3_vfs *vfs = sqlite3_vfs_find(NULL);
        journal_path = journal;
        delete_file = vfs->xDelete;
        vfs->xDelete = interrupt_commit;
        sqlite3_exec(db, "COMMIT", NULL, NULL, NULL);
        return 1;
    }
    int ok = matches(db, "SELECT v FROM t WHERE k=1", "42") &&
             matches(db, "PRAGMA integrity_check", "ok");
    int closed = sqlite3_close(db);
    ok = ok && closed == SQLITE_OK && stat(journal, &st) == -1 && errno == ENOENT;
    sqlite3_free(journal);
    puts(ok ? "SQLITE_ELF_RECOVERY_OK value=42" : "SQLITE_ELF_RECOVERY_FAILED");
    return ok ? 0 : 1;
}
