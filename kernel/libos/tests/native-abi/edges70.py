# SPDX-License-Identifier: MPL-2.0
"""Compare lexical source references. This is not a runtime call graph."""
import argparse
from collections import defaultdict
import csv
import io
from pathlib import Path
import re
import subprocess
import tarfile
from tree_sitter import Language, Parser
import tree_sitter_rust

parser = Parser(Language(tree_sitter_rust.language()))

p = argparse.ArgumentParser()
p.add_argument("repo")
p.add_argument("edges", type=Path, help="original edges.csv")
p.add_argument("out", type=Path)
p.add_argument("--head", default="HEAD")
args = p.parse_args()
args.out.mkdir()
libs = "deadline-queue event-wait fd-table io-abi linux-ops open-file task-abi vm-abi work-state".split()
guest = "kernel/libos/ports/memcached/guest/src"
paths = ["kernel/core/src", "kernel/libos/src", guest, "kernel/libs"]


def save(name, header, rows):
    with (args.out / name).open("w", encoding="utf8", newline="") as f:
        writer = csv.writer(f)
        writer.writerow(header.split())
        writer.writerows(rows)


def git(*argv):
    return subprocess.check_output(["git", "-C", args.repo, *argv])


def files(ref):
    raw = git("archive", "--format=tar", ref, "--", *paths)
    with tarfile.open(fileobj=io.BytesIO(raw)) as archive:
        for item in archive:
            if item.isfile() and item.name.endswith(".rs"):
                yield item.name, archive.extractfile(item).read().decode("utf8").splitlines()


def scan(ref):
    edges = defaultdict(set)
    calls = []
    safety = []
    snapshot = dict(files(ref))
    modules = {name.split("/")[3].removesuffix(".rs") for name in snapshot
               if name.startswith("kernel/core/src/")}
    for path, lines in snapshot.items():
        core = path.startswith("kernel/core/")
        lib = path.startswith("kernel/libs/")
        if lib and path.split("/")[2] not in libs:
            continue
        src = path.split("/")[3].removesuffix(".rs")
        if core:
            root = parser.parse("\n".join(lines).encode()).root_node
            if root.has_error:
                print("parser recovery", ref, path)
            stack = [root]
            while stack:
                node = stack.pop()
                if node.type in ("line_comment", "block_comment", "string_literal"):
                    continue
                if node.type in ("scoped_identifier", "scoped_type_identifier",
                                 "scoped_use_list", "use_wildcard"):
                    text = node.text.decode()
                    if re.match(r"crate::\s*\{", text):
                        group = node.child_by_field_name("list") or node.named_children[-1]
                        targets = [m[0] for child in group.named_children
                                   if (m := re.match(r"\w+", child.text.decode()))]
                    else:
                        targets = re.findall(r"^crate::(\w+)", text)
                    for dst in targets:
                        if dst in modules and dst != src:
                            edges[src, dst].add(path)
                stack.extend(node.named_children)
        for no, line in enumerate(lines, 1):
            code = line.split("//", 1)[0].strip()
            if lib or path.startswith(guest + "/"):
                if re.search(r"\bunsafe\b|\baster_core::", code):
                    safety.append((path, no, code))
            if lib:
                continue
            for dep in re.findall(r"\baster_(\w+)::", code):
                name = dep.replace("_", "-")
                if name in libs:
                    calls.append((name, "K" if core else "G", path, no, code))
    return edges, calls, safety


history = {}
with args.edges.open(encoding="utf-8-sig", newline="") as f:
    for rev, src, dst, count, _ in csv.reader(f):
        if rev == "f7a60259b":
            history[src, dst] = int(count)
if not history:
    raise SystemExit("missing original refactor/libos rows")
ref = git("rev-parse", "--verify", args.head + "^{commit}").decode().strip()
base, _, _ = scan("f7a60259b")
if {edge: len(paths) for edge, paths in base.items()} != history:
    raise SystemExit("historical edge counts differ")
previous, old_calls, _ = scan("83249a9a4")
now, calls, safety = scan(ref)
save("edges.csv", "source target historical_files base_files h6_files h7_files",
     [(a, b, history.get((a, b), 0), len(base[a,b]), len(previous[a,b]), len(now[a,b]))
      for a, b in sorted(history.keys() | base.keys() | previous.keys() | now.keys())])
save("calls.csv", "component entry path line reference", sorted(calls))
save("review.csv", "path line candidate", safety)
counts = []
for name in libs:
    row = [len({r[2] for r in group if r[:2] == (name, side)})
           for group in (old_calls, calls) for side in ("K", "G")]
    if not all(row[2:]):
        raise SystemExit("missing entry reference: " + name)
    counts.append([name, *row])
save("entries.csv", "component h6_K h6_G h7_K h7_G", counts)
print(ref, "references", len(calls), "review candidates", len(safety))
