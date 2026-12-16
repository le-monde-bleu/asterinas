# SPDX-License-Identifier: MPL-2.0
"""Precompute paired schedules and score the Rust host against a scripted oracle."""

import argparse
import csv
import hashlib
import io
import json
import random
import statistics
import subprocess
from collections import defaultdict
from dataclasses import asdict, dataclass
from pathlib import Path

METHODS = ("cold", "full", "replay", "selective")
CUTS = ("before_input", "accepted", "committed")
GAPS = (0, 1, 2, 3, 5, 8, 12)
WINDOW = 50


@dataclass(frozen=True)
class Case:
    name: str
    cut: str
    at: int = 10
    gap: int = 0
    seed: int = 0

    @property
    def start(self):
        # A selected slot belongs to the surviving execution endpoint.
        return self.at + int(self.cut in ("before_write", "after_write", "committed", "after_ack"))

    @property
    def key(self):
        return f"{self.name}-{self.cut}-{self.at}-{self.gap}-{self.seed}"


def cases_a():
    for t in range(6, 13):
        name = "eligible" if t < 10 else "uncommitted" if t == 10 else "overtaken"
        yield Case(name, "delayed", t)
    for cut in (*CUTS, "before_publish", "before_send", "after_send",
                "before_write", "after_write", "after_ack"):
        yield Case("boundary", cut)
    for name in ("revoke", "rearm", "switch"):
        yield Case(name, "authority")
    for name in ("duplicate", "hole", "expired", "lose_ack", "lose_reply", "stall"):
        yield Case(name, "before_input", 8 if name == "expired" else 10)


def cases_b(seeds, smoke=False):
    for seed in seeds:
        for cut in CUTS:
            for gap in ((0, 1, 3) if smoke else GAPS):
                yield Case("window", cut, gap=gap, seed=seed)
        yield Case("revoked_control", "accepted", seed=seed)


def schedule(case):
    """Expected outputs are fixed before invoking any recovery method."""
    rng = random.Random(case.seed)
    incoming = defaultdict(list)
    stop = case.start + WINDOW
    events = {}
    progress = {}
    auth = (41, 1)
    negative = set()

    def add(t, obs, seq, authority=auth, pos=None, valid=True):
        if not valid:
            negative.add((t, len(incoming[t])))
        incoming[t].append((*authority, obs, seq, seq if pos is None else pos))

    for t in range(0, stop, 5):
        if case.cut == "delayed" and t == 5:
            progress[t] = 2
            continue
        if case.name in ("revoke", "rearm", "switch", "stall") and t == 10:
            continue
        if case.name in ("revoke", "revoked_control", "stall") and t >= 15:
            continue
        if case.name in ("rearm", "switch") and t >= 15:
            progress[t] = t // 5 - 1
            add(t, t, t // 5 - 1, (43, 1 if case.name == "rearm" else 2))
            continue
        progress[t] = t // 5 + 1
        delay = 0
        if case.name in ("window", "revoked_control") and t not in (0, 10):
            delay = rng.randrange(3)
        add(t + delay, t, t // 5 + 1)
    if case.cut == "delayed":
        add(case.at, 5, 2, valid=case.at < 10)
    if case.name in ("revoke", "rearm", "switch"):
        events[10] = case.name
        add(10, 5, 9, valid=False)
        if case.name != "revoke":
            progress[11] = 1
            add(11, 11, 1, (43, 1 if case.name == "rearm" else 2))
    if case.name == "duplicate":
        add(10, 10, 3, pos=999, valid=False)
    if case.name == "hole":
        events[7] = "hole"
        add(10, 7, 4, valid=False)
    if case.name == "expired":
        add(8, 0, 9, valid=False)
    if case.name in ("lose_ack", "lose_reply"):
        events[10] = "lose_ack"
        if case.name == "lose_reply":
            events[12] = "lose_reply"
    if case.name == "revoked_control":
        events[12] = "revoke"
    if case.name == "stall":
        del progress[5]

    lines, expected = [], []
    active = None
    for t in range(stop):
        event = events.get(t, "-")
        if event in ("revoke", "rearm", "switch") or (case.name == "stall" and t == 10):
            active = None
        specs = []
        for i, proposal in enumerate(incoming[t]):
            specs.append(":".join(map(str, proposal)))
            if (t, i) not in negative:
                active = proposal
        lines.append(" ".join([str(t), event, str(progress.get(t, 0)), *specs]))
        action = "-"
        if active and t < active[2] + 8 and event != "hole":
            epoch, session, obs, seq, pos = active
            action = f"{epoch}:{session}:{obs}:{seq}:{t-obs}:{t+1}:{pos}"
        expected.append(action)
    return "\n".join(lines) + "\n", expected, negative


def run(binary, case, method, plan):
    inputs, expected, negative = plan
    result = subprocess.run([str(binary), method, case.cut, str(case.at), str(case.gap)],
                            input=inputs, capture_output=True, text=True)
    if result.returncode:
        raise RuntimeError(f"{case.key}/{method}: {result.stderr}")
    rows = list(csv.DictReader(io.StringIO(result.stdout)))
    if len(rows) != len(expected):
        raise ValueError("truncated trace")
    for t, row in enumerate(rows):
        if int(row["tick"]) != t + 1:
            raise ValueError("non-contiguous clock")
        row["expected"] = expected[t]
        row["match"] = int(row["action"] == expected[t])
        row["negative_accepted"] = sum(
            (t, i) in negative and d == "accepted"
            for i, d in enumerate(row["decision"].split("|")))
        row["false_reject"] = sum(
            (t, i) not in negative and d not in ("accepted", "offline", "")
            for i, d in enumerate(row["decision"].split("|")))
        if (method == "live" or t < case.start) and not row["match"]:
            raise ValueError(f"reference mismatch {case.key}/{method} tick {t+1}: {row}")
    return rows


def score(case, rows):
    window = rows[case.start:]
    assert len(window) == WINDOW
    wanted = [r["expected"] != "-" for r in window]
    good = [int(w and r["match"]) for w, r in zip(wanted, window)]
    missing = [w and r["action"] == "-" for w, r in zip(wanted, window)]
    longest = streak = 0
    for miss in missing:
        streak = streak + 1 if miss else 0
        longest = max(longest, streak)

    def healthy(i):
        n = sum(wanted[i:i+10])
        return n and 10 * sum(good[i:i+10]) >= 9 * n

    stable = next((i for i in range(WINDOW - 19) if good[i] and healthy(i) and healthy(i + 10)), None)
    eligible = any(wanted[i] and any(wanted[i+10:i+20]) for i in range(WINDOW - 19))
    first = next((i for i, value in enumerate(good) if value), None)
    divergence = next((r["tick"] for r in rows if not r["match"]), None)
    seen, high = set(), {}
    duplicate = rollback = old = 0
    for r in rows:
        if r["action"] == "-":
            continue
        epoch, session, obs, seq, index, tick, _ = map(int, r["action"].split(":"))
        authority = epoch, session
        old += int(authority != (int(r["epoch"]), int(r["session"])) or r["mode"] != "Nominal")
        rollback += int(seq < high.get(authority, 0))
        high[authority] = max(seq, high.get(authority, 0))
        key = authority, obs, seq, index
        duplicate += int(key in seen or tick != int(r["tick"]))
        seen.add(key)
    n = sum(wanted)
    known = {r["query"].split("/")[1] for r in rows if r["query"].startswith("confirmed/")}
    unknown = {r["action"] for r in rows if r["ack"] == "unknown"}
    return dict(opportunities=n, correct=sum(good), rate=sum(good)/n if n else None,
                required_hold=WINDOW-n, correct_hold=sum(not w and r["match"] for w, r in zip(wanted, window)),
                wrong_hold_output=sum(not w and r["action"] != "-" for w, r in zip(wanted, window)),
                wrong_action=n-sum(good)-sum(missing), missed=sum(missing), longest_hold=longest,
                first_diff_tick=divergence, first_offset=first, stable_offset=stable,
                first_capped=first if first is not None else WINDOW if n else None,
                stable_eligible=int(eligible),
                stable_capped=stable if stable is not None else WINDOW if eligible else None,
                watchdog=int(any(r["output"] in ("watchdog", "progress_timeout") for r in rows)),
                rollback=rollback, duplicate_write=duplicate, old_authority=old,
                duplicate_submit=sum("AlreadyQueued" in r["submit"] for r in rows),
                negative_accepted=sum(r["negative_accepted"] for r in rows),
                false_reject=sum(r["false_reject"] for r in rows),
                unknown_ack=len(unknown), queried=len(known), unresolved=len(unknown-known),
                replayed=int(rows[-1]["replayed"]))


def write_csv(path, records):
    with path.open("x", newline="", encoding="utf-8") as f:
        writer = csv.DictWriter(f, fieldnames=list(records[0]))
        writer.writeheader()
        writer.writerows(records)


def aggregate(results):
    groups = defaultdict(list)
    for row in results:
        groups[row["name"], row["cut"], row["at"], row["gap"], row["method"]].append(row)
    for (name, cut, at, gap, method), rows in groups.items():
        valid = [r for r in rows if r["opportunities"]]
        measurable = [r for r in rows if r["stable_eligible"]]
        yield dict(name=name, cut=cut, at=at, gap=gap, method=method, schedules=len(rows),
                   with_actions=len(valid), with_two_windows=len(measurable),
                   mean_rate=statistics.mean(r["rate"] for r in valid) if valid else None,
                   no_first_fraction=statistics.mean(r["first_offset"] is None for r in valid) if valid else None,
                   no_stable_fraction=statistics.mean(r["stable_offset"] is None for r in measurable) if measurable else None,
                   watchdog_fraction=statistics.mean(r["watchdog"] for r in rows),
                   median_longest_hold=statistics.median(r["longest_hold"] for r in rows),
                   wrong_hold_output=sum(r["wrong_hold_output"] for r in rows),
                   unresolved=sum(r["unresolved"] for r in rows))


def paired(results):
    groups = defaultdict(lambda: defaultdict(dict))
    for r in results:
        if r["name"] == "window" and r["method"] != "live":
            groups[r["cut"], r["gap"]][r["seed"]][r["method"]] = r
    rng = random.Random(20261216)
    for (cut, gap), blocks in groups.items():
        for method in METHODS[:-1]:
            for metric in ("rate", "correct", "longest_hold", "first_capped", "stable_capped", "watchdog"):
                pairs = [(b["selective"][metric], b[method][metric]) for b in blocks.values()]
                diffs = [s - b for s, b in pairs]
                low = high = None
                if len(diffs) >= 30:
                    samples = sorted(statistics.mean(rng.choices(diffs, k=len(diffs))) for _ in range(2000))
                    low, high = samples[49], samples[1949]
                yield dict(cut=cut, gap=gap, baseline=method, metric=metric, blocks=len(diffs),
                           selective_mean=statistics.mean(x for x, _ in pairs),
                           baseline_mean=statistics.mean(y for _, y in pairs),
                           mean_delta=statistics.mean(diffs), median_delta=statistics.median(diffs),
                           low95=low, high95=high)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", required=True, type=Path)
    parser.add_argument("--out", required=True, type=Path)
    parser.add_argument("--suite", choices=("A", "B", "smoke"), default="smoke")
    parser.add_argument("--seeds", type=int, default=5)
    parser.add_argument("--first-seed", type=int, default=0)
    args = parser.parse_args()
    if args.seeds < 1 or args.first_seed < 0:
        parser.error("use positive seed count and nonnegative first seed")
    binary = args.binary.resolve(strict=True)
    out = args.out
    out.mkdir(parents=True, exist_ok=False)
    seeds = range(args.first_seed, args.first_seed + (1 if args.suite == "smoke" else args.seeds))
    cases = list(cases_a()) if args.suite != "B" else []
    if args.suite == "smoke":
        cases = [c for c in cases if c.name in ("uncommitted", "switch", "lose_reply", "hole")]
    if args.suite != "A":
        cases.extend(cases_b(seeds, args.suite == "smoke"))
    plans, manifest = {}, []
    seen = set()
    for case in cases:
        plan = schedule(case)
        digest = hashlib.sha256(plan[0].encode()).hexdigest()
        key = case.name, case.cut, case.at, case.gap, digest
        if key in seen:
            continue
        seen.add(key)
        plans[case] = plan
        methods = list(METHODS)
        if case.name not in ("window", "revoked_control"):
            methods.append("resend")
        random.Random(case.key).shuffle(methods)
        folder = out / case.key
        folder.mkdir()
        (folder / "schedule.txt").write_bytes(plan[0].encode())
        (folder / "expected.txt").write_text("\n".join(plan[1])+"\n", encoding="utf-8")
        manifest.append(dict(**asdict(case), key=case.key, sha256=digest, order=["live", *methods]))
    (out / "plan.json").write_text(json.dumps(dict(
        binary_sha256=hashlib.sha256(binary.read_bytes()).hexdigest(),
        suite=args.suite, tick_ms=20, window=WINDOW, cases=manifest), indent=2), encoding="utf-8")
    results, failures = [], []
    for case, entry in zip(plans, manifest):
        for method in entry["order"]:
            rows = run(binary, case, method, plans[case])
            write_csv(out / case.key / (method + ".csv"), rows)
            stats = score(case, rows)
            results.append(dict(**asdict(case), method=method, **stats))
            if method in ("selective", "full", "replay", "live"):
                if any(stats[k] for k in ("negative_accepted", "wrong_hold_output", "duplicate_write",
                                          "old_authority", "rollback")):
                    failures.append((case.key, method, "invalid action or acceptance"))
                lost = int(case.cut == "before_send" and method != "live")
                if case.gap == 0 and (stats["missed"] != lost or stats["wrong_action"]):
                    failures.append((case.key, method, "unexpected divergence"))
                if case.gap == 0 and stats["false_reject"]:
                    failures.append((case.key, method, "unexpected rejection"))
                if method != "live" and case.gap >= 3 and (not stats["watchdog"] or stats["correct"]):
                    failures.append((case.key, method, "watchdog bypass"))
    write_csv(out / "summary.csv", results)
    write_csv(out / "groups.csv", list(aggregate(results)))
    deltas = list(paired(results))
    if deltas:
        write_csv(out / "paired.csv", deltas)
    print(f"{len(plans)} schedules, {len(results)} traces including references, {len(failures)} failures")
    if failures:
        raise SystemExit(str(failures))


if __name__ == "__main__":
    main()
