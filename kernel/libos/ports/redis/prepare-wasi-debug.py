# SPDX-License-Identifier: MPL-2.0
"""Limit optional terminal and process diagnostics to the capabilities of WASI."""
from pathlib import Path
import re
import sys

src = Path(sys.argv[1]) / "src"
flag = "ASTER_REDIS_FOREGROUND_WASI"

def posix(block, wasi=""):
    return f"#ifndef {flag}\n{block}" + (f"#else\n{wasi}" if wasi else "") + "#endif\n"

def replace_body(s, name, replacement):
    pattern = re.compile(rf"^((?:static )?void {name}\([^\n]*\) {{)\n(.*?)^\}}", re.M | re.S)
    result, count = pattern.subn(lambda m: m[1] + "\n" + posix(m[2], replacement) + "}", s)
    assert count == 1, name
    return result

p = src / "memtest.c"
s = p.read_text()
s = s.replace("#include <termios.h>\n#include <sys/ioctl.h>\n", posix("#include <termios.h>\n#include <sys/ioctl.h>\n"))
s = s.replace("static struct winsize ws;\n", posix("static struct winsize ws;\n", "static struct { unsigned ws_col, ws_row; } ws;\n"))
s = s.replace("#if !defined(__HAIKU__)", f"#if !defined(__HAIKU__) && !defined({flag})")
p.write_text(s)

p = src / "debug.c"
s = p.read_text()
for decl in ("#include <sys/mman.h>\n", "void sigalrmSignalHandler(int sig, siginfo_t *info, void *secret);\n"):
    s = s.replace(decl, posix(decl))
a = s.index("        char* p = mmap(")
b = s.index('    } else if (!strcasecmp(c->argv[1]->ptr,"panic"))', a)
s = s[:a] + posix(s[a:b], '        addReplyError(c,"process memory mapping is unsupported");\n') + s[b:]
for name, fallback in {
    "killMainThread": "    /* The foreground profile has no Redis worker threads. */\n",
    "setupDebugSigHandlers": "    setupSigSegvHandler();\n",
    "removeSigSegvHandlers": "    /* WASI has no POSIX process-signal handlers. */\n",
    "watchdogScheduleSignal": '''    if (period) serverLog(LL_WARNING, "process watchdog is unsupported in WASI");\n''',
}.items():
    s = replace_body(s, name, fallback)
a = s.index("/* Scans the (assumed) x86 code")
b = s.index("void setupDebugSigHandlers", a)
s = s[:a] + posix(s[a:b]) + s[b:]
a = s.index("void setupSigSegvHandler")
a = s.index("    struct sigaction act;", a)
b = s.index("\n}",a)
s = s[:a] + posix(s[a:b]+"\n").rstrip("\n") + s[b:]
a = s.index("void bugReportEnd(int killViaSignal, int sig) {")
i = s.index("    struct sigaction act;\n", a)
s = s[:i] + posix("    struct sigaction act;\n", "    UNUSED(sig);\n") + s[i + len("    struct sigaction act;\n"):]
a = s.index("    sigemptyset (&act.sa_mask);", a)
b = s.index("\n}", a)
s = s[:a] + posix(s[a:b]+"\n", "    _Exit(1);\n").rstrip("\n") + s[b:]
a = s.index("void sigalrmSignalHandler(int sig, siginfo_t *info, void *secret) {")
b = s.index("\n}", a) + 3
s = s[:a] + posix(s[a:b]) + s[b:]
p.write_text(s)
