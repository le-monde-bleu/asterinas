# SPDX-License-Identifier: MPL-2.0
"""Check recorded outcomes and recompute both tables without QEMU."""
import csv, json, re, statistics, sys, hashlib
from pathlib import Path

root = Path(__file__).resolve().parents[2]
out = Path(sys.argv[1]) if len(sys.argv) > 1 else root / "results/m0"
rows, peaks = [], []
total = 0
negative = 0


def write(name, values):
    with (out / name).open("w", newline="") as f:
        writer = csv.DictWriter(f, fieldnames=list(values[0]), lineterminator="\n")
        writer.writeheader()
        writer.writerows(values)


def uart(folder):
    return (folder / "first.uart").read_bytes().decode(errors="replace")


for arch in ("x86_64", "aarch64", "riscv64"):
    folder = out / arch
    old = root / "results/p13/developer" / arch / "temperature"
    lock = hashlib.sha256((old / "boot.lock").read_text().encode()).hexdigest()
    for case in (
        ["default"]
        + [f"{p}{i}" for p in ("B", "F") for i in range(4)]
        + [f"B{i}+" for i in range(4)]
        + (["sched", "bank"] if arch == "x86_64" else [])
    ):
        rec = folder / case
        build = json.loads((rec / "build.json").read_text())
        assert build["slack"] == 8388608 - 5242880 - build["iot_image"] >= 0
        assert build["iot_stacks"] == 4194304 and build["iot_heap"] == 1048576
        runs = [json.loads(s) for s in (rec / "runs.jsonl").read_text().splitlines()]
        total += len(runs)
        negative += sum(not r["ok"] for r in runs)
        assert runs[0]["tag"] == "first" and runs[0]["ok"]
        assert all(
            r["ok"] and r["entry_ns"] and r["code"] == (33 if arch == "x86_64" else 0)
            for r in runs
            if r["ram"] == 512
        )
        text = uart(rec)
        assert "M0 ENTRY" in text
        if case.startswith(("B", "F")):
            assert "M0 DONE level=" + case[1] in text
            if case[1] == "3":
                assert "EXT OUTPUT [29, 1030, 3200, 2028]" in text
            if case[1] == "2":
                assert "EXT OUTPUT []" in text
            if case.startswith("B"):
                assert build["lock"] == lock
        else:
            assert "M0 PASS " + case in text
        if case == "sched":
            assert re.search(
                r"order=21 wakes=1 tick_requests=[1-9]\d* before=0 resumed=[1-9]\d*",
                text,
            )
        if case == "bank":
            a, b = re.search(r"bank before=(\[.*?\]) after=(\[.*?\])", text).groups()
            assert [v + 1 for v in json.loads(a)] == json.loads(b)
        timed = [r["entry_ns"] for r in runs if r["tag"].startswith("serial")]
        good = [r["ram"] for r in runs if r["ok"]]
        bad = [r["ram"] for r in runs if not r["ok"]]
        if case.startswith("B"):
            assert len(timed) == 3 and max(bad) < min(good) < 512
            assert len({r["tag"] for r in runs}) == len(runs)
            for ram in bad:
                failure = (rec / f"ram{ram}.uart").read_bytes()
                assert b"M0 ENTRY" not in failure
                assert (b"Page-Fault" if arch == "x86_64" else b"DTB") in failure
            assert all((rec / f"ram{ram}.uart").is_file() for ram in bad)
        rows.append(
            dict(
                arch=arch,
                case=case,
                **{
                    k: build[k]
                    for k in (
                        "text",
                        "data",
                        "bss",
                        "iot_image",
                        "slack",
                        "media",
                        "elf_bytes",
                    )
                },
                **build["named_text"],
                entry_ms=round(statistics.median(timed) / 1e6, 2) if timed else "",
                failed_MiB=max(bad) if bad else "",
                passed_MiB=min(good) if bad else "",
            )
        )
    for i in range(4):
        frame = uart(folder / f"F{i}")
        ranges = re.findall(
            r"Adding free frames to the allocator: ([a-f0-9]+)\.\.([a-f0-9]+)", frame
        )
        pool = sum(int(b, 16) - int(a, 16) for a, b in ranges)
        start, low, end = map(
            int, re.search(r"M0 free=(\d+) min=(\d+) end=(\d+)", frame).groups()
        )
        pages, high, live, peak = map(
            int,
            re.search(
                r"M0 pages=(\d+) peak_pages=(\d+) slots=(\d+) peak_slots=(\d+)",
                uart(folder / f"B{i}+"),
            ).groups(),
        )
        assert pool >= max(start, end) >= low > 0 and (pool - low) % 4096 == 0
        assert high >= pages and high * 4096 >= peak >= live
        peaks.append(
            dict(
                arch=arch,
                case=f"B{i}",
                pool_bytes=pool,
                entry_free=start,
                min_free=low,
                end_free=end,
                sampled_used_pages=(pool - low) // 4096,
                extra_pages=(start - low) // 4096,
                heap_peak_pages=high,
                peak_slot_bytes=peak,
                end_pages=pages,
                end_slots=live,
            )
        )
write("sizes.csv", rows)
write("memory.csv", peaks)
print(len(rows), "images", total, "boots", negative, "lower-bound failures")
