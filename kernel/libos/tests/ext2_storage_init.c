/* SPDX-License-Identifier: MPL-2.0 */

#include <assert.h>
#include <errno.h>
#include <fcntl.h>
#include <stdbool.h>
#include <stdio.h>
#include <string.h>
#include <sys/mount.h>
#include <sys/reboot.h>
#include <sys/stat.h>
#include <unistd.h>

#define MOUNT_POINT "/storage"
#define FILE_PATH MOUNT_POINT "/payload"

static const char payload[] = "Asterinas ext2 writeback regression\n";

int main(void)
{
	assert(mkdir("/dev", 0755) == 0 || errno == EEXIST);
	assert(mount("none", "/dev", "devtmpfs", 0, NULL) == 0);
	assert(mkdir(MOUNT_POINT, 0700) == 0);
	assert(mount("/dev/vda", MOUNT_POINT, "ext2", 0, NULL) == 0);

	/* The first boot creates the file. A later boot must read the same bytes. */
	bool created = false;
	int fd = open(FILE_PATH, O_RDONLY);
	if (fd < 0) {
		assert(errno == ENOENT);
		fd = open(FILE_PATH, O_CREAT | O_EXCL | O_RDWR, 0600);
		assert(fd >= 0);
		assert(pwrite(fd, payload, sizeof(payload), 0) == sizeof(payload));
		assert(fsync(fd) == 0);
		created = true;
	}

	struct stat st;
	assert(fstat(fd, &st) == 0);
	assert(st.st_size == (off_t)sizeof(payload));
	char actual[sizeof(payload)];
	assert(pread(fd, actual, sizeof(actual), 0) == sizeof(actual));
	assert(memcmp(payload, actual, sizeof(payload)) == 0);
	assert(close(fd) == 0);
	assert(umount(MOUNT_POINT) == 0);
	puts(created ? "ext2: write and fsync passed" : "ext2: reboot readback passed");
	assert(fflush(stdout) == 0);
	reboot(RB_POWER_OFF);
	return 1;
}
