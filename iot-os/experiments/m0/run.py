# SPDX-License-Identifier: MPL-2.0
import hashlib, json, os, re, select, subprocess, sys, time
from pathlib import Path

arch = sys.argv[1]
os.environ["IOT_ARCH"] = arch
os.environ.pop("IOT_ARM_ICOUNT", None)
root = Path(__file__).resolve().parents[2]
sys.path.append(str(root))
import board

cases = [f"B{i}{flag}" for flag in ("", "+") for i in range(4)]
folder = root.parent / "records" / arch


def boot(case, ram, tag):
    rec = folder / case
    conf = json.loads((rec / "build.json").read_text())
    image = root.parent / arch / (case + board.EXT)
    assert hashlib.sha256(image.read_bytes()).hexdigest() == conf["image"]
    cmd = board.QEMU.copy()
    assert cmd == conf["qemu"]
    cmd[cmd.index("-m") + 1] = f"{ram}M"
    cmd += ["-kernel" if board.PCI else "-cdrom", str(image)]
    buf = bytearray()
    entry = None
    start = time.monotonic_ns()
    limit = 25 if ram == 512 else 10
    with subprocess.Popen(
        cmd,
        stdin=subprocess.DEVNULL,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        bufsize=0,
    ) as proc:
        while True:
            left = limit - (time.monotonic_ns() - start) / 1e9
            if (
                left <= 0
                or len(buf) > 262144
                or not select.select([proc.stdout], [], [], left)[0]
            ):
                proc.kill()
                break
            b = os.read(proc.stdout.fileno(), 8192)
            if not b:
                break
            buf.extend(b)
            if entry is None and b"M0 ENTRY" in buf:
                entry = time.monotonic_ns() - start
        code = proc.wait(timeout=5)
    s = buf.decode(errors="replace").replace("\r", "")
    ok = code == board.SUCCESS and entry is not None
    if case.startswith(("B", "F")):
        if case.startswith("F"):
            ok &= "M0 free=" in s
        level = int(case[1])
        match = re.search(r"M0 DONE level=(\d) ticks=(\d+)", s)
        ok &= bool(
            match and int(match[1]) == level and (int(match[2]) > 0) == (level > 0)
        )
        if level >= 2:
            ok &= "IOT EVENT count=4 period=3" in s and "finalized=1" in s
            ok &= (
                "EXT OUTPUT " + ("[]" if level == 2 else "[29, 1030, 3200, 2028]") in s
            )
        ok &= ("peak_slots=" in s) == case.endswith("+")
    else:
        ok &= "M0 PASS " + case in s
    data = dict(tag=tag, ram=ram, entry_ns=entry, code=code, ok=ok, timeout_s=limit)
    print(case, data, flush=True)
    if tag == "first" or not ok:
        (rec / (tag + ".uart")).write_bytes(bytes(buf[-12000:]))
    with (rec / "runs.jsonl").open("a") as f:
        f.write(json.dumps(data) + "\n")
    if ram == 512 and not ok:
        raise RuntimeError(s[-500:])
    return ok


if sys.argv[2:] == ["sweep"]:
    for case in cases:
        for ram in (128, 64, 32, 16, 8, 4):
            if not boot(case, ram, f"ram{ram}"):
                if ram == 128:
                    boot(case, 256, "ram256")
                break
elif sys.argv[2:] in (["time"], ["serial"]):
    for i in range(3):
        for case in cases if i % 2 == 0 else cases[::-1]:
            boot(case, 512, f"{sys.argv[2]}{i}")
else:
    for case in sys.argv[2:] or cases:
        boot(case, 512, "first")
