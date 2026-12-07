/* SPDX-License-Identifier: MPL-2.0 */
/* Redis foreground IPv4/TCP prototype for the WASI Preview 1 reactor. */
#include "netdb.h"
#include <arpa/inet.h>
#include <stdint.h>
#include <stdlib.h>

struct ipv4_result {
    struct addrinfo info;
    struct sockaddr_in address;
};

static int parse_port(const char *service, uint16_t *port) {
    unsigned parsed = 0;
    if (service != NULL) {
        if (*service == '\0') {
            return EAI_SERVICE;
        }
        for (const char *digit = service; *digit != '\0'; ++digit) {
            if (*digit < '0' || *digit > '9') {
                return EAI_SERVICE;
            }
            parsed = parsed * 10 + (unsigned)(*digit - '0');
            if (parsed > UINT16_MAX) {
                return EAI_SERVICE;
            }
        }
    }
    *port = htons((uint16_t)parsed);
    return 0;
}

int getaddrinfo(const char *host, const char *service, const struct addrinfo *hints,
                struct addrinfo **result) {
    const struct addrinfo defaults = {0};
    if (hints == NULL) {
        hints = &defaults;
    }
    *result = NULL;
    if (hints->ai_flags & ~(AI_PASSIVE | AI_NUMERICHOST | AI_NUMERICSERV)) {
        return EAI_BADFLAGS;
    }
    if (hints->ai_family != AF_UNSPEC && hints->ai_family != AF_INET) {
        return EAI_FAMILY;
    }
    if (hints->ai_socktype != 0 && hints->ai_socktype != SOCK_STREAM) {
        return EAI_SOCKTYPE;
    }
    if (hints->ai_protocol != 0 && hints->ai_protocol != IPPROTO_TCP) {
        return EAI_SERVICE;
    }
    if (host == NULL && service == NULL) {
        return EAI_NONAME;
    }
    struct sockaddr_in address = {.sin_family = AF_INET};
    int status = parse_port(service, &address.sin_port);
    if (status != 0) {
        return status;
    }
    if (host == NULL) {
        address.sin_addr.s_addr = htonl((hints->ai_flags & AI_PASSIVE) ? INADDR_ANY : INADDR_LOOPBACK);
    } else if (inet_pton(AF_INET, host, &address.sin_addr) != 1) {
        return EAI_NONAME;
    }
    struct ipv4_result *entry = calloc(1, sizeof(*entry));
    if (entry == NULL) {
        return EAI_MEMORY;
    }
    entry->address = address;
    entry->info.ai_family = AF_INET;
    entry->info.ai_socktype = SOCK_STREAM;
    entry->info.ai_protocol = IPPROTO_TCP;
    entry->info.ai_addr = (struct sockaddr *)&entry->address;
    entry->info.ai_addrlen = sizeof(entry->address);
    *result = &entry->info;
    return 0;
}

void freeaddrinfo(struct addrinfo *entry) {
    free(entry);
}

const char *gai_strerror(int status) {
    switch (status) {
    case 0: return "success";
    case EAI_BADFLAGS: return "unsupported address flags";
    case EAI_NONAME: return "expected a numeric IPv4 address";
    case EAI_FAMILY: return "unsupported address family";
    case EAI_SOCKTYPE: return "unsupported socket type";
    case EAI_SERVICE: return "expected a TCP port";
    case EAI_MEMORY: return "out of memory";
    default: return "address lookup failed";
    }
}
