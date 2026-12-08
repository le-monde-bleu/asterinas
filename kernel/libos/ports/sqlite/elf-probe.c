// SPDX-License-Identifier: MPL-2.0

#include <inttypes.h>
#include <stdio.h>
#include <string.h>
#include <time.h>

#include "sqlite3.h"

static int64_t now_us(void)
{
    struct timespec ts;
    if (clock_gettime(CLOCK_MONOTONIC, &ts) != 0)
        return -1;
    return (int64_t)ts.tv_sec * 1000000 + ts.tv_nsec / 1000;
}

static int sql(sqlite3 *db, const char *statement)
{
    int rc = sqlite3_exec(db, statement, NULL, NULL, NULL);
    if (rc != SQLITE_OK)
        fprintf(stderr, "%s: %s\n", statement, sqlite3_errmsg(db));
    return rc;
}

static int expect_text(sqlite3 *db, const char *statement, const char *expected)
{
    sqlite3_stmt *stmt = NULL;
    int ok = sqlite3_prepare_v2(db, statement, -1, &stmt, NULL) == SQLITE_OK &&
             sqlite3_step(stmt) == SQLITE_ROW &&
             sqlite3_column_text(stmt, 0) != NULL &&
             strcmp((const char *)sqlite3_column_text(stmt, 0), expected) == 0 &&
             sqlite3_step(stmt) == SQLITE_DONE;
    sqlite3_finalize(stmt);
    if (!ok)
        fprintf(stderr, "%s: expected %s\n", statement, expected);
    return ok;
}

static int verify_file(sqlite3 *db, const char *path)
{
    sqlite3 *other = NULL;
    int ok = 0;
    if (sqlite3_open_v2(path, &other, SQLITE_OPEN_READWRITE, NULL) != SQLITE_OK ||
        sql(db, "PRAGMA cache_size=8; BEGIN IMMEDIATE") != SQLITE_OK)
        goto done;
    if (sqlite3_exec(other, "BEGIN IMMEDIATE", NULL, NULL, NULL) != SQLITE_BUSY) {
        fprintf(stderr, "second writer did not return SQLITE_BUSY\n");
        goto done;
    }
    if (sql(db, "UPDATE z1 SET c=printf('%0255d',a); ROLLBACK") != SQLITE_OK ||
        !expect_text(other, "SELECT c FROM z1 WHERE a=2000", "02000") ||
        sql(other, "BEGIN IMMEDIATE; COMMIT") != SQLITE_OK)
        goto done;
    ok = 1;
done:
    sqlite3_close(other);
    return ok;
}

static int run(sqlite3 **database, const char *path)
{
    sqlite3 *db = *database;
    int memory = strcmp(path, ":memory:") == 0;
    if (!expect_text(db, "PRAGMA journal_mode=DELETE", memory ? "memory" : "delete") ||
        sql(db, "PRAGMA synchronous=FULL; PRAGMA cache_size=65536") != SQLITE_OK)
        return 1;

    int64_t start = now_us();
    if (start < 0 || sql(db,
        "BEGIN; CREATE TABLE z1(a INTEGER PRIMARY KEY,b INTEGER,c TEXT);"
        "CREATE TABLE z2(a INTEGER PRIMARY KEY,b INTEGER,c TEXT);"
        "CREATE TABLE committed(n INTEGER NOT NULL);"
        "WITH RECURSIVE t(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM t WHERE i<2000)"
        " INSERT INTO z1 SELECT i,(i*7)%2000,printf('%05d',i) FROM t;"
        "INSERT INTO z2 SELECT a,b,c FROM z1;") != SQLITE_OK)
        return 1;
    int64_t populated = now_us();
    if (sql(db, "COMMIT") != SQLITE_OK)
        return 1;
    int64_t setup_commit = now_us() - populated;
    printf("PROBE populate us=%" PRId64 "\n", populated - start);
    printf("PROBE setup_commit us=%" PRId64 "\n", setup_commit);

    int64_t commit[21];
    for (size_t i = 0; i < sizeof(commit) / sizeof(commit[0]); ++i) {
        if (sql(db, "BEGIN IMMEDIATE; INSERT INTO committed VALUES (1)") != SQLITE_OK)
            return 1;
        start = now_us();
        if (sql(db, "COMMIT") != SQLITE_OK)
            return 1;
        commit[i] = now_us() - start;
    }
    for (size_t i = 0; i < sizeof(commit) / sizeof(commit[0]); ++i)
        printf("PROBE commit us=%" PRId64 "\n", commit[i]);

    for (int i = 0; i < 3; ++i) {
        start = now_us();
        if (!expect_text(db,
            "SELECT sum(a)||'/'||avg((SELECT a FROM z2 WHERE 5+z2.b=z1.b)"
            " AND rowid<200) FROM z1 WHERE rowid<200", "19900/1.0"))
            return 1;
        printf("PROBE query us=%" PRId64 "\n", now_us() - start);
    }

    if (!memory) {
        if (!verify_file(db, path) || sqlite3_close(db) != SQLITE_OK)
            return 1;
        *database = NULL;
        if (sqlite3_open_v2(path, database, SQLITE_OPEN_READWRITE, NULL) != SQLITE_OK)
            return 1;
        db = *database;
    }
    if (!expect_text(db, "PRAGMA integrity_check", "ok") ||
        !expect_text(db, "SELECT count(*) FROM committed", "21") ||
        !expect_text(db, "SELECT count(*) FROM z1 WHERE c=printf('%05d',a)", "2000"))
        return 1;

    puts("SQLITE_ELF_OK");
    return 0;
}

int main(int argc, char **argv)
{
    sqlite3 *db = NULL;
    if (argc != 2)
        return 2;
    int rc = sqlite3_open(argv[1], &db);
    if (rc == SQLITE_OK)
        rc = run(&db, argv[1]);
    else
        fprintf(stderr, "open: %s\n", sqlite3_errmsg(db));
    return sqlite3_close(db) == SQLITE_OK ? rc : 1;
}
