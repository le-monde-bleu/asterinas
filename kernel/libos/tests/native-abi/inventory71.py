# SPDX-License-Identifier: MPL-2.0
"""Inventory structural changes in K, shared libraries and G across the research branch."""
import argparse
from collections import defaultdict
import csv
import io
from pathlib import Path
import subprocess
import tarfile
from tree_sitter import Language, Parser
import tree_sitter_rust

arg = argparse.ArgumentParser()
arg.add_argument("repo")
arg.add_argument("output", type=Path)
a = arg.parse_args()
a.output.mkdir()
parser = Parser(Language(tree_sitter_rust.language()))
libs = "deadline-queue event-wait fd-table io-abi linux-ops open-file task-abi vm-abi work-state".split()
guest = "kernel/libos/ports/memcached/guest/src/"
revs = ["f7a60259b", "18b4cb87f", "53bb318f7"]


def scan(rev):
    raw = subprocess.check_output(["git", "-C", a.repo, "archive", "--format=tar", rev, "--",
                                   "kernel/core/src", "kernel/libs", "kernel/libos/src", guest])
    inventory = defaultdict(int)
    symbols = {}
    with tarfile.open(fileobj=io.BytesIO(raw)) as files:
        for entry in files:
            path = entry.name
            if not entry.isfile() or not path.endswith(".rs"):
                continue
            if path.startswith("kernel/libs/"):
                group = path.split("/")[2]
                if group not in libs or "/src/" not in path:
                    continue
            else:
                group = ("K" if path.startswith("kernel/core/") else
                         "G" if path.startswith(guest) else "LibOS")
            data = files.extractfile(entry).read()
            root = parser.parse(data).root_node
            if root.has_error:
                print("parser recovery", rev, path)
            lines = set()
            stack = [(root, "")]
            while stack:
                node, owner = stack.pop()
                if node.type in ("line_comment", "block_comment"):
                    continue
                if node.type in ("impl_item", "trait_item", "mod_item"):
                    ty = node.child_by_field_name("type") or node.child_by_field_name("name")
                    owner += "/" + (ty.text.decode() if ty else "?")
                if node.type == "function_item":
                    key = group, path, owner, node.child_by_field_name("name").text.decode()
                    symbols[key] = symbols.get(key, 0) + 1
                if not node.children and node.text.strip():
                    lines.add(node.start_point.row)
                stack.extend((n, owner) for n in node.children)
            inventory[group] += len(lines)
    return inventory, symbols


snap = [scan(r) for r in revs]
with (a.output / "symbols.csv").open("w", newline="", encoding="utf8") as f:
    writer = csv.writer(f)
    writer.writerow(["scope", "path", "owner", "name", *revs])
    for key in sorted(set().union(*(s.keys() for _, s in snap))):
        writer.writerow([*key, *(s.get(key, 0) for _, s in snap)])
with (a.output / "inventory.csv").open("w", newline="", encoding="utf8") as f:
    writer = csv.writer(f)
    writer.writerow(["scope", "revision", "code_rows", "functions", "added", "removed", "retained"])
    for group in ["K", "G", "LibOS", *libs]:
        before = {}
        for rev, (lines, symbols) in zip(revs, snap):
            now = {k: n for k, n in symbols.items() if k[0] == group}
            total = sum(now.values())
            common = sum(min(n, before.get(k, 0)) for k, n in now.items())
            writer.writerow([group, rev, lines[group], total,
                             *([total-common, sum(before.values())-common, common] if rev != revs[0]
                               else ["", "", ""])])
            before = now
