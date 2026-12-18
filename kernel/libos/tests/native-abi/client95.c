// SPDX-License-Identifier: MPL-2.0
#include <arpa/inet.h>
#include <stdio.h>
#include <string.h>
#include <unistd.h>
#include <stdlib.h>

static int fd;
static void check(const char *cmd, const char *expected) {
    char b[80] = {};
    size_t n = strlen(expected);
    if (write(fd, cmd, strlen(cmd)) != strlen(cmd) ||
        recv(fd, b, n, MSG_WAITALL) != n || memcmp(b, expected, n)) {
        fprintf(stderr, "failed %s reply=%s\n", cmd, b);
        exit(2);
    }
    printf("verified %s", cmd);
}
int main(int argc, char **argv) {
    if (argc != 3) return 2;
    alarm(12);
    struct sockaddr_in addr = {.sin_family=AF_INET, .sin_port=htons(*argv[2] == '1' ? 19995 : 19996),
                               .sin_addr.s_addr=htonl(INADDR_LOOPBACK)};
    for (int i = 0; ; i++) {
        fd = socket(AF_INET, SOCK_STREAM, 0);
        if (!connect(fd, (void *)&addr, sizeof(addr))) break;
        close(fd);
        if (i == 80) { perror("connect"); return 1; }
        usleep(50000);
    }
    for (int attempt = 0; ; attempt++) {
        char line[256] = {};
        if (write(fd, "ping\r\n", 6) != 6) return 2;
        for (int i = 0; i < 255; i++) {
            if (read(fd, line+i, 1) != 1) return 2;
            if (line[i] == '\n') break;
        }
        if (!strcmp(line, "+PONG\r\n")) break;
        if (strncmp(line, "-LOADING ", 9) || attempt == 80) return 2;
        usleep(50000);
    }
    puts("verified ping");
    if (*argv[2] == '1') {
        check("set h95 42\r\n", "+OK\r\n");
        if (!strcmp(argv[1], "rdb")) check("save\r\n", "+OK\r\n");
    }
    int empty = *argv[2] == '2' && !strcmp(argv[1], "none");
    check("get h95\r\n", empty ? "$-1\r\n" : "$2\r\n42\r\n");
    printf("run %s %s verified value=%s\n", argv[1], argv[2], empty ? "nil" : "42");
    char c;
    return write(fd, "shutdown nosave\r\n", 17) != 17 || read(fd, &c, 1) != 0;
}
