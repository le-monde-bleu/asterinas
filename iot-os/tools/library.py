# SPDX-License-Identifier: MPL-2.0
"""Map standard providers to the v1 deployment wire layout. External roots stay flat."""
import json
import re
from assembly import ROOT, need

DOMAINS = {"rt": "rt", "mem": "memory", "flow": "flow"}
ROLES = {
    "rt": (
        "task/record",
        "task/controller",
        "scheduling/scheduler",
        "scheduling/ready_queue",
    ),
    "mem": ("memory/pool", "memory/global_heap"),
    "flow": ("service/dispatcher", "service/services", "execution/executor"),
}


def packages(root, domain):
    for role in ROLES[domain]:
        for folder in sorted((root / "components" / role).iterdir()):
            need(folder.resolve() == folder and folder.is_dir(), "linked catalog entry")
            yield folder


def standard(root, domain, name):
    if name == "api":
        return root / "contracts" / DOMAINS[domain]
    need(re.fullmatch("[a-z][a-z0-9_]{0,23}", name), "invalid implementation id")
    paths = [root / "components" / role / name for role in ROLES[domain]]
    matches = [p for p in paths if p.is_dir()]
    need(len(matches) == 1, f"missing or duplicate {domain}.{name}")
    need(matches[0].resolve() == matches[0], "linked standard provider")
    return matches[0]


def locate(base, domain, name, root=ROOT):
    if base == root / "critical":
        return standard(root, domain, name), True
    return (base / "memory" if domain == "mem" else base) / name, False


def portable(data, domain):
    # Check the sole relocation before hashing the exact portable package.
    # No other byte (including comments and whitespace) is normalized here.
    path = '"../../../../contracts/' + DOMAINS[domain] + '"'
    s = data["Cargo.toml"]
    need(s.count(path) == 1, "contract relocation mismatch")
    data["Cargo.toml"] = s.replace(path, '"../api"')


def export_review(root, out):
    """Export only independently approved files. Never derive new approvals."""
    import critical, memory

    review = (root / "critical/approval.json").read_text()
    for d, section, reader in (
        ("rt", "packages", critical.package),
        ("mem", "memory", memory.package),
    ):
        for name, expected in json.loads(review)[section].items():
            src = standard(root, d, name)
            dst = (out / "memory" if d == "mem" else out) / name
            (dst / "src").mkdir(parents=True)
            need(
                reader(root / "critical", name, root)[0] == expected,
                "standard review drift",
            )
            data = {
                p.relative_to(src).as_posix(): p.read_text()
                for p in src.rglob("*")
                if p.is_file()
            }
            if name != "api":
                portable(data, d)
            for k, v in data.items():
                (dst / k).write_text(v)
            need(reader(out, name)[0] == expected, "export review drift")
    (out / "approval.json").write_text(review)


def api_source():
    """Flatten the compatibility facade for single-file v1 clients."""
    src = (ROOT / "crates/api/src/lib.rs").read_text()

    def expand(m):
        p = ROOT / "contracts" / m[1]
        need(p.resolve() == p, "linked API input")
        return p.read_text().split("\n", 1)[1]

    return re.sub(
        r'^include!\("\.\./\.\./\.\./contracts/((?:app|policy)/\w+\.rs)"\);\n',
        expand,
        src,
        flags=re.M,
    )
