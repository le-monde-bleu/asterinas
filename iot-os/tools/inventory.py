# SPDX-License-Identifier: MPL-2.0
"""Read-only R1 catalog. Index membership never substitutes for deployment approval."""
import hashlib
import json
import re
import tomllib

import critical
import memory
from assembly import ROOT, need
from catalog import catalog
from dataclasses import asdict
from demand import CATALOG, MODELS
from providers import PORTS, BUNDLES


def source(root, rel):
    path = root / rel
    need(path.resolve() == path and path.is_relative_to(root) and path.is_file(),
         f"invalid index path {rel}")
    return path.read_text(encoding="utf8")


def inventory(root=ROOT):
    root = root.resolve()

    def load(path):
        return tomllib.loads(source(root, path))

    schema = load("catalog/roles/modules.toml")
    roles = schema["roles"]
    domains = schema["domains"]
    defaults = load("catalog/profiles/default.toml")["defaults"]
    need(len(roles) == 9 and len({spec["trait"] for spec in roles.values()}) == 9,
         "role schema drift")
    need(schema["version"] == 1 and set(domains) == {"rt", "mem", "flow"}, "catalog schema")
    for key, spec in domains.items():
        need(spec["review"] is (key != "flow"), "review scope")
    for role, spec in roles.items():
        domain = spec["domain"]
        need(domain in domains, f"unknown domain {role}")
        api = source(root, domains[domain]["api"])
        need(re.search(r"^pub trait " + re.escape(spec["trait"]) + r"\b", api, re.M),
             f"contract drift {role}")
    entries = {}

    def register(domain, name, role, meta, rel):
        key = domain + "." + name
        need(re.fullmatch("[a-z][a-z0-9_]{0,23}", name), "invalid implementation id")
        need(key not in entries, f"duplicate {key}")
        need(role in roles and roles[role]["domain"] == domain, f"unknown role {role}")
        spec = roles[role]
        need(meta["context"] == spec["context"], f"context mismatch {key}")
        need((meta.get("contract", meta.get("version")) == schema["version"]),
             f"version mismatch {key}")
        if role == "scheduler":
            need(meta["queue"] in spec["queue"], f"queue ownership {key}")
        body = source(root, rel)
        # Early inventory drift check only. rustc remains the contract authority.
        need(re.search(r"^impl(?:<[^>]+>)?\s+" + re.escape(spec["trait"]) +
                       r"\s+for\s+Plugin\b", body, re.M), f"implementation drift {key}")
        entries[key] = dict(role=role, source=rel, metadata=meta,
                            source_sha256=hashlib.sha256(body.encode()).hexdigest())

    base = root / "critical"
    approvals = json.loads(source(root, "critical/approval.json"))
    for domain, directory, reader, section in [
        ("rt", base, critical.package, "packages"),
        ("mem", base / "memory", memory.package, "memory"),
    ]:
        for folder in sorted(directory.iterdir()):
            if folder.name in {"target", "model", "memory", "api"} or not folder.is_dir():
                continue
            need(folder.resolve() == folder, "linked catalog entry")
            meta, _ = reader(base, folder.name)
            rel = (folder/"src/lib.rs").relative_to(root).as_posix()
            register(domain, folder.name, meta["kind"], meta, rel)
        for name in approvals[section]:
            if name != "api":
                need(domain+"."+name in entries, f"missing implementation {domain}.{name}")

    for role, group in load("catalog/roles/flow.toml").items():
        need(role in roles and roles[role]["domain"] == "flow", "unknown flow role")
        for name in group["implementations"]:
            register("flow", name, role, {"context": "value-only", "contract": 1},
                     f"flow/{name}/src/lib.rs")
    actual = {f"flow.{p.parent.name}" for p in (root/"flow").glob("*/Cargo.toml")
              if p.parent.name not in {"api", "model"}}
    need(actual == {k for k in entries if k.startswith("flow.")}, "flow coverage")
    need({item["role"] for item in entries.values()} == set(roles), "role coverage")
    need(set(defaults) == {k for k, v in roles.items() if v["domain"] != "mem"},
         "missing or excess defaults")
    for role, name in defaults.items():
        need(name in entries and entries[name]["role"] == role, f"default mismatch {role}")
    legacy = load("tools/component.toml")
    policies = {k: dict(default=next(iter(v)), choices=v) for k, v in legacy["choices"].items()}
    capabilities = {}
    for provider in CATALOG:
        capabilities.setdefault(provider.provides, []).append(asdict(provider))
    ports = {name: dict(field=field, kind=kind, parent=parent, default=default)
             for name, (field, kind, parent, default) in PORTS.items()}
    return dict(version=1, roles=roles, domains=domains, implementations=entries,
                capabilities=capabilities, ports=ports, models=MODELS, bundles=BUNDLES,
                defaults=defaults, policies=policies, components=legacy["component"],
                platforms=legacy["platforms"], legacy=catalog())


def lookup(index, key):
    if not key:
        return index
    if key in index["roles"]:
        return dict(role=index["roles"][key], default=index["defaults"].get(key),
                    implementations={k: v for k, v in index["implementations"].items()
                                     if v["role"] == key})
    for field in ("implementations", "policies", "components", "capabilities", "ports"):
        if key in index[field]:
            return index[field][key]
    for category in index["legacy"]["categories"].values():
        if key in category["interfaces"]:
            return category["interfaces"][key]
    raise ValueError("unknown inventory key: " + key)
