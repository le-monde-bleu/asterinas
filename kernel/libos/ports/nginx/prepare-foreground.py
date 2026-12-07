#!/usr/bin/env python3
# SPDX-License-Identifier: MPL-2.0
"""Select the foreground IPv4 path in a fresh NGINX 1.30.4 tree."""

from pathlib import Path


def change(name, old, new):
    p = Path(name)
    s = p.read_text()
    if old not in s:
        raise ValueError((name, old))
    p.write_text(s.replace(old, new, 1))


def omit(name, first, last, alternate=""):
    path = Path(name)
    source = path.read_text()
    start = source.index(first)
    end = source.index(last, start + len(first))
    path.write_text(source[:start] + alternate + source[end:])


def prepare():
    core = "src/core/nginx.c"
    omit(
        core,
        "    if (ngx_signal) {\n        return ngx_signal_process",
        "    ngx_os_status",
        '    if (ngx_signal) {\n        ngx_log_stderr(0, "process signalling is unavailable");'
        "\n        return 1;\n    }\n\n",
    )
    omit(
        core,
        "    if (ccf->master && ngx_process",
        "    if (ngx_create_pidfile",
        "    if (ccf->master || ccf->daemon) {\n"
        '        ngx_log_stderr(0, "configure master_process off and daemon off");\n'
        "        return 1;\n    }\n\n",
    )
    omit(core, "    if (ngx_process == NGX_PROCESS_SINGLE) {", "    return 0;\n}", "    ngx_single_process_cycle(cycle);\n\n")
    change(core, "    ngx_pid = ngx_getpid();\n    ngx_parent = ngx_getppid();", "    ngx_pid = 1;\n    ngx_parent = 0;")
    omit(core, "    if (ccf->user == (uid_t) NGX_CONF_UNSET_UINT && geteuid() == 0)", "    if (ccf->lock_file.len", "")
    start = Path(core).read_text().index("ngx_set_user(ngx_conf_t *cf, ngx_command_t *cmd, void *conf)\n{")
    p = Path(core)
    s = p.read_text()
    begin = s.index("{", start)
    end = s.index("\n}", begin)
    p.write_text(s[:begin] + '{\n    return "is unavailable in the foreground WASI configuration";' + s[end:])
    pc = "src/os/unix/ngx_process_cycle.c"
    omit(pc, "#include <ngx_channel.h>", "ngx_uint_t    ngx_process;")
    omit(pc, "static u_char  master_process[]", "void\nngx_single_process_cycle")
    p = Path(pc)
    s = p.read_text()
    p.write_text(s[:s.index("\n        if (ngx_terminate")] + "\n    }\n}\n")
    for file in ("ngx_channel.c", "ngx_process.c", "ngx_daemon.c",
                 "ngx_udp_send.c", "ngx_udp_sendmsg_chain.c"):
        change("auto/sources", "            src/os/unix/" + file + " \\\n", "")
    change("auto/sources", "            src/event/ngx_event_udp.c \\\n", "")
    change("auto/unix", "have=NGX_HAVE_UNIX_DOMAIN . auto/have", "have=NGX_HAVE_UNIX_DOMAIN . auto/nohave")
    change("auto/unix", 'ngx_feature_name="NGX_HAVE_FIONBIO"', 'ngx_feature_name=')
    change("auto/unix", 'ngx_feature_name="NGX_HAVE_FIONREAD"', 'ngx_feature_name=')
    p = Path("auto/unix")
    s = p.read_text()
    feature = s.index('ngx_feature_name="NGX_HAVE_ACCEPT4"')
    end = s.index(". auto/feature", feature)
    p.write_text(s[:end] + "have=NGX_HAVE_ACCEPT4 . auto/nohave" + s[end + len(". auto/feature"):])

    # Only one interpreter thread can access these NGINX atomic values.
    change("src/os/unix/ngx_atomic.h", "#define NGX_HAVE_ATOMIC_OPS  0", "#define NGX_HAVE_ATOMIC_OPS  1")
    p = Path("src/event/ngx_event.c")
    s = p.read_text()
    start = s.index("    if (ngx_timer_resolution &&", s.index("        if (module->actions.init(cycle"))
    end = s.index("    if (ngx_event_flags & NGX_USE_FD_EVENT)", start)
    s = s[:start] + (
        "    if (ngx_timer_resolution) {\n"
        "        ngx_log_error(NGX_LOG_EMERG, cycle->log, 0,\n"
        '                      "timer_resolution is unavailable in foreground WASI");\n'
        "        return NGX_ERROR;\n"
        "    }\n\n"
    ) + s[end:]
    s=s.replace("rev->handler = ngx_event_recvmsg;", "return NGX_ERROR;")
    p.write_text(s)
    for item in ["ngx_udp_unix_send,", "ngx_udp_unix_sendmsg_chain,"]:
        change("src/os/unix/ngx_posix_init.c", item, "NULL,")
    change("src/core/ngx_config.h", "#define NGX_HAVE_SO_SNDLOWAT     1", "#define NGX_HAVE_SO_SNDLOWAT     0")

    change("src/core/ngx_connection.c", "ngx_udp_rbtree_insert_value", "ngx_rbtree_insert_value")
    for header in ("pwd.h", "grp.h", "sys/wait.h", "netdb.h"):
        change("src/os/unix/ngx_posix_config.h", f"#include <{header}>\n", "")
    for name in ("ngx_trylock_fd", "ngx_lock_fd", "ngx_unlock_fd"):
        omit("src/os/unix/ngx_files.c", f"{name}(ngx_fd_t fd)\n{{", "\n}",
             f"{name}(ngx_fd_t fd)\n{{\n    return ENOTSUP;")
    omit("src/event/ngx_event.c", "ngx_send_lowat(ngx_connection_t *c, size_t lowat)\n{",
         "\n}", "ngx_send_lowat(ngx_connection_t *c, size_t lowat)\n{\n"
         "    return lowat == 0 ? NGX_OK : NGX_ERROR;")
    p = Path("src/event/ngx_event.c")
    s = p.read_text()
    start = s.index("static void\nngx_timer_signal_handler")
    end = s.index("\n}", start) + 2
    p.write_text(s[:start] + s[end:])


if __name__ == "__main__":
    prepare()
