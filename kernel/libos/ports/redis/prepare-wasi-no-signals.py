# SPDX-License-Identifier: MPL-2.0
"""Omit process-signal registration in optional diagnostic paths."""
from pathlib import Path
import sys
src = Path(sys.argv[1]) / "src"

eval_file = src / "eval.c"
data = eval_file.read_text()
a = data.index("            /* Child. Let's ignore important signals")
b = data.index("            /* Log the creation of the child", a)
eval_file.write_text(data[:a] + "#ifndef ASTER_REDIS_FOREGROUND_WASI\n" +
                     data[a:b] + "#endif\n\n" + data[b:])

rdb_file = src / "redis-check-rdb.c"
data = rdb_file.read_text()
a = data.index("void rdbCheckHandleCrash(")
b = data.index("/* Check the specified RDB file.", a)
rdb_file.write_text(data[:a] + "#ifndef ASTER_REDIS_FOREGROUND_WASI\n" +
                    data[a:b] + "#else\n" +
                    "void rdbCheckSetupSignals(void) { /* WASI has no process signals. */ }\n" +
                    "#endif\n\n" + data[b:])
