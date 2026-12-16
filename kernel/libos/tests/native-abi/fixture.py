# SPDX-License-Identifier: MPL-2.0
import hashlib
import sqlite3
from pathlib import Path

path = Path("input.db")
if not path.exists():
    with sqlite3.connect(path) as db:
        db.executescript("pragma page_size=4096; create table d(n integer primary key, b blob);")
        db.executemany("insert into d values(?,zeroblob(512))", [(i,) for i in range(64)])
    db.close()
data = path.read_bytes()
assert len(data) % 4096 == 0 and data.startswith(b"SQLite format 3\0")
Path("input.h").write_text("static const unsigned char input[]={" + ",".join(map(str, data)) + "};")
print("full", len(data), hashlib.sha256(data).hexdigest())
for i in range(0, len(data), 4096):
    print(i, hashlib.sha256(data[i:i+4096]).hexdigest())
