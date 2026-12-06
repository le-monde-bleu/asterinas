/* SPDX-License-Identifier: MPL-2.0 */

#include <assert.h>
#include <errno.h>
#include <fcntl.h>
#include <stdio.h>
#include <string.h>
#include <sys/mount.h>
#include <sys/reboot.h>
#include <sys/stat.h>
#include <unistd.h>

#define MOUNT_POINT "/storage"
#define FILE_PATH MOUNT_POINT "/payload"
#define LARGE_PATH MOUNT_POINT "/large"
#define LARGE_SIZE (1024 * 1024)
#define SPARSE_PATH MOUNT_POINT "/lost+found/offsets"
#define SINGLE_END (4096 * (12 + 1024))
#define FIRST_DOUBLE_LEAF_END (SINGLE_END + 4096 * 1024)

static const char payload[] = "Asterinas ext2 writeback regression\n";

static void check_large_file(void)
{
	int fd = open(LARGE_PATH, O_RDONLY);
	assert(fd >= 0);
	struct stat st;
	assert(fstat(fd, &st) == 0);
	assert(st.st_size == LARGE_SIZE);
	unsigned char buf[4096];
	for (size_t offset = 0; offset < LARGE_SIZE; offset += sizeof(buf)) {
		assert(pread(fd, buf, sizeof(buf), offset) == sizeof(buf));
		for (size_t i = 0; i < sizeof(buf); i++) {
			size_t pos = offset + i;
			assert(buf[i] == (unsigned char)(pos ^ (pos >> 12)));
		}
	}
	assert(close(fd) == 0);
}

static void check_double_indirect(void)
{
	int fd = open(SPARSE_PATH, O_RDONLY);
	assert(fd >= 0);
	char buf[4];
	assert(pread(fd, buf, sizeof(buf), SINGLE_END - 2) == sizeof(buf));
	assert(memcmp(buf, "efgh", sizeof(buf)) == 0);
	assert(pread(fd, buf, sizeof(buf), FIRST_DOUBLE_LEAF_END - 2) == sizeof(buf));
	assert(memcmp(buf, "ijkl", sizeof(buf)) == 0);
	assert(close(fd) == 0);
}

int main(void)
{
	assert(mkdir("/dev", 0755) == 0 || errno == EEXIST);
	assert(mount("none", "/dev", "devtmpfs", 0, NULL) == 0);
	assert(mkdir(MOUNT_POINT, 0700) == 0);
	assert(mount("/dev/vda", MOUNT_POINT, "ext2", 0, NULL) == 0);

	/* The native fixture writes the files before Linux attaches this disk. */
	int fd = open(FILE_PATH, O_RDONLY);
	assert(fd >= 0);

	struct stat st;
	assert(fstat(fd, &st) == 0);
	assert(st.st_size == (off_t)sizeof(payload));
	char actual[sizeof(payload)];
	assert(pread(fd, actual, sizeof(actual), 0) == sizeof(actual));
	assert(memcmp(payload, actual, sizeof(payload)) == 0);
	assert(close(fd) == 0);
	check_large_file();
	check_double_indirect();
	assert(umount(MOUNT_POINT) == 0);
	puts("ext2: reboot readback passed");
	assert(fflush(stdout) == 0);
	reboot(RB_POWER_OFF);
	return 1;
}
