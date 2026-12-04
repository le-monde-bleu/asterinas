/* SPDX-License-Identifier: MPL-2.0 */

#include <assert.h>
#include <errno.h>
#include <fcntl.h>
#include <stdio.h>
#include <sys/mount.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <linux/vm_sockets.h>
#include <unistd.h>

int main(void)
{
	assert(mkdir("/proc", 0755) == 0 || errno == EEXIST);
	assert(mkdir("/restricted", 0755) == 0);
	assert(mount("proc", "/proc", "proc", 0, NULL) == 0);

	int scope = open("/proc/sys/kernel/yama/ptrace_scope", O_RDONLY);
#ifdef TEST_YAMA
	char value;
	assert(scope >= 0);
	assert(read(scope, &value, 1) == 1 && value == '1');
	assert(close(scope) == 0);
#else
	assert(scope == -1 && errno == ENOENT);
#endif

	int vsock = socket(AF_VSOCK, SOCK_STREAM, 0);
#ifdef TEST_VSOCK
	assert(vsock >= 0);
	struct sockaddr_vm address = {
		.svm_family = AF_VSOCK,
		.svm_cid = VMADDR_CID_ANY,
		.svm_port = 17861,
	};
	assert(bind(vsock, (struct sockaddr *)&address, sizeof(address)) == 0);
	assert(listen(vsock, 1) == 0);
	assert(close(vsock) == 0);
#else
	assert(vsock == -1 && errno == EAFNOSUPPORT);
#endif

	assert(setuid(65534) == 0 && geteuid() == 65534);
	assert(mount("proc", "/restricted", "proc", 0, NULL) == -1 &&
	       errno == EPERM);

	puts("Linux optional services and mandatory capability checks passed");
	fflush(stdout);
	for (;;)
		pause();
}
