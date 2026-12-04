/* SPDX-License-Identifier: MPL-2.0 */

#include <arpa/inet.h>
#include <assert.h>
#include <errno.h>
#include <poll.h>
#include <signal.h>
#include <stdio.h>
#include <sys/socket.h>
#include <sys/time.h>
#include <sys/wait.h>
#include <unistd.h>

static struct sockaddr_in loopback(unsigned short port)
{
	return (struct sockaddr_in) {
		.sin_family = AF_INET,
		.sin_addr.s_addr = htonl(INADDR_LOOPBACK),
		.sin_port = htons(port),
	};
}

static void send_byte(int sender, struct sockaddr_in addr, char value)
{
	assert(sendto(sender, &value, 1, 0, (struct sockaddr *)&addr,
		      sizeof(addr)) == 1);
}

static void receive_byte(int receiver, char expected)
{
	char value = 0;
	struct iovec iov = { .iov_base = &value, .iov_len = 1 };
	struct msghdr message = { .msg_iov = &iov, .msg_iovlen = 1 };
	assert(recvmsg(receiver, &message, 0) == 1);
	assert(value == expected);
}

static void interrupt_wait(int signum)
{
	(void)signum;
}

int main(void)
{
	fputs("UDP poll: binding loopback sockets\n", stderr);
	int first = socket(AF_INET, SOCK_DGRAM | SOCK_NONBLOCK, 0);
	int second = socket(AF_INET, SOCK_DGRAM | SOCK_NONBLOCK, 0);
	int sender = socket(AF_INET, SOCK_DGRAM, 0);
	assert(first >= 0 && second >= 0 && sender >= 0);

	struct sockaddr_in left = loopback(8000);
	struct sockaddr_in right = loopback(8001);
	assert(bind(first, (struct sockaddr *)&left, sizeof(left)) == 0);
	assert(bind(second, (struct sockaddr *)&right, sizeof(right)) == 0);
	struct pollfd fds[] = { { first, POLLIN, 0 }, { second, POLLIN, 0 } };

	send_byte(sender, right, 'b');
	assert(poll(fds, 2, 1000) == 1);
	assert(fds[0].revents == 0 && fds[1].revents == POLLIN);
	receive_byte(second, 'b');

	fputs("UDP poll: checking both descriptors and timeout\n", stderr);
	send_byte(sender, left, 'a');
	send_byte(sender, right, 'b');
	assert(poll(fds, 2, 1000) == 2);
	assert(fds[0].revents == POLLIN && fds[1].revents == POLLIN);
	receive_byte(first, 'a');
	receive_byte(second, 'b');
	assert(poll(fds, 2, 40) == 0);
	assert(fds[0].revents == 0 && fds[1].revents == 0);

	struct pollfd invalid[] = { { -1, POLLIN, POLLIN },
				    { 1000, POLLIN, 0 } };
	assert(poll(invalid, 2, 0) == 1);
	assert(invalid[0].revents == 0 && invalid[1].revents == POLLNVAL);

	fputs("UDP poll: checking signal interruption\n", stderr);
	struct sigaction action = { .sa_handler = interrupt_wait };
	assert(sigemptyset(&action.sa_mask) == 0);
	assert(sigaction(SIGALRM, &action, NULL) == 0);
	struct itimerval timer = { .it_value = { .tv_usec = 40000 } };
	assert(setitimer(ITIMER_REAL, &timer, NULL) == 0);
	assert(poll(fds, 2, 1000) == -1 && errno == EINTR);

	send_byte(sender, left, 'r');
	assert(poll(fds, 2, 1000) == 1);
	assert(fds[0].revents == POLLIN && fds[1].revents == 0);
	receive_byte(first, 'r');

	fputs("UDP poll: waiting for a later datagram\n", stderr);
	pid_t child = fork();
	assert(child >= 0);
	if (child == 0) {
		assert(usleep(40000) == 0);
		send_byte(sender, right, 'w');
		_exit(0);
	}
	assert(poll(fds, 2, 1000) == 1);
	assert(fds[0].revents == 0 && fds[1].revents == POLLIN);
	receive_byte(second, 'w');
	int status;
	assert(waitpid(child, &status, 0) == child);
	assert(WIFEXITED(status) && WEXITSTATUS(status) == 0);

	puts("Linux UDP poll readiness checks passed");
	fflush(stdout);
	for (;;)
		pause();
}
