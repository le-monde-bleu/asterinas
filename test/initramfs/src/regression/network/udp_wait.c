// SPDX-License-Identifier: MPL-2.0

#include <arpa/inet.h>
#include <assert.h>
#include <errno.h>
#include <fcntl.h>
#include <signal.h>
#include <sys/socket.h>
#include <sys/time.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>

static void handle_signal(int signal)
{
	(void)signal;
}

int main(void)
{
	int receiver = socket(AF_INET, SOCK_DGRAM, 0);
	int sender = socket(AF_INET, SOCK_DGRAM, 0);
	assert(receiver >= 0 && sender >= 0);

	struct sockaddr_in addr = {
		.sin_family = AF_INET,
		.sin_addr.s_addr = htonl(INADDR_LOOPBACK),
	};
	socklen_t addrlen = sizeof(addr);
	assert(bind(receiver, (struct sockaddr *)&addr, addrlen) == 0);
	assert(getsockname(receiver, (struct sockaddr *)&addr, &addrlen) == 0);

	char byte = 0;
	int flags = fcntl(receiver, F_GETFL);
	assert(flags >= 0);
	assert(fcntl(receiver, F_SETFL, flags | O_NONBLOCK) == 0);
	assert(recv(receiver, &byte, 1, 0) == -1 && errno == EAGAIN);
	assert(fcntl(receiver, F_SETFL, flags) == 0);
	struct timeval timeout = { .tv_usec = 50000 };
	assert(setsockopt(receiver, SOL_SOCKET, SO_RCVTIMEO, &timeout,
			  sizeof(timeout)) == 0);
	struct timespec started;
	struct timespec finished;
	assert(clock_gettime(CLOCK_MONOTONIC, &started) == 0);
	assert(recv(receiver, &byte, 1, 0) == -1 && errno == EAGAIN);
	assert(clock_gettime(CLOCK_MONOTONIC, &finished) == 0);
	long elapsed_ms = (finished.tv_sec - started.tv_sec) * 1000 +
			  (finished.tv_nsec - started.tv_nsec) / 1000000;
	assert(elapsed_ms >= 20);

	timeout = (struct timeval){ .tv_sec = 2 };
	assert(setsockopt(receiver, SOL_SOCKET, SO_RCVTIMEO, &timeout,
			  sizeof(timeout)) == 0);
	struct sigaction action = { .sa_handler = handle_signal };
	assert(sigemptyset(&action.sa_mask) == 0);
	assert(sigaction(SIGALRM, &action, NULL) == 0);
	struct itimerval alarm = { .it_value.tv_usec = 50000 };
	assert(setitimer(ITIMER_REAL, &alarm, NULL) == 0);
	assert(recv(receiver, &byte, 1, 0) == -1 && errno == EINTR);

	pid_t child = fork();
	assert(child >= 0);
	if (child == 0) {
		usleep(50000);
		assert(sendto(sender, "a", 1, 0, (struct sockaddr *)&addr, addrlen) == 1);
		_exit(0);
	}
	assert(recv(receiver, &byte, 1, 0) == 1 && byte == 'a');
	int status;
	assert(waitpid(child, &status, 0) == child);
	assert(WIFEXITED(status) && WEXITSTATUS(status) == 0);

	assert(sendto(sender, "b", 1, 0, (struct sockaddr *)&addr, addrlen) == 1);
	assert(recv(receiver, &byte, 1, 0) == 1 && byte == 'b');
	assert(close(sender) == 0 && close(receiver) == 0);
	return 0;
}
