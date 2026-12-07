# SPDX-License-Identifier: MPL-2.0
"""Apply process-facing constraints for the foreground WASI experiment."""
from pathlib import Path
import re
import sys

src = Path(sys.argv[1]) / "src"
flag = "ASTER_REDIS_FOREGROUND_WASI"

def choose(posix, wasi):
    return f"#ifdef {flag}\n{wasi}\n#else\n{posix}\n#endif"

def replace_function(text, name, wasi):
    pattern = re.compile(rf"^((?:int|void) {name}\([^\n]*\) {{)\n(.*?)^\}}", re.M | re.S)
    replaced, matches = pattern.subn(lambda m: m[1] + "\n" + choose(m[2].rstrip("\n"), wasi) + "\n}", text)
    assert matches == 1, name
    return replaced

def replace_line(text, line, replacement):
    assert text.count(line) == 1, line
    return text.replace(line, replacement)

file = src / "server.c"
text = file.read_text()
cases = {
    "checkChildrenDone": "    /* This profile never starts child processes. */",
    "restartServer": "    UNUSED(flags);\n    UNUSED(delay);\n    errno = ENOTSUP;\n    return C_ERR;",
    "adjustOpenFilesLimit": """    /* The select backend reserves entries beyond the client limit. */
    const unsigned int client_limit = FD_SETSIZE - CONFIG_FDSET_INCR - 1;
    if (server.maxclients > client_limit) {
        serverLog(LL_WARNING, "maxclients reduced to %u by the WASI select capacity", client_limit);
        server.maxclients = client_limit;
    }""",
    "daemonize": '    serverPanic("Daemon mode is unavailable in the foreground WASI profile");',
    "setupSignalHandlers": "    /* The guest runs without host process signals. */",
    "setupChildSignalHandlers": '    serverPanic("The foreground WASI profile cannot start a child");',
    "redisFork": "    UNUSED(purpose);\n    errno = ENOTSUP;\n    return -1;",
}
for name, wasi in cases.items():
    text = replace_function(text, name, wasi)
line = '#include "server.h"\n'
text = replace_line(text, line, line + f"#ifdef {flag}\n#include <sys/select.h>\n#endif\n")
for line, wasi in [
    ("    tzset(); /* Populates 'timezone' global. */", "    /* The WASI environment uses UTC. */"),
    ("    umask(server.umask = umask(0777));", "    server.umask = 077;"),
]:
    text = replace_line(text, line, choose(line, wasi))
line = "                net_errno == ESOCKTNOSUPPORT || net_errno == EPFNOSUPPORT ||\n"
text = replace_line(text, line, """#ifdef ESOCKTNOSUPPORT
                net_errno == ESOCKTNOSUPPORT ||
#endif
#ifdef EPFNOSUPPORT
                net_errno == EPFNOSUPPORT ||
#endif
""")
line = "    /* Reserve dedicated used_memory slots for main + IO threads (single-writer\n"
text = replace_line(text, line, f"""#ifdef {flag}
    if (server.daemonize || server.supervised_mode != SUPERVISED_NONE ||
        server.saveparamslen != 0 || server.aof_enabled || server.io_threads_num != 1 ||
        server.cluster_enabled || server.sentinel_mode || server.tls_port || server.unixsocket) {{
        serverLog(LL_WARNING, "WASI requires foreground TCP, a single I/O thread, and no persistence");
        exit(1);
    }}
#endif

""" + line)
file.write_text(text)

file = src / "iothread.c"
text = file.read_text()
text = replace_function(text, "killIOThreads", "    serverAssert(server.io_threads_num == 1);")
file.write_text(text)

file = src / "tls.c"
text = file.read_text()
line = "#define REDISMODULE_CORE_MODULE /* A module that's part of the redis core, uses server.h too. */\n"
text = replace_line(text, line, f"#if !defined({flag})\n" + line + "#endif\n")
file.write_text(text)
