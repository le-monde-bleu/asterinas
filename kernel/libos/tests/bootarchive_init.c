// SPDX-License-Identifier: MPL-2.0

#include <assert.h>
#include <errno.h>
#include <fcntl.h>
#include <stdio.h>
#include <string.h>
#include <sys/mount.h>
#include <sys/stat.h>
#include <unistd.h>

#define VIEW "/bootarchive-view"
#define EXPECTED "Asterinas LibOS memory response\n"

int main(void)
{
	assert(mkdir(VIEW, 0700) == 0);
	assert(mount("none", VIEW, "bootarchive", 0, NULL) == -1 && errno == EROFS);
	assert(mount("none", VIEW, "bootarchive", MS_RDONLY, NULL) == 0);

	int fd = open(VIEW "/index.html", O_RDONLY);
	assert(fd >= 0);
	char text[sizeof(EXPECTED)] = { 0 };
	assert(read(fd, text, sizeof(text)) == sizeof(EXPECTED) - 1);
	assert(strcmp(text, EXPECTED) == 0);
	assert(read(fd, text, sizeof(text)) == 0);
	assert(pread(fd, text, 3, 1) == 3 && memcmp(text, "ste", 3) == 0);
	assert(close(fd) == 0);

	struct stat file;
	struct stat alias;
	assert(stat(VIEW "/index.html", &file) == 0);
	assert(stat(VIEW "/linked-index.html", &alias) == 0);
	assert(file.st_ino == alias.st_ino && file.st_nlink == 2);
	fd = open(VIEW "/linked-index.html", O_RDONLY);
	assert(fd >= 0);
	assert(read(fd, text, sizeof(text)) == sizeof(EXPECTED) - 1);
	assert(memcmp(text, EXPECTED, sizeof(EXPECTED) - 1) == 0);
	assert(close(fd) == 0);

	fd = open(VIEW "/assets/about.txt", O_RDONLY);
	assert(fd >= 0);
	assert(read(fd, text, sizeof(text)) > 0);
	assert(close(fd) == 0);
	fd = open(VIEW "/empty.txt", O_RDONLY);
	assert(fd >= 0);
	assert(read(fd, text, sizeof(text)) == 0);
	assert(close(fd) == 0);
	assert(open(VIEW "/missing", O_RDONLY) == -1 && errno == ENOENT);
	assert(open(VIEW "/symlink", O_RDONLY) == -1 && errno == ENOENT);
	assert(open(VIEW "/index.html", O_WRONLY) == -1 && errno == EROFS);
	assert(mount("none", VIEW, "bootarchive", MS_REMOUNT, NULL) == -1 && errno == EROFS);
	assert(umount(VIEW) == 0);

	// Ordinary initramfs unpacking still supplies a separate, writable root.
	fd = open("/index.html", O_RDWR);
	assert(fd >= 0);
	assert(close(fd) == 0);

	puts("bootarchive VFS checks passed");
	fflush(stdout);
	for (;;)
		pause();
}
