// SPDX-License-Identifier: MPL-2.0

#include <ngx_config.h>
#include <ngx_core.h>

int ngx_argc;
char **ngx_argv;
char **ngx_os_argv;

__attribute__((import_module("nginx_net"), import_name("socket_fd_limit")))
extern int host_socket_fd_limit(void);

void ngx_debug_point(void)
{
    ngx_core_conf_t *configuration =
        (ngx_core_conf_t *)ngx_get_conf(ngx_cycle->conf_ctx, ngx_core_module);
    if (configuration != NULL && configuration->debug_points == NGX_DEBUG_POINTS_ABORT) {
        abort();
    }
}

int getrlimit(int resource, struct rlimit *limit)
{
    if (resource != RLIMIT_NOFILE) {
        errno = EINVAL;
        return -1;
    }
    const unsigned long limit_exclusive = host_socket_fd_limit();
    limit->rlim_cur = limit_exclusive;
    limit->rlim_max = limit_exclusive;
    return 0;
}

int gethostname(char *name, size_t capacity)
{
    static const char hostname[] = "asterinas";
    if (capacity < sizeof(hostname)) {
        errno = ENAMETOOLONG;
        return -1;
    }
    memcpy(name, hostname, sizeof(hostname));
    return 0;
}

uid_t getuid(void)
{
    /* NGINX uses this value only to choose its default listening port. */
    return 1000;
}

int chown(const char *path, uid_t uid, gid_t gid)
{
    (void)path;
    (void)uid;
    (void)gid;
    errno = ENOTSUP;
    return -1;
}

int dup2(int source, int target)
{
    (void)source;
    (void)target;
    errno = ENOTSUP;
    return -1;
}

struct hostent *gethostbyname(const char *name)
{
    (void)name;
    errno = ENOTSUP;
    return NULL;
}

ngx_int_t ngx_shm_alloc(ngx_shm_t *shm)
{
    ngx_log_error(NGX_LOG_EMERG, shm->log, 0,
                  "shared-memory zones are unavailable in foreground WASI");
    return NGX_ERROR;
}

void ngx_shm_free(ngx_shm_t *shm)
{
    if (shm->addr != NULL) {
        abort();
    }
}
