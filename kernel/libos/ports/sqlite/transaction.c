// SPDX-License-Identifier: MPL-2.0

#include "sqlite3.h"
#include <stdint.h>
#include <string.h>

#ifdef LIBOS_SPEEDTEST
#if SQLITE_VERSION_NUMBER != 3048000
#error "this benchmark expects SQLite 3.48.0"
#endif
extern int64_t elapsed_microseconds(void);
#elif SQLITE_VERSION_NUMBER != 3045001
#error "this probe expects SQLite 3.45.1"
#endif

// The Wasm module can address these two files on the dedicated mount.
enum { DATABASE = 1, JOURNAL = 2 };
enum { HOST_NOT_FOUND = -2 };

extern int file_open(int path, int create);
extern int file_close(int handle);
extern int file_read(int handle, int offset, void *buffer, int size);
extern int file_write(int handle, int offset, const void *buffer, int size);
extern int file_size(int handle);
extern int file_sync(int handle);
extern int file_set_len(int handle, int size);
extern int file_delete(int path);

typedef struct {
    sqlite3_file base;
    int handle;
} NativeFile;

static int path_id(const char *name) {
    if (name && strcmp(name, "/probe.db") == 0)
        return DATABASE;
    if (name && strcmp(name, "/probe.db-journal") == 0)
        return JOURNAL;
    return 0;
}

static int close_file(sqlite3_file *file) {
    return file_close(((NativeFile *)file)->handle) ? SQLITE_IOERR_CLOSE : SQLITE_OK;
}

static int read_file(sqlite3_file *file, void *buf, int size, sqlite3_int64 offset) {
    if (offset < 0 || offset > INT32_MAX)
        return SQLITE_IOERR_READ;
    int count = file_read(((NativeFile *)file)->handle, offset, buf, size);
    if (count < 0 || count > size)
        return SQLITE_IOERR_READ;
    if (count < size) {
        memset((char *)buf + count, 0, size - count);
        return SQLITE_IOERR_SHORT_READ;
    }
    return SQLITE_OK;
}

static int write_file(sqlite3_file *file, const void *buf, int size, sqlite3_int64 offset) {
    if (offset < 0 || offset > INT32_MAX)
        return SQLITE_IOERR_WRITE;
    return file_write(((NativeFile *)file)->handle, offset, buf, size)
        ? SQLITE_IOERR_WRITE : SQLITE_OK;
}

static int truncate_file(sqlite3_file *file, sqlite3_int64 size) {
    if (size < 0 || size > INT32_MAX)
        return SQLITE_IOERR_TRUNCATE;
    return file_set_len(((NativeFile *)file)->handle, (int)size) ?
        SQLITE_IOERR_TRUNCATE : SQLITE_OK;
}

static int sync_file(sqlite3_file *file, int flags) {
    (void)flags;
    return file_sync(((NativeFile *)file)->handle) ? SQLITE_IOERR_FSYNC : SQLITE_OK;
}

static int size_file(sqlite3_file *file, sqlite3_int64 *size) {
    int length = file_size(((NativeFile *)file)->handle);
    if (length < 0)
        return SQLITE_IOERR_FSTAT;
    *size = length;
    return SQLITE_OK;
}

static int lock_file(sqlite3_file *file, int level) {
    (void)file;
    (void)level;
    // The driver below runs one connection at a time on a dedicated mount.
    return SQLITE_OK;
}

static int reserved_lock(sqlite3_file *file, int *held) {
    (void)file;
    *held = 0;
    return SQLITE_OK;
}

static int file_control(sqlite3_file *file, int op, void *arg) {
    (void)file;
    (void)op;
    (void)arg;
    return SQLITE_NOTFOUND;
}

static int sector_size(sqlite3_file *file) {
    (void)file;
    return 4096;
}

static int characteristics(sqlite3_file *file) {
    (void)file;
    return 0;
}

static const sqlite3_io_methods methods = {
    .iVersion = 1, .xClose = close_file, .xRead = read_file, .xWrite = write_file,
    .xTruncate = truncate_file, .xSync = sync_file, .xFileSize = size_file,
    .xLock = lock_file, .xUnlock = lock_file, .xCheckReservedLock = reserved_lock,
    .xFileControl = file_control, .xSectorSize = sector_size,
    .xDeviceCharacteristics = characteristics
};

static int open_file(sqlite3_vfs *vfs, const char *name, sqlite3_file *file,
                     int flags, int *out_flags) {
    (void)vfs;
    file->pMethods = NULL;
    int id = path_id(name);
    if (!id || !(flags & SQLITE_OPEN_READWRITE))
        return SQLITE_CANTOPEN;
    int handle = file_open(id, !!(flags & SQLITE_OPEN_CREATE));
    if (handle < 0)
        return SQLITE_CANTOPEN;
    ((NativeFile *)file)->handle = handle;
    file->pMethods = &methods;
    if (out_flags)
        *out_flags = flags;
    return SQLITE_OK;
}

static int delete_file(sqlite3_vfs *vfs, const char *name, int sync_dir) {
    (void)vfs;
    (void)sync_dir;
    // Mutating ext2 operations flush their metadata before returning.
    int result = file_delete(path_id(name));
    if (result == HOST_NOT_FOUND)
        return SQLITE_IOERR_DELETE_NOENT;
    return result ? SQLITE_IOERR_DELETE : SQLITE_OK;
}

static int access_file(sqlite3_vfs *vfs, const char *name, int flags, int *exists) {
    (void)vfs;
    (void)flags;
    int id = path_id(name);
    *exists = 0;
    if (!id)
        return SQLITE_OK;
    int handle = file_open(id, 0);
    if (handle == HOST_NOT_FOUND)
        return SQLITE_OK;
    if (handle < 0 || file_close(handle))
        return SQLITE_IOERR_ACCESS;
    *exists = 1;
    return SQLITE_OK;
}

static int full_path(sqlite3_vfs *vfs, const char *name, int size, char *buffer) {
    (void)vfs;
    if (!path_id(name) || strlen(name) + 1 > (size_t)size)
        return SQLITE_CANTOPEN;
    strcpy(buffer, name);
    return SQLITE_OK;
}

static int fixture_random(sqlite3_vfs *vfs, int size, char *buffer) {
    (void)vfs;
    memset(buffer, 0x63, size);
    return size;
}

static int fixture_sleep(sqlite3_vfs *vfs, int us) {
    (void)vfs;
    (void)us;
    return 0;
}

static int fixture_time(sqlite3_vfs *vfs, double *julian_day) {
    (void)vfs;
    *julian_day = 2460263.425925926;
#ifdef LIBOS_SPEEDTEST
    *julian_day += (double)elapsed_microseconds() / 86400000000.0;
#endif
    return SQLITE_OK;
}

static sqlite3_vfs file_vfs = {
    .iVersion = 1, .szOsFile = sizeof(NativeFile), .mxPathname = 64, .zName = "libos",
    .xOpen = open_file, .xDelete = delete_file, .xAccess = access_file,
    .xFullPathname = full_path, .xRandomness = fixture_random, .xSleep = fixture_sleep,
    .xCurrentTime = fixture_time
};

int sqlite3_os_init(void) { return sqlite3_vfs_register(&file_vfs, 1); }
int sqlite3_os_end(void) { return SQLITE_OK; }

static int exercise(sqlite3 *db, int mode) {
    if (mode == 2)
        return sqlite3_exec(db, "PRAGMA journal_mode=DELETE; PRAGMA synchronous=FULL;"
            "BEGIN; UPDATE t SET v=99 WHERE k=1; COMMIT;", NULL, NULL, NULL);
    if (mode == 1) {
        int rc = sqlite3_exec(db, "PRAGMA journal_mode=TRUNCATE; PRAGMA synchronous=FULL;"
            "CREATE TABLE t(k PRIMARY KEY, v);"
            "BEGIN; INSERT INTO t VALUES(1,42); COMMIT;"
            "PRAGMA journal_mode=DELETE;", NULL, NULL, NULL);
        return rc;
    }
    sqlite3_stmt *query = NULL;
    int rc = sqlite3_prepare_v2(db, "SELECT v FROM t WHERE k=1", -1, &query, NULL);
    if (rc == SQLITE_OK && (sqlite3_step(query) != SQLITE_ROW ||
                           sqlite3_column_int(query, 0) != 42 ||
                           sqlite3_step(query) != SQLITE_DONE))
        rc = SQLITE_ERROR;
    sqlite3_finalize(query);
    if (rc != SQLITE_OK)
        return rc;
    query = NULL;
    rc = sqlite3_prepare_v2(db, "PRAGMA integrity_check", -1, &query, NULL);
    if (rc == SQLITE_OK) {
        const unsigned char *result = sqlite3_step(query) == SQLITE_ROW ?
            sqlite3_column_text(query, 0) : NULL;
        if (!result || strcmp((const char *)result, "ok") || sqlite3_step(query) != SQLITE_DONE)
            rc = SQLITE_ERROR;
    }
    sqlite3_finalize(query);
    return rc;
}

int probe(int mode) {
    int flags = SQLITE_OPEN_READWRITE;
    if (mode == 1)
        flags |= SQLITE_OPEN_CREATE;
    sqlite3 *db = NULL;
    int rc = sqlite3_open_v2("/probe.db", &db, flags, "libos");
    if (rc == SQLITE_OK) {
        sqlite3_extended_result_codes(db, 1);
        rc = exercise(db, mode);
    }
    int close_rc = sqlite3_close(db);
    return rc == SQLITE_OK ? close_rc : rc;
}
